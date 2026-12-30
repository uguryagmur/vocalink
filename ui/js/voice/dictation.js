// The microphone: cuts what is said into passages at pauses, has each written
// down, and hands them on in the order they were spoken.

import { tools } from "../actions.js";
import { hostOf, throughNetwork } from "./network.js";
import { quietest } from "./quiet.js";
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
  // Whose turn it is: a ticket, or 0 for something else that the words wait for.
  let serving = null;
  let heard = Promise.resolve();
  // Passages that are not written yet, to be tried again: [sound, passage].
  // Those without a number are not stored, and only here.
  let unsent = [];
  // What was said of them, to be closed when they are tried.
  let cards = [];
  // Recordings that are being written down ("doc/n" -> false), or whose words are
  // in the document while the server may still list them (true): never twice.
  const taken = new Map();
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
    const { join } = app.assistant;
    join.ready(false);
    if (!id || id === "cloud") return;
    const off = app.prefs.get("instructions") === "0";
    if (off && !join.wanted) return;
    // Only so that the first instruction and the first pause do not have to wait.
    const loaded = off ? app.api("/api/assistant/join", { method: "POST", json: { model: id, before: "He left", options: [". Then", " then"] } })
      : app.api("/api/assistant/prepare", { method: "POST", json: { model: id, tools: tools(app) } });
    loaded.then(() => join.ready(true), () => {});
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
      recording = { stream, ctx, before: [], chunk: [], quiet: 0, length: 0, floor: 0.003, doc: app.docs.current.id, lang: app.lang };
      node.port.onmessage = (e) => recording?.ctx === ctx && listen(e.data);
      // Headphones disconnecting or the computer sleeping must not go unnoticed.
      const [track] = stream.getAudioTracks();
      track.onended = () => {
        stop();
        say("The microphone disconnected. Start dictating again to continue.");
      };
      // Nor may a switch of the keyboard or the computer that silences it.
      track.onmute = () => recording && (recording.silent = say("Your computer has muted the microphone, so nothing is heard. Unmute it to go on."));
      track.onunmute = () => recording?.silent?.close();
      if (track.muted) track.onmute();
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
    const piece = { samples, rms, ms, speaking };
    if (!r.chunk.length && !speaking) {
      r.before.push(piece);
      if (r.before.length > 8) r.before.shift();
      return;
    }
    if (!r.chunk.length) {
      r.chunk = r.before.splice(0);
      // What is selected when somebody begins to speak is what the words replace.
      r.over = r.doc === app.editor.current ? app.editor.selected() : null;
    }
    r.chunk.push(piece);
    r.length += ms;
    r.quiet = speaking ? 0 : r.quiet + ms;
    if (r.quiet >= SILENCE_MS) flush();
    else if (r.length >= MAX_MS) split();
  }

  // Speech without a pause: cut at the quietest moment of its second half, so
  // that no word is cut in two. What follows begins the next passage.
  function split() {
    const r = recording;
    const half = Math.floor(r.chunk.length / 2);
    const radius = Math.ceil(100 / r.chunk.at(-1).ms);
    const at = quietest(r.chunk.map((p) => p.rms), half, r.chunk.length, radius);
    const rest = r.chunk.splice(at);
    flush();
    r.chunk = rest;
    r.length = rest.reduce((n, p) => n + p.ms, 0);
  }

  function flush() {
    const r = recording;
    if (!r) return;
    const { chunk, over } = r;
    r.chunk = [];
    r.over = null;
    r.quiet = r.length = 0;
    const voiced = chunk.reduce((n, p) => n + (p.speaking ? p.ms : 0), 0);
    if (voiced >= MIN_VOICE_MS) send(toWav(chunk.map((p) => p.samples), r.ctx.sampleRate), { ...settled(r.doc, r.lang, instructing), over });
  }

  function stop() {
    opening++;
    if (!recording) return;
    flush();
    recording.stream.getTracks().forEach((t) => t.stop());
    recording.ctx.close();
    recording.silent?.close();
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

  // Stored before anything is done with it, and by its number from then on.
  async function store(wav, passage) {
    const answer = await app.api(`/api/docs/${passage.docId}/recordings`, { method: "POST", body: wav });
    if (answer?.stored !== true) throw new Error("it was not stored");
    passage.n = answer.n;
    taken.set(`${passage.docId}/${passage.n}`, false);
  }

  async function transcribe(passage) {
    const { docId, n, lang, engine: used, names, commands, smart } = passage;
    const params = {
      doc: docId, n, lang, engine: used, model: await passage.model, names, commands, smart,
      // Asked only now: a passage before this one may have opened a quotation.
      quote: quoteOpen(docId, passage.ticket) ? 1 : 0,
    };
    const post = (once) => {
      // Said yes for one file: not asked again for each passage of it.
      passage.agreed ||= once;
      return app.api("/api/transcribe?" + new URLSearchParams(once ? { ...params, once: 1 } : params), { method: "POST" });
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
    if (!recording) return;
    taken.set(`${docId}/${recording}`, true);
    app.docs.dealtWith(docId, [recording]).catch(() => {});
  };
  function take(docId, n) {
    const key = `${docId}/${n}`;
    if (taken.get(key)) {
      dealtWith(docId, n);
      throw new Error("The words of that recording are in the document already.");
    }
    if (taken.has(key)) throw new Error("That recording is being written down already.");
    taken.set(key, false);
  }
  // Its words are not written: it can be tried again.
  const release = (docId, n) => void (taken.get(`${docId}/${n}`) === false && taken.delete(`${docId}/${n}`));

  function missed(passage) {
    lost.push(passage.docId);
    // "Scratch that" must not reach past a passage that is missing.
    app.editor.forgetDictated();
  }

  function retry(which = () => true) {
    const now = unsent.filter(which);
    unsent = unsent.filter((args) => !now.includes(args));
    if (!unsent.length) cards.splice(0).forEach((card) => card.close());
    for (const [sound, passage] of now) send(sound, passage);
  }
  // Refused only because VocalInk was started again: nobody has to press for that.
  app.on("renewed", () => retry(([, , code]) => code === "locked"));
  // What a failed passage says, with the way to try again. One message stands
  // for all of a kind, and its button tries all there are.
  function keep(sound, passage, text, code) {
    unsent.push([sound, passage, code]);
    cards.push(say(text, [{ label: "Try again", run: () => retry() }],
      // Closed: what is stored is not to be sent with a later one. What is not
      // stored is only here, and stays.
      () => (unsent = unsent.filter(([, p]) => p.n === undefined))));
  }
  const NOTHING = "One passage had no words to write down.";

  // Each passage is stored as soon as it is cut, and then written down: the
  // assistant may take minutes over the one before. Only what is done with the
  // words waits its turn, so the text stays in spoken order.
  function send(wav, passage) {
    const ticket = ++tickets;
    waiting.set(ticket, passage.docId);
    passage.ticket = ticket;
    // Something waits: for the card of what it waits for.
    app.emit("dictation", {});
    const stored = passage.n === undefined ? Promise.resolve(wav).then((audio) => store(audio, passage)) : Promise.resolve();
    if (passage.n !== undefined) taken.set(`${passage.docId}/${passage.n}`, false);
    stored.catch(() => {}); // said when its turn comes
    // Not for long: the words should follow the voice. A service on the
    // internet may first ask the user, so there they go one at a time.
    const turn = passage.engine === "local" ? Promise.race([heard, new Promise((go) => setTimeout(go, QUOTE_MS))]) : heard;
    const written = turn.then(async () => {
      await stored;
      while (flying.size >= MOST) await Promise.race(flying);
      const answer = transcribe(passage);
      const landed = answer.catch(() => {}).then(() => flying.delete(landed));
      flying.add(landed);
      const reply = await answer;
      if (reply) unwritten.set(ticket, { doc: passage.docId, text: reply.text });
      return reply;
    });
    heard = written.catch(() => {}); // said when its turn comes
    queue = queue.then(async () => {
      serving = ticket;
      try {
        emit();
        const reply = await written;
        if (!reply) {
          missed(passage);
          const host = passage.engine === "apple" ? "Apple" : hostOf(app, "speech");
          return void keep(wav, passage, `Nothing was sent to ${host}, so what you said is not written. The recording is kept, under “Recordings not written down” in the library.`);
        }
        if (reply.empty && !reply.action) return void app.message(NOTHING);
        app.emit("dictation", { heard: reply.text });
        await app.assistant.handle({ ...passage, ...reply, ticket });
        dealtWith(passage.docId, passage.n);
      } catch (e) {
        missed(passage);
        keep(wav, passage, `Could not write one passage (${e.message}). ` + (passage.n === undefined
          ? "It is only in this window: do not close it, and try again." : "Its recording is kept, under “Recordings not written down” in the library."), e.code);
      } finally {
        serving = null;
        release(passage.docId, passage.n);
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
    // Sound that is not stored yet and only in this window.
    get holding() { return unsent.filter(([, p]) => p.n === undefined).length; },
    retry: () => retry(),
    // Whether that recording is being written down, or was a moment ago.
    underway: (docId, n) => taken.has(`${docId}/${n}`),
    // Writes down a stored recording with `write(words)`. Returns its words; null
    // when the user would not send it.
    async again(docId, lang, n, write) {
      take(docId, n);
      // Its own card must not write it a second time.
      unsent = unsent.filter(([, p]) => p.docId !== docId || p.n !== n);
      if (!unsent.length) cards.splice(0).forEach((card) => card.close());
      try {
        const reply = await transcribe({ ...settled(docId, lang, false), commands: 0, smart: "", n });
        if (!reply) return null;
        const words = reply.text.trim();
        if (words) {
          await write(words);
          dealtWith(docId, n);
        }
        return words;
      } finally {
        release(docId, n);
      }
    },
    // Writes down the passages of a sound file for document `docId`; null when
    // the user would not send them. Words are left as they were heard.
    writer(docId, lang) {
      const passage = { ...settled(docId, lang, false), commands: 0, smart: "" };
      return async (wav) => {
        const one = { ...passage };
        await store(wav, one);
        // The caller writes the words at once.
        const reply = await transcribe(one).finally(() => release(docId, one.n));
        // Said yes for one file: not asked again for each passage of it.
        passage.agreed ||= one.agreed;
        // Not sent: the user has the file, so nothing of it is kept.
        if (!reply) await app.api(`/api/recordings/${docId}/${one.n}`, { method: "DELETE" }).catch(() => {});
        return reply && { ...reply, written: () => dealtWith(docId, one.n) };
      };
    },
    toggle: () => (recording ? stop() : start()),
    // Words of this document (of any without one) are still on their way.
    // `except`: the passage that is asking.
    pending,
    // Whether words wait for what is being done now.
    get behind() { return serving !== null && [...waiting.keys()].some((ticket) => ticket !== serving); },
    // Runs `job` after the passages spoken so far, before any spoken later.
    inTurn(job) {
      const done = queue.then(() => {
        serving = 0;
        return job();
      }).finally(() => (serving = null));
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
