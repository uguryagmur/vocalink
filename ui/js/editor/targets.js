// Turns a target ("last 3 sentences") into ranges, and changes what they hold.
// Each change is one transaction, so one Undo takes it back.

import { Fragment, Slice, TextSelection } from "../../vendor/prosemirror.js";
import { schema } from "./schema.js";
import { inline, paragraph } from "./convert.js";
import { diff } from "../core/diff.js";
import { changeCase } from "./format.js";
import { setList, setListSource } from "./lists.js";
import { inlinePairs, lines } from "./markdown.js";
import { endOf, leafText, plain, posOf, range, search, sentencesOf, units, withMarks, words } from "./sentences.js";

const NAMES = {
  word: ["word", "words"], sentence: ["sentence", "sentences"], paragraph: ["paragraph", "paragraphs"],
  line: ["line", "lines"], section: ["section", "sections"], document: ["document", "documents"],
  selection: ["selection", "selections"], dictated: ["dictated passage", "dictated passages"],
};
const named = (unit, n) => `${n} ${NAMES[unit][n === 1 ? 0 : 1]}`;

// ------------------------------------------------------------------ finding

// Every thing of one kind in the document: {from, to, text, unit?, a?, b?}.
function items(session, state, kind) {
  const { mode, lang } = session;
  const list = units(state.doc, mode);
  const item = (u, a, b) => ({ ...range(u, a, b), text: u.text.slice(a, b), unit: u, a, b });
  if (kind === "word") return list.flatMap((u) => words(u.text, lang).map(([a, b]) => item(u, a, b)));
  if (kind === "sentence") return list.flatMap((u) => sentencesOf(u, lang).map(([a, b]) => item(u, a, b)));
  if (kind === "paragraph") return list.map((u) => item(u, 0, u.text.length));
  if (kind === "line") {
    const out = [];
    state.doc.forEach((node, pos) => {
      let at = pos + 1;
      for (const text of leafText(node).split(mode === "rich" ? "\n" : /$^/)) {
        if (text.trim()) out.push({ from: at, to: at + text.length, text });
        at += text.length + 1;
      }
    });
    return out;
  }
  if (kind === "section") {
    const starts = list.map((u, i) => i).filter((i) => i === 0 || /^h|title/.test(list[i].style));
    return starts.map((i) => {
      const level = (u) => ({ title: 0, h1: 1, h2: 2, h3: 3 })[u.style] ?? 4;
      let end = i + 1;
      // A section holds the smaller headings under its own.
      while (end < list.length && level(list[end]) > level(list[i])) end++;
      const some = list.slice(i, end);
      return {
        from: posOf(some[0], 0), to: endOf(some.at(-1), some.at(-1).text.length),
        text: some.map((u) => u.text).join("\n"), blocks: [some[0].first, some.at(-1).last],
      };
    });
  }
  throw new Error(`I do not know what a “${kind}” is.`);
}

export function find(session, state, target) {
  const { unit: kind, which = "current", containing } = target;
  const count = Math.max(1, target.count || 1);
  const head = state.selection.from;
  if (kind === "selection") {
    const { from, to } = state.selection;
    if (from === to) throw new Error("Nothing is selected.");
    return [{ from, to }];
  }
  if (kind === "document") {
    const list = units(state.doc, session.mode);
    if (!list.length) throw new Error("The document is empty.");
    return [{ from: posOf(list[0], 0), to: endOf(list.at(-1), list.at(-1).text.length), blocks: [0, state.doc.childCount - 1] }];
  }
  if (kind === "dictated") {
    const passages = session.dictated.filter((p) => !p.empty && p.from < p.to);
    if (!passages.length) throw new Error("There are no dictated words here.");
    return passages.slice(-count).map((p) => ({ from: p.from, to: p.to, passage: true }));
  }
  let list = items(session, state, kind);
  if (containing) {
    const folded = (text) => plain(text, false, session.lang);
    const needle = folded(containing);
    list = list.filter((it) => folded(it.text).includes(needle));
    // A section is better known by its heading than by what is somewhere in it.
    const headed = kind === "section" ? list.filter((it) => folded(it.text.split("\n")[0]).includes(needle)) : [];
    if (headed.length) list = headed;
    if (!list.length) throw new Error(`No ${NAMES[kind][0]} with “${containing}” was found.`);
    if (which === "all") return list;
    if (which === "first") return list.slice(0, count);
    if (which === "final") return list.slice(-count);
    if (typeof which === "number") return some(list.slice(which - 1, which - 1 + count), kind);
    // The nearest to the cursor.
    const distance = (it) => (head < it.from ? it.from - head : head > it.to ? head - it.to : 0);
    return [list.reduce((best, it) => (distance(it) <= distance(best) ? it : best))];
  }
  if (!list.length) throw new Error(`There is no ${NAMES[kind][0]} yet.`);
  if (which === "all") return list;
  if (which === "first") return list.slice(0, count);
  if (which === "final") return list.slice(-count);
  if (typeof which === "number") return some(list.slice(which - 1, which - 1 + count), kind);
  if (which === "last") return some(list.filter((it) => it.from < head).slice(-count), kind, " before the cursor");
  if (which === "next") return some(list.filter((it) => it.from >= head).slice(0, count), kind, " after the cursor");
  // "current": the one under the cursor, or else the one before it.
  let at = list.findIndex((it) => it.from <= head && head <= it.to);
  if (at < 0) at = list.findLastIndex((it) => it.from <= head);
  return list.slice(Math.max(0, at), Math.max(0, at) + count);
}

function some(list, kind, where = "") {
  if (!list.length) throw new Error(`There is no such ${NAMES[kind][0]}${where}.`);
  return list;
}

// ------------------------------------------------------------------ changing

// Whole blocks [first, last] that a found thing covers, or null when it is only a part.
function blocksOf(session, doc, item) {
  if (item.blocks) return item.blocks;
  const u = item.unit;
  if (u && item.a === 0 && item.b === u.text.length) return [u.first, u.last];
  const $from = doc.resolve(item.from);
  if (!u && !item.passage && $from.parentOffset === 0 && item.to === $from.end() && $from.parent.content.size) {
    return [$from.index(0), $from.index(0)];
  }
  return null;
}

const posOfBlock = (doc, index) => {
  let pos = 0;
  for (let i = 0; i < index; i++) pos += doc.child(i).nodeSize;
  return pos;
};

// Takes whole paragraphs out, and in Markdown the empty line that set them apart.
function removeBlocks(session, tr, first, last) {
  if (session.mode === "markdown") {
    const empty = (i) => i >= 0 && i < tr.doc.childCount && !tr.doc.child(i).content.size;
    const open = (i) => i < 0 || i >= tr.doc.childCount || empty(i);
    if (empty(last + 1) && open(first - 1)) last++;
    else if (empty(first - 1) && open(last + 1)) first--;
  }
  const from = posOfBlock(tr.doc, first);
  let to = from;
  for (let i = first; i <= last; i++) to += tr.doc.child(i).nodeSize;
  if (first === 0 && to === tr.doc.content.size) tr.replaceWith(from, to, paragraph());
  else tr.delete(from, to);
}

// Takes a part of a paragraph out, with the space that would be left over.
function removeText(session, tr, from, to) {
  ({ from, to } = withMarks(tr.doc, session.mode, from, to));
  const $from = tr.doc.resolve(from), $to = tr.doc.resolve(to);
  const first = leafText($from.parent), last = leafText($to.parent);
  const one = $from.parent === $to.parent;
  let a = $from.parentOffset, b = $to.parentOffset;
  while (last[b] === " ") b++;
  const open = (c) => c === undefined || c === "\n";
  // Nor is one left before the punctuation that follows.
  if (open(last[b]) || /[.,;:!?…]/.test(last[b])) while (first[a - 1] === " ") a--;
  // A line that is left empty goes too.
  if (one && open(first[a - 1]) && open(last[b])) {
    if (last[b] === "\n") b++;
    else if (first[a - 1] === "\n") a--;
  }
  if (a === 0 && b === last.length) return removeBlocks(session, tr, $from.index(0), $to.index(0));
  tr.delete($from.start() + a, $to.start() + b);
}

export function remove(session, state, target) {
  const found = find(session, state, target);
  const tr = state.tr;
  // Sentences that together make up a paragraph take the paragraph with them.
  const whole = new Map();
  for (const item of found) if (item.unit) whole.set(item.unit, [...(whole.get(item.unit) || []), item]);
  const done = new Set();
  for (const item of [...found].reverse()) {
    if (done.has(item.unit)) continue;
    const all = item.unit && whole.get(item.unit);
    let blocks = blocksOf(session, state.doc, item);
    if (all && all.length > 1 && all[0].a === sentencesOf(item.unit, session.lang)[0]?.[0] && all.at(-1).b === sentencesOf(item.unit, session.lang).at(-1)?.[1]) {
      blocks = [item.unit.first, item.unit.last];
      done.add(item.unit);
    }
    if (blocks) removeBlocks(session, tr, ...blocks);
    else removeText(session, tr, tr.mapping.map(item.from, 1), tr.mapping.map(item.to, -1));
  }
  return { tr, said: named(target.unit, found.length) };
}

// Text as paragraphs: in rich text an empty line starts one and a single break
// is a line break; otherwise every line is its own. `attrs`: of each paragraph.
function toSlice(mode, parts, attrs, marks) {
  const list = parts.map((part, i) => paragraph(mode === "rich" ? inline(part, marks) : part ? schema.text(part) : null, attrs(i)));
  return new Slice(Fragment.from(list), 1, 1);
}

const commonMarks = (doc, from, to) => {
  let marks = null;
  doc.nodesBetween(from, to, (node) => {
    if (node.isText) marks = marks ? marks.filter((m) => m.isInSet(node.marks)) : node.marks;
  });
  return marks || [];
};

// The characters of [from, to] as one text, and where each of them stands.
function characters(doc, from, to) {
  let text = "", blocks = 0;
  const at = [];
  const add = (some, pos, marks) => {
    for (let i = 0; i < some.length; i++) at.push({ pos: pos + i, marks });
    text += some;
  };
  doc.nodesBetween(from, to, (node, pos) => {
    if (node.isTextblock && blocks++) {
      text += "\n\n";
      at.push(null, null);
    }
    if (node.isText) add(node.text.slice(Math.max(0, from - pos), to - pos), Math.max(from, pos), node.marks);
    else if (node.isLeaf) add(node.type.spec.leafText(node), pos, node.marks);
  });
  return { text, at };
}

// Words that were there before keep their bold, italic, links and so on.
function keepMarks(tr, old, from, to, lang) {
  const fresh = characters(tr.doc, from, to);
  let i = 0, j = 0;
  for (const { kind, text } of diff(old.text, fresh.text, lang)) {
    if (kind === "same") {
      for (let k = 0; k < text.length; k++) {
        const was = old.at[i + k], is = fresh.at[j + k];
        if (!was || !is) continue;
        tr.removeMark(is.pos, is.pos + 1);
        for (const mark of was.marks) tr.addMark(is.pos, is.pos + 1, mark);
      }
    }
    if (kind !== "ins") i += text.length;
    if (kind !== "del") j += text.length;
  }
}

// Puts other words in place of what was found. With as many paragraphs as
// before each keeps its style; otherwise all take the first one's.
export function replace(session, state, target, text) {
  const found = find(session, state, target);
  if (target.containing && target.which === "all" && found.length > 1) throw new Error("Choose one passage to change.");
  const { from, to } = withMarks(state.doc, session.mode, found[0].from, found.at(-1).to);
  const rich = session.mode === "rich";
  const written = text.split(rich ? /\n{2,}|\u2029/ : /\n|\u2029/);
  const before = parts(state.doc, from, to).map((p) => p.node).filter((node) => node.content.size);
  const first = state.doc.resolve(from).parent.attrs;
  const attrs = (i) => (rich && before.length === written.length ? before[i].attrs : first);
  const tr = state.tr.replace(from, to, toSlice(session.mode, written, attrs, commonMarks(state.doc, from, to)));
  if (rich) keepMarks(tr, characters(state.doc, from, to), from, tr.mapping.map(to), session.lang);
  return { tr, said: named(target.unit, found.length) };
}

export function replaceText(session, state, { find: query, with: text = "", all, target }) {
  let found = search(state.doc, session.mode, query ?? "", false, session.lang);
  if (target) {
    const within = find(session, state, target);
    found = found.filter((r) => within.some((w) => r.from >= w.from && r.to <= w.to));
  }
  if (!found.length) throw new Error(`“${query}” is not in the text.`);
  if (!all) {
    const head = state.selection.from;
    found = [found.findLast((r) => r.from < head) || found[0]];
  }
  const tr = state.tr;
  for (const { from, to } of [...found].reverse()) {
    const old = state.doc.textBetween(from, to);
    // "Cat" becomes "Dog" when "cat" was asked for.
    const capital = /^\p{Lu}/u.test(old) && /^\p{Ll}/u.test(query);
    const word = capital ? text.charAt(0).toLocaleUpperCase(session.lang) + text.slice(1) : text;
    if (word) tr.replaceWith(from, to, schema.text(word, state.doc.resolve(from).marksAcross(state.doc.resolve(to)) || []));
    else removeText(session, tr, from, to);
  }
  return { tr, said: found.length === 1 ? "1 place" : `${found.length} places` };
}

// ------------------------------------------------------------------ format

const WRAP = { b: "**", i: "*", s: "~~" };
const CLASS = { b: "md-bold", i: "md-italic", s: "md-strike" };
const RICH = ["b", "i", "u", "s", "sub", "sup"];
export const markName = (name) =>
  ({ bold: "b", italic: "i", underline: "u", strikethrough: "s", subscript: "sub", superscript: "sup" })[name] || name;
// What stands around the words in Markdown, or undefined.
export const markdownMark = (mark) => WRAP[mark];

// The part of each block that [from, to] covers.
function parts(doc, from, to) {
  const out = [];
  doc.nodesBetween(from, to, (node, pos) => {
    if (!node.isTextblock) return true;
    const a = Math.max(from, pos + 1), b = Math.min(to, pos + node.nodeSize - 1);
    if (a <= b) out.push({ node, pos, from: a, to: b, index: doc.resolve(pos).index(0) });
    return false;
  });
  return out;
}

// The bold, italic or strikethrough marks around [from, to] in one Markdown line.
export function pairAround(entry, mark, from, to) {
  const start = entry.pos + 1;
  return inlinePairs(entry).find((p) => p.cls === CLASS[mark] && from >= start + p.open[0] && to <= start + p.close[1] &&
    from <= start + p.close[0] && to >= start + p.open[1]);
}

// Puts **, * or ~~ around a range of Markdown, or takes them away.
export function markMarkdown(tr, from, to, mark, on) {
  const wrap = WRAP[mark];
  const list = lines(tr.doc);
  for (const part of parts(tr.doc, from, to).reverse()) {
    const entry = list[part.index];
    const start = entry.pos + 1;
    const pair = pairAround(entry, mark, part.from, part.to);
    if (pair) {
      if (on === true) continue;
      tr.delete(start + pair.close[0], start + pair.close[1]);
      tr.delete(start + pair.open[0], start + pair.open[1]);
      continue;
    }
    if (on === false) continue;
    // Marks go inside the block marks and the spaces.
    const text = entry.line.text;
    let a = Math.max(part.from - start, entry.line.prefix), b = part.to - start;
    while (a < b && text[a] === " ") a++;
    while (b > a && text[b - 1] === " ") b--;
    if (a >= b) continue;
    // Pairs of the same kind inside would end the new one too early.
    const inside = inlinePairs(entry).filter((p) => p.cls === CLASS[mark] && p.open[0] >= a && p.close[1] <= b)
      .flatMap((p) => [p.open, p.close]).sort((x, y) => y[0] - x[0]);
    for (const [x, y] of inside) {
      tr.delete(start + x, start + y);
      b -= y - x;
    }
    tr.insertText(wrap, start + b).insertText(wrap, start + a);
  }
}

export function format(session, state, target, mark, on) {
  mark = markName(mark);
  const found = find(session, state, target);
  const tr = state.tr;
  if (session.mode === "text" || (session.mode === "markdown" && !WRAP[mark])) {
    throw new Error("This kind of document cannot be formatted that way.");
  }
  if (session.mode === "rich") {
    const type = schema.marks[mark];
    if (!type || !RICH.includes(mark)) throw new Error("I do not know that format.");
    const set = on ?? !found.every(({ from, to }) => state.doc.rangeHasMark(from, to, type));
    for (const { from, to } of found) set ? tr.addMark(from, to, type.create()) : tr.removeMark(from, to, type);
  } else {
    for (const { from, to } of [...found].reverse()) markMarkdown(tr, from, to, mark, on);
  }
  return { tr, said: named(target.unit, found.length) };
}

// Gives the paragraphs that [from, to] touches a style.
export function setStyleIn(session, tr, from, to, style) {
  if (session.mode === "text") throw new Error("Plain text has no styles.");
  for (const part of parts(tr.doc, from, to).reverse()) {
    if (session.mode === "rich") {
      tr.setNodeMarkup(part.pos, null, { ...part.node.attrs, style });
      continue;
    }
    const text = part.node.textContent;
    const old = /^ {0,3}#{1,6}([ \t]+|$)/.exec(text)?.[0] || "";
    const level = { title: 1, h1: 1, h2: 2, h3: 3, p: 0 }[style];
    if (!text && from !== to) continue;
    const prefix = level ? "#".repeat(level) + " " : "";
    if (prefix !== old) tr.replaceWith(part.pos + 1, part.pos + 1 + old.length, prefix ? schema.text(prefix) : Fragment.empty);
  }
}

export function style(session, state, target, name) {
  const found = find(session, state, target);
  const tr = state.tr;
  for (const { from, to } of [...found].reverse()) setStyleIn(session, tr, from, to, name);
  return { tr, said: named(target.unit, found.length) };
}

// kind: "bullet", "number" or null for normal text.
export function list(session, state, target, kind) {
  const found = find(session, state, target);
  if (session.mode === "text" && kind === "number") throw new Error("Plain text files cannot hold numbered lists.");
  const tr = state.tr;
  const change = session.mode === "rich" ? setList : setListSource;
  // All at once, so that the numbers go on from one found thing to the next.
  change(tr, found[0].from, found.at(-1).to, kind);
  const count = blocks(state.doc, found[0].from, found.at(-1).to);
  return { tr, said: named("paragraph", count) };
}

const blocks = (doc, from, to) => parts(doc, from, to).filter((p) => p.node.content.size).length;

// to: "upper", "lower", "title" or "sentence".
export function recase(session, state, target, to) {
  const found = find(session, state, target);
  return { tr: changeCase(session, state, to, found), said: named(target.unit, found.length) };
}

// ------------------------------------------------------------------ moving

// to: "up", "down", "start", "end", "cursor", {before: target} or {after: target}.
export function move(session, state, target, to) {
  const found = find(session, state, target);
  const { doc } = state;
  const said = named(target.unit, found.length);
  const first = blocksOf(session, doc, found[0]), last = blocksOf(session, doc, found.at(-1));
  if (first && last) return { tr: moveBlocks(session, state, target.unit, first[0], last[1], to), said };
  return { tr: moveText(session, state, target.unit, found, to), said };
}

const nowhere = () => new Error("It cannot be moved further.");

function moveBlocks(session, state, kind, first, last, to) {
  const { doc } = state;
  const all = units(doc, session.mode);
  let at; // the block index to put them in front of
  if (to === "start") at = 0;
  else if (to === "end") at = doc.childCount;
  else if (to === "cursor") at = state.selection.$from.index(0);
  else if (to === "up" || to === "down") {
    let neighbour;
    if (kind === "section") {
      const sections = items(session, state, "section");
      neighbour = to === "up"
        ? sections.findLast((s) => s.blocks[1] < first)?.blocks
        : sections.find((s) => s.blocks[0] > last)?.blocks;
    } else {
      const u = to === "up" ? all.findLast((u) => u.last < first) : all.find((u) => u.first > last);
      neighbour = u && [u.first, u.last];
    }
    if (!neighbour) throw nowhere();
    at = to === "up" ? neighbour[0] : neighbour[1] + 1;
  } else {
    const other = find(session, state, to.before || to.after);
    const u = blocksOf(session, doc, other[0]) || [doc.resolve(other[0].from).index(0), doc.resolve(other.at(-1).to).index(0)];
    at = to.before ? u[0] : (blocksOf(session, doc, other.at(-1))?.[1] ?? u[1]) + 1;
  }
  if (at >= first && at <= last + 1) throw nowhere();
  const moved = [];
  for (let i = first; i <= last; i++) moved.push(doc.child(i));
  const pos = posOfBlock(doc, at);
  const tr = state.tr;
  removeBlocks(session, tr, first, last);
  let place = tr.mapping.map(pos, at < first ? -1 : 1);
  if (session.mode === "markdown") {
    // Keep an empty line on both sides.
    const index = tr.doc.resolve(place).index(0);
    if (index > 0 && tr.doc.child(index - 1).content.size) moved.unshift(paragraph());
    if (index < tr.doc.childCount && tr.doc.child(index).content.size) moved.push(paragraph());
  }
  tr.insert(place, moved);
  const start = place + (moved[0].content.size ? 1 : 3);
  return tr.setSelection(TextSelection.near(tr.doc.resolve(Math.min(start, tr.doc.content.size))));
}

// Sentences and words move as text, with a space on the side where one is needed.
function moveText(session, state, kind, found, to) {
  const { from, to: end } = withMarks(state.doc, session.mode, found[0].from, found.at(-1).to);
  const slice = state.doc.slice(from, end);
  const list = items(session, state, kind === "dictated" || kind === "selection" ? "sentence" : kind);
  let at;
  if (to === "up") at = list.findLast((it) => it.to <= from)?.from;
  else if (to === "down") at = list.find((it) => it.from >= end)?.to;
  else if (to === "start") at = list[0]?.from;
  else if (to === "end") at = list.at(-1)?.to;
  else if (to === "cursor") at = state.selection.from;
  else {
    const other = find(session, state, to.before || to.after);
    at = to.before ? other[0].from : other.at(-1).to;
  }
  if (at === undefined || (at >= from && at <= end)) throw nowhere();
  const tr = state.tr;
  removeText(session, tr, from, end);
  let place = tr.mapping.map(at);
  const space = (pos) => {
    const $pos = tr.doc.resolve(pos);
    const text = leafText($pos.parent);
    return [text[$pos.parentOffset - 1], text[$pos.parentOffset]];
  };
  let [left, right] = space(place);
  if (left && !/\s/.test(left)) tr.insertText(" ", place++);
  const size = tr.doc.content.size;
  tr.replace(place, place, slice);
  const after = place + tr.doc.content.size - size;
  [left, right] = space(after);
  if (right && !/[\s.,;:!?]/.test(right)) tr.insertText(" ", after);
  return tr;
}
