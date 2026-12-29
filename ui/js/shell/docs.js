// The open documents: what they hold, saving, files, closing.

import { GONE } from "../core/api.js";
import { dialog } from "../core/dialogs.js";
import { h } from "../core/dom.js";

const SOON = 700, RETRY = 3000;
// How long a file may take to say whether it is there: a drive can hang.
const PATIENCE = 3000;
const MISSING = "The file is gone. Save it again, save it somewhere else, or keep it in VocalInk.";
// Files that are written down rather than opened.
const SOUND = /\.(wav|mp3|m4a|ogg|oga|opus|flac|aac|weba)$/i;

export function createDocs(app) {
  // id -> { doc, changes, saved, timer, chain }
  const open = new Map();
  let order = [], current = null, quitting = false, gone = null;

  const entryOf = (id = current) => open.get(id);
  const hasText = (id) => app.editor.blocks(id).some((b) => b.runs.some((r) => r.text.trim()));
  const unsaved = ({ doc, changes, saved, gone }) => {
    if (doc.home.kind === "draft") return hasText(doc.id);
    if (doc.home.kind === "file") return gone || doc.rev !== doc.home.saved_rev || changes !== saved;
    return false;
  };
  const view = (entry) => ({ ...entry.doc, unsaved: unsaved(entry), pending: entry.changes !== entry.saved });
  const name = (doc) => doc.title || "Untitled";

  function remember() {
    app.prefs.set("tabs", JSON.stringify(order));
    app.prefs.set("doc", current);
  }
  // Messages about one document leave the screen with it. Those that stay
  // until they are closed come back with it, while they are true. `about`
  // names what would end that.
  let said = [];
  function say(id, text, options = {}, about) {
    said = said.filter((m) => m.id !== id || m.text !== text);
    const m = { id, text, options, about };
    if (id === current) put(m);
    if (options.sticky || options.kind === "error") said.push(m);
  }
  function put(m) {
    m.toast = app.message(m.text, { ...m.options, dismissed: () => (said = said.filter((x) => x !== m)) });
  }
  function forget(id, ...about) {
    said = said.filter((m) => {
      if (m.id !== id || (about.length && !about.includes(m.about))) return true;
      m.toast?.close();
      return false;
    });
  }
  function hush() {
    for (const m of said) {
      if (m.id === current) continue;
      m.toast?.close();
      m.toast = null;
    }
  }

  function listed() {
    remember();
    app.emit("documents");
  }

  // ---------------------------------------------------------------- saving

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
        const body = JSON.stringify(doc);
        const { rev } = await app.api(`/api/docs/${doc.id}`, {
          method: "PUT", json: doc,
          // A browser only sends small requests on while the page goes away.
          keepalive: keepalive && body.length < 60_000,
        });
        doc.rev = rev;
        entry.saved = upTo;
        gone?.close();
        gone = null;
        entry.failed = false;
      } catch (e) {
        entry.failed = true;
        if (e.code === "conflict") await copy(entry, upTo).catch(failed);
        else failed(e);
        if (entry.saved < upTo && open.get(doc.id) === entry) entry.timer ||= setTimeout(() => save(entry), RETRY);
      }
      app.emit("changed", entry.doc.id);
    }));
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
    const next = { doc, changes: later ? 1 : 0, saved: 0, timer: null, chain: Promise.resolve() };
    open.set(doc.id, next);
    order[order.indexOf(old.id)] = doc.id;
    open.delete(old.id);
    if (current === old.id) display(doc.id);
    app.editor.close(old.id);
    forget(old.id);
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
    await app.api(`/api/docs/${id}/recordings`, { method: "POST", json: { done: recordings } });
    return true;
  }

  // What was typed is stored by the server. False, and said, when it is not.
  async function flush(id = current) {
    const entry = open.get(id);
    if (!entry) return true;
    await save(entry);
    // A conflict has moved the text to a copy, which is stored.
    if (!open.has(id) || entry.changes === entry.saved) return true;
    app.message("Your latest changes could not be saved yet, so the document stays open.", { kind: "error" });
    return false;
  }

  // ---------------------------------------------------------------- tabs

  function add(doc) {
    if (open.has(doc.id)) return;
    app.editor.open(doc);
    open.set(doc.id, { doc, changes: 0, saved: 0, timer: null, chain: Promise.resolve() });
    order.push(doc.id);
  }

  function display(id) {
    current = id;
    app.editor.show(id);
    hush();
    for (const m of said) if (m.id === id && !m.toast) put(m);
    remember();
    app.emit("document", id);
  }

  function show(id) {
    if (!open.has(id) || id === current) return;
    display(id);
    app.editor.focus();
    listed();
    look().catch(() => {});
  }

  // What became of the shown document while this window was elsewhere: its file
  // deleted, or changes made in another window.
  async function look() {
    const entry = entryOf();
    if (!entry || document.hidden) return;
    const { id } = entry.doc;
    const now = await app.api(`/api/docs/${id}/state`);
    if (open.get(id) !== entry || entry.changes !== entry.saved) return;
    if (Boolean(entry.gone) !== now.gone) {
      entry.gone = now.gone;
      if (now.gone) say(id, MISSING, { kind: "error", sticky: true }, "gone");
      else forget(id, "gone");
      listed();
      app.emit("changed", id);
    }
    if (now.rev === entry.doc.rev) entry.doc.home = now.home;
    else if (now.rev > entry.doc.rev && !app.voiceBusy()) {
      await adopt(await app.api(`/api/docs/${id}`));
      listed();
    }
  }

  async function openDoc(id) {
    if (!open.has(id)) add(await app.api(`/api/docs/${id}`));
    show(id);
    app.editor.focus();
    listed();
  }

  async function create({ title = "Untitled", mode = "rich", blocks = [] } = {}) {
    const from = entryOf()?.doc.settings;
    const settings = from ? { ...from, names: "" } : { lang: app.settings.language || "en" };
    const doc = await app.api("/api/docs", { method: "POST", json: { title, mode, blocks, settings } });
    add(doc);
    show(doc.id);
    return doc.id;
  }

  // Takes it off the screen, saved or not.
  function drop(id) {
    const entry = open.get(id);
    if (!entry) return;
    clearTimeout(entry.timer);
    const at = order.indexOf(id);
    order.splice(at, 1);
    open.delete(id);
    if (current === id) {
      current = null;
      const next = order[Math.min(at, order.length - 1)];
      app.editor.close(id);
      if (next) display(next);
      else {
        hush();
        app.emit("document", null);
      }
    } else app.editor.close(id);
    forget(id);
    listed();
  }

  const trash = (id) => app.api(`/api/docs/${id}`, { method: "DELETE" }).then(() => drop(id));

  // Settles what is not saved before a document goes. False: the user wants to stay.
  // `own`, here and below: the spoken instruction that asks, see app.quietVoice.
  async function settle(id, own) {
    if (!(await flush(id))) return false;
    const entry = open.get(id);
    if (!entry) return true;
    const { doc } = entry;
    if (doc.home.kind === "draft" && !hasText(id)) {
      await trash(id);
      return true;
    }
    // A program that has stopped has nothing left to ask about.
    // No answer in time: go on as if the file were there.
    const state = doc.home.kind === "file" && (await Promise.race([
      app.api(`/api/docs/${id}/state`).catch((e) => {
        if (e.code !== "gone") throw e;
      }),
      new Promise((done) => setTimeout(done, PATIENCE)),
    ]));
    if (state?.gone) {
      show(id);
      return Boolean(await missing(id, own));
    }
    if (!unsaved(entry)) return true;
    show(id);
    const draft = doc.home.kind === "draft";
    const choice = await app.ask({
      title: draft ? `Save “${name(doc)}”?` : `Save the changes to “${name(doc)}”?`,
      text: draft ? "It has no file yet." : `The file ${doc.home.path} still has the old text.`,
      buttons: draft
        ? [{ label: "Cancel", value: null }, { label: "Delete", value: "trash", kind: "danger-text" },
          { label: "Keep in VocalInk", value: "keep" }, { label: "Save…", value: "save", kind: "primary" }]
        : [{ label: "Cancel", value: null }, { label: "Don’t save", value: "trash", kind: "danger-text" },
          { label: "Save", value: "save", kind: "primary" }],
    });
    if (!choice) return false;
    if (choice === "trash") {
      // Delete means trash: the words can still be found there.
      await trash(id);
      return true;
    }
    if (choice === "save") {
      const done = await (draft ? saveAs(id) : saveFile(id, false, own));
      if (!done) return false;
      // A copy in Downloads leaves the draft without a home of its own.
      if (done === "exported") await keep(id);
      return true;
    }
    await keep(id);
    return true;
  }

  async function keep(id) {
    const { home } = await app.api(`/api/docs/${id}/keep`, { method: "POST" });
    const entry = open.get(id);
    if (entry) Object.assign(entry, { gone: false }).doc.home = home;
    forget(id, "gone", "save");
    listed();
  }

  async function close(id = current, own) {
    if (!open.has(id)) return false;
    if (!(await app.quietVoice(id, own)) || !open.has(id)) return false;
    if (!(await settle(id, own))) return false;
    drop(id);
    return true;
  }

  // ---------------------------------------------------------------- files

  function notes(list, id, about) {
    if (!list?.length) return;
    if (id) say(id, list.join(" "), { sticky: true }, about);
    else app.message(list.join(" "), { sticky: true });
  }

  // Each document's notes leave and come back with it.
  const notesAbout = (about) => {
    for (const [id, list] of Object.entries(about || {})) notes(list, id);
  };

  // A document as the server has it now.
  async function adopt(doc) {
    let entry = open.get(doc.id);
    // Typed since it was stored: saving is refused as a conflict, so that
    // becomes a copy instead of being replaced.
    if (entry && entry.doc.rev !== doc.rev && entry.changes !== entry.saved) {
      await save(entry);
      entry = open.get(doc.id);
      if (entry && entry.changes !== entry.saved) return void flush(doc.id);
    }
    if (!entry) return add(doc);
    if (entry.doc.rev === doc.rev) return void (entry.doc.home = doc.home);
    entry.doc = doc;
    entry.saved = entry.changes;
    app.editor.replace(doc);
    if (doc.id === current) app.emit("document", doc.id);
  }

  async function arrived(docs, own) {
    let last;
    for (const doc of docs) {
      const entry = open.get(doc.id);
      // Words on their way would be lost under the new text.
      if (entry && entry.doc.rev !== doc.rev && !(await app.quietVoice(doc.id, own))) continue;
      await adopt(doc);
      last = doc.id;
    }
    if (last) show(last);
    listed();
  }

  async function upload(files) {
    for (const file of files) {
      try {
        if (SOUND.test(file.name) || file.type.startsWith("audio/")) {
          const sound = await import("../voice/recordings.js");
          // Not waited for: a long one must not hold up the other files.
          void sound.offer(app, file).catch((e) => app.message(`${file.name}: ${e.message}`, { kind: "error" }));
          continue;
        }
        const answer = await app.api(`/api/files/upload?name=${encodeURIComponent(file.name)}`, { method: "POST", body: file });
        await arrived(answer.docs);
        notes(answer.notes, current);
      } catch (e) {
        app.message(`${file.name}: ${e.message}`, { kind: "error" });
      }
    }
  }

  // False: nothing was opened.
  async function openFile(own) {
    for (const id of order) await flush(id);
    const answer = await app.api("/api/files/open", { method: "POST" });
    if (answer.dialog === false) return void document.querySelector("#file").click() || true;
    if (answer.cancelled) return false;
    await arrived(answer.docs, own);
    notesAbout(answer.about);
    notes(answer.notes);
    return true;
  }

  // Files opened from outside, in the Finder.
  async function takePending() {
    const { docs, notes: failures, about } = await app.api("/api/files/pending");
    notes(failures);
    for (const id of docs) {
      try {
        if (open.has(id)) await flush(id);
        await arrived([await app.api(`/api/docs/${id}`)]);
      } catch (e) {
        app.message(e.message, { kind: "error" });
      }
    }
    notesAbout(about);
  }

  async function chooseFormat(doc, title, label) {
    // A document with styles is not offered what would only be its bare text.
    const formats = (await app.api("/api/formats")).filter((f) => doc.mode !== "rich" || f.rich !== false);
    const preferred = doc.home.format || formats.find((f) => f.available && f.mode === doc.mode)?.id;
    return dialog({ title, className: "ask formats" }, (el, done) => {
      el.append(h("form", {
        onsubmit: (e) => {
          e.preventDefault();
          done(new FormData(e.target).get("format"));
        },
      },
        h("h2", {}, title),
        h("div", { class: "choices" }, formats.map((f) => h("label", { class: f.available ? "" : "off" },
          h("input", { type: "radio", name: "format", value: f.id, checked: f.id === preferred, disabled: !f.available, autofocus: f.id === preferred }),
          h("span", {}, f.name, " ", h("small", {}, "." + f.extensions[0])),
          !f.available && h("small", { class: "why" }, f.reason)))),
        h("div", { class: "buttons" },
          h("button", { type: "button", onclick: () => done(null) }, "Cancel"),
          h("button", { type: "submit", class: "primary" }, label))));
    });
  }

  // True when the file now holds the document; "exported" when only a copy could be made.
  async function saveAs(id = current, format) {
    if (!(await flush(id))) return false;
    const entry = open.get(id);
    if (!entry) return false; // it became a copy
    format ||= await chooseFormat(entry.doc, "Save as", "Save");
    if (!format) return false;
    const answer = await app.api(`/api/docs/${id}/save-as`, { method: "POST", json: { format } });
    if (answer.cancelled) return false;
    if (answer.dialog === false) return (await exportDoc(id, format)) && "exported";
    entry.gone = false;
    entry.doc.home = answer.home;
    forget(id, "gone", "save");
    listed();
    app.emit("changed", id);
    say(id, `Saved as ${answer.home.path}`, { kind: "done" });
    notes(answer.notes, id, "save");
    return true;
  }

  async function saveFile(id = current, force = false, own) {
    if (!(await flush(id))) return false;
    const entry = open.get(id);
    if (!entry) return false;
    if (entry.doc.home.kind === "draft") return saveAs(id);
    if (entry.doc.home.kind === "library") {
      say(id, "Kept in VocalInk. Use “Save as” to make a file of it.", { kind: "done" });
      return true;
    }
    try {
      const answer = await app.api(`/api/docs/${id}/save`, { method: "POST", json: { force } });
      entry.gone = false;
      entry.doc.home = answer.home;
      forget(id, "gone", "save");
      listed();
      app.emit("changed", id);
      notes(answer.notes, id, "save");
      return true;
    } catch (e) {
      if (e.code === "no_file") return saveAs(id);
      if (e.code === "file_gone") return missing(id, own);
      if (e.code === "gone") throw e;
      if (e.code !== "changed_on_disk") {
        say(id, e.message, { kind: "error" }, "save");
        return false;
      }
      const choice = await app.ask({
        title: "The file was changed by another program",
        text: "Overwrite it with what you see here, or show what is in the file now? Nothing is lost: what is replaced is kept.",
        // Enter must not replace anything: Cancel has the focus.
        buttons: [{ label: "Cancel", value: null, kind: "primary" }, { label: "Take over the file", value: "reload" }, { label: "Overwrite", value: "force" }],
      });
      if (choice === "force") return saveFile(id, true, own);
      // The words still coming belong to the text that is kept as a version.
      if (choice === "reload" && await app.quietVoice(id, own) && await flush(id)) {
        const answer = await app.api(`/api/docs/${id}/reload`, { method: "POST" });
        await arrived([answer.doc], own);
        notes(answer.notes, id);
      }
      return false;
    }
  }

  // The file was deleted or moved away. False: nothing was decided.
  async function missing(id, own) {
    const choice = await app.ask({
      title: "The file is gone",
      text: `Save it again, save it somewhere else, or keep it in VocalInk. It was ${open.get(id).doc.home.path}`,
      buttons: [{ label: "Cancel", value: null }, { label: "Keep in VocalInk", value: "keep" },
        { label: "Save somewhere else…", value: "elsewhere" }, { label: "Save it again", value: "again", kind: "primary" }],
    });
    if (choice === "again") return saveFile(id, true, own);
    if (choice === "keep") return keep(id).then(() => true);
    if (choice !== "elsewhere") return false;
    const done = await saveAs(id);
    // A copy in Downloads leaves the document without a file of its own.
    if (done === "exported") await keep(id);
    return done;
  }

  async function exportDoc(id = current, format) {
    if (!(await flush(id)) || !open.has(id)) return false;
    format ||= await chooseFormat(open.get(id).doc, "Export a copy to Downloads", "Export");
    if (!format) return false;
    const answer = await app.api(`/api/docs/${id}/export?format=${encodeURIComponent(format)}`, { method: "POST" });
    say(id, `Saved as ${answer.path}` + (answer.notes.length ? `. Note: ${answer.notes.join("; ")}.` : ""), { kind: "done", sticky: true });
    return true;
  }

  // ---------------------------------------------------------------- about the document

  function setTitle(id = current, title) {
    open.get(id).doc.title = title;
    changed(id);
    listed();
  }

  function change(part) {
    const entry = entryOf();
    if (!entry) return;
    Object.assign(entry.doc.settings, part);
    app.editor.setSettings(entry.doc.settings);
    changed(entry.doc.id);
    app.emit("document", current);
  }

  // Moves to the trash from the library, with a way back.
  async function remove(id) {
    if (!(await app.quietVoice(id))) return;
    if (open.has(id) && !(await flush(id))) return;
    const doc = await app.api(`/api/docs/${id}`);
    await trash(id);
    listed();
    app.message(`Moved “${name(doc)}” to the trash.`, {
      actions: [{
        label: "Undo",
        run: async () => {
          await app.api(`/api/docs/${id}/untrash`, { method: "POST" });
          await openDoc(id);
        },
      }],
    });
  }

  // Also what closing the app's window does.
  async function quit() {
    if (quitting) return;
    // A question that waits for its answer must not be covered by another one.
    const open = document.querySelector("dialog.question[open], dialog.formats[open]");
    if (open) return void open.querySelector("button, input")?.focus();
    quitting = true;
    try {
      if (app.recording && !(await app.ask({
        title: "Stop writing down the recording?", text: "What is not written down yet would be missing from its document.",
        buttons: [{ label: "Cancel", value: false }, { label: "Quit", value: true, kind: "primary" }],
      }))) return;
      if (!(await app.quietVoice())) return;
      for (const id of [...order]) if (!(await settle(id))) return;
      for (const id of [...order]) if (!(await flush(id))) return;
      // A program that is gone already has stopped; anything else has not.
      await app.api("/api/quit", { method: "POST" }).catch((e) => {
        if (e.code !== "gone") throw e;
      });
      // Hidden, not removed: what still comes in is drawn into the page.
      for (const el of document.body.children) el.hidden = true;
      document.body.append(h("p", { class: "stopped" }, "VocalInk has stopped. You can close this window."));
      window.ipc?.postMessage("exit");
    } finally {
      quitting = false;
    }
  }

  async function restore() {
    let ids = [];
    try {
      ids = JSON.parse(app.prefs.get("tabs")) || [];
    } catch {}
    const last = app.prefs.get("doc");
    // The old page remembered only one document.
    if (!ids.length && last) ids = [last];
    const known = new Set((await app.api("/api/docs")).map((d) => d.id));
    for (const id of ids.filter((id) => known.has(id))) {
      try {
        add(await app.api(`/api/docs/${id}`));
      } catch (e) {
        app.message(e.message, { kind: "error" });
      }
    }
    if (order.length) display(open.has(last) ? last : order[0]);
    else app.emit("document", null);
    listed();
  }

  function move(id, to) {
    order.splice(order.indexOf(id), 1);
    order.splice(to, 0, id);
    listed();
  }

  addEventListener("focus", () => look().catch(() => {}));
  addEventListener("beforeunload", (e) => {
    if (![...open.values()].some((x) => x.changes !== x.saved) && !app.voiceBusy()) return;
    e.preventDefault();
    e.returnValue = true; // Safari
  });
  const saveAll = (keepalive) => open.forEach((entry) => save(entry, keepalive));
  document.addEventListener("visibilitychange", () => document.hidden && saveAll());
  addEventListener("pagehide", () => saveAll(true));

  return {
    get current() {
      const entry = entryOf();
      return entry ? view(entry) : null;
    },
    get tabs() {
      return order.map((id) => view(open.get(id)));
    },
    // Nothing typed is waiting to be stored.
    get stored() {
      return [...open.values()].every((x) => x.changes === x.saved);
    },
    failed: (id = current) => Boolean(open.get(id)?.failed),
    changed, flush, dealtWith, create, show, close, move, openFile, upload, takePending, saveAs, setTitle, change, remove, quit, restore,
    open: openDoc,
    save: saveFile,
    export: exportDoc,
    adopt: async (doc) => (await adopt(doc), listed()),
  };
}
