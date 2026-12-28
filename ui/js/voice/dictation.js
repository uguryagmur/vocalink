// The microphone: cuts what is said into passages at pauses, has each written
// down, and hands them on in the order they were spoken.

import { tools } from "../actions.js";
import { hostOf, throughNetwork } from "./network.js";

const SILENCE_MS = 900, MAX_MS = 25000, MIN_VOICE_MS = 120;

export function createDictation(app) {
  let recording = null, starting = null, queue = Promise.resolve(), tickets = 0;
  // ticket -> document of each passage not yet written; the documents of those lost.
  const waiting = new Map(), lost = [];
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
    const offline = new OfflineAudioContext(1, Math.ceil((length * 16000) / rate), 16000);
    const node = new AudioBufferSourceNode(offline, { buffer: source });
    node.connect(offline.destination);
    node.start();
    const samples = (await offline.startRendering()).getChannelData(0);
    const view = new DataView(new ArrayBuffer(44 + samples.length * 2));
    const text = (o, s) => [...s].forEach((ch, i) => view.setUint8(o + i, ch.charCodeAt(0)));
    text(0, "RIFF"); view.setUint32(4, 36 + samples.length * 2, true); text(8, "WAVEfmt ");
    view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
    view.setUint32(24, 16000, true); view.setUint32(28, 32000, true); view.setUint16(32, 2, true); view.setUint16(34, 16, true);
    text(36, "data"); view.setUint32(40, samples.length * 2, true);
    samples.forEach((x, i) => view.setInt16(44 + i * 2, Math.max(-1, Math.min(1, x)) * 32767, true));
    return view.buffer;
  }

  async function transcribe(wav, passage) {
    const { docId, lang, engine: used, names, commands, smart } = passage;
    const params = {
      doc: docId, lang, engine: used, model: await passage.model, names, commands, smart,
      // Asked only now: the passage before this one may have opened a quotation.
      quote: docId === app.docs.current?.id && app.editor.quoteOpen() ? 1 : 0,
    };
    const post = (once) => app.api("/api/transcribe?" + new URLSearchParams(once ? { ...params, once: 1 } : params), { method: "POST", body: wav });
    if (used === "apple") return app.withNetwork("Apple", "Apple dictation has to download its data for this language first.", post);
    if (used !== "cloud") return post(false);
    return throughNetwork(app, "speech", (host) => `Your recording and your list of names are sent to ${host}, which writes it down.`, post);
  }

  function missed(passage) {
    lost.push(passage.docId);
    // "Scratch that" must not reach past a passage that is missing.
    app.editor.forgetDictated();
  }

  // Passages are written one at a time, so the text stays in spoken order.
  function send(wav, passage) {
    const ticket = ++tickets;
    waiting.set(ticket, passage.docId);
    queue = queue.then(async () => {
      try {
        emit();
        const audio = await wav;
        const reply = await transcribe(audio, passage);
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
      } catch (e) {
        missed(passage);
        // An HTTP status means the server got the audio and stored it first.
        say(`Could not write one passage (${e.message}). ` + (e.status ? "Its recording is kept in the audio folder." : "Please say it again."));
      } finally {
        waiting.delete(ticket);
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
    toggle: () => (recording ? stop() : start()),
    // Words of this document (of any without one) are still on their way.
    // `except`: the passage that is asking.
    pending,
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
