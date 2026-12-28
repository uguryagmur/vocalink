// Text and instructions in one breath. The assistant answers with `parts` of
// what was heard; what is written is the text after the spoken punctuation. The
// two are matched word by word, so that every mark of the written text goes to
// one part only: nothing is punctuated twice.

import { common } from "../core/diff.js";

const WORD = /[\p{L}\p{N}]+/gu;
const OPENERS = "“‘«(\\[{「『（【《〈";
const bare = (s) => s.replace(/\s/g, "");

// Whether the parts are what was sent, in order and without gaps.
export const whole = (parts, heard) => bare(parts.map((p) => p.text ?? p.heard ?? "").join("")) === bare(heard);

// Steps in spoken order: {text, maybe?, heard?} to write, {calls, heard} to
// carry out. Null when the parts cannot be found in the written text.
export function steps(parts, heard, text, lang) {
  if (!whole(parts, heard)) return null;
  const small = (w) => w.toLocaleLowerCase(lang);
  const raw = parts.flatMap((p, part) => ((p.text ?? p.heard).match(WORD) || []).map((w) => ({ word: small(w), part })));
  const written = [...text.matchAll(WORD)].map((m) => ({ word: small(m[0]), from: m.index, to: m.index + m[0].length }));
  const pairs = common(raw.map((w) => w.word), written.map((w) => w.word));
  for (const [i, j] of pairs) written[j].part = raw[i].part;
  // A word the rules changed goes with the one before it, but is never left out.
  let last = pairs.length ? raw[pairs[0][0]].part : 0;
  for (const w of written) {
    if (w.part === undefined) {
      if (parts[last].heard !== undefined) return null;
      w.part = last;
    }
    last = w.part;
  }
  // The words of each part that has some in the written text.
  const spans = [];
  for (const { part, from, to } of written) {
    if (spans.at(-1)?.part === part) spans.at(-1).to = to;
    else spans.push({ part, from, to, start: 0, end: text.length });
  }
  for (let i = 1; i < spans.length; i++) {
    const before = spans[i - 1], after = spans[i];
    const gap = text.slice(before.to, after.from);
    // Marks stay with the words they hang on. Line breaks go to what is written.
    const cut = parts[after.part].heard === undefined
      ? before.to + gap.match(new RegExp(`^[^\\s${OPENERS}]*`))[0].length
      : after.from - gap.match(new RegExp(`[${OPENERS}]*$`))[0].length;
    before.end = after.start = cut;
  }
  const breaks = (s) => (s.match(/[\n\u2029]/g) || []).join("");
  const out = [];
  parts.forEach((p, i) => {
    const span = spans.find((s) => s.part === i);
    if (p.heard !== undefined) {
      // Its words are not written, but a spoken new line beside them is.
      const before = span ? breaks(text.slice(span.start, span.from)) : "";
      const after = span ? breaks(text.slice(span.to, span.end)) : "";
      if (before) out.push({ text: before });
      out.push({ calls: p.calls || [], heard: p.heard });
      if (after) out.push({ text: after });
    } else if (span) {
      const piece = text.slice(span.start, span.end).replace(/^[ \t]+|[ \t]+$/g, "");
      if (piece) out.push({ text: piece, ...(p.maybe?.length ? { maybe: p.maybe, heard: p.text } : {}) });
    }
  });
  // Spoken punctuation alone, with no word to hang on.
  if (!written.length && text.trim() !== "") return null;
  return out;
}
