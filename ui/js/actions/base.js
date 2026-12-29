// What the actions share: parameters of the voice tools and small helpers.

import { WORDS } from "../editor/sentences.js";

// ------------------------------------------------------------------ parameters

export const object = (properties = {}, required = []) => ({ type: "object", properties, required });
export const text = { type: "string" };
export const oneOf = (...values) => ({ enum: values });
export const whole = { type: "integer", minimum: 1 };

export const TARGET = {
  type: "object",
  description: "Which part of the text. unit: the kind of piece. which: current (\"this\", \"that\"), last (counted back from the cursor, \"the last three\"), next, first, final (counted from the end of the document), all, or a number (\"the second paragraph\" is 2). \"Everything\" is unit document, which all. \"Scratch that\" or \"what I just said\" is unit dictated, which last.",
  properties: {
    unit: oneOf("word", "sentence", "paragraph", "line", "section", "document", "selection", "dictated"),
    which: { anyOf: [oneOf("current", "last", "next", "first", "final", "all"), whole] },
    count: whole,
    containing: { type: "string", description: "a word the piece mentions: \"the word never\" is unit word, containing never" },
  },
  required: ["unit", "which"],
};
export const onTarget = (more = {}) => object({ target: TARGET, ...more }, ["target", ...Object.keys(more)]);

// ------------------------------------------------------------------ helpers

export const open = (app) => Boolean(app.docs.current);
export const quoted = (s) => `“${s.length > 40 ? s.slice(0, 40) + "…" : s}”`;
export { WORDS };

// The document and the selection, without changing anything.
export const stateOf = (app) => app.editor.edit((tr) => ({ doc: tr.doc, from: tr.selection.from, to: tr.selection.to }));
// The same, with what was decided on suggestions: that is a step of the history
// that leaves the text as it is.
export const sameAs = (app, doc, decided) => stateOf(app).doc.eq(doc) && (decided === undefined || app.editor.decided === decided);
export const passage = (app, from, to) => app.editor.edit((tr) =>
  tr.doc.textBetween(from, to, app.docs.current.mode === "rich" ? "\n\n" : "\n", (leaf) => leaf.type.spec.leafText(leaf)));

// The place of a target, from its first character to its last.
export function span(app, target) {
  const found = app.editor.resolve(target);
  return { from: found[0].from, to: found.at(-1).to };
}

const MUCH = 10; // paragraphs

// A question before much of the text changes.
export function large(app, verb, ranges, everything) {
  const touched = app.editor.edit((tr) => {
    const blocks = new Set();
    for (const { from, to } of ranges) tr.doc.nodesBetween(from, to, (node, pos) => { if (node.isTextblock) blocks.add(pos); });
    return blocks.size;
  });
  if (everything) return `${verb} the whole document?`;
  return touched > MUCH ? `${verb} ${touched} paragraphs?` : "";
}

export const asks = (verb) => (app, { target }) => large(app, verb, app.editor.resolve(target), target.unit === "document");

// Several changes of the editor made into one Undo step.
export function oneStep(app, change) {
  const done = app.editor.gather();
  try {
    return change();
  } finally {
    done();
  }
}

export const keepSelection = (app) => {
  const { from, to } = stateOf(app);
  return () => app.editor.select({ from, to });
};

// Shows a document again, from the trash if closing it put it there.
export async function reopen(app, id) {
  try {
    await app.docs.open(id);
  } catch (e) {
    await app.api(`/api/docs/${id}/untrash`, { method: "POST" }).catch(() => { throw e; });
    await app.docs.open(id);
  }
}

// Back to the document that was shown.
export const backToDocument = (app) => {
  const id = app.docs.current?.id;
  return () => id && app.docs.current?.id !== id && reopen(app, id);
};

// What makes a new document remembers it here, to take it away again.
export function made(app, args) {
  const { id } = app.docs.current;
  args.made = { id, was: contents(app, id) };
}
const contents = (app, id) => JSON.stringify([app.docs.tabs.find((d) => d.id === id)?.title, app.editor.blocks(id)]);

// Back, and the document that was made goes to the trash if it is as it was
// made. Returns what stays, if something does.
export const backFromNew = (app, args) => {
  const back = backToDocument(app);
  return async () => {
    await back();
    if (!args.made) return;
    const { id, was } = args.made;
    const doc = app.docs.tabs.find((d) => d.id === id);
    // Closed meanwhile: an empty one is in the trash, another was kept on purpose.
    if (!doc) {
      const kept = (await app.api("/api/docs")).find((d) => d.id === id);
      return kept && `${quoted(kept.title || "Untitled")} was closed meanwhile, so it stays in your library.`;
    }
    const why = doc.home.kind === "file" ? "is saved as a file" : contents(app, id) !== was ? "was changed since"
      : app.dictation?.pending(id) ? "is still being written in" : "";
    if (why) return `Back where you were. ${quoted(doc.title || "Untitled")} ${why}, so it stays.`;
    // Not waited for: removing waits for the words spoken so far, and this Undo
    // has its turn among them.
    void app.docs.remove(id).catch(app.report);
  };
};

// A kind of document that cannot hold something says so once for each; a spoken
// instruction says it every time.
const told = new Set();
export function cannot(app, what, voice) {
  const { id, mode } = app.docs.current;
  const markdown = ["bold", "italic", "strikethrough", "links", "headings"].includes(what);
  const text = `${mode === "markdown" ? "Markdown" : "Plain text"} files cannot hold ${what}. ` +
    `Save as ${mode === "text" && markdown ? "Word or Markdown" : "Word"} to use it.`;
  if (voice) throw new Error(text);
  if (!told.has(id + what)) app.message(text, { kind: "info" });
  told.add(id + what);
  return "";
}

// Runs a command of the editor, or says why this document cannot.
export const command = (app, done, what, voice) => (done ? "" : cannot(app, what, voice));

// A link is opened only when the user asked for it, and with the network switch
// off only after who will see the address was named.
export async function openLink(app, url) {
  if (/^https?:/i.test(url) && !app.settings.network &&
    !await app.allowNetwork(new URL(url).host, "Opening this link shows the page in your web browser.")) return;
  window.open(url, "_blank", "noopener,noreferrer");
}

// Nothing happened: said on the card of a spoken instruction, silent otherwise.
export function nothing(voice, why) {
  if (voice) throw new Error(why);
  return "";
}

const TOO_LONG = "That is too much text for the assistant at once. Choose a shorter part.";

// Waits for the assistant, with a way to stop waiting. `send(job)` asks under
// that name, so that the assistant can be told to stop too.
export async function working(app, send, said = "Working…") {
  const job = crypto.randomUUID();
  let stop;
  const stopped = new Promise((_, reject) => (stop = reject));
  const card = app.message(said, {
    kind: "info", sticky: true,
    actions: [{
      label: "Cancel",
      run: () => {
        app.api(`/api/assistant/jobs/${job}`, { method: "DELETE" }).catch(() => {});
        stop(Object.assign(new Error("Cancelled, so nothing was changed."), { code: "cancelled" }));
      },
    }],
  });
  // Said only when something waits behind it.
  const tell = () => card.say(app.dictation?.behind ? `${said} What you dictate meanwhile is kept, and written afterwards.` : said);
  const quiet = app.on("dictation", tell);
  tell();
  try {
    return await Promise.race([send(job), stopped]);
  } catch (e) {
    if (e.code === "too_long") e.message = TOO_LONG;
    throw e;
  } finally {
    quiet();
    card.close();
  }
}

export async function documentNamed(app, name) {
  const wanted = name.toLocaleLowerCase(app.lang).replace(/[.!?]+$/, "").trim();
  const list = [...app.docs.tabs, ...await app.api("/api/docs")];
  const title = (d) => (d.title || "").toLocaleLowerCase(app.lang);
  const found = list.find((d) => title(d) === wanted) || list.find((d) => wanted && title(d).includes(wanted));
  if (!found) throw new Error(`There is no document called ${quoted(name)}.`);
  return found.id;
}

export function tab(app, by) {
  const { tabs, current } = app.docs;
  if (tabs.length < 2) throw new Error("No other document is open.");
  app.docs.show(tabs[(tabs.findIndex((d) => d.id === current.id) + by + tabs.length) % tabs.length].id);
}

export const times = (app, step, count = 1) => {
  let done = 0;
  while (done < count && app.editor[step]()) done++;
  return done;
};

export const STYLES = { title: "title", heading1: "h1", heading2: "h2", heading3: "h3", normal: "p" };

// How a target sounds in words a person understands: "the last 2 sentences".
export function named(target = {}) {
  const { unit = "selection", which = "current", count = 1, containing } = target;
  if (unit === "dictated") return "what you just said";
  if (unit === "selection") return "the selection";
  if (unit === "document") return "the whole document";
  const many = count > 1 ? `${count} ${unit}s` : unit;
  const what = containing ? `${many} with ${quoted(containing)}` : many;
  if (which === "all") return `every ${containing ? `${unit} with ${quoted(containing)}` : unit}`;
  if (typeof which === "number") return `${unit} ${which}`;
  return `the ${{ current: count > 1 ? "next" : "this", last: "last", next: "next", first: "first", final: "final" }[which]} ${what}`
    .replace(/^the this /, "this ");
}

// The entries of one subject, in a list of its own.
export function subject() {
  const list = [];
  const action = (entry) => list.push(entry);
  // Shorthand for what only changes the text at the cursor.
  const editing = (id, title, keys, run, more = {}) => action({ id, title, keys, palette: true, when: open, edits: true, effect: "text", run, ...more });
  return { list, action, editing };
}
