// The formatting commands for the selection or the word at the cursor, in all
// three kinds of documents. Each returns a transaction for one Undo step, or
// false when the kind of document cannot hold it.

import { TextSelection } from "../../vendor/prosemirror.js";
import { isLink, schema, startsRtl } from "./schema.js";
import { textSlice } from "./convert.js";
import { inlinePairs, lines } from "./markdown.js";
import { allListed, blocksIn, indentRich, indentSource, lineList, setList, setListSource } from "./lists.js";
import { leafText, split, units, words } from "./sentences.js";
import { markMarkdown, markName, markdownMark, pairAround, setStyleIn } from "./targets.js";

// The word around a place. `touching`: also one that only ends or begins there.
export function wordAt($pos, lang, touching = false) {
  const at = $pos.parentOffset;
  const found = words(leafText($pos.parent), lang)
    .find(([a, b]) => (touching ? a <= at && at <= b : a < at && at < b));
  return found && { from: $pos.start() + found[0], to: $pos.start() + found[1] };
}

// The selection, else the word the cursor is in, else nothing.
function chosen(session, state, touching) {
  const { from, to, empty, $from } = state.selection;
  return empty ? wordAt($from, session.lang, touching) : { from, to };
}

// Keeps words selected, without marks that are now around them.
const keep = (tr, from, to) => tr.setSelection(TextSelection.create(tr.doc, tr.mapping.map(from, 1), tr.mapping.map(to, -1)));

// ------------------------------------------------------------------ marks

const has = (state, range, type) => {
  let all = true, any = false;
  state.doc.nodesBetween(range.from, range.to, (node) => {
    if (!node.isText) return;
    any = true;
    all &&= Boolean(type.isInSet(node.marks));
  });
  return any && all;
};

export function toggleMark(session, state, name) {
  const mark = markName(name);
  const { mode } = session;
  const { from, to, empty, $from } = state.selection;
  const range = chosen(session, state);
  const tr = state.tr;
  if (mode === "rich") {
    const type = schema.marks[mark];
    if (!range) {
      // For what is typed next.
      return type.isInSet(state.storedMarks || $from.marks()) ? tr.removeStoredMark(type) : tr.addStoredMark(type.create());
    }
    // As in Word: a partly marked passage becomes marked as a whole.
    return has(state, range, type) ? tr.removeMark(range.from, range.to, type) : tr.addMark(range.from, range.to, type.create());
  }
  const wrap = markdownMark(mark);
  if (mode !== "markdown" || !wrap) return false;
  if (!range) {
    const text = $from.parent.textContent, at = $from.parentOffset;
    const run = (s) => s.length - s.replaceAll(wrap[0], "").length;
    const before = run(text.slice(0, at).match(/[*~]*$/)[0]), after = run(text.slice(at).match(/^[*~]*/)[0]);
    // An empty pair is taken away again. A single * is italic, not half of bold.
    const paired = wrap === "*" ? before % 2 === 1 && after % 2 === 1 : before >= 2 && after >= 2;
    if (paired) return tr.delete(from - wrap.length, from + wrap.length);
    return tr.insertText(wrap + wrap, from).setSelection(TextSelection.create(tr.doc, from + wrap.length));
  }
  const list = lines(state.doc);
  const all = blocksIn(state.doc, range.from, range.to).filter(({ node }) => node.content.size).every(({ pos, node, index }) =>
    pairAround(list[index], mark, Math.max(range.from, pos + 1), Math.min(range.to, pos + node.nodeSize - 1)));
  markMarkdown(tr, range.from, range.to, mark, !all);
  return empty ? tr : keep(tr, range.from, range.to);
}

// Everything about the looks of the letters; links stay.
export function clearFormat(session, state) {
  const range = chosen(session, state);
  const tr = state.tr;
  if (session.mode === "rich") {
    if (!range) return tr.setStoredMarks([]);
    for (const type of Object.values(schema.marks)) if (type !== schema.marks.link) tr.removeMark(range.from, range.to, type);
    return tr;
  }
  if (session.mode !== "markdown") return false;
  if (!range) return tr;
  for (const mark of ["b", "i", "s"]) markMarkdown(tr, tr.mapping.map(range.from, -1), tr.mapping.map(range.to, 1), mark, false);
  return tr;
}

// The sizes of Word's list.
const SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 26, 28, 36, 48, 72];
// How much larger headings are shown, see page.css.
const SCALE = { title: 2.2, h1: 1.7, h2: 1.4, h3: 1.15, p: 1 };

// by: +1 or -1, one size of the list, or (`fine`) one point.
export function growFont(session, state, by, fine = false) {
  if (session.mode !== "rich") return false;
  const step = (pt) => {
    const next = fine ? pt + by : by > 0 ? SIZES.find((s) => s > pt) : SIZES.findLast((s) => s < pt);
    return Math.max(1, Math.min(400, next ?? pt));
  };
  const base = (node) => Math.round(session.settings.size * SCALE[node.attrs.style] * 2) / 2;
  const type = schema.marks.size;
  const range = chosen(session, state);
  const tr = state.tr;
  const apply = (node, marks) => step(type.isInSet(marks)?.attrs.pt ?? base(node));
  if (!range) {
    const { $from } = state.selection;
    const pt = apply($from.parent, state.storedMarks || $from.marks());
    return pt === base($from.parent) ? tr.removeStoredMark(type) : tr.addStoredMark(type.create({ pt }));
  }
  state.doc.nodesBetween(range.from, range.to, (node, pos, parent) => {
    if (!node.isText) return;
    const a = Math.max(pos, range.from), b = Math.min(pos + node.nodeSize, range.to);
    const pt = apply(parent, node.marks);
    if (pt === base(parent)) tr.removeMark(a, b, type);
    else tr.addMark(a, b, type.create({ pt }));
  });
  return tr;
}

// ------------------------------------------------------------------ copying a format

// The looks of the letters at the start of the selection, and of its paragraph.
export function copyFormat(session, state) {
  if (session.mode !== "rich") return false;
  const { from, empty, $from } = state.selection;
  const marks = empty ? state.storedMarks || $from.marks() : state.doc.nodeAt(from)?.marks || [];
  return { marks: marks.filter((m) => m.type !== schema.marks.link), attrs: $from.parent.attrs };
}

export function pasteFormat(session, state, format) {
  if (session.mode !== "rich" || !format) return false;
  const { from, to, empty, $from, $to } = state.selection;
  const range = chosen(session, state);
  const tr = state.tr;
  if (range) {
    for (const type of Object.values(schema.marks)) if (type !== schema.marks.link) tr.removeMark(range.from, range.to, type);
    for (const mark of format.marks) tr.addMark(range.from, range.to, mark);
  } else tr.setStoredMarks(format.marks);
  // The paragraph's looks only when a whole one is meant.
  if (empty ? !range : $from.parentOffset === 0 && to === $to.end()) {
    for (const { node, pos } of blocksIn(state.doc, from, to)) tr.setNodeMarkup(pos, null, { ...node.attrs, ...format.attrs });
  }
  return tr;
}

// A font or size for the selection, or for what is typed next.
function setLook(session, state, type, attrs) {
  if (session.mode !== "rich") return false;
  const { from, to, empty } = state.selection;
  const tr = state.tr;
  if (empty) return attrs ? tr.addStoredMark(type.create(attrs)) : tr.removeStoredMark(type);
  return attrs ? tr.addMark(from, to, type.create(attrs)) : tr.removeMark(from, to, type);
}

export const setFont = (session, state, name) =>
  setLook(session, state, schema.marks.font, name && name !== session.settings.font ? { name } : null);

export const setSize = (session, state, pt) => setLook(session, state, schema.marks.size, pt ? { pt: +pt } : null);

// ------------------------------------------------------------------ paragraphs

export function setStyle(session, state, style) {
  if (session.mode === "text") return false;
  const { from, to } = state.selection;
  const tr = state.tr;
  setStyleIn(session, tr, from, to, style);
  return tr;
}

export function setAlign(session, state, align) {
  if (session.mode !== "rich") return false;
  const { from, to } = state.selection;
  const tr = state.tr;
  for (const { node, pos } of blocksIn(state.doc, from, to)) tr.setNodeMarkup(pos, null, { ...node.attrs, align: align === (startsRtl(node.textContent) ? "right" : "left") ? null : align });
  return tr;
}

export function toggleList(session, state, kind) {
  const { from, to } = state.selection;
  const { mode } = session;
  if (mode === "rich") return setList(state.tr, from, to, allListed(state.doc, from, to, kind) ? null : kind);
  if (mode === "text" && kind === "number") return false;
  const found = blocksIn(state.doc, from, to).filter(({ node }, i, all) => all.length === 1 || node.content.size);
  const all = found.every(({ node }) => lineList(node.textContent) === kind);
  return setListSource(state.tr, from, to, all ? null : kind);
}

export function indent(session, state, by) {
  const { from, to } = state.selection;
  if (session.mode === "rich") return indentRich(state.tr, from, to, by);
  const tr = indentSource(state.tr, from, to, by);
  // Markdown and text can only indent the items of a list.
  return blocksIn(state.doc, from, to).some(({ node }) => lineList(node.textContent)) && tr;
}

export function setLine(session, state, line) {
  if (session.mode !== "rich") return false;
  const { from, to } = state.selection;
  const tr = state.tr;
  for (const { node, pos } of blocksIn(state.doc, from, to)) tr.setNodeMarkup(pos, null, { ...node.attrs, line: line || null });
  return tr;
}

export function insertBreak(session, state, kind) {
  if (kind !== "line" && session.mode !== "rich") return false;
  if (session.mode !== "rich") return state.tr.deleteSelection().split(state.selection.from);
  const node = schema.nodes[kind === "page" ? "page_break" : "hard_break"];
  return state.tr.replaceSelectionWith(node.create(), true);
}

export const pasteText = (state, text) => state.tr.replaceSelection(textSlice(text));

// ------------------------------------------------------------------ links

// What was typed as an address, as one a link may have, or "".
export function address(typed) {
  const url = typed.trim().replace(/ /g, "%20");
  if (isLink(url)) return url;
  // Another scheme ("javascript:", "file:") is refused.
  if (/^[a-z][a-z0-9+.-]*:(?!\d)/i.test(url)) return "";
  if (/^[^\s@/]+@[^\s@/]+\.\p{L}{2,}$/u.test(url)) return "mailto:" + url;
  return /^[^\s/]+\.\p{L}{2,}([/?#:].*)?$/u.test(url) ? "https://" + url : "";
}

// The link of rich text at or beside the cursor, over all its differently formatted words.
function richLink($pos) {
  const runs = [];
  let at = $pos.start();
  $pos.parent.forEach((node) => {
    const href = schema.marks.link.isInSet(node.marks)?.attrs.href;
    const last = runs.at(-1);
    if (href && last?.href === href && last.to === at) last.to += node.nodeSize;
    else if (href) runs.push({ href, from: at, to: at + node.nodeSize });
    at += node.nodeSize;
  });
  return runs.find((r) => r.from <= $pos.pos && $pos.pos <= r.to);
}

const TARGET = /^\]\(\s*(?:<([^<>]*)>|((?:[^\s()]|\([^\s()]*\))*))/;

// The link of a Markdown line that holds [from, to].
function sourceLink(state) {
  const { from, to, $from } = state.selection;
  const entry = lines(state.doc)[$from.index(0)];
  const start = entry.pos + 1;
  for (const pair of inlinePairs(entry)) {
    if (pair.cls !== "md-link" || from < start + pair.open[0] || to > start + pair.close[1]) continue;
    const text = entry.line.text;
    const close = text.slice(...pair.close);
    const found = close === ">" ? text.slice(pair.open[1], pair.close[0]) : TARGET.exec(close)?.slice(1).find(Boolean);
    return {
      href: found || "", from: start + pair.open[0], to: start + pair.close[1],
      words: [start + pair.open[1], start + pair.close[0]], angle: close === ">",
    };
  }
}

export function linkAt(session, state) {
  if (!session || session.mode === "text") return "";
  if (session.mode === "markdown") return sourceLink(state)?.href || "";
  const { from, to, $from } = state.selection;
  const link = richLink($from);
  return link && to <= link.to && from >= link.from ? link.href : "";
}

// url: null takes the link away.
export function setLink(session, state, url) {
  if (session.mode === "text" || (url !== null && !isLink(url))) return false;
  const { from, to, empty, $from, $to } = state.selection;
  const tr = state.tr;
  const shown = url?.replace(/^mailto:/i, "");
  if (session.mode === "markdown") {
    if (!$from.sameParent($to)) return false;
    const old = sourceLink(state);
    const target = url?.replace(/\(/g, "%28").replace(/\)/g, "%29");
    if (old) {
      const inner = state.doc.textBetween(...old.words);
      if (url === null) return tr.insertText(old.angle ? inner.replace(/^mailto:/i, "") : inner, old.from, old.to);
      return tr.insertText(old.angle ? `<${url}>` : `[${inner}](${target})`, old.from, old.to);
    }
    if (url === null) return tr;
    return tr.insertText(`[${empty ? shown : state.doc.textBetween(from, to)}](${target})`, from, to);
  }
  const type = schema.marks.link;
  const old = richLink($from);
  const range = empty ? old : { from, to };
  if (!range) {
    if (url === null) return tr;
    return tr.replaceSelectionWith(schema.text(shown, [type.create({ href: url }), ...$from.marks()]), false).removeStoredMark(type);
  }
  tr.removeMark(range.from, range.to, type);
  return url === null ? tr : tr.addMark(range.from, range.to, type.create({ href: url }));
}

// ------------------------------------------------------------------ case

const ADDRESS = /(?:https?:\/\/|www\.)\S+|\S+@\S+\.\S+/g;

// The next case after the one the words have, as Shift+F3 does in Word.
function nextCase(text, lang) {
  if (text === text.toLocaleLowerCase(lang)) return "title";
  return text === text.toLocaleUpperCase(lang) ? "lower" : "upper";
}

// Which characters of a paragraph are capitals.
function capitals(u, lang, to) {
  if (to === "upper" || to === "lower") return () => to === "upper";
  // A sentence that was typed without its capital counts too.
  const sentences = () => split(u.text.replace(/(?<=[.!?…]["”’)]?\s+)\p{Ll}/gu, (c) => c.toLocaleUpperCase(lang)), lang);
  const starts = new Set((to === "title" ? words(u.text, lang) : sentences()).map(([a, b]) =>
    a + u.text.slice(a, b).search(/[\p{L}\p{N}]|$/u)));
  // English writes "I" large wherever it stands.
  if (to === "sentence" && lang === "en") for (const [a, b] of words(u.text, lang)) if (/^i(['’]|$)/i.test(u.text.slice(a, b))) starts.add(a);
  return (i) => starts.has(i);
}

// to: "upper", "lower", "title", "sentence" or, without, the next one.
export function changeCase(session, state, to, ranges) {
  if (!ranges) {
    const range = chosen(session, state, true);
    ranges = range ? [range] : [];
  }
  const { lang, mode } = session;
  // The words as they are shown: never the address of a Markdown link.
  const found = [];
  for (const u of units(state.doc, mode)) {
    for (const range of ranges) {
      for (const piece of u.pieces) {
        const from = Math.max(range.from, piece.pos), end = Math.min(range.to, piece.pos + piece.length);
        if (from < end) found.push({ u, from, to: end, at: piece.at + from - piece.pos });
      }
    }
  }
  if (!found.length) return state.tr;
  to ||= nextCase(found.map((f) => f.u.text.slice(f.at, f.at + f.to - f.from)).join(" "), lang);
  const changes = [];
  for (const { u, from, to: end, at } of found) {
    const capital = capitals(u, lang, to);
    const skip = [...u.text.matchAll(ADDRESS)].map((m) => [m.index, m.index + m[0].length]);
    state.doc.nodesBetween(from, end, (node, pos) => {
      if (!node.isText) return;
      const a = Math.max(pos, from), b = Math.min(pos + node.nodeSize, end);
      const old = node.text.slice(a - pos, b - pos);
      let text = "", i = at + a - from;
      for (const c of old) {
        const same = skip.some(([x, y]) => x <= i && i < y);
        text += same ? c : capital(i) ? c.toLocaleUpperCase(lang) : c.toLocaleLowerCase(lang);
        i += c.length;
      }
      if (text !== old) changes.push({ from: a, to: b, node: schema.text(text, node.marks) });
    });
  }
  const tr = state.tr;
  for (const change of changes.sort((a, b) => b.from - a.from)) tr.replaceWith(change.from, change.to, change.node);
  const { from, to: end } = state.selection;
  return tr.setSelection(TextSelection.create(tr.doc, tr.mapping.map(from, -1), tr.mapping.map(end, 1)));
}

// ------------------------------------------------------------------ what applies here

// What the toolbar shows as pressed, and what this kind of document can hold.
export function active(session, state) {
  const { $from, from, to, empty } = state.selection;
  const rich = session?.mode === "rich";
  const markdown = session?.mode === "markdown";
  const both = rich || markdown;
  const out = {
    style: "p", align: "left", font: session?.settings.font, size: session?.settings.size,
    b: false, i: false, u: false, s: false, sub: false, sup: false, list: "", line: 0, indent: 0, link: linkAt(session, state),
    can: {
      b: both, i: both, u: rich, s: both, sub: rich, sup: rich, style: both, align: rich, font: rich, size: rich,
      list: Boolean(session), line: rich, link: both, indent: Boolean(session),
    },
  };
  if (rich) {
    const { attrs } = $from.parent;
    Object.assign(out, { style: attrs.style, align: attrs.align || (startsRtl($from.parent.textContent) ? "right" : "left"), list: attrs.list || "", line: attrs.line || 0, indent: attrs.list ? attrs.level : attrs.indent });
    const marks = empty ? state.storedMarks || $from.marks() : state.doc.resolve(from).marksAcross(state.doc.resolve(to)) || [];
    for (const mark of marks) {
      if (mark.type.name === "font") out.font = mark.attrs.name;
      else if (mark.type.name === "size") out.size = mark.attrs.pt;
      else if (mark.type.name !== "link") out[mark.type.name] = true;
    }
  } else if (session) {
    out.list = lineList($from.parent.textContent) || "";
    if (!markdown) return out;
    const entry = lines(state.doc)[$from.index(0)];
    if (entry.kind === "heading") out.style = "h" + Math.min(3, entry.line.level);
    out.indent = out.list ? entry.line.level : 0;
    const end = Math.min(to, $from.end());
    for (const mark of ["b", "i", "s"]) out[mark] = Boolean(pairAround(entry, mark, from, end));
  }
  return out;
}
