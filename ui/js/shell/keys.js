// The keyboard: keys come from the actions.
// "mod+shift+K": mod is ⌘ on a Mac and Ctrl elsewhere, ctrl is a Mac's Control.

import { builtIn, GROUPS } from "../actions.js";
import { dialog } from "../core/dialogs.js";
import { h } from "../core/dom.js";

const MAC = /Mac|iPhone|iPad/.test(navigator.platform);

const NAMES = { ",": "Comma", ".": "Period", "/": "Slash", "\\": "Backslash", " ": "Space" };

// One spelling for each combination, whatever the order it was written in.
function normal(combo) {
  const parts = combo.split("+");
  let key = parts.pop();
  key = NAMES[key] || (key.length === 1 ? key.toUpperCase() : key);
  return [...["mod", "ctrl", "alt", "shift"].filter((m) => parts.includes(m)), key].join("+");
}

const SHOWN = {
  Escape: "Esc", Period: ".", Comma: ",", Slash: "/", Backslash: "\\", Equal: "=", Minus: "-", BracketLeft: "[", BracketRight: "]",
  ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→", PageUp: "PgUp", PageDown: "PgDn",
};
// A browser keeps these for itself; the app's own window does not.
const KEPT = ["mod+N", "mod+W", "mod+shift+N", "mod+F4", "F12"];

// The keys of an action or variant on this computer. `word`: Word's keys are chosen.
export function keysOf(entry, word) {
  const own = (MAC && entry.mac) || entry.keys || [];
  return word ? (MAC && entry.wordMac) || entry.word || own : own;
}

export function keyLabel(combo) {
  const parts = normal(combo).split("+");
  const key = parts.pop();
  const shown = SHOWN[key] || key;
  const mods = MAC ? { mod: "⌘", ctrl: "⌃", alt: "⌥", shift: "⇧" } : { mod: "Ctrl+", ctrl: "Ctrl+", alt: "Alt+", shift: "Shift+" };
  // Control alone is another key than ⌘ only on a Mac.
  return parts.filter((p) => MAC || p !== "ctrl").map((p) => mods[p]).join("") + shown;
}
const usable = (combo) => MAC || !normal(combo).split("+").includes("ctrl");
export const keysLabel = (keys = []) => keys.filter(usable).map(keyLabel);

// The combination pressed, or null when the keys are for typing.
function pressed(e) {
  // AltGr (and Ctrl+Alt on Windows) types characters such as ₺ or @.
  if (e.getModifierState("AltGraph")) return null;
  if (!MAC && e.metaKey) return null;
  if (!MAC && e.ctrlKey && e.altKey && e.key.length === 1 && !/[a-z0-9]/i.test(e.key)) return null;
  let key = e.code, shift = e.shiftKey;
  // With Shift a number key is that number, whatever the layout prints there:
  // "/" or "=" on German, Turkish, Spanish, Italian and Nordic keyboards.
  const number = (MAC ? e.metaKey : e.ctrlKey) && shift && /^Digit\d$/.test(e.code);
  // "/" is Shift+7 on a Turkish Q keyboard, and ⇧, and ⇧. print ; and : there.
  // "=" and "+" move around as much; Word means them by what is printed.
  if (number) key = e.code.at(-1);
  // Ctrl+Minus is the zoom: where "-" is printed, not where US keyboards have it.
  else if (e.key === "-" || e.key === "_") key = "Minus";
  else if (e.key === "/") [key, shift] = ["Slash", false];
  else if (e.key === "=") [key, shift] = ["Equal", false];
  else if (e.key === "+") [key, shift] = ["Equal", true];
  else if (shift && e.key === ";") key = "Comma";
  else if (shift && e.key === ":" && e.code !== "Semicolon") key = "Period";
  // Letters follow the keyboard layout; with ⌥ the Mac reports another character.
  else if (/^[a-z]$/i.test(e.key)) key = e.key.toUpperCase();
  else if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3);
  else if (/^(Digit|Numpad)\d$/.test(e.code)) key = e.code.at(-1);
  else if (e.key === "Escape") key = "Escape";
  // Punctuation by what the key prints; otherwise by where the key is.
  else if (e.key === ",") key = "Comma";
  else if (e.key === ".") key = "Period";
  const mods = [(MAC ? e.metaKey : e.ctrlKey) && "mod", MAC && e.ctrlKey && "ctrl", e.altKey && "alt", shift && "shift"];
  return [...mods.filter(Boolean), key].join("+");
}

export function createKeys(app) {
  const word = () => app.prefs.get("word_keys") === "1";

  // Everything that can have keys, with those it has now. An action may have
  // `variants`: more keys, each running it with arguments, and those keys are
  // then the variant's.
  function shortcuts() {
    const chosen = word();
    return app.actions.flatMap((a) => {
      const variants = (a.variants || []).map((v) => ({ ...v, id: a.id, group: a.group, edits: a.edits, when: a.when, keys: keysOf(v, chosen), run: () => app.run(a.id, v.args) }));
      const theirs = new Set(variants.flatMap((v) => v.keys.map(normal)));
      const keys = keysOf(a, chosen).filter((k) => !theirs.has(normal(k)));
      return [...(keys.length ? [{ ...a, keys, run: () => app.run(a.id) }] : []), ...variants];
    });
  }

  function press(e) {
    if (e.isComposing) return;
    const combo = pressed(e);
    if (!combo) return;
    // The editor takes Escape for itself, so it counts even then; it is looked
    // at last. Everything else is taken before the editor or the browser act.
    if ((combo === "Escape") !== (e.eventPhase === Event.BUBBLING_PHASE)) return;
    // Nothing fires behind a dialog.
    if (document.querySelector("dialog[open]")) return;
    const found = shortcuts().find((s) => s.keys.filter(usable).map(normal).includes(combo) && (!s.when || s.when(app)));
    if (!found) {
      if (combo === "Escape") app.find.close();
      return;
    }
    // A field keeps its own undo and editing keys.
    if (found.edits && e.target.matches?.("input, textarea")) return;
    e.preventDefault();
    if (combo !== "Escape") e.stopPropagation();
    if (!e.repeat) Promise.resolve(found.run()).catch(app.report);
  }
  addEventListener("keydown", press, true);
  addEventListener("keydown", press);

  // Held down, whatever is said is an instruction. Not a key with ⌘: a Mac does
  // not tell when such a key is let go.
  let held = false;
  const instruct = (on) => {
    if (held === on) return;
    held = on;
    app.emit("instruction", on);
    app.run("toggle_dictation", { instruction: on });
  };
  addEventListener("keydown", (e) => {
    if (e.code !== "Space" || !e.altKey || !e.shiftKey || e.ctrlKey || e.metaKey) return;
    if (document.querySelector("dialog[open]")) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    if (!e.repeat) instruct(true);
  }, true);
  addEventListener("keyup", (e) => ["Space", "AltLeft", "AltRight", "ShiftLeft", "ShiftRight"].includes(e.code) && instruct(false));
  addEventListener("blur", () => instruct(false));

  // Every row of the list: {group, title, keys}.
  function rows() {
    const hold = { group: "Speaking and listening", title: "Hold: what you say is an instruction", keys: ["alt+shift+Space"] };
    // shell/selbar.js
    const bar = { group: "Editing", title: "Go to the bar at selected text", keys: ["alt+F10"] };
    const system = builtIn.map((b) => ({ ...b, keys: keysOf(b) }));
    return [...shortcuts(), hold, bar, ...system].filter((s) => keysLabel(s.keys).length);
  }

  // The list of all of them, under headings and with a field to search it.
  function table() {
    const body = h("table", { class: "shortcuts" });
    const search = h("input", { type: "search", class: "shortcut-search", placeholder: "Search shortcuts", "aria-label": "Search shortcuts", spellcheck: "false" });
    const fill = () => {
      const wanted = search.value.trim().toLocaleLowerCase();
      const all = rows().filter((s) => `${s.title} ${s.group} ${keysLabel(s.keys).join(" ")}`.toLocaleLowerCase().includes(wanted));
      const kept = (s) => !window.ipc && keysLabel(s.keys.filter((k) => KEPT.includes(normal(k)))).join(", ");
      body.replaceChildren(...Object.keys(GROUPS).flatMap((group) => {
        const some = all.filter((s) => s.group === group);
        return some.length ? [
          h("tr", {}, h("th", { colspan: "2", scope: "colgroup" }, group)),
          ...some.map((s) => h("tr", {}, h("td", {}, s.title, kept(s) && h("small", {}, `A browser may keep ${kept(s)} for itself; it works in the VocalInk window.`)),
            h("td", {}, keysLabel(s.keys).map((k) => h("kbd", {}, k))))),
        ] : [];
      }));
      if (!all.length) body.replaceChildren(h("tr", {}, h("td", {}, "Nothing found.")));
    };
    search.oninput = fill;
    fill();
    const box = h("div", {}, search, body);
    box.fill = fill;
    return box;
  }

  // Controls say which keys do the same. data-variant: the argument of one.
  function decorate(root = document) {
    for (const el of root.querySelectorAll("[data-action], [data-tip]")) {
      const action = app.actions.find((a) => a.id === el.dataset.action);
      const variant = action?.variants?.find((v) => Object.values(v.args).map(String).includes(el.dataset.variant));
      const tip = el.dataset.tip || variant?.title || action?.title;
      if (!tip) continue;
      const entry = el.dataset.variant ? variant : action;
      const keys = entry ? keysLabel(keysOf(entry, word())) : [];
      el.title = keys.length ? `${tip} (${keys.join(", ")})` : tip;
    }
  }
  app.on("settings", () => decorate());

  const sheet = () => dialog({ title: "Keyboard shortcuts", className: "ask sheet" }, (el, close) => {
    const list = table();
    const words = h("label", { class: "check" }, h("input", {
      type: "checkbox", checked: word(), onchange: (e) => {
        app.prefs.set("word_keys", e.target.checked ? "1" : "0");
        app.emit("settings");
        list.fill();
      },
    }), h("span", {}, "Use Word's keys", h("small", {}, "Where VocalInk has a key of its own, Word's meaning wins, and VocalInk's gets another one.")));
    el.append(h("h2", {}, "Keyboard shortcuts"), words, list, h("div", { class: "buttons" }, h("button", { onclick: () => close() }, "Close")));
    list.querySelector("input").autofocus = true;
  });

  return { table, decorate, sheet, shortcuts: rows, word };
}
