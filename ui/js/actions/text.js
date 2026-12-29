// Changing, finding and moving text.

import { around } from "../editor/highlights.js";
import { withMarks } from "../editor/sentences.js";
import {
  TARGET, WORDS, asks, backFromNew, keepSelection, large, nothing, object, onTarget, oneOf, open, passage, quoted, span, stateOf, named, subject, text, times, whole, working,
} from "./base.js";

const { list, action, editing } = subject();

action({
  id: "delete", effect: "text",
  would: ({ target }) => `Remove ${named(target)}`, title: "Delete text", when: open,
  voice: { description: "Delete part of the text.", parameters: onTarget() },
  confirm: asks("Delete"),
  run: (app, { target }) => `Removed ${app.editor.deleteTarget(target)}`,
});

action({
  id: "replace", effect: "text",
  would: (args) => `Replace ${quoted(args.find || "")} with ${quoted(args.with || "")}`, title: "Replace a word", when: open,
  voice: { description: "Change a word or name into another, everywhere.", parameters: object({ find: text, with: text }, ["find", "with"]) },
  confirm: (app, args) => large(app, "Replace words in", app.editor.find(args.find), false),
  run: (app, args) => `Replaced ${quoted(args.find)} in ${app.editor.replaceText({ find: args.find, with: args.with, all: true })}`,
});

// The setting "Show changes before using them".
const reviews = (app) => app.prefs.get("review") !== "0" && Boolean(app.assistant.review);

action({
  id: "rewrite", effect: "text",
  would: ({ target }) => `Rewrite ${named(target)}`, title: "Rewrite text", when: open,
  voice: { description: "Change existing text as told: rephrase, shorten, translate, correct.", parameters: onTarget({ instruction: text }) },
  // Shown first, so there is nothing to ask before; then only the offer goes.
  confirm: (app, args) => (reviews(app) ? "" : asks("Rewrite")(app, args)),
  revert: (app, args) => (reviews(app) ? () => {
    // Used: its own card takes it back.
    if (args.used && !stateOf(app).doc.eq(args.used)) throw new Error("the new wording is in use. Take that back first.");
    app.assistant.dropReview(args);
  } : undefined),
  run: async (app, args, voice) => {
    const { target, instruction } = args;
    const id = app.docs.current.id;
    const found = span(app, target);
    // Followed, as the author may write on elsewhere meanwhile.
    const marked = app.editor.follow(app.editor.edit((tr) => withMarks(tr.doc, app.docs.current.mode, found.from, found.to)));
    const old = passage(app, marked.from, marked.to);
    const written = await working(app, (job) => app.assistant.write(instruction, old, { job }));
    if (app.docs.current?.id !== id || passage(app, marked.from, marked.to) !== old) {
      throw new Error("The text changed while I was working, so nothing was replaced. Please ask again.");
    }
    if (reviews(app)) {
      app.assistant.review({ docId: id, range: marked, old, written: written.trim(), instruction, said: voice, args });
      return "Have a look at the new wording: use it or keep the old";
    }
    app.editor.select(marked);
    app.editor.setTarget({ unit: "selection" }, written.trim());
    return "Rewrote the passage";
  },
});

action({
  id: "compose", effect: "text",
  would: () => "Write new text", title: "Write new text", when: open,
  voice: { description: "Write new text at the cursor because the user asks for it, e.g. \"write a short poem about rain\".", parameters: object({ instruction: text }, ["instruction"]) },
  run: async (app, { instruction }) => {
    const id = app.docs.current.id;
    const written = await working(app, (job) => app.assistant.write(instruction, "", { job }));
    if (app.docs.current?.id !== id) throw new Error("You changed documents while I was working, so nothing was written.");
    const why = app.editor.insertDictated(written.trim().replace(/\n{2,}/g, "\u2029"));
    if (why) throw new Error(why);
    return "Wrote new text";
  },
});

action({
  id: "diagram", effect: "text",
  would: () => "Draw a diagram", title: "Insert a diagram", when: open, palette: true,
  voice: {
    description: "Draw a diagram from the text: the characters and how they relate, the course of the story, a timeline, or a mind map.",
    parameters: object({ kind: oneOf("characters", "story", "timeline", "mindmap"), about: { ...text, description: "what to show, in the user's words" }, target: TARGET }, ["kind"]),
  },
  // A new document is left again; a block in this one is taken back like any text.
  revert: (app, args) => (app.docs.current.mode === "markdown" ? undefined : backFromNew(app, args)),
  // Without a kind (keys, palette) a template is offered.
  run: async (app, args) => (await import("../voice/diagram.js")).make(app, args),
});

action({
  id: "move", effect: "text",
  would: ({ target, to }) => `Move ${named(target)} ${{ start: "to the start", end: "to the end", up: "up", down: "down" }[to] || ""}`, title: "Move text", when: open,
  voice: { description: "Move text to the start or end of the document, or one place up or down.", parameters: onTarget({ to: oneOf("start", "end", "up", "down") }) },
  confirm: asks("Move"),
  run: (app, { target, to }) => `Moved ${app.editor.moveTarget(target, to)}`,
});

action({
  id: "select", effect: "view",
  would: ({ target }) => `Select ${named(target)}`, title: "Select text", when: open,
  voice: { description: "Select text.", parameters: onTarget() },
  on: "text",
  revert: keepSelection,
  run: (app, { target }) => `Selected ${app.editor.selectTarget(target)}`,
});

action({
  id: "go_to", effect: "view",
  would: ({ target, edge = "after" }) => `Put the cursor ${edge} ${named(target)}`, title: "Go to a place", when: open,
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
  id: "insert_text", effect: "text",
  would: (args) => `Write ${quoted(args.text || "")}`, title: "Type words", when: open,
  voice: { description: "Type exactly these words, when the user says \"write the word ...\" or \"type ...\".", parameters: object({ text }, ["text"]) },
  run: (app, args) => {
    const why = app.editor.insertDictated(args.text);
    if (why) throw new Error(why);
    return `Wrote ${quoted(args.text)}`;
  },
});

const steps = { count: { ...whole, maximum: 100 } };

action({
  id: "undo", effect: "text",
  would: () => "Undo the last change", title: "Undo", keys: ["mod+Z"], palette: true, when: open, edits: true,
  voice: { description: "Undo the last changes.", parameters: object(steps) },
  history: true,
  on: "text",
  revert: (app, { count }) => () => times(app, "redo", count),
  run: (app, { count }, voice) => {
    const done = times(app, "undo", count);
    if (!done) return nothing(voice, "There is nothing to undo.");
    // The page shows it; only a spoken one needs words.
    if (!voice && done === 1) return "";
    return done === 1 ? "Undone" : `Undid ${done} changes`;
  },
});

action({
  id: "redo", effect: "text",
  would: () => "Redo", title: "Redo", keys: ["mod+shift+Z", "mod+Y"], palette: true, when: open, edits: true,
  voice: { description: "Redo what was undone.", parameters: object(steps) },
  history: true,
  on: "text",
  revert: (app, { count }) => () => times(app, "undo", count),
  run: (app, { count }, voice) => {
    const done = times(app, "redo", count);
    if (!done) return nothing(voice, "There is nothing to redo.");
    if (!voice && done === 1) return "";
    return done === 1 ? "Redone" : `Redid ${done} changes`;
  },
});

action({
  id: "find", effect: "view",
  would: (args) => `Find ${quoted(args.text || "")}`, title: "Find and replace", keys: ["mod+F"], palette: true, when: open,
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
    const at = Math.max(0, found.findIndex((r) => r.from >= from));
    app.editor.highlight("find", around(found, at));
    app.editor.select(found[at]);
    return `${quoted(args.text)} is there ${found.length === 1 ? "once" : found.length + " times"}`;
  },
});

action({
  id: "count_words", effect: "view",
  would: () => "Count the words", title: "Count words", keys: ["mod+shift+G"], palette: true, when: open,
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
  id: "undo_dictated", title: "Remove the last dictated words", palette: true, when: open, effect: "text",
  ai: { as: "delete", args: { target: { unit: "dictated", which: "last" } } },
  run: (app) => {
    const why = app.editor.undoDictated();
    if (why) throw new Error(why);
    return "";
  },
});

editing("paste_plain", "Paste without formatting", ["mod+alt+shift+V"], async (app) => {
  let copied;
  try {
    copied = await navigator.clipboard.readText();
  } catch {
    throw new Error("The clipboard could not be read. Paste with the usual keys.");
  }
  app.editor.pasteText(copied);
  return "";
}, { ai: { does: "Paste what was copied, as plain text without its look." } });

editing("repeat", "Repeat the last formatting", ["F4"], (app) => void app.editor.repeat() || "",
  { ai: { does: "Give the selected text the last formatting once more." } });

action({
  id: "replace_text", title: "Replace…", keys: ["mod+H"], mac: ["ctrl+H", "mod+shift+H"], palette: true, when: open, effect: "view",
  ai: { does: "Open the bar for finding and replacing words." },
  run: (app) => {
    app.show("find");
    const query = document.querySelector("#find-text");
    document.querySelector(query?.value ? "#replace-text" : "#find-text")?.focus();
    return "";
  },
});

action({
  id: "find_next", title: "Find next", keys: ["F3", "shift+F4"], mac: ["mod+G", "F3"], palette: true, when: open, effect: "view",
  ai: { does: "Go to the next place where the word searched for is found." }, on: "text", revert: keepSelection,
  run: (app) => {
    const bar = document.querySelector("#findbar");
    if (bar && !bar.hidden) return void document.querySelector("#find-next").click() || "";
    const query = document.querySelector("#find-text")?.value;
    const found = query ? app.editor.find(query) : [];
    if (!found.length) return void app.show("find") || "";
    const { to } = stateOf(app);
    app.editor.select(found.find((r) => r.from >= to) || found[0]);
    return "";
  },
});

action({
  id: "go_to_place", title: "Go to a heading or paragraph…", keys: ["mod+G", "F5"], mac: ["mod+alt+G", "F5"], palette: true, when: open, effect: "view",
  ai: { does: "Go to a chapter or heading by its words.", parameters: object({ place: text }, ["place"]) }, on: "text", revert: keepSelection,
  run: async (app, args) => {
    let place = args.place?.trim();
    if (!place) {
      const answer = await app.ask({
        title: "Go to", input: "", text: "The words of a heading, or the number of a paragraph.",
        buttons: [{ label: "Cancel", value: null }, { label: "Go", value: "go", kind: "primary" }],
      });
      place = answer?.value === "go" && answer.input.trim();
    }
    if (!place) return "";
    const heading = app.editor.outline().find((o) => o.text.toLocaleLowerCase(app.lang).includes(place.toLocaleLowerCase(app.lang)));
    const from = /^\d+$/.test(place) ? app.editor.resolve({ unit: "paragraph", which: +place })[0].from
      : heading?.from ?? app.editor.resolve({ unit: "paragraph", which: "first", containing: place })[0].from;
    app.editor.select({ from });
    app.editor.focus();
    return "";
  },
});

const moved = (to) => (app) => void app.editor.moveTarget({ unit: "paragraph" }, to) || "";

editing("move_up", "Move the paragraph up", ["alt+shift+ArrowUp"], moved("up"), { mac: ["ctrl+shift+ArrowUp"], ai: { as: "move", args: { to: "up" } } });

editing("move_down", "Move the paragraph down", ["alt+shift+ArrowDown"], moved("down"), { mac: ["ctrl+shift+ArrowDown"], ai: { as: "move", args: { to: "down" } } });

const type = (app, characters) => void app.editor.edit((tr) => void tr.insertText(characters).scrollIntoView()) || "";

// A Mac types a non-breaking space itself, with ⌥Space.

editing("nbsp", "Non-breaking space", [], (app) => type(app, "\u00a0"), { word: ["mod+shift+Space"], wordMac: [], ai: { as: "insert_text", args: { text: "\u00a0" } } });

editing("nbhyphen", "Non-breaking hyphen", ["mod+shift+Minus"], (app) => type(app, "\u2011"), { ai: { as: "insert_text", args: { text: "\u2011" } } });

editing("insert_date", "Insert today's date", ["alt+shift+D"],
  (app) => type(app, new Date().toLocaleDateString(app.lang, { day: "numeric", month: "long", year: "numeric" })), { mac: ["ctrl+shift+D"], ai: { does: "Write today's date at the cursor." } });

export default list;
