// Decides cheaply whether a passage could be an instruction, so that ordinary
// dictation is not slowed by the model, and knows the plainest instructions
// without one. A language is added by a file in phrases/ and a line here.

import { split } from "../editor/sentences.js";
import * as de from "./phrases/de.js";
import * as en from "./phrases/en.js";
import * as es from "./phrases/es.js";
import * as fr from "./phrases/fr.js";
import * as tr from "./phrases/tr.js";

const PHRASES = { de, en, es, fr, tr };

// Starts of words for what the assistant finds in its second step (the functions
// and settings that are not among its tools): printing, looks, the program.
const MORE = {
  en: "quit|exit|print|export|allow|enable|disable|hide|zoom|theme|set|insert|indent|focus|pause|setting|shortcut|renam|landscape|portrait|version|slow|use|online|internet|proofread|suggest|accept|reject|rule|copy|measur|edit|next|previous",
  tr: "tema|odak|yazdır|çık|internet|büyüt|küçült|gizle|göster|ayar|sürüm|yavaş|hızlı|izin|kenar|tarih|girinti|öner|düzelt|kabul|reddet|kural|ölç",
  de: "schalt|zeig|druck|exportier|version|seite|design|einstellung|beend|größer|kleiner|langsam|schneller|internet|datum|fokus|benenn|vorschl|schlag|akzeptier|annehm|lehn|regel|kopier|miss",
};
const stemsOf = (lang) => PHRASES[lang]?.stems && [...PHRASES[lang].stems, ...(MORE[lang]?.split("|") || [])];

// Nobody gives a longer instruction.
const LONG = 25;

const words = (lang, heard) => heard.toLocaleLowerCase(lang).split(/\s+/)
  .map((w) => w.replace(/^\p{P}+|\p{P}+$/gu, "")).filter(Boolean);

// In a language without a phrase file every short sentence is asked about.
export function could(lang, heard) {
  const said = words(lang, heard);
  if (!said.length || said.length > LONG) return false;
  const stems = stemsOf(lang);
  const joined = " " + said.join(" ");
  return !stems || stems.some((stem) => joined.includes(" " + stem));
}

// Whether the model is asked about a passage: when one of its sentences could be
// an instruction, however long the whole of it is.
export function worthAsking(lang, heard) {
  return heard.split(/[\n\u2029]/).some((line) => split(line, lang).some(([from, to]) => {
    const one = line.slice(from, to);
    return wake(one) !== null || could(lang, one);
  }));
}

export const single = (lang, heard) => heard.trim().split(/[\n\u2029]+/).flatMap((line) => split(line, lang)).length <= 1;

// "use", "keep", "again" or "yes": an answer to what the page offers.
export function answer(lang, heard) {
  const said = words(lang, heard).join(" ");
  return Object.entries(PHRASES[lang]?.answers || {}).find(([, pattern]) => pattern.test(said))?.[0] || null;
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
