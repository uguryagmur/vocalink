// A sound file written down: cut at pauses and sent passage after passage the
// way dictation is, into a new document. No instructions are looked for, and
// words such as "comma" stay words: a recording was not spoken to VocalInk.

import { paragraph } from "../editor/convert.js";
import { schema } from "../editor/schema.js";
import { h } from "../core/dom.js";
import { quietest } from "./quiet.js";
import { encodeWav, RATE } from "./wav.js";

// The whole file is decoded at once: longer ones could fill the memory.
const HOURS = 2, BYTES = 1 << 30;
// For a file that does not say how long it is, only its size can be limited.
const UNTIMED = 200 << 20;
const LIMIT = `Recordings of up to ${HOURS} hours and 1 GB can be written down. Cut a longer one into parts first.`;

let busy = false;

export function choose(app) {
  const input = h("input", { type: "file", accept: "audio/*,.wav,.mp3,.m4a,.ogg,.oga,.opus,.flac,.aac", hidden: true });
  input.id = "sound";
  document.querySelector("#sound")?.remove();
  input.onchange = () => {
    input.remove();
    if (input.files[0]) offer(app, input.files[0]).catch((e) => app.message(e.message, { kind: "error" }));
  };
  document.body.append(input);
  input.click();
}

export async function offer(app, file) {
  const stamps = h("input", { type: "checkbox", id: "stamps" });
  const answer = await app.ask({
    title: `Write down “${file.name}”?`,
    text: "Its words go into a new document. Nothing in it is taken as an instruction.",
    body: h("label", { class: "check" }, stamps, h("span", {}, "Note the time before each passage")),
    buttons: [{ label: "Cancel", value: false }, { label: "Write it down", value: true, kind: "primary" }],
  });
  if (!answer) return;
  if (busy) return void app.message("Another recording is still being written down.", { kind: "error" });
  // app.recording: leaving the page asks first.
  busy = app.recording = true;
  try {
    await writeDown(app, file, stamps.checked);
  } finally {
    busy = app.recording = false;
  }
}

async function seconds(file) {
  const url = URL.createObjectURL(file);
  try {
    return await new Promise((done) => {
      const audio = new Audio();
      audio.preload = "metadata";
      audio.onloadedmetadata = () => done(Number.isFinite(audio.duration) ? audio.duration : 0);
      audio.onerror = () => done(0);
      audio.src = url;
    });
  } finally {
    URL.revokeObjectURL(url);
  }
}

// One channel at 16 kHz.
async function decode(file) {
  if (file.size > BYTES) throw new Error(LIMIT);
  const long = await seconds(file);
  if (long > HOURS * 3600 || (!long && file.size > UNTIMED)) throw new Error(LIMIT);
  let buffer;
  try {
    buffer = await new OfflineAudioContext(1, 1, RATE).decodeAudioData(await file.arrayBuffer());
  } catch {
    throw new Error(`“${file.name}” could not be read as sound.`);
  }
  const first = buffer.getChannelData(0);
  for (let c = 1; c < buffer.numberOfChannels; c++) {
    const other = buffer.getChannelData(c);
    for (let i = 0; i < first.length; i++) first[i] += other[i];
  }
  if (buffer.numberOfChannels > 1) for (let i = 0; i < first.length; i++) first[i] /= buffer.numberOfChannels;
  return first;
}

const FRAME = RATE / 50; // 20 ms

// [from, to] sample offsets of passages of at most 25 s, cut in pauses. Only
// stretches without any sound are left out.
export function cut(samples) {
  const loud = [];
  for (let at = 0; at < samples.length; at += FRAME) {
    let sum = 0;
    const end = Math.min(samples.length, at + FRAME);
    for (let i = at; i < end; i++) sum += samples[i] * samples[i];
    loud.push(Math.sqrt(sum / (end - at)));
  }
  const sorted = [...loud].sort((a, b) => a - b);
  const quiet = Math.max(0.004, Math.min(sorted[Math.floor(sorted.length / 10)] * 3, sorted[Math.floor(sorted.length * 0.9)] * 0.25));
  const out = [];
  for (let from = 0; from < loud.length;) {
    let to = loud.length, still = 0;
    const most = Math.min(loud.length, from + 1250);
    let at = from;
    for (; at < most; at++) {
      still = loud[at] < quiet ? still + 1 : 0;
      // A pause of 0.7 s after at least 2 s: cut in its middle.
      if (still >= 35 && at - from >= 100) {
        to = at - 17;
        break;
      }
    }
    // No pause: at the quietest moment of the second half.
    if (at === most && most < loud.length) to = quietest(loud, from + 595, most, 5);
    if (loud.slice(from, to).some((x) => x > 0.001)) out.push([from * FRAME, Math.min(samples.length, to * FRAME)]);
    from = to;
  }
  return out;
}

const time = (sample) => {
  const s = Math.floor(sample / RATE);
  return [s / 3600, (s / 60) % 60, s % 60].map((n) => String(Math.floor(n)).padStart(2, "0")).join(":");
};

// One paragraph at the end of document `id`, shown or not.
export function append(app, id, line) {
  const shown = app.editor.current;
  if (shown !== id) app.editor.show(id);
  app.editor.edit((tr) => {
    const node = paragraph(schema.text(line));
    const empty = tr.doc.childCount === 1 && !tr.doc.firstChild.content.size;
    if (empty) tr.replaceWith(0, tr.doc.content.size, node);
    else tr.insert(tr.doc.content.size, node);
  });
  if (shown !== id && shown) app.editor.show(shown);
}

async function writeDown(app, file, stamps) {
  let cancelled = false;
  const label = h("span", { role: "status" }, `Reading “${file.name}”…`);
  const bar = h("progress", { "aria-label": "Written down so far" });
  const panel = h("section", { class: "recording-job", "aria-label": "Writing down a recording" },
    label, bar, h("button", { type: "button", onclick: () => ((cancelled = true), panel.remove()) }, "Cancel"));
  document.body.append(panel);
  try {
    // Before the long decoding: a document that appeared after it would take
    // the cursor, and what is being typed, away.
    await app.docs.create({ title: file.name.replace(/\.[^.]+$/, ""), mode: "rich" });
    const id = app.docs.current.id, lang = app.lang;
    // Nothing to write down: the empty document goes again.
    const none = async (e) => {
      await app.docs.close(id);
      throw e;
    };
    const samples = await decode(file).catch(none);
    const pieces = cut(samples);
    if (cancelled) return;
    if (!pieces.length) return await none(new Error(`There is no sound in “${file.name}”.`));
    const send = app.dictation.writer(id, lang);
    const open = () => app.docs.tabs.some((d) => d.id === id);
    bar.max = pieces.length;
    let failures = 0;
    for (const [i, [from, to]] of pieces.entries()) {
      label.textContent = `Writing down “${file.name}”: ${i + 1} of ${pieces.length}`;
      bar.value = i;
      let reply, why;
      try {
        reply = await send(encodeWav(samples.subarray(from, to)));
      } catch (e) {
        why = e.message;
      }
      // The mark for all that is missing, so that nobody takes the text for complete.
      const rest = () => append(app, id, `[Not written down: ${time(from)} to ${time(samples.length)}]`);
      if (cancelled) {
        if (open()) rest();
        return void app.message("Stopped. What was written down so far stays.");
      }
      if (!open()) return void app.message("The document was closed, so writing down the recording stopped.");
      if (why === undefined && !reply) return void app.message("Nothing was sent, so the recording was not written down.", { kind: "error" });
      if (why !== undefined) {
        if (++failures === 3) {
          rest();
          return void app.message(`Writing down stopped: ${why}`, { kind: "error" });
        }
        // The gap is marked, so that nobody takes the text for complete.
        append(app, id, `[Not written down: ${time(from)} to ${time(to)}]`);
        continue;
      }
      failures = 0;
      const words = reply.text.replace(/\s+/g, " ").trim();
      if (words) append(app, id, stamps ? `[${time(from)}] ${words}` : words);
      reply.written();
    }
    app.message(`“${file.name}” is written down.`, { kind: "done" });
  } finally {
    panel.remove();
  }
}
