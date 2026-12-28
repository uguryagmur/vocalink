// The user's own voice commands: "when I say … write …". An exact phrase, as a
// passage or a sentence of its own, is replaced without any model.

import { split } from "../editor/sentences.js";

const plain = (s, lang) => s.toLocaleLowerCase(lang).replace(/^[\p{P}\s]+|[\p{P}\s]+$/gu, "").replace(/\s+/g, " ");

// Written text with each phrase replaced, or null when none was said. `mode`: of
// the document; an empty line in what is written starts a paragraph.
export function expand(list, lang, text, mode) {
  if (!list?.length) return null;
  const known = new Map(list.map((p) => [plain(p.say, lang), mode === "text" ? p.write : p.write.replace(/\n[ \t]*\n\s*/g, "\u2029")]));
  known.delete("");
  const all = known.get(plain(text, lang));
  if (all !== undefined) return all;
  let found = false;
  const out = text.split(/([\n\u2029])/).map((line) => {
    let done = "", at = 0;
    for (const [from, to] of split(line, lang)) {
      const write = known.get(plain(line.slice(from, to), lang));
      if (write === undefined) continue;
      done += line.slice(at, from) + write;
      at = to;
      found = true;
    }
    return done + line.slice(at);
  }).join("");
  return found ? out : null;
}
