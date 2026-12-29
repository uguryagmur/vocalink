// Documents and files.

import {
  backFromNew, backToDocument, documentNamed, made, nothing, object, oneOf, open, quoted, reopen, subject, tab, text,
} from "./base.js";

const { list, action } = subject();

action({
  id: "new_document", effect: "document",
  would: () => "Start a new document", title: "New document", keys: ["mod+N"], palette: true,
  voice: { description: "Start a new, empty document.", parameters: object({ title: text }) },
  confirm: (app) => open(app) ? "Leave this document and start a new one?" : "",
  revert: backFromNew,
  run: async (app, args) => {
    await app.docs.create({ title: args.title, mode: app.docs.current?.mode });
    made(app, args);
    app.editor.focus();
    return "Started a new document";
  },
});

action({
  id: "open_document", effect: "document",
  would: ({ name }) => (name ? `Open ${quoted(name)}` : "Open a file"), title: "Open a file…", keys: ["mod+O", "mod+F12"], palette: true,
  voice: { description: "Open a document or file.", parameters: object({ name: text }) },
  confirm: (app, { name }) => (name ? `Open ${quoted(name)}?` : "Open another file?"),
  revert: backToDocument,
  run: async (app, { name }, voice) => {
    if (!name) return (await app.docs.openFile(voice)) ? (voice ? "Opened a file" : "") : nothing(voice, "Nothing was opened.");
    await app.docs.open(await documentNamed(app, name));
    return `Opened ${quoted(name)}`;
  },
});

action({
  id: "save", effect: "document",
  would: () => "Save the document", title: "Save", keys: ["mod+S"], palette: true, when: open,
  voice: { description: "Save the document.", parameters: object() },
  run: async (app, args, voice) => {
    const { id, home } = app.docs.current;
    if (!(await app.docs.save(id, false, voice))) return nothing(voice, "Nothing was saved.");
    // The others have said it themselves; a spoken one still needs its card.
    return voice || home.kind === "file" ? "Saved" : "";
  },
});

action({
  id: "close_document", effect: "document",
  would: () => "Close the document", title: "Close document", keys: ["mod+W", "mod+F4"], palette: true, when: open,
  voice: { description: "Close the document.", parameters: object() },
  confirm: (app) => `Close ${quoted(app.docs.current.title || "Untitled")}?`,
  revert: (app) => {
    const { id } = app.docs.current;
    return () => reopen(app, id);
  },
  run: async (app, args, voice) => (await app.docs.close(app.docs.current.id, voice))
    ? "Closed the document" : nothing(voice, "The document stays open."),
});

action({
  id: "switch_document", effect: "view",
  would: ({ name }) => `Go to the document ${quoted(name || "")}`, title: "Switch document", when: open,
  voice: { description: "Go to another open document, by its name, or \"next\" or \"previous\".", parameters: object({ name: text }, ["name"]) },
  confirm: (app, { name }) => `Leave this document for ${quoted(name)}?`,
  revert: backToDocument,
  run: async (app, { name }) => {
    const way = { next: 1, previous: -1 }[name.toLowerCase()];
    if (way) tab(app, way);
    else await app.docs.open(await documentNamed(app, name));
    return "Switched documents";
  },
});

// What can be written, as the server has it; asked once.
let formats = null;
async function kinds(app) {
  formats ||= app.api("/api/formats").catch((e) => ((formats = null), Promise.reject(e)));
  return (await formats).map((f) => f.id);
}
const asKind = async (app) => object({ format: { ...oneOf(...await kinds(app)), description: "docx is Word" } });
const nameOf = (doc) => quoted(doc?.title || "Untitled");

const codes = (app) => app.languages?.map((l) => l.code) || ["en", "tr"];

action({
  id: "set_language", effect: "document",
  would: ({ language }) => `Change the language to ${language}`, title: "Change language", when: open,
  voice: { description: "Change the language the user dictates in.", parameters: (app) => object({ language: oneOf(...codes(app)) }, ["language"]) },
  on: "document",
  revert: (app) => {
    const lang = app.lang;
    return () => app.docs.change({ lang });
  },
  run: async (app, { language }) => {
    if (!codes(app).includes(language)) throw new Error("That language is not there.");
    await app.docs.change({ lang: language });
    return `Language changed to ${app.languages?.find((l) => l.code === language)?.name || language}`;
  },
});

action({
  id: "save_as", title: "Save as…", keys: ["mod+shift+S", "F12"], palette: true, when: open, effect: "outside",
  ai: { does: "Save the document as a file, also as another kind of file.", parameters: asKind },
  // Without a kind it is asked for, which is question enough.
  confirm: (app, { format }) => (format ? `Save ${nameOf(app.docs.current)} as a file of the kind “${format}”?` : ""),
  run: async (app, { format }, voice) => {
    const done = await app.docs.saveAs(app.docs.current.id, format);
    return voice ? (done ? "Saved" : nothing(voice, "Nothing was saved.")) : "";
  },
});

action({
  id: "export", title: "Export a copy to Downloads…", palette: true, when: open, effect: "outside",
  ai: { does: "Put a copy of the document into Downloads, also as another kind of file.", parameters: asKind },
  confirm: (app, { format }) => (format ? `Put a copy of ${nameOf(app.docs.current)} into Downloads, of the kind “${format}”?` : ""),
  run: async (app, { format }, voice) => {
    const done = await app.docs.export(app.docs.current.id, format);
    return voice ? (done ? "Exported a copy" : nothing(voice, "Nothing was exported.")) : "";
  },
});

action({
  id: "print", title: "Print", keys: ["mod+P", "mod+F2"], mac: ["mod+P"], palette: true, when: open, effect: "outside",
  ai: { does: "Print the document on paper." }, confirm: (app) => `Print ${nameOf(app.docs.current)}?`,
  run: () => void (window.ipc ? window.ipc.postMessage("print") : window.print()) || "",
});

action({
  id: "rename_document", title: "Rename document…", palette: true, when: open, effect: "document",
  ai: { does: "Give this document another name.", parameters: object({ title: text }, ["title"]) },
  revert: (app) => {
    const { id, title } = app.docs.current;
    return async () => {
      if (!app.docs.tabs.some((d) => d.id === id)) await reopen(app, id);
      await app.docs.setTitle(id, title);
    };
  },
  run: async (app, { title }) => {
    const { id } = app.docs.current;
    if (title === undefined) {
      const answer = await app.ask({
        title: "Rename document", input: app.docs.current.title,
        buttons: [{ label: "Cancel", value: null }, { label: "Rename", value: "ok", kind: "primary" }],
      });
      if (answer?.value !== "ok") return "";
      title = answer.input;
    }
    await app.docs.setTitle(id, title);
    return "";
  },
});

action({ id: "next_tab", title: "Next document", keys: ["alt+PageDown", "mod+F6"], palette: true, when: open, effect: "view", ai: { as: "switch_document", args: { name: "next" } }, run: (app) => void tab(app, 1) || "" });

action({ id: "previous_tab", title: "Previous document", keys: ["alt+PageUp", "mod+shift+F6"], palette: true, when: open, effect: "view", ai: { as: "switch_document", args: { name: "previous" } }, run: (app) => void tab(app, -1) || "" });

action({
  id: "write_down", title: "Write down a recording…", palette: true, effect: "document",
  ai: { does: "Choose a sound file and write down what is said in it." },
  // A browser lets a page choose a file only right after a click: this is it.
  confirm: () => "Choose a recording to write down?",
  run: async (app, args, voice) => {
    (await import("../voice/recordings.js")).choose(app);
    return voice ? "Choose the file with the recording" : "";
  },
});

// These three have their buttons in the library and at the tabs.
action({
  id: "delete_document", title: "Move the document to the trash", when: open, effect: "document",
  ai: { does: "Move this whole document to the trash." },
  confirm: (app) => `Move ${nameOf(app.docs.current)} to the trash?`,
  revert: backToDocument,
  run: async (app, args, voice) => {
    // Like closing, it settles the words on their way, which a spoken
    // instruction cannot wait for: it is one of them.
    const removed = app.docs.remove(app.docs.current.id);
    if (voice) return void removed.catch(app.report) || "Moving it to the trash";
    await removed;
    return "";
  },
});

action({
  id: "move_tab", title: "Move the tab", when: open, effect: "view",
  ai: { does: "Move the tab of this document one place to the left or right.", parameters: object({ to: oneOf("left", "right") }, ["to"]) },
  revert: (app) => {
    const { tabs, current } = app.docs;
    const at = tabs.findIndex((d) => d.id === current.id);
    return () => {
      if (!app.docs.tabs.some((d) => d.id === current.id)) return "The document was closed meanwhile, so no tab was moved.";
      app.docs.move(current.id, at);
    };
  },
  run: (app, { to }) => {
    const { tabs, current } = app.docs;
    const at = tabs.findIndex((d) => d.id === current.id) + (to === "left" ? -1 : 1);
    if (at < 0 || at >= tabs.length) throw new Error("There is no place further that way.");
    app.docs.move(current.id, at);
    return "Moved the tab";
  },
});

for (const [id, title, does, show] of [
  ["trash", "Recently deleted documents", "Show the documents deleted lately, to put one back.", "showTrash"],
  ["recordings", "Recordings not written down", "Show what was said whose words are not in a document yet.", "showRecordings"],
]) {
  action({ id, title, effect: "view", ai: { does }, run: async (app) => void (await import("../shell/kept.js"))[show](app) || "" });
}

export default list;
