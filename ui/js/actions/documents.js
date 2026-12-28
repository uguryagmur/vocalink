// Documents and files.

import {
  backFromNew, backToDocument, documentNamed, made, nothing, object, oneOf, open, quoted, reopen, subject, tab, text,
} from "./base.js";

const { list, action } = subject();

action({
  id: "new_document",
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
  id: "open_document",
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
  id: "save",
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
  id: "close_document",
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
  id: "switch_document",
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

const codes = (app) => app.languages?.map((l) => l.code) || ["en", "tr"];

action({
  id: "set_language",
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
  id: "save_as", title: "Save as…", keys: ["mod+shift+S", "F12"], palette: true, when: open,
  run: async (app, { format }) => void await app.docs.saveAs(app.docs.current.id, format) || "",
});

action({
  id: "export", title: "Export a copy to Downloads…", palette: true, when: open,
  run: async (app, { format }) => void await app.docs.export(app.docs.current.id, format) || "",
});

action({
  id: "print", title: "Print", keys: ["mod+P", "mod+F2"], mac: ["mod+P"], palette: true, when: open,
  run: () => void (window.ipc ? window.ipc.postMessage("print") : window.print()) || "",
});

action({
  id: "rename_document", title: "Rename document…", palette: true, when: open,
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

action({ id: "next_tab", title: "Next document", keys: ["alt+PageDown", "mod+F6"], palette: true, when: open, run: (app) => void tab(app, 1) || "" });

action({ id: "previous_tab", title: "Previous document", keys: ["alt+PageUp", "mod+shift+F6"], palette: true, when: open, run: (app) => void tab(app, -1) || "" });

action({
  id: "write_down", title: "Write down a recording…", palette: true,
  run: async (app) => void (await import("../voice/recordings.js")).choose(app) || "",
});

export default list;
