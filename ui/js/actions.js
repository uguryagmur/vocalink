// TEMPORARY: the actions the page itself needs. The full list, with what the
// voice may do, replaces this file. All the work is done by `app.*`.

const hasDoc = (app) => Boolean(app.docs.current);
const reading = (app) => Boolean(app.reading?.on);
const list = [];
const action = (entry) => list.push({ palette: true, ...entry });
const needs = (part) => {
  if (!part) throw new Error("This is not available in this version.");
  return part;
};

action({ id: "new_document", title: "New document", keys: ["mod+N"], run: async (app) => void (await app.docs.create()) });
action({ id: "open_document", title: "Open a file…", keys: ["mod+O"], run: (app) => app.docs.openFile() });
action({ id: "save", title: "Save", keys: ["mod+S"], when: hasDoc, run: async (app) => void (await app.docs.save()) });
action({ id: "save_as", title: "Save as…", keys: ["mod+shift+S"], when: hasDoc, run: async (app) => void (await app.docs.saveAs()) });
action({ id: "export", title: "Export a copy to Downloads…", when: hasDoc, run: async (app) => void (await app.docs.export()) });
action({ id: "print", title: "Print", keys: ["mod+P"], when: hasDoc, run: () => void (window.ipc ? window.ipc.postMessage("print") : print()) });
action({ id: "close_document", title: "Close document", keys: ["mod+W"], when: hasDoc, run: async (app) => void (await app.docs.close()) });
action({
  id: "rename_document", title: "Rename document…", when: hasDoc,
  run: async (app) => {
    const { id, title } = app.docs.current;
    const answer = await app.ask({ title: "Title of the document", input: title, buttons: [{ label: "Cancel", value: null }, { label: "Rename", value: true, kind: "primary" }] });
    if (answer) app.docs.setTitle(id, answer.input.trim() || "Untitled");
  },
});
const step = (by) => (app) => {
  const { tabs, current } = app.docs;
  app.docs.show(tabs[(tabs.findIndex((d) => d.id === current.id) + by + tabs.length) % tabs.length].id);
};
action({ id: "next_tab", title: "Next document", keys: ["alt+PageDown"], when: hasDoc, run: step(1) });
action({ id: "previous_tab", title: "Previous document", keys: ["alt+PageUp"], when: hasDoc, run: step(-1) });
action({ id: "undo", title: "Undo", keys: ["mod+Z"], when: hasDoc, run: (app) => void app.editor.undo() });
action({ id: "redo", title: "Redo", keys: ["mod+shift+Z", "mod+Y"], when: hasDoc, run: (app) => void app.editor.redo() });
for (const [id, title, mark, key] of [["bold", "Bold", "b", "mod+B"], ["italic", "Italic", "i", "mod+I"], ["underline", "Underline", "u", "mod+U"]]) {
  action({ id, title, keys: [key], when: hasDoc, run: (app) => void app.editor.toggleMark(mark) });
}
action({ id: "find", title: "Find and replace", keys: ["mod+F"], when: hasDoc, run: (app) => void app.show("find") });
action({
  id: "toggle_dictation", title: "Start or stop dictating", keys: ["ctrl+Space", "mod+Space", "mod+D"],
  run: async (app) => {
    const dictation = needs(app.dictation);
    if (!app.docs.current) await app.docs.create();
    await dictation.toggle();
  },
});
action({ id: "stop_dictating", title: "Stop dictating", when: (app) => Boolean(app.dictation?.on), run: (app) => app.dictation.stop() });
action({ id: "undo_dictated", title: "Scratch that: remove the last words said", when: hasDoc, run: (app) => {
  const why = app.editor.undoDictated();
  if (why) throw new Error(why);
} });
action({
  id: "read_aloud", title: "Read aloud from here", keys: ["mod+4"], when: hasDoc,
  variants: [["1", "sentence"], ["2", "paragraph"], ["3", "chapter"], ["5", "selection"]]
    .map(([key, scope]) => ({ title: `Read aloud: ${scope}`, keys: ["mod+" + key], args: { scope } })),
  run: (app, { scope = "here" }) => needs(app.reading).start(scope),
});
action({
  id: "style", title: "Title or heading", palette: false, when: hasDoc,
  variants: [["Normal text", "0", "p"], ["Heading 1", "1", "h1"], ["Heading 2", "2", "h2"], ["Heading 3", "3", "h3"], ["Title", "T", "title"]]
    .map(([title, key, style]) => ({ title, keys: ["mod+alt+" + key], args: { style } })),
  run: (app, { style }) => void app.editor.setStyle(style),
});
action({
  id: "align", title: "Align paragraphs", palette: false, when: hasDoc,
  variants: [["Align left", "L", "left"], ["Centre", "E", "center"], ["Align right", "R", "right"], ["Justify", "J", "justify"]]
    .map(([title, key, to]) => ({ title, keys: ["mod+shift+" + key], args: { to } })),
  run: (app, { to }) => void app.editor.setAlign(to),
});
action({ id: "stop_reading", title: "Stop reading", keys: ["Escape", "mod+Period"], when: reading, run: (app) => app.reading.stop() });
action({ id: "pause_reading", title: "Pause or resume reading", keys: ["mod+shift+Space"], when: reading, run: (app) => app.reading.pause() });
action({ id: "read_previous", title: "Previous sentence while reading", keys: ["alt+ArrowUp"], when: reading, run: (app) => app.reading.skip(-1) });
action({ id: "read_next", title: "Next sentence while reading", keys: ["alt+ArrowDown"], when: reading, run: (app) => app.reading.skip(1) });
const faster = (by) => (app) => {
  const rate = Math.min(1.6, Math.max(0.6, +(app.prefs.get("rate") || 1) + by));
  app.prefs.set("rate", rate.toFixed(1));
  app.emit("settings");
  return `Voice speed ${rate.toFixed(1)}`;
};
action({ id: "read_slower", title: "Slower voice", keys: ["mod+shift+Comma"], run: faster(-0.1) });
action({ id: "read_faster", title: "Faster voice", keys: ["mod+shift+Period"], run: faster(0.1) });
action({ id: "palette", title: "All actions", keys: ["mod+K"], run: (app) => void app.show("palette") });
action({ id: "library", title: "Library: all your documents", run: (app) => void app.show("library") });
action({ id: "sidebar", title: "Show or hide the sidebar", keys: ["mod+Backslash"], run: (app) => app.sidebar.toggle() });
action({ id: "versions", title: "Earlier versions", when: hasDoc, run: (app) => void app.show("versions") });
action({ id: "settings", title: "Settings", keys: ["mod+Comma"], run: (app) => void app.show("settings") });
action({ id: "models", title: "Language and AI models", run: (app) => void app.show("settings/models") });
action({ id: "shortcuts", title: "Keyboard shortcuts", keys: ["mod+Slash"], run: (app) => void app.show("shortcuts") });
action({ id: "setup", title: "Set up again", run: (app) => void app.show("setup") });
action({ id: "theme", title: "Change theme", keys: ["mod+shift+D"], run: (app) => app.view.cycleTheme() });
action({ id: "focus_mode", title: "Focus mode", keys: ["mod+shift+F"], run: (app) => app.view.toggle("focus") });
action({ id: "quit", title: "Quit VocalInk", run: (app) => app.docs.quit() });

export const actions = list;
export const byId = (id) => list.find((a) => a.id === id);
export const tools = () => list.filter((a) => a.voice).map((a) => ({ name: a.id, ...a.voice }));
