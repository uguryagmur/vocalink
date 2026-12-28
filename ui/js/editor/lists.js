// Lists and indents. A list item is a paragraph that says so; its number is
// counted and only shown, never part of the text.

import { Decoration, Plugin, closeHistory } from "../../vendor/prosemirror.js";
import { LineDecorations } from "./decorations.js";

// ------------------------------------------------------------------ numbers

const ROMAN = [[10, "x"], [9, "ix"], [5, "v"], [4, "iv"], [1, "i"]];
function roman(n) {
  let out = "";
  for (const [value, letters] of ROMAN) for (; n >= value; n -= value) out += letters;
  return out;
}
const alpha = (n) => String.fromCharCode(97 + (n - 1) % 26).repeat(Math.ceil(n / 26));
// 1. then a. then i. and again.
export const numberLabel = (n, level) => [String, alpha, roman][level % 3](n) + ".";

// One decoration for each paragraph and number, made once.
const made = new WeakMap();

function draw(doc) {
  const starts = [], outer = [];
  let counters = [], pos = 0;
  for (let i = 0; i < doc.childCount; i++) {
    const node = doc.child(i);
    const { list, level } = node.attrs;
    // Numbers start again after a block of level 0 that is not numbered; deeper
    // ones also after a shallower item.
    if (list === "number") {
      counters.length = level + 1;
      counters[level] = (counters[level] || 0) + 1;
      const label = numberLabel(counters[level], level);
      let kept = made.get(node);
      if (kept?.from !== pos || kept.spec.label !== label) {
        kept = Decoration.node(pos, pos + node.nodeSize, { "data-num": label }, { label });
        made.set(node, kept);
      }
      starts.push(pos);
      outer.push(kept);
    } else if (!list || !level) counters = [];
    else counters.length = Math.min(counters.length, level + 1);
    pos += node.nodeSize;
  }
  return outer.length ? new LineDecorations(starts, [], outer) : null;
}

export const numbering = () => new Plugin({
  state: {
    init: (_, state) => draw(state.doc),
    apply: (tr, value) => (tr.docChanged ? draw(tr.doc) : value),
  },
  props: {
    decorations(state) {
      return this.getState(state);
    },
  },
});

// ------------------------------------------------------------------ rich text

// The paragraphs that [from, to] touches.
export function blocksIn(doc, from, to) {
  const out = [];
  doc.nodesBetween(from, to, (node, pos) => {
    if (node.isTextblock) out.push({ node, pos, index: doc.resolve(pos).index(0) });
    return !node.isTextblock;
  });
  return out;
}

const set = (tr, pos, node, attrs) => tr.setNodeMarkup(pos, null, { ...node.attrs, ...attrs });

// Makes the paragraphs of [from, to] items of a list, or (null) normal text.
export function setList(tr, from, to, kind) {
  for (const { node, pos } of blocksIn(tr.doc, from, to)) {
    set(tr, pos, node, kind ? { list: kind, level: node.attrs.list ? node.attrs.level : 0, indent: 0 } : { list: null, level: 0 });
  }
  return tr;
}

export const allListed = (doc, from, to, kind) => blocksIn(doc, from, to).every(({ node }) => node.attrs.list === kind);

// A list item changes its level, other paragraphs their indent. `listOnly`:
// only the items.
export function indentRich(tr, from, to, by, listOnly = false) {
  const clamp = (n) => Math.max(0, Math.min(8, n));
  for (const { node, pos } of blocksIn(tr.doc, from, to)) {
    const { list, level, indent } = node.attrs;
    if (list) set(tr, pos, node, { level: clamp(level + by) });
    else if (!listOnly) set(tr, pos, node, { indent: clamp(indent + by) });
  }
  return tr;
}

// ------------------------------------------------------------------ Markdown and text

const MARKER = /^((?: {0,3}>[ \t]?)*)([ \t]*)([-*+][ \t]+|\d{1,9}[.)][ \t]+)?/;

const kindOf = (marker) => (!marker ? null : /\d/.test(marker) ? "number" : "bullet");
export const lineList = (text) => kindOf(MARKER.exec(text)[3]);

// The lines of [from, to] that hold something; an empty one only when alone.
function sourceLines(doc, from, to) {
  const all = blocksIn(doc, from, to);
  return all.length > 1 ? all.filter((l) => l.node.content.size) : all;
}

export function setListSource(tr, from, to, kind) {
  const found = sourceLines(tr.doc, from, to);
  // Numbers go on from the item above, for each depth.
  const counts = new Map();
  const above = found.length && found[0].index && MARKER.exec(tr.doc.child(found[0].index - 1).textContent);
  if (above && kindOf(above[3]) === "number") counts.set(above[2].length, parseInt(above[3], 10));
  const changes = found.map(({ node, pos }) => {
    const [, quote, space, marker = ""] = MARKER.exec(node.textContent);
    const at = pos + 1 + quote.length + space.length;
    let next = "";
    if (kind === "bullet") next = "- ";
    else if (kind === "number") {
      counts.set(space.length, (counts.get(space.length) || 0) + 1);
      next = counts.get(space.length) + ". ";
    }
    return { at, marker, next };
  });
  for (const { at, marker, next } of changes.reverse()) {
    if (next) tr.insertText(next, at, at + marker.length);
    else if (marker) tr.delete(at, at + marker.length);
  }
  return tr;
}

// Only list lines: four spaces elsewhere would make code of Markdown.
export function indentSource(tr, from, to, by) {
  for (const { node, pos } of sourceLines(tr.doc, from, to).reverse()) {
    const [, quote, space, marker] = MARKER.exec(node.textContent);
    if (!marker) continue;
    const width = /\d/.test(marker) ? 3 : 2;
    const at = pos + 1 + quote.length;
    if (by > 0) tr.insertText(" ".repeat(width), at);
    else if (space) tr.delete(at, at + Math.min(width, space.length));
  }
  return tr;
}

// ------------------------------------------------------------------ keys

// Tab changes the level in a list and is left to the browser elsewhere, so that
// it never traps the keyboard. In a list, Esc and then Tab leaves the page.
export function listKeys(mode) {
  let leaving = false;
  const watch = new Plugin({
    props: {
      handleKeyDown(view, event) {
        if (event.key === "Escape") leaving = true;
        else if (!["Tab", "Shift"].includes(event.key)) leaving = false;
        return false;
      },
      handleDOMEvents: { mousedown: () => void (leaving = false) },
    },
  });

  const tab = (by) => (state, dispatch) => {
    if (leaving) return (leaving = false);
    const { from, to } = state.selection;
    const listed = mode === "rich"
      ? blocksIn(state.doc, from, to).some(({ node }) => node.attrs.list)
      : sourceLines(state.doc, from, to).some(({ node }) => lineList(node.textContent));
    if (!listed) return false;
    dispatch?.((mode === "rich" ? indentRich(state.tr, from, to, by, true) : indentSource(state.tr, from, to, by)).scrollIntoView());
    return true;
  };
  const bindings = { Tab: tab(1), "Shift-Tab": tab(-1) };
  if (mode !== "rich") return { watch, bindings };

  // An empty item ends the list; Backspace at the start takes a paragraph out.
  const out = (when) => (state, dispatch) => {
    const { $head, empty, from } = state.selection;
    if (!empty || !$head.parent.attrs.list || !when($head)) return false;
    dispatch?.(setList(state.tr, from, from, null).scrollIntoView());
    return true;
  };
  bindings.Enter = out(($head) => !$head.parent.content.size);
  bindings.Backspace = out(($head) => !$head.parentOffset);
  return { watch, bindings };
}

// "- " or "1. " typed at the start of a paragraph makes a list. One Undo gives
// the typed characters back.
export const autoList = () => new Plugin({
  props: {
    handleTextInput(view, from, to, text) {
      const $from = view.state.doc.resolve(from);
      const { parent } = $from;
      if (text !== " " || from !== to || parent.attrs.list || parent.attrs.style !== "p") return false;
      const typed = parent.textBetween(0, $from.parentOffset, undefined, "\n");
      const kind = /^[-*]$/.test(typed) ? "bullet" : /^1[.)]$/.test(typed) ? "number" : null;
      if (!kind) return false;
      view.dispatch(view.state.tr.insertText(" ", from));
      const tr = view.state.tr.delete($from.start(), from + 1);
      view.dispatch(closeHistory(setList(tr, $from.start(), $from.start(), kind)).scrollIntoView());
      view.dispatch(closeHistory(view.state.tr));
      return true;
    },
  },
});
