// Suggested changes, shown in the text like Word's tracked changes. They are
// decorations, never part of the document: what saves, counts or reads it sees
// only the author's words until a change is accepted.
//
// A change is {id, p, old, new, before, after, kind, why}. Kept paragraph by
// paragraph, like the highlights: a key stroke only looks at its own paragraph.

import { Decoration, DecorationSet, Plugin, PluginKey, Step, StepResult } from "../../vendor/prosemirror.js";
import { diff } from "../core/diff.js";
import { LineDecorations, startsOf } from "./decorations.js";
import { leafText } from "./sentences.js";
import { schema } from "./schema.js";

export const changesKey = new PluginKey("changes");

// Accepting and rejecting are steps of the history that leave the text as it is:
// so Undo and Redo bring a decision back and forth with the words.
class Decide extends Step {
  // `job`: every job numbers its changes from 1, and a step of the one before is
  // still in the history.
  constructor(ids, to, from, job) {
    super();
    Object.assign(this, { ids, to, from, job });
  }
  apply(doc) {
    return StepResult.ok(doc);
  }
  invert() {
    return new Decide(this.ids, this.from, this.to, this.job);
  }
  map() {
    return this;
  }
  toJSON() {
    return { stepType: "vi-decide" };
  }
}

const texts = new WeakMap();
function textOf(node) {
  let text = texts.get(node);
  if (text === undefined) texts.set(node, (text = leafText(node)));
  return text;
}

const LETTER = /[\p{L}\p{N}]/u;
const letter = (text, at) => LETTER.test(text.charAt(at));
// Whether a letter at an edge of `s` runs on in the text: then the word is
// another one than the change is about.
const glued = (text, from, to) => (letter(text, from) && letter(text, from - 1) ? 1 : 0) | (letter(text, to - 1) && letter(text, to) ? 2 : 0);

// Where `s` still stands at one of the ends of what was [from, to].
function fit(text, from, to, s) {
  if (!s) return from === to ? [from, from] : null;
  if (text.startsWith(s, from)) return [from, from + s.length];
  if (to >= s.length && text.startsWith(s, to - s.length)) return [to - s.length, to];
  return null;
}

// The item as it is now: still on its words, or gone.
function checked(item, change, done, text) {
  const accepted = done === "accepted";
  const found = fit(text, item.from, item.to, accepted ? change.new : change.old);
  let gone = !found;
  if (found && !accepted) {
    const [from, to] = found;
    gone = (glued(text, from, to) & ~item.glued) > 0 ||
      // The author wrote the suggestion in by hand.
      (change.new.length > change.old.length && change.new.includes(change.old) && Boolean(fit(text, from, to, change.new)));
  }
  const [from, to] = found || [item.from, item.to];
  return from === item.from && to === item.to && gone === item.gone ? item : { ...item, from, to, gone };
}

// So many, on one side alone, are not found in another paragraph by chance.
const MUCH = 20;

// Where a change is in this paragraph, given what stood around it; -1 if not.
// `near`: it is the paragraph it was found in, so little context will do.
function place(text, { before, old, after }, sides, near) {
  if (sides === 2) {
    if (!near && before.length + after.length < MUCH && text !== before + old + after) return -1;
    for (let at = text.indexOf(before + old + after); at >= 0; at = text.indexOf(before + old + after, at + 1)) {
      if ((before || !at) && (after || at + before.length + old.length === text.length)) return at + before.length;
    }
  } else if (sides === 1) {
    const enough = (side) => side.length >= (near ? 1 : MUCH);
    const at = enough(before) ? text.indexOf(before + old) : -1;
    if (at >= 0) return at + before.length;
    return enough(after) ? text.indexOf(old + after) : -1;
  } else {
    const at = text.indexOf(old);
    return at >= 0 && text.indexOf(old, at + 1) < 0 ? at : -1;
  }
  return -1;
}

// Looks in paragraph p and then further and further from it.
function locate(doc, change, taken) {
  const n = doc.childCount;
  const p = Math.max(0, Math.min(change.p, n - 1));
  // With less of the context, only nearer by: else another place would be taken.
  // `own`: only its own paragraph, where little is enough.
  for (const [sides, reach, own] of [[2, n], [1, 20], [1, 0, true], [0, 0, true]]) {
    for (let d = 0; d <= Math.min(reach, n); d++) {
      for (const i of d ? [p + d, p - d] : [p]) {
        if (i < 0 || i >= n) continue;
        const text = textOf(doc.child(i));
        const from = place(text, change, sides, own || (sides === 2 && !d));
        if (from < 0) continue;
        const to = from + change.old.length;
        if (taken(i, from, to)) continue;
        return { i, item: { id: change.id, from, to, gone: false, glued: glued(text, from, to) } };
      }
    }
  }
  return null;
}

// What differs within one change: [{at, del, ins}], `at` counted in the old words.
function hunksOf(change, lang) {
  if (change.hunks) return change.hunks;
  const hunks = [];
  let at = 0, open = null;
  for (const { kind, text } of diff(change.old, change.new, lang)) {
    if (kind === "same") {
      open = null;
      at += text.length;
      continue;
    }
    if (!open) hunks.push((open = { at, del: "", ins: "" }));
    open[kind] += text;
    if (kind === "del") at += text.length;
  }
  return (change.hunks = hunks);
}

const SHOWN = (text) => text.replace(/\n/g, "↵ ").replace(/\f/g, "");

function inserted(id, text, current) {
  const el = document.createElement("ins");
  el.className = "vi-ins" + (current ? " vi-current" : "");
  el.dataset.change = id;
  el.contentEditable = "false";
  el.dir = "auto";
  el.textContent = SHOWN(text);
  return el;
}

const sets = new WeakMap();
function setOf(node, row, state) {
  let set = sets.get(row);
  if (set !== undefined) return set;
  const list = [];
  for (const item of row) {
    if (item.gone || state.done.has(item.id)) continue;
    const change = state.data.get(item.id);
    const current = item.id === state.current;
    const cls = current ? " vi-current" : "";
    // A question changes nothing: its words are marked.
    if (change.kind === "question") {
      list.push(Decoration.inline(item.from, item.to, { class: "vi-question" + cls, "data-change": String(item.id) }));
      continue;
    }
    hunksOf(change, state.lang).forEach((hunk, n) => {
      const from = item.from + hunk.at, to = from + hunk.del.length;
      if (hunk.del) list.push(Decoration.inline(from, to, { nodeName: "del", class: "vi-del" + cls, "data-change": String(item.id) }));
      if (hunk.ins) {
        list.push(Decoration.widget(to, () => inserted(item.id, hunk.ins, current), {
          key: `change-${item.id}-${n}${cls}`, side: -1, ignoreSelection: true, marks: [],
        }));
      }
    });
  }
  sets.set(row, (set = list.length ? DecorationSet.create(node, list) : null));
  return set;
}

function drawn(state) {
  const { doc, rows } = state;
  if (!rows.some(Boolean)) return null;
  const starts = startsOf(doc), inner = [], outer = [];
  rows.forEach((row, i) => {
    if (!row) return;
    const node = doc.child(i);
    const set = setOf(node, row, state);
    if (!set) return;
    inner[i] = set;
    // Markdown shows the source of a line with a change (editing.css).
    outer.push(Decoration.node(starts[i], starts[i] + node.nodeSize, { class: "vi-has-change" }));
  });
  return new LineDecorations(starts, inner, outer);
}

// The rows after a change of the text: only changed paragraphs are looked at.
function moved(state, tr, done) {
  const { doc: old, rows } = state;
  const { doc, mapping } = tr;
  if (doc === old) return rows;
  const most = Math.min(old.childCount, doc.childCount);
  let head = 0, tail = 0;
  while (head < most && old.child(head) === doc.child(head)) head++;
  while (tail < most - head && old.child(old.childCount - 1 - tail) === doc.child(doc.childCount - 1 - tail)) tail++;
  const next = new Array(doc.childCount);
  for (let i = 0; i < head; i++) next[i] = rows[i];
  for (let i = 1; i <= tail; i++) next[doc.childCount - i] = rows[old.childCount - i];
  const starts = startsOf(doc);
  const touched = new Map();
  const into = (i) => {
    if (!touched.has(i)) touched.set(i, (next[i] = [...(next[i] || [])]));
    return touched.get(i);
  };
  for (let i = head; i < doc.childCount - tail; i++) into(i);
  let pos = 0;
  for (let i = 0; i < old.childCount - tail; i++) {
    if (i >= head) {
      for (const item of rows[i] || []) {
        const from = mapping.map(pos + 1 + item.from, 1), to = Math.max(from, mapping.map(pos + 1 + item.to, -1));
        const at = Math.min(doc.resolve(from).index(0), doc.childCount - 1);
        const start = starts[at] + 1;
        into(at).push({ ...item, from: Math.max(0, from - start), to: Math.max(0, to - start) });
      }
    }
    pos += old.child(i).nodeSize;
  }
  for (const [i, row] of touched) {
    const text = textOf(doc.child(i));
    row.forEach((item, k) => (row[k] = checked(item, state.data.get(item.id), done.get(item.id), text)));
    row.sort((a, b) => a.from - b.from);
    if (!row.length) next[i] = undefined;
  }
  return next;
}

// Rows that show one of these ids are drawn anew.
const redrawn = (rows, ids) => rows.map((row) => (row?.some((item) => ids.has(item.id)) ? [...row] : row));

function added(state, list, lang) {
  const data = new Map(state.data), lost = new Set(state.lost), rows = [...state.rows];
  const taken = (i, from, to) => rows[i]?.some((x) => !x.gone && x.from < to && from < x.to);
  for (const change of list) {
    if (data.has(change.id)) continue;
    data.set(change.id, { ...change });
    const found = change.old && locate(state.doc, change, taken);
    if (!found) lost.add(change.id);
    else rows[found.i] = [...(rows[found.i] || []), found.item].sort((a, b) => a.from - b.from);
  }
  return { ...state, data, lost, rows, lang };
}

let jobs = 0;
const empty = (doc) => ({ job: ++jobs, doc, rows: new Array(doc.childCount), data: new Map(), done: new Map(), lost: new Set(), current: null, lang: "en", version: 0 });

export const changes = () => new Plugin({
  key: changesKey,
  state: {
    init: (_, state) => ({ ...empty(state.doc), decorations: null }),
    apply(tr, value) {
      const meta = tr.getMeta(changesKey);
      if (!meta && !tr.steps.length) return value;
      if (meta?.clear) return { ...empty(tr.doc), version: value.version + 1, decorations: null };
      let next = value;
      const flipped = new Set();
      const done = new Map(value.done);
      for (const step of tr.steps) {
        if (!(step instanceof Decide) || step.job !== value.job) continue;
        for (const id of step.ids) {
          if (step.to) done.set(id, step.to);
          else done.delete(id);
          flipped.add(id);
        }
      }
      let rows = !value.data.size ? new Array(tr.doc.childCount) : moved(value, tr, done);
      if (flipped.size) rows = redrawn(rows, flipped);
      next = { ...value, doc: tr.doc, rows, done: flipped.size ? done : value.done };
      if (meta?.add) next = added(next, meta.add, meta.lang);
      if (meta && "current" in meta && meta.current !== next.current) {
        next = { ...next, rows: redrawn(next.rows, new Set([next.current, meta.current])), current: meta.current };
      }
      // Whether the set of open changes is another one.
      const other = flipped.size || meta?.add || (next.rows !== value.rows && openKey(next) !== openKey(value));
      next.version = value.version + (other ? 1 : 0);
      next.decorations = next.data.size ? drawn(next) : null;
      return next;
    },
  },
  props: { decorations: (state) => changesKey.getState(state).decorations },
});

const keys = new WeakMap();
function openKey(state) {
  let key = keys.get(state.rows);
  if (key === undefined) {
    key = "";
    for (const row of state.rows) if (row) for (const item of row) if (!item.gone) key += item.id + " ";
    keys.set(state.rows, key);
  }
  return key;
}

// The changes waiting to be decided, in the order of the text, with their places.
export function openChanges(state) {
  const { rows, done, data, doc } = changesKey.getState(state);
  const out = [];
  let pos = 0;
  for (let i = 0; i < doc.childCount; i++) {
    for (const item of rows[i] || []) {
      if (!item.gone && !done.has(item.id)) out.push({ id: item.id, from: pos + 1 + item.from, to: pos + 1 + item.to, change: data.get(item.id) });
    }
    pos += doc.child(i).nodeSize;
  }
  return out;
}

// The places where the words would be others: [{from, to, ins}], in order.
export function openHunks(state, only) {
  const { lang } = changesKey.getState(state);
  return openChanges(state).filter((c) => only === undefined || c.id === only)
    .flatMap(({ from, change }) => hunksOf(change, lang).map((hunk) => ({ from: from + hunk.at, to: from + hunk.at + hunk.del.length, ins: hunk.ins })));
}

// What stands between two places with these hunks in it. `read` gives the words
// of the document between two places. Words that are put in where two sentences
// meet belong to the one before.
export function withHunks(hunks, from, to, read) {
  let out = "", at = from;
  for (const { from: a, to: b, ins } of hunks) {
    if (b < from || a > to || (a === to && b > a) || (b === from && (b > a || a === from))) continue;
    if (a > at) out += read(at, a);
    // One that began in the sentence before was read with it.
    if (a >= from) out += ins;
    at = Math.max(at, Math.min(b, to));
  }
  return at < to ? out + read(at, to) : out;
}

// What was accepted and rejected, as text to compare; "" for nothing.
export function decided(state) {
  const { done, job } = changesKey.getState(state) || {};
  return done?.size ? `${job}: ${[...done].map(([id, how]) => id + how).sort().join()}` : "";
}

// What became of each: "open", "accepted", "rejected" or "gone".
export function changeStates(state) {
  const { rows, done, lost } = changesKey.getState(state);
  const out = new Map();
  for (const id of lost) out.set(id, "gone");
  for (const row of rows) {
    if (row) for (const item of row) out.set(item.id, done.get(item.id) || (item.gone ? "gone" : "open"));
  }
  return out;
}

// The words as the document holds them: a line or page break is its own leaf.
function content(mode, text, marks) {
  if (mode !== "rich") return schema.text(text, marks);
  return text.split(/([\n\f])/).filter(Boolean).map((part) =>
    (part === "\n" ? schema.nodes.hard_break.create(null, null, marks)
      : part === "\f" ? schema.nodes.page_break.create(null, null, marks) : schema.text(part, marks)));
}

// New words look like the first of those they replace; a link only if it went
// around all of them.
function marksFor(doc, from, to) {
  if (from === to) return doc.resolve(from).marks();
  let first = null, link = null;
  doc.nodesBetween(from, to, (node) => {
    if (!node.isInline) return true;
    first ||= node.marks;
    const own = node.marks.find((m) => m.type === schema.marks.link);
    link = link === null ? own || false : link && own?.eq(link) ? link : false;
    return false;
  });
  return (first || []).filter((m) => m.type !== schema.marks.link || link);
}

// Accepts or rejects the given changes in one transaction: null when none of
// them is waiting.
export function decide(tr, state, ids, how, mode) {
  const wanted = new Set(ids);
  let chosen = openChanges(state).filter((c) => wanted.has(c.id));
  if (!chosen.length) return null;
  if (how === "accepted") {
    // From the end, so that the places before stay true. Of two that overlap only one.
    let limit = Infinity;
    chosen = chosen.reverse().filter((c) => c.to <= limit && ((limit = c.from), true));
    const { lang } = changesKey.getState(state);
    for (const { from, change } of chosen) {
      for (const hunk of [...hunksOf(change, lang)].reverse()) {
        const a = from + hunk.at, b = a + hunk.del.length;
        if (hunk.ins) tr.replaceWith(a, b, content(mode, hunk.ins, marksFor(tr.doc, a, b)));
        else tr.delete(a, b);
      }
    }
  }
  tr.step(new Decide(chosen.map((c) => c.id), how, null, changesKey.getState(state).job));
  return chosen.length;
}
