// Panels, looks, settings and the program itself.

import { nextCard } from "../core/dialogs.js";
import { inUse, optionOf, valueFor } from "../core/options.js";
import { object, oneOf, quoted, reopen, subject, text } from "./base.js";

const { list, action } = subject();

const PARTS = ["models", "voice", "look", "document", "shortcuts", "editing"];
for (const [id, title, keys, ai, panel = id, word] of [
  ["palette", "All actions", ["mod+K"], { does: "Show the list of everything the app can do." }, undefined, ["mod+shift+K"]],
  ["library", "Library: all your documents", undefined, { does: "Show the library, the list of all documents." }],
  ["sidebar", "Show or hide the sidebar", ["mod+Backslash"], { as: "set_option", args: { option: "sidebar" } }],
  ["versions", "Earlier versions", undefined, { does: "Show earlier versions of this document, to go back to one." }],
  ["settings", "Settings", ["mod+Comma"], { does: "Open the settings, to look at them.", parameters: object({ section: oneOf(...PARTS) }) }],
  ["models", "Language and AI models", undefined, { as: "settings", args: { section: "models" } }, "settings/models"],
  ["shortcuts", "Keyboard shortcuts", ["mod+Slash", "F1"], { does: "Show the list of keyboard shortcuts." }],
  ["setup", "Set up VocalInk", undefined, { does: "Go through the questions of the first start again." }],
]) {
  action({ id, title, keys, ...(word ? { word } : {}), palette: true, effect: "view", ai,
    run: (app, { section }) => void app.show(section ? `${panel}/${section}` : panel) || "" });
}

// Every setting there is, so that a new one needs no action of its own.
const wordsOf = async (app, option, value) => {
  const found = option.kind ? null : (await option.values(app)).find(([v]) => v === value);
  return found ? found[1] : value;
};
const reach = (app, id) => {
  const option = optionOf(id);
  if (!option) throw new Error("There is no such setting.");
  if (option.ai?.never) throw new Error(option.ai.never);
  if (option.ai) throw new Error("That is not changed here.");
  if (option.when && !option.when(app)) throw new Error(`“${option.title}” cannot be changed right now.`);
  return option;
};
// Without a value: the next one, which of two is the other.
async function wanted(app, option, value) {
  if (value !== undefined) return valueFor(app, option, value);
  const all = (await option.values(app)).map(([v]) => v);
  return all[(all.indexOf(option.get(app)) + 1) % all.length];
}

action({
  id: "set_option", title: "Change a setting", effect: "view",
  // Told as one call for each setting, `set_theme {value}`: see actions.js.
  ai: { does: "Change a setting.", parameters: object({ option: text, value: text }, ["option"]) },
  confirm: async (app, args) => {
    const option = reach(app, args.option);
    return option.confirm?.(app, await wanted(app, option, args.value)) || "";
  },
  revert: (app, args) => {
    const option = reach(app, args.option);
    const was = option.get(app), id = option.effect === "document" && app.docs.current?.id;
    return async () => {
      if (id && app.docs.current?.id !== id) await reopen(app, id);
      await option.set(app, was);
    };
  },
  run: async (app, args) => {
    const option = reach(app, args.option);
    const value = await wanted(app, option, args.value);
    await option.set(app, value);
    return `${option.title}: ${await wordsOf(app, option, value) || "none"}`;
  },
});

action({
  id: "own_command", title: "Make a voice command of my own", effect: "view",
  ai: {
    does: "From now on, when the user says one thing, write another: a signature, an address.",
    parameters: object({ say: text, write: text }, ["say", "write"]),
  },
  revert: (app) => {
    const { phrases } = app.settings;
    return () => app.changeSettings({ phrases });
  },
  run: async (app, { say, write }) => {
    if (!say?.trim() || !write?.trim()) throw new Error("Say both: the words to listen for and what to write.");
    const others = (app.settings.phrases || []).filter((p) => p.say.toLocaleLowerCase() !== say.toLocaleLowerCase());
    await app.changeSettings({ phrases: [...others, { say, write }] });
    return `When you say ${quoted(say)}, ${quoted(write)} is written`;
  },
});

action({
  id: "measure_model", title: "Measure the assistant's speed", effect: "view",
  ai: { does: "Measure how fast the assistant model is on this computer." },
  run: (app) => {
    const model = inUse(app);
    if (!model) throw new Error("No assistant model on this computer is in use.");
    // Not waited for: it takes a quarter of a minute, and what is said meanwhile goes first.
    app.api(`/api/models/${encodeURIComponent(model.id)}/measure?lang=${app.lang}`, { method: "POST" }).then(async ({ read, write }) => {
      const words = (n) => (n == null ? "?" : n < 10 ? n.toFixed(1) : Math.round(n));
      app.message(`${model.name} reads ${words(read)} and writes ${words(write)} words a second here.`, { kind: "done" });
      await app.refreshEngines();
    }).catch((e) => e.code === "cancelled" || app.report(e));
    return "Measuring, about 15 seconds";
  },
});

const next = async (app, id, value) => {
  const option = optionOf(id);
  const chosen = await wanted(app, option, value);
  await option.set(app, chosen);
  return chosen;
};

action({
  id: "theme", title: "Change theme", keys: ["mod+shift+D"], palette: true, effect: "view", ai: { as: "set_option", args: { option: "theme" } },
  run: async (app) => `Theme: ${{ auto: "like the computer", light: "light", dark: "dark", sepia: "sepia" }[await next(app, "theme")]}`,
});

action({
  id: "focus_mode", title: "Focus mode", keys: ["mod+shift+F"], palette: true, effect: "view", ai: { as: "set_option", args: { option: "focus" } },
  run: async (app) => void await next(app, "focus") || "",
});

action({
  id: "go_to_card", title: "Go to the newest message", keys: ["F6"], palette: true, effect: "view",
  ai: { does: "Put the keyboard on the newest message of the app." },
  run: () => void nextCard() || "",
});

action({
  id: "quit", title: "Quit VocalInk", palette: true, effect: "outside", ai: { does: "Close the whole app." },
  run: async (app, args, voice) => {
    // It waits for the words on their way, and a spoken instruction is one of them.
    const gone = app.docs.quit();
    if (voice) return void gone.catch(app.report) || "Closing VocalInk";
    await gone;
    return "";
  },
});

export default list;
