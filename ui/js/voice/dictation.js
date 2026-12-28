// The microphone: cuts what is said into passages at pauses, has each written
// down, and hands them on in the order they were spoken.

import { tools } from "../actions.js";
import { hostOf, throughNetwork } from "./network.js";
import { encodeWav, RATE } from "./wav.js";

const SILENCE_MS = 900, MAX_MS = 25000, MIN_VOICE_MS = 120;
// How long a passage waits to hear whether the one before opened a quotation.
const QUOTE_MS = 3000;
// So many recordings are under way at once: a browser opens six connections, and
// saving what is typed must never wait for a slow model.
const MOST = 3;

export function createDictation(app) {
  let recording = null, starting = null, queue = Promise.resolve(), tickets = 0;
  // ticket -> document of each passage not yet written; the documents of those lost.
  const waiting = new Map(), lost = [];
  // ticket -> what was heard, of those written down but not yet in their document;
  // and the writing down of the passage cut last.
  const unwritten = new Map();
  const flying = new Set();
  let heard = Promise.resolve();
  // What the user would not send, to be tried again.
  const unsent = [];
  // Raised by stop(), so that a microphone still being opened is let go.
  let opening = 0;
  // Reading aloud holds the microphone, so that it does not hear itself.
  let held = false;
  // The instruction key: down, and whether pressing it started dictation.
  let instructing = false, startedByKey = false;

  // Stopped with words still on their way is not idle yet.
  const emit = () => app.emit("dictation", { state: recording ? "listening" : waiting.size ? "thinking" : "idle" });
  const pending = (id, except) => [...waiting].some(([ticket, doc]) => ticket !== except && (!id || doc === id));
  const say = (text, actions, dismissed) => app.message(text, { kind: "error", actions, dismissed });

  function engine() {
    const wanted = app.prefs.get("engine") || "local";
    return wanted === "apple" && !app.engines.apple?.available ? "local" : wanted;
  }

  function model(lang, engines = app.engines, wanted = app.prefs.get("model." + lang)) {
    const list = (engines.speech || []).filter((m) => m.downloaded);
    const pick = [wanted, engines.recommended?.speech].map((id) => list.find((m) => m.id === id)).find(Boolean);
    return (pick || list[0])?.id || "";
  }

  // What a passage is written down with is settled when it is cut: by the time
  // its turn comes, the page may show another language.
  function settled(docId, lang, instruction) {
    const commands = app.prefs.get("commands") !== "0";
    const helper = app.assistant.model;
    const wanted = app.prefs.get("model." + lang);
    // The page's list may still be that of the language shown before.
    const list = app.engines.lang && app.engines.lang !== lang ? app.api(`/api/engines?lang=${lang}`) : app.engines;
    const chosen = Promise.resolve(list).then((engines) => model(lang, engines, wanted));
    chosen.catch(() => {}); // said when the passage is written
    return {
      docId, lang, instruction, engine: engine(), model: chosen,
      names: app.docs.tabs.find((d) => d.id === docId)?.settings?.names || "",
      commands: commands ? 1 : 0, smart: commands && helper !== "cloud" ? helper : "",
    };
  }

  function prepare() {
    const id = app.assistant.model;
    const off = app.prefs.get("instructions") === "0";
    // Only so that the first instruction does not have to wait.
    if (id && id !== "cloud" && !off) app.api("/api/assistant/prepare", { method: "POST", json: { model: id, tools: tools(app) } }).catch(() => {});
  }

  async function open() {
    if (!app.docs.current) return say("Open a document first.");
    if (engine() === "local" && !model(app.lang)) {
      say("Download a speech model first.");
      return app.show("settings/models");
    }
    app.reading.stop();
    const mine = ++opening;
    let stream, ctx;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
      ctx = new AudioContext();
      await ctx.audioWorklet.addModule("/js/voice/recorder.js");
      const node = new AudioWorkletNode(ctx, "recorder");
      ctx.createMediaStreamSource(stream).connect(node);
      node.connect(ctx.destination);
      await ctx.resume();
      if (mine !== opening) {
        stream.getTracks().forEach((t) => t.stop());
        return void ctx.close();
      }
      recording = { stream, ctx, before: [], chunk: [], voiced: 0, quiet: 0, length: 0, floor: 0.003, doc: app.docs.current.id, lang: app.lang };
      node.port.onmessage = (e) => recording?.ctx === ctx && listen(e.data);
      // Headphones disconnecting or the computer sleeping must not go unnoticed.
      stream.getAudioTracks()[0].onended = () => {
        stop();
        say("The microphone disconnected. Start dictating again to continue.");
      };
      ctx.onstatechange = () => recording?.ctx === ctx && ctx.state !== "running" && ctx.resume();
      prepare();
      emit();
    } catch (e) {
      stream?.getTracks().forEach((t) => t.stop());
      ctx?.close();
      say("Cannot use the microphone: " + e.message);
    }
  }

  function start() {
    if (recording) return Promise.resolve();
    starting ??= open().finally(() => (starting = null));
    return starting;
  }

  // Cuts the microphone stream at pauses, so each piece is a phrase or sentence.
  function listen(samples) {
    if (held) return;
    const r = recording;
    const ms = (samples.length / r.ctx.sampleRate) * 1000;
    const rms = Math.sqrt(samples.reduce((sum, x) => sum + x * x, 0) / samples.length);
    // The noise floor follows the quietest sound heard and creeps back up.
    r.floor = Math.min(rms, r.floor * 1.02 + 0.00002);
    const speaking = rms > Math.max(r.floor * 3, 0.006);
    app.emit("dictation", { level: Math.min(1, rms * 6) });
    if (!r.chunk.length && !speaking) {
      r.before.push(samples);
      if (r.before.length > 8) r.before.shift();
      return;
    }
    if (!r.chunk.length) r.chunk = r.before.splice(0);
    r.chunk.push(samples);
    r.length += ms;
    if (speaking) { r.voiced += ms; r.quiet = 0; } else r.quiet += ms;
    if (r.quiet >= SILENCE_MS || r.length >= MAX_MS) flush();
  }

  function flush() {
    const r = recording;
    if (!r) return;
    const { chunk, voiced } = r;
    r.chunk = [];
    r.voiced = r.quiet = r.length = 0;
    if (voiced >= MIN_VOICE_MS) send(toWav(chunk, r.ctx.sampleRate), settled(r.doc, r.lang, instructing));
  }

  function stop() {
    opening++;
    if (!recording) return;
    flush();
    recording.stream.getTracks().forEach((t) => t.stop());
    recording.ctx.close();
    recording = null;
    emit();
  }

  // Each passage belongs to the document that was shown when it was spoken.
  app.on("document", () => {
    if (!recording) return;
    flush();
    Object.assign(recording, { doc: app.docs.current?.id, lang: app.lang });
    if (!app.docs.current) stop();
  });

  async function toWav(chunk, rate) {
    const length = chunk.reduce((n, c) => n + c.length, 0);
    const source = new AudioBuffer({ length, sampleRate: rate });
    let at = 0;
    for (const c of chunk) { source.copyToChannel(c, 0, at); at += c.length; }
    const offline = new OfflineAudioContext(1, Math.ceil((length * RATE) / rate), RATE);
    const node = new AudioBufferSourceNode(offline, { buffer: source });
    node.connect(offline.destination);
    node.start();
    return encodeWav((await offline.startRendering()).getChannelData(0));
  }

  async function transcribe(wav, passage) {
    const { docId, lang, engine: used, names, commands, smart } = passage;
    const params = {
      doc: docId, lang, engine: used, model: await passage.model, names, commands, smart,
      // Asked only now: a passage before this one may have opened a quotation.
      quote: quoteOpen(docId, passage.ticket) ? 1 : 0,
    };
    const post = (once) => {
      // Said yes for one file: not asked again for each passage of it.
      passage.agreed ||= once;
      return app.api("/api/transcribe?" + new URLSearchParams(once ? { ...params, once: 1 } : params), { method: "POST", body: wav });
    };
    if (passage.agreed) return post(true);
    if (used === "apple") return app.withNetwork("Apple", "Apple dictation has to download its data for this language first.", post);
    if (used !== "cloud") return post(false);
    return throughNetwork(app, "speech", (host) => `Your recording and your list of names are sent to ${host}, which writes it down.`, post);
  }

  // Whether a quotation is open where passage `ticket` will go: on the page, or
  // by words that are still on their way there.
  function quoteOpen(docId, ticket) {
    let open = docId === app.docs.current?.id && app.editor.quoteOpen();
    // In the order they were spoken; a slow answer comes after a later one.
    for (const [before, { doc, text }] of [...unwritten].sort(([a], [b]) => a - b)) {
      if (before < ticket && doc === docId && /[“”]/.test(text)) open = text.lastIndexOf("“") > text.lastIndexOf("”");
    }
    return open;
  }

  // Typing goes on while a passage waits, so "stored" is not enough for the
  // server to know that its words are: it is told. Not told, it keeps the
  // recording longer, so a failure needs no message.
  const dealtWith = (docId, recording) => {
    if (recording) app.docs.dealtWith(docId, [recording]).catch(() => {});
  };

  function missed(passage) {
    lost.push(passage.docId);
    // "Scratch that" must not reach past a passage that is missing.
    app.editor.forgetDictated();
  }

  // Each passage is sent to be written down, and by that stored, as soon as it is
  // cut: the assistant may take minutes over the one before. Only what is done
  // with the words waits its turn, so the text stays in spoken order.
  function send(wav, passage) {
    const ticket = ++tickets;
    waiting.set(ticket, passage.docId);
    passage.ticket = ticket;
    // Not for long: what is not stored yet is lost with the page. A service on
    // the internet may first ask the user, so there they go one at a time.
    const turn = passage.engine === "local" ? Promise.race([heard, new Promise((go) => setTimeout(go, QUOTE_MS))]) : heard;
    const written = turn.then(async () => {
      const audio = await wav;
      while (flying.size >= MOST) await Promise.race(flying);
      const answer = transcribe(audio, passage);
      const landed = answer.catch(() => {}).then(() => flying.delete(landed));
      flying.add(landed);
      const reply = await answer;
      if (reply) unwritten.set(ticket, { doc: passage.docId, text: reply.text });
      return { audio, reply };
    });
    heard = written.catch(() => {}); // said when its turn comes
    queue = queue.then(async () => {
      try {
        emit();
        const { audio, reply } = await written;
        if (!reply) {
          missed(passage);
          const host = passage.engine === "apple" ? "Apple" : hostOf(app, "speech");
          unsent.push([audio, passage]);
          // One message stands for all of them, so its button tries all.
          return void say(`Nothing was sent to ${host}, so what you said is not written. The recording is kept in the audio folder.`,
            [{ label: "Try again", run: () => unsent.splice(0).forEach((args) => send(...args)) }],
            // Closed: these are not to be sent with a later one.
            () => unsent.splice(0));
        }
        app.emit("dictation", { heard: reply.text });
        await app.assistant.handle({ ...passage, ...reply, ticket });
        dealtWith(passage.docId, reply.recording);
      } catch (e) {
        missed(passage);
        // An HTTP status means the server got the audio and stored it first.
        say(`Could not write one passage (${e.message}). ` + (e.status ? "Its recording is kept in the audio folder." : "Please say it again."));
      } finally {
        waiting.delete(ticket);
        unwritten.delete(ticket);
        emit();
      }
    });
  }

  return {
    get on() { return Boolean(recording); },
    // Words are still on their way.
    get busy() { return Boolean(recording || starting || waiting.size); },
    start,
    stop,
    // Writes down the passages of a sound file for document `docId`; null when
    // the user would not send them. Words are left as they were heard.
    writer(docId, lang) {
      const passage = { ...settled(docId, lang, false), commands: 0, smart: "" };
      return async (wav) => {
        const reply = await transcribe(wav, passage);
        return reply && { ...reply, written: () => dealtWith(docId, reply.recording) };
      };
    },
    toggle: () => (recording ? stop() : start()),
    // Words of this document (of any without one) are still on their way.
    // `except`: the passage that is asking.
    pending,
    // Runs `job` after the passages spoken so far, before any spoken later.
    inTurn(job) {
      const done = queue.then(job);
      queue = done.catch(() => {}); // the caller's to say
      return done;
    },
    // Resolves when they are done: false when one could not be written meanwhile.
    async finished(id) {
      const from = lost.length;
      while (pending(id)) await queue;
      return !lost.slice(from).some((doc) => !id || doc === id);
    },
    // What was said before is still written; nothing is heard until resume().
    pause() {
      flush();
      held = true;
    },
    resume() {
      held = false;
      if (recording) recording.before = [];
    },
    async instruct(down) {
      if (down === instructing) return;
      // What was said before the key went down or up keeps its meaning.
      flush();
      instructing = down;
      if (down) {
        app.reading.stop();
        startedByKey = !recording && !starting;
        await start();
      } else if (startedByKey) {
        await starting;
        stop();
      }
    },
  };
}
