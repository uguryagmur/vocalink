// Highlighted ranges by name ("reading", "find"), kept in place while editing.
// A common letter is highlighted a hundred thousand times in a novel, so the
// ranges are kept paragraph by paragraph, and only a paragraph that changed or
// whose highlights did is done again.

import { Decoration, DecorationSet, Plugin, PluginKey } from "../../vendor/prosemirror.js";
import { LineDecorations, startsOf } from "./decorations.js";

const key = new PluginKey("highlight");

// The decorations of one paragraph, by its ranges: they never change.
const sets = new WeakMap();
function setOf(node, row) {
  let set = sets.get(row);
  if (!set) sets.set(row, (set = DecorationSet.create(node, row.map((r) => Decoration.inline(r.from, r.to, { class: "vi-hl-" + r.name })))));
  return set;
}

// Every highlight is an element of the page, and the browser slows down with
// tens of thousands of them: of many found places those around the chosen one
// are marked.
const MOST = 2000;
export function around(found, at) {
  const from = Math.max(0, Math.min(at - MOST / 2, found.length - MOST));
  return found.slice(from, from + MOST);
}

// `rows`: for each paragraph its ranges, in its own positions, or undefined.
function made(doc, rows) {
  if (!rows.some(Boolean)) return null;
  return { doc, rows, decorations: new LineDecorations(startsOf(doc), rows.map((row, i) => row && setOf(doc.child(i), row))) };
}

// Adds ranges of the document to the rows. A row in `rows` but not in `own` may
// be in use, and is copied first.
function spread(doc, rows, own, ranges) {
  for (const { name, from, to } of ranges) {
    // The paragraph the range starts in, then the others it reaches.
    const $from = doc.resolve(from);
    let i = $from.index(0);
    for (let pos = $from.posAtIndex(i, 0); i < doc.childCount && pos + 1 < to; pos += doc.child(i++).nodeSize) {
      const a = Math.max(0, from - pos - 1), b = Math.min(doc.child(i).content.size, to - pos - 1);
      if (a >= b) continue;
      if (!own.has(i)) {
        rows[i] = [...(rows[i] || [])];
        own.add(i);
      }
      rows[i].push({ name, from: a, to: b });
    }
  }
}

// The rows after a change of the document.
function moved({ doc: old, rows }, tr) {
  const { doc, mapping } = tr;
  const most = Math.min(old.childCount, doc.childCount);
  let head = 0, tail = 0;
  while (head < most && old.child(head) === doc.child(head)) head++;
  while (tail < most - head && old.child(old.childCount - 1 - tail) === doc.child(doc.childCount - 1 - tail)) tail++;
  const next = new Array(doc.childCount);
  for (let i = 0; i < head; i++) next[i] = rows[i];
  for (let i = 1; i <= tail; i++) next[doc.childCount - i] = rows[old.childCount - i];
  const ranges = [];
  let pos = 0;
  for (let i = 0; i < old.childCount - tail; i++) {
    if (i >= head) {
      for (const r of rows[i] || []) {
        const from = mapping.map(pos + 1 + r.from, 1), to = mapping.map(pos + 1 + r.to, -1);
        if (from < to) ranges.push({ name: r.name, from, to });
      }
    }
    pos += old.child(i).nodeSize;
  }
  spread(doc, next, new Set(), ranges);
  return next;
}

const same = (a, b) => a.length === b.length && a.every((r, i) => r.name === b[i].name && r.from === b[i].from && r.to === b[i].to);

// `set`: {name: ranges}; each name given replaces what it had.
function replaced(doc, rows, set) {
  const next = Array.from({ length: doc.childCount }, (_, i) => rows[i]?.filter((r) => !(r.name in set)));
  const ranges = Object.entries(set).flatMap(([name, list]) => list.map(({ from, to }) => ({ name, from, to })));
  spread(doc, next, new Set(), ranges);
  return next.map((row, i) => {
    if (!row?.length) return undefined;
    row.sort((a, b) => a.from - b.from);
    return rows[i] && same(row, rows[i]) ? rows[i] : row;
  });
}

export const highlights = () => new Plugin({
  key,
  state: {
    init: () => null,
    apply(tr, value) {
      const set = tr.getMeta(key);
      if (!set && !tr.docChanged) return value;
      let rows = !value ? [] : tr.docChanged ? moved(value, tr) : value.rows;
      if (set) rows = replaced(tr.doc, rows, set);
      return made(tr.doc, rows);
    },
  },
  props: { decorations: (state) => key.getState(state)?.decorations },
});

// Shows ranges under their names: {find: [...], current: [...]}.
export const highlighting = (tr, set) => tr.setMeta(key, set);

// The highlighted ranges of one paragraph, for what draws itself (table rows).
export const litIn = (state) => {
  const rows = key.getState(state)?.rows;
  return (index) => rows?.[index]?.map((r) => ({ from: r.from, to: r.to, cls: "vi-hl-" + r.name }));
};
