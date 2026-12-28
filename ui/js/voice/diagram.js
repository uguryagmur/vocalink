// Diagrams by command: made from the text by the assistant, or from a template
// to fill in by hand. Also saves the pictures, which the editor only asks for.

import { made as remember } from "../actions/base.js";
import { api } from "../core/api.js";
import { message } from "../core/dialogs.js";
import { diagramSource, lines } from "../editor/markdown.js";
import { throughNetwork } from "./network.js";

const TEMPLATES = [
  ["Character map", `flowchart LR
  subgraph g1["The family"]
    a["Ann<br>the mother"]
    b["Ben<br>her son"]
  end
  c["Cleo<br>a friend"]
  a -->|"mother of"| b
  c -->|"friend of"| a`],
  ["Story flow", `flowchart TD
  a["A letter arrives"] --> b["Ann reads it"]
  b -->|"believes it"| c["Ann leaves town"]
  b -->|"does not"| d["Ann burns it"]`],
  ["Timeline", `timeline
  title The story
  1998 : Ann is born
  2016 : Ann leaves home
  2024 : The letter arrives`],
  ["Mind map", `mindmap
  root(("My book"))
    n1["People"]
      n2["Ann"]
    n3["Places"]
      n4["The harbour"]`],
  ["Flowchart", `flowchart TD
  a["Start"] --> b{"Ready?"}
  b -->|"yes"| c["Go on"]
  b -->|"no"| a`],
];

const DOWNLOAD = "To draw a diagram from your text, download an assistant model. You can also insert a diagram and fill it in yourself.";

const fenced = (mermaid) => ["```mermaid", ...mermaid.split("\n"), "```"];
const paragraphs = (schema, texts) => texts.map((t) => schema.nodes.paragraph.create(null, t ? schema.text(t) : null));
const blocks = (texts) => texts.map((t) => ({ style: "p", runs: t ? [{ text: t }] : [] }));

const cursor = (app) => app.editor.edit((tr) => ({ doc: tr.doc, from: tr.selection.from, to: tr.selection.to, line: tr.selection.$head.index(0) }));

// The diagram the cursor is in, if it is in one.
function around(app) {
  const { doc, line } = cursor(app);
  const list = lines(doc);
  const block = list[line]?.diagram;
  return block && { block, source: diagramSource(list, block) };
}

// The words to draw: the chosen part, else the selection, else everything but
// the diagrams already there.
function passage(app, target) {
  const { doc, from, to } = cursor(app);
  const text = (a, b) => doc.textBetween(a, b, "\n", (leaf) => leaf.type.spec.leafText(leaf));
  if (target && target.unit !== "document") {
    const found = app.editor.resolve(target);
    return { text: text(found[0].from, found.at(-1).to), what: "the part of the text you chose" };
  }
  const markdown = app.docs.current.mode === "markdown";
  if (!target && from !== to && !(markdown && around(app))) return { text: text(from, to), what: "the selected text" };
  const list = markdown ? lines(doc) : [];
  const all = [];
  doc.forEach((node, _, i) => !list[i]?.diagram && all.push(node.textBetween(0, node.content.size, "\n", (leaf) => leaf.type.spec.leafText(leaf))));
  return { text: all.join("\n"), what: "the text of the whole document" };
}

// Puts the lines of a block after the paragraph with the cursor, or after the
// code block it is in. Returns where its first own line is.
function insert(app, mermaid) {
  return app.editor.edit((tr) => {
    const list = lines(tr.doc);
    let at = tr.selection.$head.index(0);
    while (at + 1 < list.length && ["fence", "code"].includes(list[at].kind)) at++;
    const entry = list[at];
    const empty = !entry.line.text.trim() && entry.kind === "blank";
    const before = empty ? list[at - 1] : entry;
    const after = list[at + 1];
    const texts = [...(before?.line.text.trim() ? [""] : []), ...fenced(mermaid), ...(after?.line.text.trim() || !after ? [""] : [])];
    const start = empty ? entry.pos : entry.pos + entry.node.nodeSize;
    const schema = tr.doc.type.schema;
    if (empty) tr.replaceWith(start, start + entry.node.nodeSize, paragraphs(schema, texts));
    else tr.insert(start, paragraphs(schema, texts));
    // Past the blank line and the fence.
    const first = texts.indexOf("```mermaid");
    return texts.slice(0, first + 1).reduce((pos, t) => pos + t.length + 2, start) + 1;
  });
}

// New lines for the diagram the cursor is in.
function replace(app, block, mermaid) {
  app.editor.edit((tr) => {
    const list = lines(tr.doc);
    const from = list[block.first + 1].pos, to = list[block.last].pos;
    tr.replaceWith(from, to, paragraphs(tr.doc.type.schema, mermaid.split("\n")));
  });
}

// Into this document, or for one that cannot hold it into a new one.
async function place(app, title, mermaid) {
  if (app.docs.current.mode === "markdown") return { at: insert(app, mermaid) };
  await app.docs.create({ title, mode: "markdown", blocks: blocks(["# " + title, "", ...fenced(mermaid), ""]) });
  return { made: `Made a new Markdown document “${title}” with the diagram` };
}

async function template(app) {
  const chosen = await app.ask({
    title: "Insert a diagram", text: "Pick one, then change its words to your own.",
    buttons: [{ label: "Cancel", value: null }, ...TEMPLATES.map(([name]) => ({ label: name, value: name }))],
  });
  const found = TEMPLATES.find(([name]) => name === chosen);
  if (!found) return "";
  const { at, made } = await place(app, found[0], found[1]);
  if (made) return made;
  app.editor.select({ from: at });
  app.editor.focus();
  return "Inserted a diagram";
}

// The assistant's answer, with a way to stop waiting for it.
async function working(app, job) {
  let stop, card;
  const stopped = new Promise((_, reject) => (stop = reject));
  card = app.message("Working… Reading the text takes a while.", {
    kind: "info", sticky: true,
    actions: [{
      label: "Cancel",
      run: () => {
        app.api("/api/assistant/diagram", { method: "DELETE" }).catch(() => {});
        stop(new Error("Cancelled, so nothing was changed."));
      },
    }],
  });
  try {
    return await Promise.race([job(), stopped]);
  } finally {
    card.close();
  }
}

export async function make(app, args) {
  const { kind, about = "", target } = args;
  if (!kind) return template(app);
  const model = app.assistant?.model;
  if (!model) throw new Error(DOWNLOAD);
  const { id, mode, title } = app.docs.current;
  const old = mode === "markdown" ? around(app) : null;
  const { text, what } = passage(app, target);
  if (!text.trim()) throw new Error("There is no text to draw a diagram from.");
  const json = { kind, about, text, title: title === "Untitled" ? "" : title, lang: app.lang, model };
  const post = (once) => app.api("/api/assistant/diagram", { method: "POST", json: { ...json, ...(once ? { once: true } : {}) } });
  const answer = await working(app, () => model !== "cloud" ? post(false) : throughNetwork(app, "assistant",
    (host) => `To draw the diagram, ${what}, the document's title and what you asked for are sent to ${host}.`, post));
  if (!answer) throw new Error("Nothing was sent, so nothing was changed.");
  if (app.docs.current?.id !== id) throw new Error("You changed documents while I was working, so nothing was drawn.");
  const note = answer.note ? ` ${answer.note}` : "";
  if (old) {
    const now = around(app);
    if (now?.source !== old.source) throw new Error("The diagram changed while I was working, so it was left as it is.");
    replace(app, now.block, answer.mermaid);
    return "Updated the diagram." + note;
  }
  const { made } = await place(app, answer.title, answer.mermaid);
  if (made) remember(app, args);
  return (made || "Drew the diagram") + "." + note;
}

document.addEventListener("vi-diagram-said", ({ detail }) => message(detail.text, { kind: detail.kind }));
document.addEventListener("vi-diagram-save", async ({ detail: { kind, blob } }) => {
  const name = window.app?.docs.current?.title || "Untitled";
  try {
    const { path } = await api(`/api/diagram/save?name=${encodeURIComponent(name + " diagram")}&kind=${kind}`, { method: "POST", body: blob });
    message("Saved as " + path, { kind: "done", sticky: true });
  } catch (e) {
    message(e.message, { kind: "error" });
  }
});
