// Looks and habits. The server keeps them, so that a start on another port, which
// to the browser is another page, finds them; the browser's copy is what is read.
// The keys of the old page stay readable.

import { api, onRenewed } from "./api.js";

const PREFIX = "vocalink.";
const own = () => Object.keys(localStorage).filter((k) => k.startsWith(PREFIX));

// What the server has not confirmed yet, kept through a reload: only of these the
// browser's copy is newer than the server's.
const UNSENT = "vocalink-unsent";
const unsent = new Set();
try {
  for (const key of JSON.parse(localStorage.getItem(UNSENT) || "[]")) unsent.add(key);
} catch { /* damaged: the server's are taken */ }
const note = () => localStorage.setItem(UNSENT, JSON.stringify([...unsent]));

// One request after the other, each with all that is new, so that the last word
// wins. What fails is sent with the next change, or at the next start.
let sending = Promise.resolve();
function send(...keys) {
  keys.forEach((key) => unsent.add(key));
  note();
  sending = sending.then(async () => {
    if (!unsent.size) return;
    const part = Object.fromEntries([...unsent].map((key) => [key, localStorage.getItem(PREFIX + key)]));
    await api("/api/prefs", { method: "PATCH", json: part, keepalive: true });
    for (const [key, value] of Object.entries(part)) if (localStorage.getItem(PREFIX + key) === value) unsent.delete(key);
    note();
  }).catch(() => {});
}

// Nothing is read before this: whoever imports this module waits for it.
try {
  const { prefs: kept } = await api("/api/prefs");
  const old = (key) => !unsent.has(key);
  if (kept) {
    for (const key of own()) if (old(key.slice(PREFIX.length))) localStorage.removeItem(key);
    for (const [key, value] of Object.entries(kept)) if (old(key)) localStorage.setItem(PREFIX + key, value);
  }
  // The first start: what the browser already holds is taken over.
  const mine = kept ? [...unsent] : own().map((k) => k.slice(PREFIX.length));
  if (mine.length) send(...mine);
} catch (e) {
  console.warn(`settings of the page: ${e.message}`);
}

// What the server refused while it did not know this page.
onRenewed(() => unsent.size && send());

export const prefs = {
  get: (key) => localStorage.getItem(PREFIX + key) ?? undefined,
  set(key, value) {
    const text = value === null || value === undefined ? null : String(value);
    if (text === null) localStorage.removeItem(PREFIX + key);
    else localStorage.setItem(PREFIX + key, text);
    send(key);
  },
};
