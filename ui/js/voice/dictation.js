// The microphone: cuts what is said into passages at pauses, has each written
// down, and hands them on in the order they were spoken.

import { tools } from "../actions.js";
import { throughNetwork } from "./network.js";

const SILENCE_MS = 900, MAX_MS = 25000, MIN_VOICE_MS = 120;

export function createDictation(app) {
  let recording = null, starting = null, pending = 0, queue = Promise.resolve(), failures = 0, seen = 0;
  // Reading aloud holds the microphone, so that it does not hear itself.
  let held = false;
  // The instruction key: down, and whether pressing it started dictation.
  let instructing = false, startedByKey = false;

  // Stopped with words still on their way is not idle yet.
  const emit = () => app.emit("dictation", { state: recording ? "listening" : pending ? "thinking" : "idle" });
  const say = (text, actions) => app.message(text, { kind: "error", actions });

  function engine() {
    const wanted = app.prefs.get("engine") || "local";
    return wanted === "apple" && !app.engines.apple?.available ? "local" : wanted;
  }

  function model(lang) {
    const list = (app.engines.speech || []).filter((m) => m.downloaded);
    const pick = [app.prefs.get("model." + lang), app.engines.recommended?.speech]
      .map((id) => list.find((m) => m.id === id)).find(Boolean);
    return (pick || list[0])?.id || "";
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
    let stream, ctx;
    try {
      stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
      ctx = new AudioContext();
      await ctx.audioWorklet.addModule("/js/voice/recorder.js");
      const node = new AudioWorkletNode(ctx, "recorder");
      ctx.createMediaStreamSource(stream).connect(node);
      node.connect(ctx.destination);
      await ctx.resume();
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
    if (voiced >= MIN_VOICE_MS) send(chunk, r.ctx.sampleRate, { docId: r.doc, lang: r.lang, instruction: instructing });
  }

  function stop() {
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

  function transcribe(wav, passage) {
    const used = engine();
    const commands = app.prefs.get("commands") !== "0";
    const helper = app.assistant.model;
    const params = {
      doc: passage.docId, lang: passage.lang, engine: used, model: model(passage.lang),
      names: app.docs.current?.settings?.names || "", commands: commands ? 1 : 0,
      smart: commands && helper !== "cloud" ? helper : "",
      // Asked only now: the passage before this one may have opened a quotation.
      quote: passage.docId === app.docs.current?.id && app.editor.quoteOpen() ? 1 : 0,
    };
    const post = (once) => app.api("/api/transcribe?" + new URLSearchParams(once ? { ...params, once: 1 } : params), { method: "POST", body: wav });
    if (used !== "cloud") return post(false);
    return throughNetwork(app, "speech", (host) => `Your voice is sent to ${host}, which writes it down.`, post);
  }

  // Passages are written one at a time, so the text stays in spoken order.
  function send(chunk, rate, passage) {
    pending++;
    const wav = toWav(chunk, rate);
    queue = queue.then(async () => {
      try {
        emit();
        const reply = await transcribe(await wav, passage);
        app.emit("dictation", { heard: reply.text });
        await app.assistant.handle({ ...passage, ...reply });
      } catch (e) {
        failures++;
        // "Scratch that" must not reach past a passage that is missing.
        app.editor.forgetDictated();
        // An HTTP status means the server got the audio and stored it first.
        say(`Could not write one passage (${e.message}). ` + (e.status ? "Its recording is kept in the audio folder." : "Please say it again."));
      } finally {
        pending--;
        emit();
      }
    });
  }

  return {
    get on() { return Boolean(recording); },
    // Words are still on their way.
    get busy() { return Boolean(recording || starting || pending); },
    start,
    stop,
    toggle: () => (recording ? stop() : start()),
    // Resolves when every passage is done: false when one could not be written
    // since the last time this was asked.
    async finished() {
      let last;
      do { last = queue; await last; } while (last !== queue);
      const fine = failures === seen;
      seen = failures;
      return fine;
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
        startedByKey = !recording && !starting;
        await start();
      } else if (startedByKey) {
        await starting;
        stop();
      }
    },
  };
}
