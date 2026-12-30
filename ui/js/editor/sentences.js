// The words of a document as they are shown: paragraphs, their sentences, and
// where each character stands. Targets, reading aloud and finding all use it.

import { inlinePairs, lines, shownRanges } from "./markdown.js";

// A word, for counting.
export const WORDS = /[\p{L}\p{N}]+(['’][\p{L}]+)*/gu;

// A paragraph: its shown text and `pieces`, which place that text in the
// document. from/to are the positions of its first and after its last node;
// first/last the indexes of those nodes.
function unit(mode, entries, style) {
  let text = "";
  const pieces = [];
  for (const entry of entries) {
    const start = entry.pos + 1;
    const ranges = mode === "markdown" ? shownRanges(entry) : [[0, entry.node.content.size]];
    if (!ranges.length) continue;
    if (text) text += " ";
    let previous = null;
    for (const [a, b] of ranges) {
      // A pipe between two cells of a table is a pause.
      if (entry.table && previous !== null && entry.line.text.slice(previous, a).includes("|")) text += " ";
      const shown = mode === "markdown" ? entry.line.text.slice(a, b) : leafText(entry.node);
      pieces.push({ at: text.length, pos: start + a, length: b - a });
      text += shown;
      previous = b;
    }
  }
  const head = entries[0], tail = entries.at(-1);
  return {
    text, pieces, style, entries, first: head.index, last: tail.index,
    from: head.pos, to: tail.pos + tail.node.nodeSize,
  };
}

// Line and page breaks count one character, like they do in the document.
export const leafText = (node) => node.textBetween(0, node.content.size, undefined, (leaf) => leaf.type.spec.leafText(leaf));

const made = new WeakMap();

// All paragraphs that have words. In Markdown, lines that run on are one.
export function units(doc, mode) {
  let list = made.get(doc);
  if (list) return list;
  list = [];
  if (mode === "markdown") {
    let group = [], style = "p";
    const close = () => {
      if (group.length) list.push(unit(mode, group, style));
      group = [];
      style = "p";
    };
    lines(doc).forEach((entry, index) => {
      entry.index = index;
      const { kind, line } = entry;
      if (["blank", "fence", "fence-end", "separator", "rule"].includes(kind)) return close();
      // A plain line runs on from the one before it; so does quoted text.
      const runsOn = group.length && ((kind === "p" && ["p", "bullet", "number", "task"].includes(group.at(-1).kind) && line.quote <= group.at(-1).line.quote) ||
        (kind === "code" && group.at(-1).kind === "code"));
      if (!runsOn) close();
      group.push(entry);
      if (kind === "heading") {
        style = "h" + Math.min(3, line.level);
        close();
      }
    });
    close();
  } else {
    let pos = 0;
    for (let index = 0; index < doc.childCount; index++) {
      const node = doc.child(index);
      if (node.content.size) list.push(unit(mode, [{ node, pos, index }], node.attrs.style));
      pos += node.nodeSize;
    }
  }
  list = list.filter((u) => u.text.trim());
  made.set(doc, list);
  return list;
}

// Where the character at this offset starts in the document.
export function posOf(u, offset) {
  const piece = findLast(u.pieces, (p) => p.at <= offset);
  if (!piece) return u.pieces[0].pos;
  return piece.pos + Math.min(offset - piece.at, piece.length);
}

// Where a range ends: after its last character, not at the start of the next.
export function endOf(u, offset) {
  const piece = findLast(u.pieces, (p) => p.at < offset);
  return piece ? piece.pos + Math.min(offset - piece.at, piece.length) : u.pieces[0].pos;
}

function findLast(list, test) {
  let low = 0, high = list.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (test(list[mid])) low = mid + 1;
    else high = mid;
  }
  return list[low - 1];
}

export const range = (u, from, to) => ({ from: posOf(u, from), to: endOf(u, to) });

// Words after whose period a sentence goes on, by language.
const ABBREVIATIONS = {
  en: "Mr Mrs Ms Dr Prof St Mt Rev Gen Col Lt Sgt Capt Sr Jr vs etc e.g i.e approx No Fig Vol pp ca",
  de: "z.B d.h u.a o.ä bzw ca Dr Prof Hr Fr Nr St vgl ggf evtl inkl Str S Abb usw",
  tr: "Dr Prof Doç Av Sn vb vs örn yy Cad Sok Mah No",
  fr: "M Mme Mlle Dr Pr St Ste p.ex cf env",
  es: "Sr Sra Srta Dr Dra Ud Uds p.ej pág núm",
  it: "Sig Sigg Dr Prof Dott pag ecc es",
  pt: "Sr Sra Dr Dra Prof p.ex pág",
  nl: "dhr mevr mw dr prof bijv o.a d.w.z nl ca",
};
const tables = new Map();
function abbreviations(lang) {
  let set = tables.get(lang);
  if (!set) {
    set = new Set((ABBREVIATIONS[lang] || ABBREVIATIONS.en).split(" "));
    tables.set(lang, set);
  }
  return set;
}

// Whether the segmenter cut after a period that does not end the sentence.
function goesOn(before, after, lang) {
  if (/^\s*\p{Ll}/u.test(after)) return true;
  const word = /(?:^|[\s("“„'‘«])([\p{L}.]+)\.\s*$/u.exec(before)?.[1];
  if (!word) return false;
  // Initials ("J. K."), but not the word "I".
  return abbreviations(lang).has(word) || (/^\p{Lu}$/u.test(word) && !(lang === "en" && word === "I"));
}

// Whether the period at the end of a text belongs to its last word.
export const abbreviated = (text, lang) => /\p{L}\.\p{L}\.$/u.test(text.trim()) || goesOn(text, " X", lang);

const segmenters = new Map();
function segmenter(lang, granularity) {
  const key = lang + granularity;
  if (!segmenters.has(key)) segmenters.set(key, new Intl.Segmenter(lang, { granularity }));
  return segmenters.get(key);
}

// [from, to] offsets of the sentences of a text, without the space around them.
export function split(text, lang) {
  const parts = [];
  // Line breaks do not end a sentence; an ellipsis, which the segmenter does
  // not know, may.
  for (const { index, segment } of segmenter(lang, "sentence").segment(text.replace(/[\n\f\r]/g, " ").replace(/…/g, "."))) {
    const last = parts.at(-1);
    if (last && goesOn(text.slice(last[0], last[1]), segment, lang)) last[1] = index + segment.length;
    else parts.push([index, index + segment.length]);
  }
  return parts.filter(([a, b]) => /[\p{L}\p{N}]/u.test(text.slice(a, b))).map(([a, b]) => {
    const part = text.slice(a, b);
    return [a + part.length - part.trimStart().length, a + part.trimEnd().length];
  });
}

export const words = (text, lang) =>
  [...segmenter(lang, "word").segment(text)].filter((w) => w.isWordLike).map((w) => [w.index, w.index + w.segment.length]);

const cut = new WeakMap();
export function sentencesOf(u, lang) {
  let found = cut.get(u);
  if (found?.lang !== lang) {
    found = { lang, list: split(u.text, lang) };
    cut.set(u, found);
  }
  return found.list;
}

// Marks that pair up inside [from, to) go along with it: "**Bold.**" is one sentence.
export function withMarks(doc, mode, from, to) {
  if (mode !== "markdown") return { from, to };
  const list = lines(doc);
  for (const [pos, end] of [[from, 1], [to, -1]]) {
    const entry = list[doc.resolve(pos).index(0)];
    if (!entry) continue;
    const start = entry.pos + 1;
    // Innermost first, so that nested marks are all taken.
    for (const pair of [...inlinePairs(entry)].sort((a, b) => a.open[1] - a.open[0] - (b.open[1] - b.open[0]) || b.open[0] - a.open[0])) {
      const [a, b] = pair.open, [c, d] = pair.close;
      if (end === 1 && from === start + b && to >= start + c) from = start + a;
      if (end === -1 && to === start + c && from <= start + b) to = start + d;
    }
  }
  return { from, to };
}

// What to read aloud: a list of sentences and the part of it to start with.
export function toRead(state, mode, lang, scope, placed) {
  const list = units(state.doc, mode);
  const { from, to, head } = state.selection;
  const all = (some) => some.flatMap((u) => sentencesOf(u, lang).map(([a, b]) => range(u, a, b)));
  const whole = (some) => ({ list: some, from: 0, to: some.length });
  if (scope === "selection") {
    if (from === to) return whole([]);
    return whole(all(list.filter((u) => u.from < to && u.to > from))
      .filter((r) => r.to > from && r.from < to)
      .map((r) => ({ from: Math.max(r.from, from), to: Math.min(r.to, to) })));
  }
  const cursor = placed ? head : 0;
  let at = list.findIndex((u) => u.to > cursor);
  if (at < 0) at = list.length - 1;
  if (at < 0) return whole([]);
  if (scope === "paragraph") return whole(all([list[at]]));
  if (scope === "chapter") {
    let start = at, end = at + 1;
    while (start > 0 && list[start].style !== "h1") start--;
    while (end < list.length && list[end].style !== "h1") end++;
    return whole(all(list.slice(start, end)));
  }
  // "sentence" and "here" start at the sentence under the cursor. The list holds
  // the whole document, so that "previous sentence" can go back.
  const earlier = all(list.slice(0, at));
  const here = all([list[at]]);
  const found = here.findIndex((r) => cursor <= r.to);
  const start = earlier.length + (found < 0 ? here.length - 1 : found);
  const every = [...earlier, ...here, ...all(list.slice(at + 1))];
  return { list: every, from: start, to: scope === "sentence" ? start + 1 : every.length };
}

// The sentences that touch a place.
export const everySentence = (doc, mode, lang, from, to) => units(doc, mode)
  .filter((u) => u.from <= to && u.to >= from)
  .flatMap((u) => sentencesOf(u, lang).map(([a, b]) => range(u, a, b)))
  .filter((r) => r.from <= to && r.to >= from);

// The same letters, whatever the case, quotes or dashes.
export function plain(text, matchCase = false, lang = "en") {
  const folded = text.replace(/[“”„«»]/g, '"').replace(/[‘’‚‹›]/g, "'").replace(/[–—]/g, "-").replace(/[\u00a0\n\f]/g, " ");
  if (matchCase) return folded;
  // Character by character, so that offsets stay where they were ("İ" grows otherwise).
  return folded.replace(/[^a-z]/g, (c) => {
    // As the language has it: Turkish has two letters i.
    const low = c.toLocaleLowerCase(lang);
    return low.length === c.length ? low : c === "İ" ? "i" : c;
  });
}

// Whether a letter or number goes on at `at`: then the word is not whole.
const inWord = (text, at) => /[\p{L}\p{N}\p{M}]$/u.test(text.slice(Math.max(0, at - 2), at)) && /^[\p{L}\p{N}\p{M}]/u.test(text.slice(at, at + 2));

// `whole`: "art" is not found in "party".
export function search(doc, mode, query, matchCase, lang, whole = false) {
  const needle = plain(query, matchCase, lang);
  const found = [];
  if (!needle) return found;
  for (const u of units(doc, mode)) {
    const hay = plain(u.text, matchCase, lang);
    for (let at = hay.indexOf(needle); at >= 0; at = hay.indexOf(needle, at + needle.length)) {
      if (whole && (inWord(hay, at) || inWord(hay, at + needle.length))) continue;
      found.push(range(u, at, at + needle.length));
    }
  }
  return found;
}
