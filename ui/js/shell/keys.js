// The keyboard: keys come from the actions.
// "mod+shift+K": mod is ⌘ on a Mac and Ctrl elsewhere, ctrl is a Mac's Control.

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

export function keyLabel(combo) {
  const parts = normal(combo).split("+");
  const key = parts.pop();
  const shown = { Escape: "Esc", Period: ".", Comma: ",", Slash: "/", Backslash: "\\", ArrowUp: "↑", ArrowDown: "↓", PageUp: "PgUp", PageDown: "PgDn" }[key] || key;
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
  // "/" is Shift+7 on a Turkish Q keyboard, and ⇧, and ⇧. print ; and : there.
  if (e.key === "/") [key, shift] = ["Slash", false];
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
  // Everything that has keys. An action may have `variants`: more keys, each
  // running it with arguments, and those keys are then the variant's.
  function shortcuts() {
    return app.actions.flatMap((a) => {
      const variants = (a.variants || []).map((v) => ({ ...v, when: a.when, run: () => app.run(a.id, v.args) }));
      const theirs = new Set(variants.flatMap((v) => v.keys.map(normal)));
      const keys = (a.keys || []).filter((k) => !theirs.has(normal(k)));
      return [...(keys.length ? [{ ...a, keys, run: () => app.run(a.id) }] : []), ...variants];
    });
  }

  addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    const combo = pressed(e);
    if (!combo) return;
    // The editor takes Escape for itself, so it counts even then.
    if (e.defaultPrevented && combo !== "Escape") return;
    // Nothing fires behind a dialog.
    if (document.querySelector("dialog[open]")) return;
    // A field keeps its own undo and formatting keys.
    if (e.target.matches?.("input, textarea") && /^mod\+(shift\+)?[ZYBIU]$/.test(combo)) return;
    const found = shortcuts().find((s) => s.keys.map(normal).includes(combo) && (!s.when || s.when(app)));
    if (!found) {
      if (combo === "Escape") app.find.close();
      return;
    }
    e.preventDefault();
    if (!e.repeat) Promise.resolve(found.run()).catch(app.report);
  });

  // Held down, whatever is said is an instruction. Not a key with ⌘: a Mac does
  // not tell when such a key is let go.
  let held = false;
  const instruct = (on) => {
    if (held === on) return;
    held = on;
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

  // The list of all of them.
  function table() {
    return h("table", { class: "shortcuts" }, shortcuts().filter((s) => keysLabel(s.keys).length).map((s) =>
      h("tr", {}, h("td", {}, s.title), h("td", {}, keysLabel(s.keys).map((k) => h("kbd", {}, k))))),
      h("tr", {}, h("td", {}, "Hold: what you say is an instruction"), h("td", {}, h("kbd", {}, keyLabel("alt+shift+Space")))));
  }

  // Controls say which keys do the same.
  function decorate(root = document) {
    for (const el of root.querySelectorAll("[data-action], [data-tip]")) {
      const action = app.actions.find((a) => a.id === el.dataset.action);
      const tip = el.dataset.tip || action?.title;
      if (!tip) continue;
      const keys = keysLabel(action?.keys);
      el.title = keys.length ? `${tip} (${keys.join(", ")})` : tip;
    }
  }

  const sheet = () => dialog({ title: "Keyboard shortcuts", className: "ask sheet" }, (el, close) => {
    el.append(h("h2", {}, "Keyboard shortcuts"), table(), h("div", { class: "buttons" }, h("button", { autofocus: true, onclick: () => close() }, "Close")));
  });

  return { table, decorate, sheet };
}
