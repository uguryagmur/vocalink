// The page: one ProseMirror view, and one session (a state with its own Undo)
// for each open document. It knows nothing of the server.

import {
  Decoration, DecorationSet, EditorState, EditorView, Plugin, PluginKey, TextSelection, Selection,
  closeHistory, history, redo, toggleMark, undo,
} from "../../vendor/prosemirror.js";
import { schema } from "./schema.js";
import { cleanPasted, clipboardSerializer, clipboardText, textSlice, toBlocks, toDoc } from "./convert.js";
import { lines, markdownKey, markdownPlugin } from "./markdown.js";
import { keys } from "./keys.js";
import { LineDecorations, startsOf } from "./decorations.js";
import * as dictated from "./dictated.js";
import * as targets from "./targets.js";
import { search, toRead, units } from "./sentences.js";

// Portrait page sizes in inches, the same as the Word export uses.
const PAGES = { a4: [8.27, 11.69], letter: [8.5, 11], a5: [5.83, 8.27], b5: [6.93, 9.84], "6x9": [6, 9] };
const DEFAULTS = { font: "Times New Roman", size: 12, page: "a4", landscape: false, lang: "en" };
const WORDS = /[\p{L}\p{N}]+(['’][\p{L}]+)*/gu;

const highlightKey = new PluginKey("highlight");
const lit = (state) => Object.values(highlightKey.getState(state)).flatMap((h) => h.ranges);

// Highlighted ranges by name ("reading", "find"), kept in place while editing.
const highlights = () => new Plugin({
  key: highlightKey,
  state: {
    init: () => ({}),
    apply(tr, value) {
      const set = tr.getMeta(highlightKey);
      if (!set && !tr.docChanged) return value;
      const next = {};
      for (const [name, { ranges }] of Object.entries(value)) next[name] = { ranges: mapped(ranges, tr.mapping) };
      if (set) next[set.name] = { ranges: set.ranges.map(({ from, to }) => ({ from, to, cls: "vi-hl-" + set.name })) };
      for (const [name, h] of Object.entries(next)) {
        if (h.ranges.length) h.set = highlighted(tr.doc, h.ranges);
        else delete next[name];
      }
      return next;
    },
  },
  props: {
    decorations(state) {
      const all = Object.values(highlightKey.getState(state));
      return all.length < 2 ? all[0]?.set : highlighted(state.doc, all.flatMap((h) => h.ranges));
    },
  },
});

function highlighted(doc, ranges) {
  const starts = startsOf(doc);
  const found = [];
  for (const { from, to, cls } of ranges) {
    // The paragraph the range starts in, then the others it reaches.
    for (let i = doc.resolve(from).index(0); i < starts.length && starts[i] + 1 < to; i++) {
      const size = doc.child(i).content.size;
      const a = Math.max(0, from - starts[i] - 1), b = Math.min(size, to - starts[i] - 1);
      if (a < b) (found[i] ||= []).push(Decoration.inline(a, b, { class: cls }));
    }
  }
  return new LineDecorations(starts, found.map((list, i) => DecorationSet.create(doc.child(i), list)));
}

const mapped = (ranges, mapping) => ranges
  .map((r) => ({ ...r, from: mapping.map(r.from, 1), to: mapping.map(r.to, -1) }))
  .filter((r) => r.from < r.to);

export class Editor {
  #sessions = new Map();
  #current = null;
  #view;
  #mount;
  #events;
  #page;
  // Whether what is being pasted comes from another program.
  #foreign = false;

  constructor(mount, events = {}) {
    this.#mount = mount;
    this.#events = events;
    this.#page = document.createElement("style");
    document.head.append(this.#page);
    this.#view = new EditorView(mount, {
      state: EditorState.create({ schema }),
      dispatchTransaction: (tr) => this.#dispatch(tr),
      editable: () => this.#current !== null,
      attributes: () => ({
        class: "vi-page vi-" + ({ rich: "rich", markdown: "md", text: "text" }[this.#session?.mode] || "none"),
        spellcheck: "true",
        lang: this.#session?.settings.lang || "en",
        role: "textbox",
        "aria-multiline": "true",
        "aria-label": "Page",
      }),
      clipboardSerializer,
      clipboardTextSerializer: clipboardText,
      transformPastedHTML: (html) => {
        this.#foreign = !html.includes("data-pm-slice");
        return html;
      },
      transformPasted: (slice) => {
        const foreign = this.#foreign;
        this.#foreign = false;
        return foreign ? cleanPasted(slice, this.#session.settings) : slice;
      },
      handlePaste: (view, event) => {
        if (this.#session.mode === "rich") return false;
        // Only the characters: the document is its source.
        const text = event.clipboardData?.getData("text/plain");
        if (text) view.dispatch(view.state.tr.replaceSelection(textSlice(text)).scrollIntoView());
        return true;
      },
      handleDOMEvents: {
        focus: () => void this.#events.onFocus?.(),
      },
    });
  }

  get #session() {
    return this.#sessions.get(this.#current);
  }

  get current() {
    return this.#current;
  }

  // ---------------------------------------------------------------- sessions

  #makeState(doc) {
    const mode = doc.mode || "rich";
    const content = toDoc(doc.blocks || [], mode);
    return EditorState.create({
      doc: content,
      selection: Selection.atEnd(content),
      plugins: [history(), highlights(), ...keys(mode), ...(mode === "markdown" ? [markdownPlugin(lit)] : [])],
    });
  }

  // Makes the session of a document, without showing it. One that is open stays as it is.
  open(doc) {
    if (this.#sessions.has(doc.id)) return;
    const settings = { ...DEFAULTS, ...doc.settings };
    this.#sessions.set(doc.id, {
      id: doc.id, mode: doc.mode || "rich", settings, lang: settings.lang,
      state: this.#makeState(doc), scroll: 0, placed: false, dictated: [], reading: [],
    });
  }

  show(id) {
    const next = this.#sessions.get(id);
    if (!next) throw new Error("That document is not open.");
    if (id === this.#current) return;
    this.#keep();
    this.#current = id;
    this.#layout();
    this.#view.updateState(next.state);
    // The focus may have moved since this document was last shown.
    if (next.mode === "markdown") this.#view.dispatch(this.#view.state.tr.setMeta(markdownKey, { focused: this.#view.hasFocus(), frozen: false }));
    this.#scroller().scrollTop = next.scroll;
    this.#events.onSelect?.();
  }

  #keep() {
    if (!this.#session) return;
    this.#session.state = this.#view.state;
    this.#session.scroll = this.#scroller().scrollTop;
  }

  close(id) {
    this.#sessions.delete(id);
    if (id !== this.#current) return;
    this.#current = null;
    this.#view.updateState(EditorState.create({ schema }));
  }

  replace(doc) {
    const session = this.#sessions.get(doc.id);
    if (!session) return this.open(doc);
    Object.assign(session, {
      mode: doc.mode || "rich", settings: { ...DEFAULTS, ...doc.settings }, dictated: [], reading: [],
    });
    session.lang = session.settings.lang;
    session.state = this.#makeState(doc);
    if (doc.id !== this.#current) return;
    this.#layout();
    this.#view.updateState(session.state);
    this.#events.onSelect?.();
  }

  #stateOf(id) {
    if (id === undefined || id === this.#current) return this.#view.state;
    return this.#sessions.get(id)?.state;
  }

  blocks(id) {
    return toBlocks(this.#stateOf(id).doc);
  }

  #scroller() {
    for (let el = this.#view.dom.parentElement; el; el = el.parentElement) {
      if (/(auto|scroll)/.test(getComputedStyle(el).overflowY)) return el;
    }
    return document.scrollingElement;
  }

  setSettings(settings) {
    const session = this.#session;
    if (!session) return;
    session.settings = { ...session.settings, ...settings };
    session.lang = session.settings.lang;
    this.#layout();
    // The page's language is one of the view's attributes.
    this.#view.setProps({});
  }

  #layout() {
    const s = this.#session.settings;
    let [w, h] = PAGES[s.page] || PAGES.a4;
    if (s.landscape) [w, h] = [h, w];
    const margin = Math.min(w, h) < 7 ? 0.75 : 1;
    Object.assign(this.#view.dom.style, {
      width: w + "in", minHeight: h + "in", padding: margin + "in",
      fontFamily: `"${s.font}", serif`, fontSize: s.size + "pt",
    });
    this.#page.textContent = `@page { size: ${w}in ${h}in; margin: ${margin}in; }`;
  }

  // ---------------------------------------------------------------- changes

  #dispatch(tr) {
    const session = this.#session;
    const view = this.#view;
    const before = view.state;
    // Marks appearing and disappearing must not move the line with the cursor.
    // (A selection of everything has no such line.)
    const steady = session?.mode === "markdown" && !tr.docChanged && view.hasFocus() && tr.selection.$head.depth > 0;
    const line = () => view.nodeDOM(tr.selection.$head.before(1)).getBoundingClientRect().top;
    const top = steady ? line() : 0;
    view.updateState(before.apply(tr));
    if (!session) return;
    session.state = view.state;
    if (steady) {
      const moved = line() - top;
      if (Math.abs(moved) >= 1) this.#scroller().scrollTop += moved;
    }
    if (tr.docChanged) {
      for (const passage of session.dictated) {
        if (passage.empty) continue;
        passage.from = tr.mapping.map(passage.from, 1);
        passage.to = tr.mapping.map(passage.to, -1);
      }
      // Sentences being read aloud stay on their words.
      for (const item of session.reading) {
        item.from = tr.mapping.map(item.from, 1);
        item.to = Math.max(item.from, tr.mapping.map(item.to, -1));
      }
      this.#events.onChange?.(session.id);
    }
    if (tr.selectionSet) session.placed = true;
    if (tr.docChanged || !view.state.selection.eq(before.selection) || tr.storedMarksSet) this.#events.onSelect?.();
  }

  // fn(tr) builds ONE undoable step.
  edit(fn) {
    const tr = this.#view.state.tr;
    const result = fn(tr);
    this.#commit(tr);
    return result;
  }

  #commit(tr) {
    if (!tr.docChanged) {
      if (tr.selectionSet || tr.storedMarksSet) this.#view.dispatch(tr);
      return;
    }
    this.#view.dispatch(closeHistory(tr));
    this.#view.dispatch(closeHistory(this.#view.state.tr));
  }

  #command(command) {
    return command(this.#view.state, (tr) => this.#view.dispatch(tr.scrollIntoView()));
  }

  undo() {
    return this.#command(undo);
  }

  redo() {
    return this.#command(redo);
  }

  focus() {
    this.#view.focus();
  }

  // Puts the cursor or a selection somewhere and shows it.
  select({ from, to = from }) {
    const { doc } = this.#view.state;
    const selection = TextSelection.between(doc.resolve(from), doc.resolve(to));
    this.#view.dispatch(this.#view.state.tr.setSelection(selection));
    this.#reveal(from);
  }

  #reveal(pos) {
    const { node } = this.#view.domAtPos(pos);
    (node.nodeType === Node.TEXT_NODE ? node.parentElement : node).scrollIntoView({ block: "nearest" });
  }

  // ---------------------------------------------------------------- toolbar

  toggleMark(name) {
    const mark = targets.markName(name);
    const { mode } = this.#session;
    const state = this.#view.state;
    if (mode === "rich") return this.#command(toggleMark(schema.marks[mark]));
    if (mode !== "markdown" || mark === "u") return false;
    const { from, to, empty, $from } = state.selection;
    const tr = state.tr;
    if (empty) {
      const entry = lines(state.doc)[$from.index(0)];
      const pair = targets.pairAround(entry, mark, from, from);
      const wrap = mark === "b" ? "**" : "*";
      if (pair) targets.markMarkdown(tr, from, to, mark, false);
      else tr.insertText(wrap + wrap, from).setSelection(TextSelection.create(tr.doc, from + wrap.length));
    } else {
      targets.markMarkdown(tr, from, to, mark);
      // The words stay selected, without the marks now around them.
      tr.setSelection(TextSelection.create(tr.doc, tr.mapping.map(from, 1), tr.mapping.map(to, -1)));
    }
    this.#commit(tr);
    return true;
  }

  setStyle(style) {
    if (this.#session.mode === "text") return false;
    const { from, to } = this.#view.state.selection;
    this.edit((tr) => targets.setStyleIn(this.#session, tr, from, to, style));
    return true;
  }

  setAlign(align) {
    if (this.#session.mode !== "rich") return false;
    const { from, to } = this.#view.state.selection;
    this.edit((tr) => tr.doc.nodesBetween(from, to, (node, pos) => {
      if (node.isTextblock) tr.setNodeMarkup(pos, null, { ...node.attrs, align: align === "left" ? null : align });
      return false;
    }));
    return true;
  }

  // A font or size for the selection, or for what is typed next.
  #setMark(type, attrs) {
    if (this.#session.mode !== "rich") return false;
    const { from, to, empty } = this.#view.state.selection;
    this.edit((tr) => {
      if (empty) attrs ? tr.addStoredMark(type.create(attrs)) : tr.removeStoredMark(type);
      else if (attrs) tr.addMark(from, to, type.create(attrs));
      else tr.removeMark(from, to, type);
    });
    return true;
  }

  // "" or the document's own: no formatting of its own.
  setFont(name) {
    return this.#setMark(schema.marks.font, name && name !== this.#session.settings.font ? { name } : null);
  }

  setSize(pt) {
    return this.#setMark(schema.marks.size, pt ? { pt: +pt } : null);
  }

  // What applies at the cursor.
  active() {
    const session = this.#session;
    const state = this.#view.state;
    const { $from, from, to, empty } = state.selection;
    const rich = session?.mode === "rich";
    const markdown = session?.mode === "markdown";
    const out = {
      style: "p", align: "left", font: session?.settings.font, size: session?.settings.size, b: false, i: false, u: false,
      can: { b: rich || markdown, i: rich || markdown, u: rich, style: rich || markdown, align: rich, font: rich, size: rich },
    };
    if (rich) {
      const node = $from.parent;
      out.style = node.attrs.style;
      out.align = node.attrs.align || "left";
      const marks = empty ? state.storedMarks || $from.marks() : state.doc.resolve(from).marksAcross(state.doc.resolve(to)) || [];
      for (const mark of marks) {
        if (mark.type.name === "font") out.font = mark.attrs.name;
        else if (mark.type.name === "size") out.size = mark.attrs.pt;
        else out[mark.type.name] = true;
      }
    } else if (markdown) {
      const entry = lines(state.doc)[$from.index(0)];
      if (entry.kind === "heading") out.style = "h" + Math.min(3, entry.line.level);
      const end = Math.min(to, $from.end());
      out.b = Boolean(targets.pairAround(entry, "b", from, end));
      out.i = Boolean(targets.pairAround(entry, "i", from, end));
    }
    return out;
  }

  // ---------------------------------------------------------------- targets

  resolve(target) {
    return targets.find(this.#session, this.#view.state, target).map(({ from, to }) => ({ from, to }));
  }

  #change(made) {
    this.#commit(made.tr);
    return made.said;
  }

  deleteTarget(target) {
    return this.#change(targets.remove(this.#session, this.#view.state, target));
  }

  replaceText(args) {
    return this.#change(targets.replaceText(this.#session, this.#view.state, args));
  }

  setTarget(target, text) {
    return this.#change(targets.replace(this.#session, this.#view.state, target, text));
  }

  formatTarget(target, mark, on) {
    return this.#change(targets.format(this.#session, this.#view.state, target, mark, on));
  }

  styleTarget(target, style) {
    return this.#change(targets.style(this.#session, this.#view.state, target, style));
  }

  moveTarget(target, to) {
    return this.#change(targets.move(this.#session, this.#view.state, target, to));
  }

  selectTarget(target) {
    const found = targets.find(this.#session, this.#view.state, target);
    this.select({ from: found[0].from, to: found.at(-1).to });
    return `${found.length} ${target.unit}${found.length === 1 ? "" : "s"}`;
  }

  // ---------------------------------------------------------------- voice

  insertDictated(text) {
    const why = dictated.insertDictated(this.#session, this.#view, text);
    if (!why) this.#reveal(this.#view.state.selection.head);
    return why;
  }

  undoDictated() {
    const why = dictated.undoDictated(this.#session, this.#view);
    if (!why) this.#reveal(this.#view.state.selection.head);
    return why;
  }

  // After a passage was lost, "scratch that" must not reach past it.
  forgetDictated() {
    if (this.#session) this.#session.dictated = [];
  }

  quoteOpen() {
    return dictated.quoteOpen(this.#view.state);
  }

  textAround(n) {
    const { doc, selection: { from, to } } = this.#view.state;
    const text = (a, b) => doc.textBetween(a, b, "\n", (leaf) => leaf.type.spec.leafText(leaf));
    return {
      before: n ? text(Math.max(0, from - 2 * n), from).slice(-n) : "",
      after: text(to, Math.min(doc.content.size, to + 2 * n)).slice(0, n),
      selection: text(from, to).slice(0, n),
    };
  }

  // ---------------------------------------------------------------- reading and finding

  sentences(scope) {
    const session = this.#session;
    const state = this.#view.state;
    const found = toRead(state, session.mode, session.lang, scope, session.placed);
    const view = this.#view;
    const mode = session.mode;
    session.reading = found.list.map(({ from, to }) => ({
      from,
      to,
      // As it is shown now: the words may have changed since the list was made.
      get text() {
        const { doc } = session.state || view.state;
        return shownText(doc, mode, this.from, this.to);
      },
    }));
    return { ...found, list: session.reading };
  }

  highlight(name, ranges, { scroll = false } = {}) {
    if (!this.#session) return;
    this.#view.dispatch(this.#view.state.tr.setMeta(highlightKey, { name, ranges }));
    if (scroll && ranges.length) this.#reveal(ranges[0].from);
  }

  find(query, { matchCase = false } = {}) {
    return search(this.#view.state.doc, this.#session.mode, query, matchCase);
  }

  // ---------------------------------------------------------------- about the text

  // The headings, for the sidebar.
  outline() {
    if (!this.#session) return [];
    const { doc } = this.#view.state;
    const found = [];
    if (this.#session.mode === "markdown") {
      for (const u of units(doc, "markdown")) {
        if (u.style !== "p") found.push({ level: +u.style[1], text: u.text, from: u.pieces[0].pos });
      }
    } else if (this.#session.mode === "rich") {
      doc.forEach((node, pos) => {
        if (/^h/.test(node.attrs.style)) found.push({ level: +node.attrs.style[1], text: node.textContent, from: pos + 1 });
      });
    }
    return found;
  }

  stats() {
    const out = { words: 0, characters: 0, paragraphs: 0 };
    if (!this.#session) return out;
    for (const u of units(this.#view.state.doc, this.#session.mode)) {
      let counted = counts.get(u);
      if (counted === undefined) counts.set(u, (counted = u.text.match(WORDS)?.length || 0));
      out.words += counted;
      out.characters += u.text.length;
      out.paragraphs++;
    }
    return out;
  }
}

const counts = new WeakMap();

function shownText(doc, mode, from, to) {
  if (mode !== "markdown") return doc.textBetween(from, to, " ", " ").trim();
  let text = "";
  for (const u of units(doc, mode)) {
    if (u.to <= from || u.from >= to) continue;
    for (const piece of u.pieces) {
      const a = Math.max(from, piece.pos), b = Math.min(to, piece.pos + piece.length);
      if (a >= b) continue;
      const at = piece.at + a - piece.pos;
      if (text && u.text[at - 1] === " ") text += " ";
      text += u.text.slice(at, at + b - a);
    }
  }
  return text.replace(/\s+/g, " ").trim();
}
