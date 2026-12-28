// Decides cheaply whether a passage could be an instruction, so that ordinary
// dictation is not slowed by the model, and knows the plainest instructions
// without one. A language is added by a file in phrases/ and a line here.

import * as de from "./phrases/de.js";
import * as en from "./phrases/en.js";
import * as es from "./phrases/es.js";
import * as fr from "./phrases/fr.js";
import * as tr from "./phrases/tr.js";

const PHRASES = { de, en, es, fr, tr };

// Nobody gives a longer instruction.
const LONG = 25;

const words = (lang, heard) => heard.toLocaleLowerCase(lang).split(/\s+/)
  .map((w) => w.replace(/^\p{P}+|\p{P}+$/gu, "")).filter(Boolean);

// In a language without a phrase file every short passage is asked about.
export function could(lang, heard) {
  const said = words(lang, heard);
  if (!said.length || said.length > LONG) return false;
  const stems = PHRASES[lang]?.stems;
  const joined = " " + said.join(" ");
  return !stems || stems.some((stem) => joined.includes(" " + stem));
}

// The calls of an instruction that is unmistakable, or null. The passage must be
// nothing but the instruction; quotation marks and questions are story.
export function fixed(lang, heard, that) {
  const phrases = PHRASES[lang];
  if (!phrases?.fixed || /["“”„«»?]/.test(heard)) return null;
  const said = words(lang, heard).join(" ").replace(phrases.filler, "");
  for (const [pattern, calls] of phrases.fixed) {
    const match = pattern.exec(said);
    if (match) return calls(match, that);
  }
  return null;
}

// "VocalInk, …" as speech models write it: then the rest is an instruction.
const WAKE = /^[^\p{L}]*(?:vo[ck]al[\s-]*(?:ink|inc|inq|link|ling|ing)|focal[\s-]*ink)(?!\p{L})[\s,.:;!?—-]*/iu;

export function wake(heard) {
  const match = WAKE.exec(heard);
  return match ? heard.slice(match[0].length) : null;
}
