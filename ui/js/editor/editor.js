// The page: one ProseMirror view, and one session (a state with its own Undo)
// for each open document. It knows nothing of the server.

import {
  EditorState, EditorView, TextSelection, Selection,
  closeHistory, history, redo, undo,
} from "../../vendor/prosemirror.js";
import { schema } from "./schema.js";
import { cleanPasted, tidyHtml, clipboardSerializer, clipboardText, textSlice, toBlocks, toDoc } from "./convert.js";
import { markdownKey, markdownPlugin } from "./markdown.js";
import { keys } from "./keys.js";
import { changeStates, changes, changesKey, decide, decided, openChanges, openHunks, withHunks } from "./changes.js";
import { highlighting, highlights, litIn } from "./highlights.js";
import * as format from "./format.js";
import * as dictated from "./dictated.js";
import * as targets from "./targets.js";
import { WORDS, everySentence, search, toRead, units } from "./sentences.js";

// Portrait page sizes in inches, the same as the Word export uses.
const PAGES = { a4: [8.27, 11.69], letter: [8.5, 11], a5: [5.83, 8.27], b5: [6.93, 9.84], "6x9": [6, 9] };
const DEFAULTS = { font: "Times New Roman", size: 12, page: "a4", landscape: false, lang: "en" };

export class Editor {
  #sessions = new Map();
  #current = null;
  #view;
  #mount;
  #events;
  #page;
  // Whether what is being pasted comes from another program.
  #foreign = false;
  // The last formatting, to be done again, and the format that was copied.
  #again = null;
  #copied = null;
  // The changes that are being made into one Undo step.
  #group = null;

  constructor(mount, events = {}) {
    this.#mount = mount;
    this.#events = events;
    this.#page = document.createElement("style");
    document.head.append(this.#page);
    this.#view = new EditorView(mount, {
      state: EditorState.create({ schema }),
      dispatchTransaction: (tr) => this.#dispatch(tr),
      // The cursor stays clear of the microphone and its cards.
      scrollMargin: { top: 8, bottom: 150, left: 8, right: 8 },
      scrollThreshold: { top: 0, bottom: 130, left: 0, right: 0 },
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
        return tidyHtml(html);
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
      // What is dropped from elsewhere follows the rules of pasting.
      handleDrop: (view, event) => {
        if (this.#session.mode === "rich" || view.dragging) return false;
        const text = event.dataTransfer?.getData("text/plain");
        const at = view.posAtCoords({ left: event.clientX, top: event.clientY });
        // Formatting without its characters is left out.
        if (!text || !at) return Boolean(event.dataTransfer?.getData("text/html"));
        const tr = view.state.tr.replace(at.pos, at.pos, textSlice(text));
        view.dispatch(tr.setSelection(TextSelection.between(tr.doc.resolve(at.pos), tr.doc.resolve(tr.mapping.map(at.pos)))));
        view.focus();
        return true;
      },
      handleDOMEvents: {
        focus: () => void this.#events.onFocus?.(),
        // A click on a suggestion chooses it.
        mousedown: (view, event) => {
          const id = event.target.closest?.("[data-change]")?.dataset.change;
          if (id) this.#events.onPick?.(+id);
          return false;
        },
        // A link only opens when the user says so.
        click: (view, event) => void (event.target.closest("a") && event.preventDefault()),
        auxclick: (view, event) => void (event.target.closest("a") && event.preventDefault()),
      },
    });
  }

  get #session() {
    return this.#sessions.get(this.#current);
  }

  get current() {
    return this.#current;
  }

  // Of the shown document, in characters and paragraph edges.
  get size() {
    return this.#view.state.doc.content.size;
  }

  // ---------------------------------------------------------------- sessions

  #makeState(doc) {
    const mode = doc.mode || "rich";
    const content = toDoc(doc.blocks || [], mode);
    return EditorState.create({
      doc: content,
      selection: Selection.atEnd(content),
      plugins: [history(), highlights(), changes(), ...keys(mode, (mark) => this.toggleMark(mark)), ...(mode === "markdown" ? [markdownPlugin(litIn)] : [])],
    });
  }

  // Makes the session of a document, without showing it. One that is open stays as it is.
  open(doc) {
    if (this.#sessions.has(doc.id)) return;
    const settings = { ...DEFAULTS, ...doc.settings };
    this.#sessions.set(doc.id, {
      id: doc.id, mode: doc.mode || "rich", settings, lang: settings.lang,
      state: this.#makeState(doc), scroll: 0, placed: false, dictated: [], reading: [], followed: [],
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
      mode: doc.mode || "rich", settings: { ...DEFAULTS, ...doc.settings }, dictated: [], reading: [], followed: [],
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
    // Typed while changes are gathered: not a part of their step.
    if (this.#group && tr.docChanged && tr !== this.#group.mine) closeHistory(tr);
    view.updateState(before.apply(tr));
    if (!session) return;
    session.state = view.state;
    if (steady) {
      const moved = line() - top;
      if (Math.abs(moved) >= 1) this.#scroller().scrollTop += moved;
    }
    const suggested = changesKey.getState(view.state);
    if (suggested && suggested.version !== changesKey.getState(before)?.version) this.#events.onChanges?.(session.id);
    // A decision that leaves the words as they are is a step, but nothing to save.
    if (view.state.doc !== before.doc) {
      for (const passage of session.dictated) {
        if (passage.empty) continue;
        passage.from = tr.mapping.map(passage.from, 1);
        passage.to = tr.mapping.map(passage.to, -1);
      }
      // Sentences being read aloud stay on their words, and so does what is
      // being rewritten.
      for (const item of [...session.reading, ...session.followed]) {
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
    const group = this.#group;
    if (!group) {
      this.#view.dispatch(closeHistory(tr));
      this.#view.dispatch(closeHistory(this.#view.state.tr));
      return;
    }
    // The history takes what is "appended" into the step before it.
    if (group.first && this.#view.state.doc === group.doc) tr.setMeta("appendedTransaction", group.first);
    else {
      group.first = closeHistory(tr);
      group.steps++;
    }
    group.mine = tr;
    this.#view.dispatch(tr);
    group.doc = this.#view.state.doc;
  }

  // The changes made until the returned function is called are one Undo step,
  // as long as nothing else changes the page in between. That function says how
  // many steps they came to.
  gather() {
    if (this.#group) return () => 0;
    const group = (this.#group = { first: null, mine: null, doc: null, steps: 0 });
    return () => {
      this.#group = null;
      if (group.steps) this.#view.dispatch(closeHistory(this.#view.state.tr));
      return group.steps;
    };
  }

  // Makes the page what `doc` was, changing only what differs, so that what
  // remembers a place keeps it.
  restore(doc) {
    this.edit((tr) => void dictated.restore(tr, doc));
  }

  // A range of the shown document that stays on its words while the text changes.
  follow({ from, to }) {
    const range = { from, to };
    this.#session.followed = [...this.#session.followed.slice(-9), range];
    return range;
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

  // Where the cursor is: the number of the paragraph and the place in it.
  place() {
    const { $head } = this.#view.state.selection;
    return [$head.index(0), $head.parentOffset];
  }

  goTo([block, offset]) {
    const { doc } = this.#view.state;
    const node = doc.maybeChild(block);
    // The text became shorter elsewhere.
    if (!node) return;
    let from = 0;
    for (let i = 0; i < block; i++) from += doc.child(i).nodeSize;
    this.select({ from: from + 1 + Math.min(offset, node.content.size) });
  }

  #reveal(pos) {
    const { node } = this.#view.domAtPos(pos);
    (node.nodeType === Node.TEXT_NODE ? node.parentElement : node).scrollIntoView({ block: "nearest" });
  }

  // ---------------------------------------------------------------- suggestions

  // Of any open document. They are shown in the text and are no part of it.
  addChanges(id, list) {
    this.#suggest(id, { add: list, lang: this.#sessions.get(id)?.lang });
  }

  clearChanges(id) {
    this.#suggest(id, { clear: true });
  }

  #suggest(id, meta) {
    const session = this.#sessions.get(id);
    if (!session) return;
    if (id === this.#current) return this.#view.dispatch(this.#view.state.tr.setMeta(changesKey, meta));
    session.state = session.state.apply(session.state.tr.setMeta(changesKey, meta));
  }

  // id -> "open", "accepted", "rejected" or "gone".
  changeStates(id) {
    const state = this.#stateOf(id);
    return state ? changeStates(state) : new Map();
  }

  // The decisions made on the suggestions of the shown document, to compare.
  get decided() {
    return this.#session ? decided(this.#view.state) : "";
  }

  // Of the shown document, in the order of the text: {id, from, to, change}.
  openChanges() {
    return this.#session ? openChanges(this.#view.state) : [];
  }

  // The sentences around a suggestion, as they are and as they would be.
  changeTexts(id) {
    const found = this.openChanges().find((c) => c.id === id);
    if (!found) return { old: "", new: "" };
    const { doc } = this.#view.state;
    const { mode, lang } = this.#session;
    const sentences = everySentence(doc, mode, lang, found.from, found.to);
    const from = sentences[0]?.from ?? found.from, to = sentences.at(-1)?.to ?? found.to;
    const read = (a, b) => shownWords(doc, mode, a, b);
    return { old: shownText(doc, mode, from, to), new: tidy(withHunks(openHunks(this.#view.state, id), from, to, read), mode) };
  }

  get currentChange() {
    return this.#session ? changesKey.getState(this.#view.state).current : null;
  }

  // Marks one as the chosen one and brings it into view.
  showChange(id) {
    this.#suggest(this.#current, { current: id });
    // Old or new words may be hidden.
    [...this.#view.dom.querySelectorAll(`[data-change="${id}"]`)].find((el) => el.getClientRects().length)?.scrollIntoView({ block: "nearest" });
  }

  // how: "accepted" or "rejected". All of them are one Undo step.
  decideChanges(ids, how) {
    const session = this.#session;
    if (!session) return 0;
    const tr = this.#view.state.tr;
    const count = decide(tr, this.#view.state, ids, how, session.mode);
    if (count) this.#commit(tr);
    return count || 0;
  }

  // The first and last paragraph of the selection, and where the cursor is.
  blockRange() {
    const { $from, $to, empty, from } = this.#view.state.selection;
    return { from: $from.index(0), to: Math.max($from.index(0), Math.min($to.index(0), this.#view.state.doc.childCount - 1)), empty, pos: from };
  }

  // ---------------------------------------------------------------- toolbar

  // Each formatting command is one undo step, returns false when this kind of
  // document cannot hold it, and can be done again with repeat().
  #format(make, ...args) {
    const tr = make(this.#session, this.#view.state, ...args);
    if (!tr) return false;
    this.#again = () => this.#format(make, ...args);
    this.#commit(tr.scrollIntoView());
    return true;
  }

  toggleMark(name) {
    return this.#format(format.toggleMark, name);
  }

  clearFormat() {
    return this.#format(format.clearFormat);
  }

  // by: +1 or -1; fine: by one point rather than one size of Word's list.
  growFont(by, fine = false) {
    return this.#format(format.growFont, by, fine);
  }

  toggleList(kind) {
    return this.#format(format.toggleList, kind);
  }

  indent(by) {
    return this.#format(format.indent, by);
  }

  setLine(line) {
    return this.#format(format.setLine, line);
  }

  // url: null takes the link away.
  setLink(url) {
    return this.#format(format.setLink, url);
  }

  link() {
    return format.linkAt(this.#session, this.#view.state);
  }

  // to: "upper", "lower", "title", "sentence", or the next one without it.
  changeCase(to) {
    return this.#format(format.changeCase, to);
  }

  insertBreak(kind) {
    return this.#format(format.insertBreak, kind);
  }

  copyFormat() {
    const copied = format.copyFormat(this.#session, this.#view.state);
    if (!copied) return false;
    this.#copied = copied;
    return true;
  }

  pasteFormat() {
    return this.#format(format.pasteFormat, this.#copied);
  }

  get hasCopiedFormat() {
    return Boolean(this.#copied);
  }

  // Characters only, without any formatting of their own.
  pasteText(text) {
    this.#commit(format.pasteText(this.#view.state, text).scrollIntoView());
  }

  // The last formatting once more. False when there was none or it cannot be.
  repeat() {
    return this.#again?.() ?? false;
  }

  setStyle(style) {
    return this.#format(format.setStyle, style);
  }

  setAlign(align) {
    return this.#format(format.setAlign, align);
  }

  // "" or the document's own: no formatting of its own.
  setFont(name) {
    return this.#format(format.setFont, name);
  }

  setSize(pt) {
    return this.#format(format.setSize, pt);
  }

  // What applies at the cursor.
  active() {
    return format.active(this.#session, this.#view.state);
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

  listTarget(target, kind) {
    return this.#change(targets.list(this.#session, this.#view.state, target, kind));
  }

  caseTarget(target, to) {
    return this.#change(targets.recase(this.#session, this.#view.state, target, to));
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

  // `over`: what `selected()` gave when the words were spoken. It is replaced if it
  // is still what is selected. `drop`, `stop`: see dictated.js.
  insertDictated(text, { over, ...how } = {}) {
    const why = dictated.insertDictated(this.#session, this.#view.state, text, (tr) => this.#commit(tr), { ...how, over: this.#still(over) });
    if (!why) this.#reveal(this.#view.state.selection.head);
    return why;
  }

  // The selection of the shown document, kept on its words; null for none.
  selected() {
    const { from, to, empty } = this.#view.state.selection;
    return this.#session && !empty ? this.follow({ from, to }) : null;
  }

  #still(over) {
    const { from, to, empty } = this.#view.state.selection;
    return Boolean(over && !empty && over.from === from && over.to === to);
  }

  // What stands where dictated words will go: {before, after, old, stopped, around}.
  seam(over) {
    return this.#session ? dictated.seam(this.#session, this.#view.state, this.#still(over) ? over : null) : null;
  }

  // The text that dictated words would replace.
  replaced(over) {
    return this.#still(over) ? this.#view.state.doc.textBetween(over.from, over.to, "\n", " ") : "";
  }

  undoDictated() {
    const why = dictated.undoDictated(this.#session, this.#view);
    if (!why) this.#reveal(this.#view.state.selection.head);
    return why;
  }

  forgetUndone(before, after) {
    if (this.#session) dictated.forgetUndone(this.#session, before, after);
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
      // With the suggestions that wait to be decided.
      get suggested() {
        const now = session.state || view.state;
        return tidy(withHunks(openHunks(now), this.from, this.to, (a, b) => shownWords(now.doc, mode, a, b)), mode);
      },
    }));
    return { ...found, list: session.reading };
  }

  highlight(name, ranges, { scroll = false } = {}) {
    this.highlightAll({ [name]: ranges }, { scroll: scroll && name });
  }

  // Several names at once: {find: [...], current: [...]}. `scroll`: the name to show.
  highlightAll(set, { scroll = "" } = {}) {
    if (!this.#session) return;
    this.#view.dispatch(highlighting(this.#view.state.tr, set));
    if (set[scroll]?.length) this.#reveal(set[scroll][0].from);
  }

  find(query, { matchCase = false, whole = false } = {}) {
    return search(this.#view.state.doc, this.#session.mode, query, matchCase, this.#session.lang, whole);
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

  // The words of the selection; 0 without one.
  selectedWords() {
    const { from, to, empty } = this.#view.state.selection;
    if (!this.#session || empty) return 0;
    const text = this.#view.state.doc.textBetween(from, to, "\n", " ");
    return text.match(WORDS)?.length || 0;
  }

  // The headings with the words up to the next one of the same level or above.
  chapters() {
    const found = this.outline().map((o) => ({ ...o, words: 0 }));
    if (!found.length) return found;
    let at = 0;
    const inside = [];
    for (const u of units(this.#view.state.doc, this.#session.mode)) {
      while (at < found.length && u.pieces[0]?.pos >= found[at].from) {
        while (inside.length && inside.at(-1).level >= found[at].level) inside.pop();
        inside.push(found[at++]);
      }
      const words = this.#words(u);
      for (const o of inside) o.words += words;
    }
    return found;
  }

  #words(u) {
    let counted = counts.get(u);
    if (counted === undefined) counts.set(u, (counted = u.text.match(WORDS)?.length || 0));
    return counted;
  }

  stats() {
    const out = { words: 0, characters: 0, paragraphs: 0 };
    if (!this.#session) return out;
    for (const u of units(this.#view.state.doc, this.#session.mode)) {
      out.words += this.#words(u);
      out.characters += u.text.length;
      out.paragraphs++;
    }
    return out;
  }
}

const counts = new WeakMap();

const tidy = (text, mode) => (mode === "markdown" ? text.replace(/\s+/g, " ") : text).trim();
const shownText = (doc, mode, from, to) => tidy(shownWords(doc, mode, from, to), mode);

// With the spaces at both ends, so that parts can be put together again.
function shownWords(doc, mode, from, to) {
  if (mode !== "markdown") return doc.textBetween(from, to, " ", " ");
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
  return text;
}
