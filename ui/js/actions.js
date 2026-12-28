// The one list of everything the user can do. Buttons, keys, the command
// palette, the voice assistant and its tests are all made from it.
//
// Beyond the contract an entry may have:
//   variants: [{ title, keys, args }]   more keys, each running it with arguments
//   confirm(app, args) -> question      asked first when it comes from the voice
//   revert(app, args) -> fn             how the voice takes back what is not a change
//                                       of the text (those are taken back with Undo)
//   on: "text" | "document"             what revert needs: its document shown and
//                                       unchanged, or only shown
//   run(app, args, voice)               `voice`: set when spoken, {ticket} of the
//                                       passage. Then what did not happen is thrown,
//                                       so that the card says it
//
// The assistant was measured with the `voice` entries below, in this order:
// experiments/assistant/tools.json is made from them by
//   python tests/ui/voice.py --write-tools
// and a test says when the two differ. Change a description only with a new
// measurement (experiments/assistant).

import { withMarks } from "./editor/sentences.js";

export const actions = [];
const action = (entry) => actions.push({ palette: false, ...entry });

export const byId = (id) => actions.find((a) => a.id === id);

// What the assistant may use, as it is told.
export const tools = (app) => actions.filter((a) => a.voice).map((a) => {
  const { description, parameters } = a.voice;
  return { name: a.id, description, parameters: typeof parameters === "function" ? parameters(app) : parameters };
});

// ------------------------------------------------------------------ parameters

const object = (properties = {}, required = []) => ({ type: "object", properties, required });
const text = { type: "string" };
const oneOf = (...values) => ({ enum: values });
const whole = { type: "integer", minimum: 1 };

const TARGET = {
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
const onTarget = (more = {}) => object({ target: TARGET, ...more }, ["target", ...Object.keys(more)]);

// ------------------------------------------------------------------ helpers

const open = (app) => Boolean(app.docs.current);
const quoted = (s) => `“${s.length > 40 ? s.slice(0, 40) + "…" : s}”`;
const WORDS = /[\p{L}\p{N}]+(['’][\p{L}]+)*/gu;

// The document and the selection, without changing anything.
export const stateOf = (app) => app.editor.edit((tr) => ({ doc: tr.doc, from: tr.selection.from, to: tr.selection.to }));
const passage = (app, from, to) => app.editor.edit((tr) =>
  tr.doc.textBetween(from, to, app.docs.current.mode === "rich" ? "\n\n" : "\n", (leaf) => leaf.type.spec.leafText(leaf)));

// The place of a target, from its first character to its last.
function span(app, target) {
  const found = app.editor.resolve(target);
  return { from: found[0].from, to: found.at(-1).to };
}

const MUCH = 10; // paragraphs

// A question before much of the text changes.
function large(app, verb, ranges, everything) {
  const touched = app.editor.edit((tr) => {
    const blocks = new Set();
    for (const { from, to } of ranges) tr.doc.nodesBetween(from, to, (node, pos) => { if (node.isTextblock) blocks.add(pos); });
    return blocks.size;
  });
  if (everything) return `${verb} the whole document?`;
  return touched > MUCH ? `${verb} ${touched} paragraphs?` : "";
}

const asks = (verb) => (app, { target }) => large(app, verb, app.editor.resolve(target), target.unit === "document");

// Several changes of the editor made into one Undo step.
function oneStep(app, change) {
  const before = stateOf(app).doc;
  const said = change();
  const after = stateOf(app).doc;
  let steps = 0;
  while (!stateOf(app).doc.eq(before) && app.editor.undo()) steps++;
  if (steps) app.editor.edit((tr) => { tr.replaceWith(0, tr.doc.content.size, after.content); });
  return said;
}

const keepSelection = (app) => {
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
const backToDocument = (app) => {
  const id = app.docs.current?.id;
  return () => id && app.docs.current?.id !== id && reopen(app, id);
};

// Nothing happened: said on the card of a spoken instruction, silent otherwise.
function nothing(voice, why) {
  if (voice) throw new Error(why);
  return "";
}

async function working(app, job) {
  const message = app.message("Working…", { kind: "info", sticky: true });
  try {
    return await job();
  } finally {
    message.close();
  }
}

async function documentNamed(app, name) {
  const wanted = name.toLocaleLowerCase(app.lang).replace(/[.!?]+$/, "").trim();
  const list = [...app.docs.tabs, ...await app.api("/api/docs")];
  const title = (d) => (d.title || "").toLocaleLowerCase(app.lang);
  const found = list.find((d) => title(d) === wanted) || list.find((d) => wanted && title(d).includes(wanted));
  if (!found) throw new Error(`There is no document called ${quoted(name)}.`);
  return found.id;
}

function tab(app, by) {
  const { tabs, current } = app.docs;
  if (tabs.length < 2) throw new Error("No other document is open.");
  app.docs.show(tabs[(tabs.findIndex((d) => d.id === current.id) + by + tabs.length) % tabs.length].id);
}

const times = (app, step, count = 1) => {
  let done = 0;
  while (done < count && app.editor[step]()) done++;
  return done;
};

function cycle(app, key, order) {
  const next = order[(order.indexOf(app.prefs.get(key) ?? order[0]) + 1) % order.length];
  app.prefs.set(key, next);
  app.emit("settings");
  return next;
}

function rate(app, by) {
  const next = Math.min(1.6, Math.max(0.6, Math.round(((+app.prefs.get("rate") || 1) + by) * 10) / 10));
  app.prefs.set("rate", String(next));
  app.emit("settings");
  return `Voice speed ${next.toFixed(1)}`;
}

const STYLES = { title: "title", heading1: "h1", heading2: "h2", heading3: "h3", normal: "p" };

// ------------------------------------------------------------------ for the voice too

action({
  id: "delete", title: "Delete text", when: open,
  voice: { description: "Delete part of the text.", parameters: onTarget() },
  confirm: asks("Delete"),
  run: (app, { target }) => `Removed ${app.editor.deleteTarget(target)}`,
});

action({
  id: "replace", title: "Replace a word", when: open,
  voice: { description: "Change a word or name into another, everywhere.", parameters: object({ find: text, with: text }, ["find", "with"]) },
  confirm: (app, args) => large(app, "Replace words in", app.editor.find(args.find), false),
  run: (app, args) => `Replaced ${quoted(args.find)} in ${app.editor.replaceText({ find: args.find, with: args.with, all: true })}`,
});

action({
  id: "rewrite", title: "Rewrite text", when: open,
  voice: { description: "Change existing text as told: rephrase, shorten, translate, correct.", parameters: onTarget({ instruction: text }) },
  confirm: asks("Rewrite"),
  run: async (app, { target, instruction }) => {
    const id = app.docs.current.id;
    const found = span(app, target);
    const marked = app.editor.edit((tr) => withMarks(tr.doc, app.docs.current.mode, found.from, found.to));
    const old = passage(app, marked.from, marked.to);
    const written = await working(app, () => app.assistant.write(instruction, old));
    if (app.docs.current?.id !== id || passage(app, marked.from, marked.to) !== old) {
      throw new Error("The text changed while I was working, so nothing was replaced. Please ask again.");
    }
    app.editor.select(marked);
    app.editor.setTarget({ unit: "selection" }, written.trim());
    return "Rewrote the passage";
  },
});

action({
  id: "compose", title: "Write new text", when: open,
  voice: { description: "Write new text at the cursor because the user asks for it, e.g. \"write a short poem about rain\".", parameters: object({ instruction: text }, ["instruction"]) },
  run: async (app, { instruction }) => {
    const id = app.docs.current.id;
    const written = await working(app, () => app.assistant.write(instruction, ""));
    if (app.docs.current?.id !== id) throw new Error("You changed documents while I was working, so nothing was written.");
    const why = app.editor.insertDictated(written.trim().replace(/\n{2,}/g, "\u2029"));
    if (why) throw new Error(why);
    return "Wrote new text";
  },
});

action({
  id: "diagram", title: "Insert a diagram", when: open, palette: true,
  voice: {
    description: "Draw a diagram from the text: the characters and how they relate, the course of the story, a timeline, or a mind map.",
    parameters: object({ kind: oneOf("characters", "story", "timeline", "mindmap"), about: { ...text, description: "what to show, in the user's words" }, target: TARGET }, ["kind"]),
  },
  // A new document is left again; a block in this one is taken back like any text.
  revert: (app) => (app.docs.current.mode === "markdown" ? undefined : backToDocument(app)),
  // Without a kind (keys, palette) a template is offered.
  run: async (app, args) => (await import("./voice/diagram.js")).make(app, args),
});

action({
  id: "format", title: "Bold, italic or underline", when: open,
  voice: { description: "Make text bold, italic, underlined, or plain again.", parameters: onTarget({ mark: oneOf("bold", "italic", "underline", "plain") }) },
  confirm: asks("Change the format of"),
  run: (app, { target, mark }) => {
    if (mark !== "plain") return `Made ${app.editor.formatTarget(target, mark, true)} ${mark === "underline" ? "underlined" : mark}`;
    const marks = app.docs.current.mode === "rich" ? ["b", "i", "u"] : ["b", "i"];
    return oneStep(app, () => `Made ${marks.map((m) => app.editor.formatTarget(target, m, false)).at(-1)} plain`);
  },
});

action({
  id: "style", title: "Title or heading", when: open,
  voice: { description: "Make a paragraph a title, a heading or normal text.", parameters: onTarget({ style: oneOf(...Object.keys(STYLES)) }) },
  variants: [["Normal text", "0", "normal"], ["Heading 1", "1", "heading1"], ["Heading 2", "2", "heading2"], ["Heading 3", "3", "heading3"], ["Title", "T", "title"]]
    .map(([title, key, style]) => ({ title, keys: ["mod+alt+" + key], args: { style } })),
  confirm: asks("Change the style of"),
  run: (app, { target, style }) => {
    if (target) return `Changed the style of ${app.editor.styleTarget(target, STYLES[style])}`;
    if (!app.editor.setStyle(STYLES[style])) throw new Error("Plain text has no styles.");
    return "";
  },
});

action({
  id: "align", title: "Align paragraphs", when: open,
  voice: { description: "Align paragraphs.", parameters: onTarget({ to: oneOf("left", "center", "right", "justify") }) },
  variants: [["Align left", "L", "left"], ["Centre", "E", "center"], ["Align right", "R", "right"], ["Justify", "J", "justify"]]
    .map(([title, key, to]) => ({ title, keys: ["mod+shift+" + key], args: { to } })),
  confirm: asks("Align"),
  run: (app, { target, to }) => {
    const rich = app.docs.current.mode === "rich";
    if (!rich) throw new Error("Only rich text can be aligned.");
    if (!target) return void app.editor.setAlign(to) || "";
    const found = app.editor.resolve(target);
    app.editor.edit((tr) => {
      for (const { from, to: end } of found) {
        tr.doc.nodesBetween(from, end, (node, pos) => {
          if (node.isTextblock) tr.setNodeMarkup(pos, null, { ...node.attrs, align: to === "left" ? null : to });
        });
      }
    });
    return to === "justify" ? "Justified the text" : `Aligned the text ${to === "center" ? "in the centre" : "to the " + to}`;
  },
});

action({
  id: "move", title: "Move text", when: open,
  voice: { description: "Move text to the start or end of the document, or one place up or down.", parameters: onTarget({ to: oneOf("start", "end", "up", "down") }) },
  confirm: asks("Move"),
  run: (app, { target, to }) => `Moved ${app.editor.moveTarget(target, to)}`,
});

action({
  id: "select", title: "Select text", when: open,
  voice: { description: "Select text.", parameters: onTarget() },
  on: "text",
  revert: keepSelection,
  run: (app, { target }) => `Selected ${app.editor.selectTarget(target)}`,
});

action({
  id: "go_to", title: "Go to a place", when: open,
  voice: { description: "Put the cursor before or after part of the text. The end of the document: after it.", parameters: object({ target: TARGET, edge: oneOf("before", "after") }, ["target"]) },
  on: "text",
  revert: keepSelection,
  run: (app, { target, edge = "after" }) => {
    const { from, to } = span(app, target);
    app.editor.select({ from: edge === "before" ? from : to });
    app.editor.focus();
    return "Moved the cursor";
  },
});

action({
  id: "insert_text", title: "Type words", when: open,
  voice: { description: "Type exactly these words, when the user says \"write the word ...\" or \"type ...\".", parameters: object({ text }, ["text"]) },
  run: (app, args) => {
    const why = app.editor.insertDictated(args.text);
    if (why) throw new Error(why);
    return `Wrote ${quoted(args.text)}`;
  },
});

const steps = { count: { ...whole, maximum: 100 } };

action({
  id: "undo", title: "Undo", keys: ["mod+Z"], palette: true, when: open,
  voice: { description: "Undo the last changes.", parameters: object(steps) },
  history: true,
  on: "text",
  revert: (app, { count }) => () => times(app, "redo", count),
  run: (app, { count }) => {
    const done = times(app, "undo", count);
    if (!done) throw new Error("There is nothing to undo.");
    return done === 1 ? "Undone" : `Undid ${done} changes`;
  },
});

action({
  id: "redo", title: "Redo", keys: ["mod+shift+Z", "mod+Y"], palette: true, when: open,
  voice: { description: "Redo what was undone.", parameters: object(steps) },
  history: true,
  on: "text",
  revert: (app, { count }) => () => times(app, "undo", count),
  run: (app, { count }) => {
    const done = times(app, "redo", count);
    if (!done) throw new Error("There is nothing to redo.");
    return done === 1 ? "Redone" : `Redid ${done} changes`;
  },
});

action({
  id: "read_aloud", title: "Read aloud from here", keys: ["mod+4"], palette: true, when: open,
  voice: { description: "Read part of the text to the user.", parameters: onTarget() },
  variants: ["sentence", "paragraph", "chapter", "here", "selection"].flatMap((scope, i) => scope === "here" ? [] :
    [{ title: `Read aloud: ${scope}`, keys: ["mod+" + (i + 1)], args: { scope } }]),
  revert: (app) => () => app.reading.stop(),
  run: async (app, { target, scope = "here" }, voice) => {
    if (!app.reading) throw new Error("Reading aloud is not available.");
    await app.reading.start(target ? app.editor.resolve(target) : scope);
    return app.reading.on ? "Reading aloud" : nothing(voice, "There was nothing to read.");
  },
});

action({
  id: "stop_reading", title: "Stop reading", keys: ["Escape", "mod+Period"], palette: true,
  voice: { description: "Stop reading aloud.", parameters: object() },
  when: (app) => app.reading.on,
  run: (app) => void app.reading.stop() || "",
});

action({
  id: "stop_dictating", title: "Stop dictating", palette: true,
  voice: { description: "Stop listening: the user is done dictating.", parameters: object() },
  when: (app) => app.dictation.on,
  revert: (app) => () => app.dictation.start(),
  run: (app) => void app.dictation.stop() || "Stopped listening",
});

action({
  id: "new_document", title: "New document", keys: ["mod+N"], palette: true,
  voice: { description: "Start a new, empty document.", parameters: object({ title: text }) },
  confirm: (app) => open(app) ? "Leave this document and start a new one?" : "",
  revert: backToDocument,
  run: async (app, { title }) => {
    await app.docs.create({ title, mode: app.docs.current?.mode });
    app.editor.focus();
    return "Started a new document";
  },
});

action({
  id: "open_document", title: "Open a file…", keys: ["mod+O"], palette: true,
  voice: { description: "Open a document or file.", parameters: object({ name: text }) },
  confirm: (app, { name }) => (name ? `Open ${quoted(name)}?` : "Open another file?"),
  revert: backToDocument,
  run: async (app, { name }, voice) => {
    if (!name) return (await app.docs.openFile(voice)) ? (voice ? "Opened a file" : "") : nothing(voice, "Nothing was opened.");
    await app.docs.open(await documentNamed(app, name));
    return `Opened ${quoted(name)}`;
  },
});

action({
  id: "save", title: "Save", keys: ["mod+S"], palette: true, when: open,
  voice: { description: "Save the document.", parameters: object() },
  run: async (app, args, voice) => {
    const { id, home } = app.docs.current;
    if (!(await app.docs.save(id, false, voice))) return nothing(voice, "Nothing was saved.");
    // The others have said it themselves; a spoken one still needs its card.
    return voice || home.kind === "file" ? "Saved" : "";
  },
});

action({
  id: "close_document", title: "Close document", keys: ["mod+W"], palette: true, when: open,
  voice: { description: "Close the document.", parameters: object() },
  confirm: (app) => `Close ${quoted(app.docs.current.title || "Untitled")}?`,
  revert: (app) => {
    const { id } = app.docs.current;
    return () => reopen(app, id);
  },
  run: async (app, args, voice) => (await app.docs.close(app.docs.current.id, voice))
    ? "Closed the document" : nothing(voice, "The document stays open."),
});

action({
  id: "switch_document", title: "Switch document", when: open,
  voice: { description: "Go to another open document, by its name, or \"next\" or \"previous\".", parameters: object({ name: text }, ["name"]) },
  confirm: (app, { name }) => `Leave this document for ${quoted(name)}?`,
  revert: backToDocument,
  run: async (app, { name }) => {
    const way = { next: 1, previous: -1 }[name.toLowerCase()];
    if (way) tab(app, way);
    else await app.docs.open(await documentNamed(app, name));
    return "Switched documents";
  },
});

action({
  id: "find", title: "Find and replace", keys: ["mod+F"], palette: true, when: open,
  voice: { description: "Search the text for a word and show where it is.", parameters: object({ text }, ["text"]) },
  on: "text",
  revert: (app) => {
    const back = keepSelection(app);
    return () => {
      app.editor.highlight("find", []);
      back();
    };
  },
  run: (app, args) => {
    if (!args.text) return void app.show("find") || "";
    const found = app.editor.find(args.text);
    if (!found.length) throw new Error(`${quoted(args.text)} is not in the text.`);
    const { from } = stateOf(app);
    app.editor.highlight("find", found);
    app.editor.select(found.find((r) => r.from >= from) || found[0]);
    return `${quoted(args.text)} is there ${found.length === 1 ? "once" : found.length + " times"}`;
  },
});

const codes = (app) => app.languages?.map((l) => l.code) || ["en", "tr"];

action({
  id: "set_language", title: "Change language", when: open,
  voice: { description: "Change the language the user dictates in.", parameters: (app) => object({ language: oneOf(...codes(app)) }, ["language"]) },
  on: "document",
  revert: (app) => {
    const lang = app.lang;
    return () => app.docs.change({ lang });
  },
  run: async (app, { language }) => {
    if (!codes(app).includes(language)) throw new Error("That language is not there.");
    await app.docs.change({ lang: language });
    return `Language changed to ${app.languages?.find((l) => l.code === language)?.name || language}`;
  },
});

action({
  id: "count_words", title: "Count words", palette: true, when: open,
  voice: { description: "Say how many words there are.", parameters: object({ target: TARGET }) },
  run: (app, { target }) => {
    let count;
    if (target && target.unit !== "document") {
      count = app.editor.resolve(target).reduce((n, r) => n + (passage(app, r.from, r.to).match(WORDS)?.length || 0), 0);
    } else count = app.editor.stats().words;
    return count === 1 ? "1 word" : `${count.toLocaleString("en")} words`;
  },
});

action({
  id: "answer", title: "Answer a question",
  voice: { description: "Answer a question the user asks you about the text.", parameters: object({ text }, ["text"]) },
  run: (app, args) => {
    app.message(args.text, { kind: "info", sticky: true, actions: [{ label: "Read it aloud", run: () => app.reading.say(args.text) }] });
    return "";
  },
});

// ------------------------------------------------------------------ keys, buttons, palette

action({
  id: "save_as", title: "Save as…", keys: ["mod+shift+S"], palette: true, when: open,
  run: async (app, { format }) => void await app.docs.saveAs(app.docs.current.id, format) || "",
});

action({
  id: "export", title: "Export a copy to Downloads…", palette: true, when: open,
  run: async (app, { format }) => void await app.docs.export(app.docs.current.id, format) || "",
});

action({
  id: "print", title: "Print", keys: ["mod+P"], palette: true, when: open,
  run: () => void (window.ipc ? window.ipc.postMessage("print") : window.print()) || "",
});

action({
  id: "rename_document", title: "Rename document…", palette: true, when: open,
  run: async (app, { title }) => {
    const { id } = app.docs.current;
    if (title === undefined) {
      const answer = await app.ask({
        title: "Rename document", input: app.docs.current.title,
        buttons: [{ label: "Cancel", value: null }, { label: "Rename", value: "ok", kind: "primary" }],
      });
      if (answer?.value !== "ok") return "";
      title = answer.input;
    }
    await app.docs.setTitle(id, title);
    return "";
  },
});

action({ id: "next_tab", title: "Next document", keys: ["alt+PageDown"], palette: true, when: open, run: (app) => void tab(app, 1) || "" });
action({ id: "previous_tab", title: "Previous document", keys: ["alt+PageUp"], palette: true, when: open, run: (app) => void tab(app, -1) || "" });

// { instruction: true } while the instruction key is held, { instruction: false }
// when it is let go: what is said in between is never written.
action({
  id: "toggle_dictation", title: "Start or stop dictating", keys: ["ctrl+Space", "mod+Space", "mod+D"], palette: true,
  run: async (app, { instruction }) => {
    if (!app.dictation) throw new Error("Dictation is not available.");
    if (instruction === undefined) await app.dictation.toggle();
    else await app.dictation.instruct(instruction);
    return "";
  },
});

action({
  id: "undo_dictated", title: "Remove the last dictated words", palette: true, when: open,
  run: (app) => {
    const why = app.editor.undoDictated();
    if (why) throw new Error(why);
    return "";
  },
});

for (const [id, title, key, mark] of [["bold", "Bold", "B", "b"], ["italic", "Italic", "I", "i"], ["underline", "Underline", "U", "u"]]) {
  action({ id, title, keys: ["mod+" + key], palette: true, when: open, run: (app) => void app.editor.toggleMark(mark) || "" });
}

const reading = (app) => app.reading.on;
action({ id: "pause_reading", title: "Pause or resume reading", keys: ["mod+shift+Space"], palette: true, when: reading, run: (app) => void app.reading.pause() || "" });
action({ id: "read_next", title: "Next sentence while reading", keys: ["alt+ArrowDown"], palette: true, when: reading, run: (app) => void app.reading.skip(1) || "" });
action({ id: "read_previous", title: "Previous sentence while reading", keys: ["alt+ArrowUp"], palette: true, when: reading, run: (app) => void app.reading.skip(-1) || "" });
action({ id: "read_faster", title: "Faster voice", keys: ["mod+shift+Period"], palette: true, run: (app) => rate(app, 0.1) });
action({ id: "read_slower", title: "Slower voice", keys: ["mod+shift+Comma"], palette: true, run: (app) => rate(app, -0.1) });

for (const [id, title, keys, panel = id] of [
  ["palette", "All actions", ["mod+K"]], ["library", "Library: all your documents"], ["sidebar", "Show or hide the sidebar", ["mod+Backslash"]], ["versions", "Earlier versions"],
  ["settings", "Settings", ["mod+Comma"]], ["models", "Language and AI models", undefined, "settings/models"],
  ["shortcuts", "Keyboard shortcuts", ["mod+Slash"]], ["setup", "Set up VocalInk"],
]) {
  action({ id, title, keys, palette: true, run: (app) => void app.show(panel) || "" });
}

action({
  id: "theme", title: "Change theme", keys: ["mod+shift+D"], palette: true,
  run: (app) => `Theme: ${{ auto: "like the computer", light: "light", dark: "dark", sepia: "sepia" }[cycle(app, "theme", ["auto", "light", "dark", "sepia"])]}`,
});

action({
  id: "focus_mode", title: "Focus mode", keys: ["mod+shift+F"], palette: true,
  run: (app) => void cycle(app, "focus", ["0", "1"]) || "",
});

action({
  id: "quit", title: "Quit VocalInk", palette: true,
  run: async (app) => void (await app.docs.quit()) || "",
});
