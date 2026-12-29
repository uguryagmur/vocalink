// Storing what is written, and what happens when two have written.

import { GONE } from "../core/api.js";

const SOON = 700, RETRY = 3000;
// A browser only sends this much while the page goes away.
const LEAVING = 60_000;

// What is kept of an open document.
export const session = (doc, changes = 0) => ({ doc, changes, saved: 0, timer: null, chain: Promise.resolve() });

// `open`: id -> session. `replaced(id, session)`: a copy takes a document's place.
export function createSaving(app, { open, name, replaced, listed, say }) {
  let gone = null;

  function changed(id) {
    const entry = open.get(id);
    if (!entry) return;
    entry.changes++;
    // Not put off by further typing: every change is stored within a second.
    entry.timer ||= setTimeout(() => save(entry), SOON);
    app.emit("changed", id);
  }

  // Saves run one after another, so revisions never race.
  function save(entry, keepalive) {
    clearTimeout(entry.timer);
    entry.timer = null;
    return (entry.chain = entry.chain.then(async () => {
      if (entry.changes === entry.saved) return;
      const upTo = entry.changes;
      const { doc } = entry;
      doc.blocks = app.editor.blocks(doc.id);
      try {
        const { rev } = await app.api(`/api/docs/${doc.id}`, {
          method: "PUT", json: doc,
          // Measured in bytes: most letters outside English take two or three.
          keepalive: keepalive && new Blob([JSON.stringify(doc)]).size < LEAVING,
        });
        doc.rev = rev;
        entry.saved = upTo;
        gone?.close();
        gone = null;
        entry.failed = false;
      } catch (e) {
        entry.failed = true;
        // Changed in another window, or moved to the trash there: what is on
        // this page is kept as a copy.
        if (e.code === "conflict" || await deleted(doc.id, e)) await copy(entry, upTo).catch(failed);
        else failed(e);
        if (entry.saved < upTo && open.get(doc.id) === entry) entry.timer ||= setTimeout(() => save(entry), RETRY);
      }
      app.emit("changed", entry.doc.id);
    }));
  }

  // The server refuses to save a document that it does not have any more.
  async function deleted(id, e) {
    if (e.code === "gone" || e.status === 403) return false;
    const docs = await app.api("/api/docs").catch(() => null);
    return Boolean(docs) && !docs.some((d) => d.id === id);
  }

  function failed(e) {
    if (e.code === "gone") gone = app.message(GONE, { kind: "error", sticky: true });
    else app.message(e.message, { kind: "error" });
  }

  // Another window saved this document meanwhile: keep both versions.
  async function copy(entry, upTo) {
    const old = entry.doc;
    const doc = await app.api("/api/docs", { method: "POST", json: { ...old, title: name(old) + " (copy)" } });
    // Typed while the copy was made.
    doc.blocks = app.editor.blocks(old.id);
    app.editor.open(doc);
    const later = entry.changes !== upTo;
    const next = session(doc, later ? 1 : 0);
    replaced(old.id, next);
    if (later) save(next);
    listed();
    say(doc.id, `This document was also changed in another window. What you see here is now saved separately as “${doc.title}”.`, { sticky: true });
  }

  // These recordings of a document are dealt with. The server keeps the others
  // longer, so it is told only when what came of them is stored.
  async function dealtWith(id, recordings) {
    const entry = open.get(id);
    if (entry) await save(entry);
    if (entry && entry.changes !== entry.saved && open.get(id) === entry) return false;
    await app.api(`/api/docs/${id}/recordings/done`, { method: "POST", json: { done: recordings } });
    return true;
  }

  // What was typed is stored by the server. False, and said, when it is not.
  async function flush(id) {
    const entry = open.get(id);
    if (!entry) return true;
    // Typed while it was being stored: that is stored too.
    do {
      await save(entry);
      // A conflict has moved the text to a copy, which is stored.
      if (!open.has(id) || entry.changes === entry.saved) return true;
    } while (!entry.failed);
    app.message("Your latest changes could not be saved yet, so the document stays open.", { kind: "error" });
    return false;
  }

  return { changed, save, flush, dealtWith };
}
