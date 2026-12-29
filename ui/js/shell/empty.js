// What shows when no document is open: ways to start, the documents written
// last, and what to say.

import { $, h } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { countWords, preview } from "./preview.js";
import { when } from "./sidebar.js";
import { TEMPLATES } from "./templates.js";

// `model`: only with an assistant.
const TIPS = [
  ["“new paragraph”", "starts a new paragraph"],
  ["“comma”, “question mark”", "writes , and ?"],
  ["“scratch that”", "removes what you said last"],
  ["“delete the last sentence”", "changes the text, one Undo away"],
  ["“make that a bulleted list”", "turns it into a list"],
  ["“make this a numbered list”", "numbers the lines"],
  ["“draw the characters”", "makes a diagram of who knows whom", true],
  ["“read that back”", "reads it to you"],
  ["“make that bold”", "changes how it looks"],
  ["“make this a heading”", "gives the line a heading style", true],
  ["“make the last paragraph shorter”", "rewrites it, only because you asked", true],
  ["“stop dictating”", "turns the microphone off"],
];
const SHOWN = 4, CARDS = 8;
const FILES = { docx: "Word", odt: "OpenDocument", rtf: "Rich text", html: "Web page" };

const kind = (d) => (d.mode === "markdown" ? "Markdown" : d.mode === "text" ? "Text" : FILES[d.home.format] || "Word");

export function createEmpty(app) {
  // What was read of a document, until it changes: id -> {modified, doc}.
  const read = new Map();
  let turn = 0, tip = 0, drawn = "";

  function fill(card, doc) {
    card.querySelector(".preview").replaceWith(preview(doc));
    const words = countWords(doc.blocks);
    card.querySelector(".words").textContent = ` · ${words.toLocaleString()} word${words === 1 ? "" : "s"}`;
  }

  function card(d) {
    const el = h("button", { class: "card", "data-id": d.id, onclick: () => app.docs.open(d.id).catch(app.report) },
      h("span", { class: "preview", "aria-hidden": "true" }),
      h("span", { class: "name", dir: "auto" }, d.title || "Untitled"),
      h("small", {}, `${kind(d)} · ${when(d.modified)}`, h("span", { class: "words" })));
    const known = read.get(d.id);
    if (known?.modified === d.modified) fill(el, known.doc);
    // Only the documents on the screen are read, not the whole library.
    else app.api(`/api/docs/${d.id}`).then((doc) => {
      read.set(d.id, { modified: d.modified, doc });
      fill(el, doc);
    }).catch(() => {});
    return el;
  }

  const create = (t) => app.docs.create({ title: t.title, mode: t.mode, blocks: t.blocks }).then(() => app.editor.focus()).catch(app.report);

  const starts = () => [
    h("button", { class: "start blank", "data-action": "new_document", onclick: () => app.run("new_document") }, h("span", { class: "preview" }, icon("plus")), "Blank page"),
    ...TEMPLATES.map((t) => h("button", { class: "start", "data-template": t.id, onclick: () => create(t) }, preview(t), t.name)),
    h("button", { class: "start", "data-action": "open_document", onclick: () => app.run("open_document") }, h("span", { class: "preview" }, icon("folder")), "Open a file…"),
  ];

  function tips() {
    const list = h("dl", {});
    const show = () => {
      list.replaceChildren(...Array.from({ length: SHOWN }, (_, i) => TIPS[(tip + i) % TIPS.length]).map(([said, does, model]) =>
        h("div", {}, h("dt", {}, said), h("dd", {}, does, model && !app.assistant?.model && " (needs the assistant)"))));
      tip = (tip + SHOWN) % TIPS.length;
    };
    show();
    return h("section", { class: "say" }, h("h2", {}, "Say it"), list, h("button", { class: "link", onclick: show }, "More examples"));
  }

  async function render(again) {
    const none = !app.docs.current;
    $("#empty").hidden = !none;
    $("#scroll").hidden = none;
    if (!none) return void (drawn = "");
    const mine = ++turn;
    // A damaged one is shown, and can be brought back, in the library.
    const all = (await app.api("/api/docs")).filter((d) => !d.damaged);
    if (mine !== turn || app.docs.current) return;
    const state = JSON.stringify(all.map((d) => [d.id, d.modified, d.title]));
    if (again && state === drawn) return;
    drawn = state;
    $("#empty").replaceChildren(h("div", { class: "welcome" },
      h("header", {}, h("img", { src: "/icon.png", alt: "", class: "mark" }),
        h("div", {}, h("h1", {}, "Talk to write"),
          h("p", { class: "muted" }, "Start a page and press the microphone. Your voice and your words stay on this computer."))),
      h("section", {}, h("h2", {}, "Start with"), h("div", { class: "starts" }, starts()),
        h("p", { class: "muted" }, "You can also drop a file anywhere on this window.")),
      all.length > 0 && h("section", {}, h("h2", {}, "Recent"), h("div", { class: "cards" }, all.slice(0, CARDS).map(card)),
        all.length > CARDS && h("button", { class: "link", onclick: () => app.show("library") }, `All ${all.length.toLocaleString()} documents`)),
      tips()));
    app.decorate($("#empty"));
  }
  app.on("document", () => render().catch(app.report));
  app.on("documents", () => !app.docs.current && render(true).catch(app.report));
}
