// What VocalInk keeps besides the documents: the trash, and recordings that are
// not written down.

import { dialog } from "../core/dialogs.js";
import { h } from "../core/dom.js";
import { when } from "./sidebar.js";

const STATES = { waiting: "Not written down yet", failed: "Could not be written down", empty: "No words were heard" };
const count = (n, word) => `${n.toLocaleString()} ${word}${n === 1 ? "" : "s"}`;
const named = (d) => d.title || "Untitled";

// A list in a dialog that is read again after whatever a button did.
function listDialog(app, { title, note, load, row, empty, foot = () => [] }) {
  return dialog({ title, className: "ask sheet kept" }, (el, close) => {
    const list = h("ul", {});
    const extra = h("div", { class: "buttons" });
    // What a button of a row does, then the list as it is now.
    const run = (job, at) => async () => {
      try {
        await job();
      } catch (e) {
        app.report(e);
      }
      if (el.isConnected) await draw(at).catch(app.report);
    };
    async function draw(at) {
      const items = await load();
      list.replaceChildren(...items.map((item, i) => row(item, { run: (job) => run(job, i), close })));
      if (!items.length) list.replaceChildren(h("li", { class: "muted" }, empty));
      extra.replaceChildren(...foot(items, { run: (job) => run(job, 0) }), h("button", { onclick: () => close(), autofocus: true }, "Close"));
      // The row that had the keyboard is gone: its neighbour takes it.
      if (at !== undefined && !el.contains(document.activeElement)) {
        (list.children[Math.min(at, items.length - 1)]?.querySelector("button") || extra.lastChild).focus();
      }
    }
    el.append(h("h2", {}, title), h("p", { class: "muted" }, note), list, extra);
    draw().then(() => extra.lastChild.focus()).catch(app.report);
  });
}

const button = (label, about, onclick, more = {}) => h("button", { type: "button", "aria-label": `${label}: ${about}`, onclick, ...more }, label);
const sure = (app, title, text, label) => app.ask({
  title, text, buttons: [{ label: "Cancel", value: false, kind: "primary" }, { label, value: true, kind: "danger-text" }],
});
const entry = (name, facts, ...buttons) => h("li", {},
  h("div", { class: "about" }, h("b", { dir: "auto" }, name), h("small", {}, facts)), h("div", { class: "actions" }, buttons));

export function showTrash(app) {
  return listDialog(app, {
    title: "Recently deleted",
    note: "Deleted documents stay here until you delete them for good.",
    empty: "Nothing has been deleted.",
    load: () => app.api("/api/trash"),
    row: (d, { run }) => entry(named(d), `${count(d.words, "word")} · deleted ${when(d.deleted)}`,
      button("Put back", named(d), run(async () => {
        await app.api(`/api/docs/${d.id}/untrash`, { method: "POST" });
        app.emit("documents");
        app.message(`“${named(d)}” is back in the library.`, { kind: "done", actions: [{ label: "Open", run: () => app.docs.open(d.id) }] });
      })),
      button("Delete for good", named(d), run(async () => {
        if (await sure(app, `Delete “${named(d)}” for good?`, "Its earlier versions and recordings go with it. This cannot be undone.", "Delete for good")) {
          await app.api(`/api/trash/${d.id}`, { method: "DELETE" });
        }
      }), { class: "danger-text" })),
    foot: (items, { run }) => (items.length ? [h("button", { class: "danger-text", onclick: run(async () => {
      if (await sure(app, "Empty the list of deleted documents?", `${count(items.length, "document")} will be deleted for good. This cannot be undone.`, "Delete all")) {
        await app.api("/api/trash", { method: "DELETE" });
      }
    }) }, "Delete all for good")] : []),
  });
}

let speaker = null, playing = null;
async function play(app, { doc, n }) {
  speaker ??= new AudioContext();
  speaker.resume();
  playing?.stop();
  const buffer = await speaker.decodeAudioData(await app.api(`/api/recordings/${doc}/${n}`));
  playing = new AudioBufferSourceNode(speaker, { buffer });
  playing.connect(speaker.destination);
  playing.start();
}

// Its words go to the end of the document they were spoken into.
async function writeDown(app, { doc, n }) {
  const known = await app.api("/api/docs");
  if (!known.some((d) => d.id === doc && !d.damaged)) throw new Error("Its document is not in the library. Put it back first.");
  await app.docs.open(doc);
  const reply = await app.dictation.again(doc, app.lang, n);
  if (!reply) return;
  const words = reply.text.trim();
  if (!words) return void app.message("That recording had no words to write down.");
  const { append } = await import("../voice/recordings.js");
  append(app, doc, words);
  reply.written();
  app.message("Written at the end of the document.", { kind: "done" });
}

export function showRecordings(app) {
  return listDialog(app, {
    title: "Recordings not written down",
    note: "What you said whose words are not in a document yet.",
    empty: "Every recording is written down.",
    load: () => app.api("/api/recordings"),
    row: (r, { run, close }) => {
      const about = `${named(r)}, ${when(r.at)}`;
      return entry(named(r), `${when(r.at)} · ${count(Math.round(r.seconds), "second")} · ${STATES[r.state] || r.state}`,
        button("Play", about, () => play(app, r).catch(app.report)),
        app.dictation && button("Try again", about, () => (close(), writeDown(app, r).catch(app.report))),
        button("Delete", about, run(async () => {
          if (await sure(app, "Delete this recording?", "What was said in it is lost. This cannot be undone.", "Delete")) {
            await app.api(`/api/recordings/${r.doc}/${r.n}`, { method: "DELETE" });
          }
        }), { class: "danger-text" }));
    },
    // Not stored at all: the page is all that has them.
    foot: (items, { run }) => (app.dictation?.holding
      ? [h("button", { onclick: run(async () => app.dictation.retry()) },
        `Try again to store ${count(app.dictation.holding, "passage")} held by this window`)]
      : []),
  }).then(() => playing?.stop());
}
