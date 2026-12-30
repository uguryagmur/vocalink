// Starts everything; owns nothing.

import { actions, byId } from "./actions.js";
import { api, onRenewed } from "./core/api.js";
import { ask, makeNetwork, message } from "./core/dialogs.js";
import { $ } from "./core/dom.js";
import { placeIcons } from "./core/icons.js";
import { prefs } from "./core/prefs.js";
import { Editor } from "./editor/editor.js";
import { createDocs } from "./shell/docs.js";
import { createEditing } from "./shell/editing.js";
import { createEmpty } from "./shell/empty.js";
import { createFind } from "./shell/find.js";
import { createKeys } from "./shell/keys.js";
import { createMic } from "./shell/mic.js";
import { showPalette } from "./shell/palette.js";
import { createSelectionBar } from "./shell/selbar.js";
import { createSettings } from "./shell/settings.js";
import { createSetup } from "./shell/setup.js";
import { createSidebar } from "./shell/sidebar.js";
import { createStatus } from "./shell/status.js";
import { createTabs } from "./shell/tabs.js";
import { createToolbar } from "./shell/toolbar.js";
import { showVersions } from "./shell/versions.js";
import { createView } from "./shell/view.js";
import { createPlaces } from "./shell/place.js";
import { createZoom } from "./shell/zoom.js";

const listeners = new Map();

const app = {
  actions,
  api,
  prefs,
  message,
  ask,
  on(event, fn) {
    if (!listeners.has(event)) listeners.set(event, new Set());
    listeners.get(event).add(fn);
    return () => listeners.get(event).delete(fn);
  },
  emit(event, detail) {
    // One module's fault must not silence the others.
    for (const fn of listeners.get(event) || []) {
      try {
        fn(detail);
      } catch (e) {
        // As if nobody had caught it: core/dialogs.js says it.
        reportError(e);
      }
    }
  },
  report(e) {
    message(e.message, { kind: "error" });
  },
  settings: null,
  engines: null,
  languages: [],
  get lang() {
    return app.docs.current?.settings.lang || app.settings?.language || "en";
  },
  async changeSettings(part) {
    app.settings = await app.api("/api/settings", { method: "PATCH", json: part });
    app.emit("settings");
    return app.settings;
  },
  async refreshEngines() {
    clearTimeout(enginesTimer);
    const lang = app.lang;
    const engines = await app.api(`/api/engines?lang=${lang}`);
    if (lang !== app.lang) return;
    // Whose list this is: dictation must not take another language's model.
    engines.lang = lang;
    const changed = JSON.stringify(engines) !== JSON.stringify(app.engines);
    app.engines = engines;
    if (changed) app.emit("engines");
    clearTimeout(enginesTimer);
    if ([...engines.speech, ...engines.assistant].some((m) => m.progress != null)) {
      enginesTimer = setTimeout(() => app.refreshEngines().catch(app.report), 1000);
    }
  },
  async run(id, args = {}) {
    const action = byId(id);
    try {
      if (!action || (action.when && !action.when(app))) throw new Error("That cannot be done right now.");
      const said = await action.run(app, args);
      if (said) app.message(said, { kind: "done" });
    } catch (e) {
      app.report(e);
    }
  },
  show(panel) {
    const [name, section] = panel.split("/");
    const panels = {
      palette: () => showPalette(app),
      find: () => app.find.open(),
      settings: () => app.settingsPanel.show(section),
      library: () => app.sidebar.show("library"),
      sidebar: () => app.sidebar.toggle(),
      versions: () => showVersions(app).catch(app.report),
      shortcuts: () => app.keys.sheet(),
      setup: () => app.setup.show().catch(app.report),
    };
    // Nothing is returned: a caller must not wait for a panel to be closed.
    panels[name]?.();
  },
};
let enginesTimer = null;

Object.assign(app, makeNetwork(app));
app.editor = new Editor($("#mount"), {
  onChange: (id) => app.docs.changed(id),
  onSelect: () => app.emit("selection"),
  onChanges: (id) => app.emit("changes", id),
  onPick: (id) => app.emit("pick", id),
});
placeIcons();
app.docs = createDocs(app);
app.view = createView(app);
app.keys = createKeys(app);
app.decorate = app.keys.decorate;
createTabs(app);
createToolbar(app);
app.find = createFind(app);
app.sidebar = createSidebar(app);
createStatus(app);
createZoom(app);
createPlaces(app);
createMic(app);
createEmpty(app);
createSelectionBar(app);
app.settingsPanel = createSettings(app);
app.setup = createSetup(app);
app.editing = createEditing(app);

for (const el of document.querySelectorAll("[data-run]")) el.onclick = () => app.run(el.dataset.run);
$("#file").onchange = (e) => {
  const files = [...e.target.files];
  e.target.value = "";
  app.docs.upload(files);
};
// Dropped files are opened. The editor's own dragging of words is left alone.
const hasFiles = (e) => e.dataTransfer?.types.includes("Files");
for (const type of ["dragover", "drop"]) {
  addEventListener(type, (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.stopPropagation();
    if (type === "drop") app.docs.upload([...e.dataTransfer.files]);
  }, true);
}

// A document in another language needs other models; a right-to-left one is read
// the other way.
let shownLang = "";
app.on("document", () => {
  const rtl = app.languages.find((l) => l.code === app.lang)?.rtl;
  $("#mount").dir = rtl ? "rtl" : "ltr";
  if (shownLang && shownLang !== app.lang) app.refreshEngines().catch(app.report);
  shownLang = app.lang;
});

// What the app's window on a Mac asks of the page.
const FROM_MENU = { new: "new_document", open: "open_document", save: "save", "save-as": "save_as", close: "close_document" };
// Its keys never reach the page, so the guards of shell/keys.js are needed here.
const behindDialog = () => document.querySelector("dialog[open]");
// A field keeps its own undo.
function menuHistory(how) {
  if (document.activeElement?.matches("input, textarea")) document.execCommand(how);
  else if (!behindDialog()) app.editor[how]();
}
window.vocalink = {
  run: (name) => behindDialog() || app.run(FROM_MENU[name] || name),
  undo: () => menuHistory("undo"),
  redo: () => menuHistory("redo"),
};
window.quitApp = () => app.docs.quit().catch(app.report);

async function voice() {
  for (const [name, file, create] of [["dictation", "dictation", "createDictation"], ["reading", "reading", "createReading"], ["assistant", "assistant", "createAssistant"]]) {
    try {
      app[name] = (await import(`./voice/${file}.js`))[create](app);
    } catch (e) {
      console.warn(`no ${name}: ${e.message}`);
      app[name] = null;
    }
  }
  app.emit("dictation");
  app.emit("reading");
}

// Files opened from the Finder while the page is open.
const look = () => !document.hidden && app.docs.takePending().catch(() => {});

async function start() {
  [app.settings, app.languages] = await Promise.all([app.api("/api/settings"), app.api("/api/languages")]);
  await app.refreshEngines();
  await voice();
  app.decorate();
  await app.docs.restore();
  app.sidebar.start();
  app.emit("settings");
  shownLang = app.lang;
  await app.refreshEngines();
  await app.docs.takePending();
  addEventListener("focus", look);
  setInterval(look, 3000);
  document.body.dataset.ready = "1";
  // For the tests, and for looking into a problem.
  window.app = app;
  if (!app.settings.setup_done) await app.setup.show();
}

// VocalInk was started again, and another tab has passed on its secret.
onRenewed(() => app.emit("renewed"));

start().catch((e) => {
  // Nothing is written on a page that did not start, so it can start anew.
  if (e.code === "locked") onRenewed(() => location.reload());
  app.report(e);
});
