// A name the speech model got wrong and the user put right is offered for the
// document's names, which help it next time. Once, quietly, never unasked.

const RECENT = 5 * 60_000, PAUSE = 1500;
const CAPITAL = /(?<![\p{L}\p{N}])\p{Lu}[\p{L}'’-]{2,}/gu;

// How many single letters have to change to make one word the other.
function distance(a, b) {
  let row = Array.from({ length: b.length + 1 }, (_, i) => i);
  for (let i = 1; i <= a.length; i++) {
    const next = [i];
    for (let j = 1; j <= b.length; j++) next[j] = Math.min(row[j] + 1, next[j - 1] + 1, row[j - 1] + (a[i - 1] !== b[j - 1]));
    row = next;
  }
  return row[b.length];
}

// "Heidi" and "Haydee": the same sounds apart from the vowels, or nearly the same letters.
function similar(a, b) {
  [a, b] = [a.toLowerCase(), b.toLowerCase()];
  const bones = (w) => w[0] + w.slice(1).replace(/[aeiouyhäöüıéèê'’-]/g, "").replace(/(.)\1+/g, "$1");
  return a !== b && a[0] === b[0] && (bones(a) === bones(b) || distance(a, b) <= (a.length > 4 ? 2 : 1));
}

export function learnNames(app) {
  // docId -> {base: counts, watched: name -> time, offered: names}
  const docs = new Map();
  let timer = null;

  const textOf = (id) => app.editor.blocks(id).map((b) => b.runs.map((r) => r.text).join("")).join("\n");

  // name -> {n, inside: seen elsewhere than at the start of a sentence}
  function capitals(text) {
    const found = new Map();
    for (const m of text.matchAll(CAPITAL)) {
      const entry = found.get(m[0]) || { n: 0, inside: false };
      entry.n++;
      entry.inside ||= /[\p{L}\p{N},;:] *$/u.test(text.slice(Math.max(0, m.index - 3), m.index));
      found.set(m[0], entry);
    }
    return found;
  }

  const namesOf = (id) => app.docs.tabs.find((d) => d.id === id)?.settings?.names || "";
  const listed = (id) => namesOf(id).split(",").map((n) => n.trim());

  function offer(id, name, doc) {
    doc.offered.add(name);
    app.message(`Remember „${name}“ for this document?`, {
      kind: "info",
      actions: [{
        label: "Remember",
        run: () => {
          if (app.docs.current?.id !== id) return void app.message("Show that document first.", { kind: "error" });
          if (!listed(id).includes(name)) app.docs.change({ names: [namesOf(id).trim().replace(/,$/, ""), name].filter(Boolean).join(", ") });
        },
      }],
    });
  }

  function check(id) {
    const doc = docs.get(id);
    if (!doc || app.docs.current?.id !== id) return;
    const text = textOf(id);
    const now = capitals(text);
    const count = (map, name) => map.get(name)?.n || 0;
    for (const [name, { time, inside }] of doc.watched) {
      if (Date.now() - time > RECENT) doc.watched.delete(name);
      else if (count(now, name) < count(doc.base, name)) {
        const right = [...now.keys()].find((w) => count(now, w) > count(doc.base, w) && similar(name, w) &&
          // Not a word that is also written small, and a name rather than how a sentence starts.
          (inside || now.get(w).inside) && !new RegExp(`(?<!\\p{L})(${w.toLowerCase()}|${name.toLowerCase()})(?!\\p{L})`, "u").test(text));
        if (!right) continue;
        doc.watched.delete(name);
        doc.base = now;
        if (!doc.offered.has(right) && !listed(id).includes(right)) offer(id, right, doc);
      }
    }
  }

  app.on("changed", (id) => {
    if (!docs.has(id)) return;
    clearTimeout(timer);
    // Not while a word is still being typed.
    timer = setTimeout(() => check(id), PAUSE);
  });

  // Dictated words were just written into the shown document `id`.
  return function wrote(id, words) {
    const doc = docs.get(id) || { base: new Map(), watched: new Map(), offered: new Set() };
    docs.set(id, doc);
    const now = capitals(textOf(id));
    for (const name of capitals(words).keys()) doc.watched.set(name, { time: Date.now(), inside: Boolean(now.get(name)?.inside) });
    doc.base = now;
  };
}
