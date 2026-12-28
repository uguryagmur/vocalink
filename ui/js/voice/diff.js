// What changed between two texts, word by word; long passages sentence by
// sentence, which is quicker and easier to read.

import { split } from "../editor/sentences.js";

// Above this many word pairs the words are not compared one by one.
const MUCH = 400_000;

const words = (text) => text.match(/\s+|[\p{L}\p{N}]+(?:['’][\p{L}\p{N}]+)*|[^]/gu) || [];

// Sentences with what follows them, so that joined together they are the text.
function sentences(text, lang) {
  const starts = split(text, lang).map(([from]) => from).slice(1);
  return [0, ...starts].map((from, i) => text.slice(from, starts[i])).filter(Boolean);
}

// The longest common subsequence of two lists: the pairs [i, j] that are equal.
export function common(a, b) {
  const width = b.length + 1;
  const length = new Uint32Array((a.length + 1) * width);
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      length[i * width + j] = a[i] === b[j] ? length[(i + 1) * width + j + 1] + 1
        : Math.max(length[(i + 1) * width + j], length[i * width + j + 1]);
    }
  }
  const pairs = [];
  for (let i = 0, j = 0; i < a.length && j < b.length;) {
    if (a[i] === b[j]) pairs.push([i++, j++]);
    else if (length[(i + 1) * width + j] >= length[i * width + j + 1]) i++;
    else j++;
  }
  return pairs;
}

// [{kind: "same" | "del" | "ins", text}]: without "ins" it is the old text,
// without "del" the new one.
export function diff(old, fresh, lang = "en") {
  let a = words(old), b = words(fresh), trim = (s) => s;
  if (a.length * b.length > MUCH) {
    [a, b] = [sentences(old, lang), sentences(fresh, lang)];
    trim = (s) => s.trimEnd();
  }
  const out = [];
  const add = (kind, text) => {
    if (!text) return;
    if (out.at(-1)?.kind === kind) out.at(-1).text += text;
    else out.push({ kind, text });
  };
  let i = 0, j = 0, gone = "", came = "";
  const settle = () => {
    add("del", gone);
    add("ins", came);
    gone = came = "";
  };
  const pairs = common(a.map(trim), b.map(trim));
  const kept = new Set(pairs.map(([x]) => x));
  for (const [x, y] of [...pairs, [a.length, b.length]]) {
    gone += a.slice(i, x).join("");
    came += b.slice(j, y).join("");
    [i, j] = [x + 1, y + 1];
    if (x === a.length) break;
    // A lone space between two changes belongs to them: easier to read.
    if ((gone || came) && a[x] === b[y] && !a[x].trim() && !kept.has(x + 1)) {
      gone += a[x];
      came += b[y];
      continue;
    }
    settle();
    if (a[x] === b[y]) add("same", a[x]);
    else {
      add("same", trim(b[y]));
      // The same sentence with another space after it.
      add("del", a[x].slice(trim(a[x]).length));
      add("ins", b[y].slice(trim(b[y]).length));
    }
  }
  settle();
  return out;
}
