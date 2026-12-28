// Looks and habits. The server keeps them, so that a start on another port, which
// to the browser is another page, finds them; the browser's copy is what is read.
// The keys of the old page stay readable.

import { api } from "./api.js";

const PREFIX = "vocalink.";
const own = () => Object.keys(localStorage).filter((k) => k.startsWith(PREFIX));

// One after the other, so that the last word wins.
let sending = Promise.resolve();
function send(part) {
  // Lost, it is still in this copy, and the writing goes on.
  sending = sending.then(() => api("/api/prefs", { method: "PATCH", json: part, keepalive: true })).catch(() => {});
}

// Nothing is read before this: whoever imports this module waits for it.
try {
  const { prefs: kept } = await api("/api/prefs");
  if (kept) {
    for (const key of own()) localStorage.removeItem(key);
    for (const [key, value] of Object.entries(kept)) localStorage.setItem(PREFIX + key, value);
  } else {
    // The first start: what the browser already holds is taken over.
    send(Object.fromEntries(own().map((k) => [k.slice(PREFIX.length), localStorage.getItem(k)])));
  }
} catch (e) {
  console.warn(`settings of the page: ${e.message}`);
}

export const prefs = {
  get: (key) => localStorage.getItem(PREFIX + key) ?? undefined,
  set(key, value) {
    const text = value === null || value === undefined ? null : String(value);
    if (text === null) localStorage.removeItem(PREFIX + key);
    else localStorage.setItem(PREFIX + key, text);
    send({ [key]: text });
  },
};
