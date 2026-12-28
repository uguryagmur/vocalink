// Looks while writing: theme, zoom, focus mode, typewriter scrolling.

import { $ } from "../core/dom.js";

export const THEMES = [["auto", "Match the computer"], ["light", "Light"], ["dark", "Dark"], ["sepia", "Sepia"]];

export function createView(app) {
  const root = document.documentElement;
  const dark = matchMedia("(prefers-color-scheme: dark)");
  // The paragraph being written stays clear while the others are dimmed.
  const dim = document.head.appendChild(document.createElement("style"));

  function apply() {
    const theme = app.prefs.get("theme") || "auto";
    root.dataset.theme = theme === "auto" ? (dark.matches ? "dark" : "light") : theme;
    document.body.classList.toggle("focus", app.prefs.get("focus") === "1");
    document.body.classList.toggle("no-sidebar", app.prefs.get("sidebar") !== "1");
    document.body.classList.toggle("typewriter", app.prefs.get("typewriter") === "1");
    $("#mount").style.zoom = app.prefs.get("zoom") || 1;
    root.classList.toggle("vi-mono", app.prefs.get("mono") === "1");
    follow();
  }
  // Also after an action changed a choice itself.
  app.on("settings", apply);
  function set(key, value) {
    app.prefs.set(key, value);
    app.emit("settings");
  }

  let pending = 0;
  function follow() {
    pending ||= requestAnimationFrame(() => {
      pending = 0;
      const page = $("#mount .vi-page");
      // Gone once VocalInk has stopped.
      if (!page) return;
      const selection = getSelection();
      let block = selection.anchorNode;
      while (block && block.parentNode !== page) block = block.parentNode;
      const focusing = document.body.classList.contains("focus");
      const at = block ? [...page.children].indexOf(block) + 1 : 0;
      dim.textContent = focusing && at ? `body.focus .vi-page > :nth-child(${at}) { opacity: 1; }` : "";
      if (app.prefs.get("typewriter") !== "1" || !block || !page.contains(document.activeElement) || !selection.rangeCount) return;
      let box = selection.getRangeAt(0).getBoundingClientRect();
      // An empty line has a cursor without a box of its own.
      if (!box.height) box = (block.nodeType === 1 ? block : block.parentElement).getBoundingClientRect();
      const scroller = $("#scroll");
      const frame = scroller.getBoundingClientRect();
      const off = box.top + box.height / 2 - (frame.top + frame.height * 0.45);
      if (Math.abs(off) > 4) scroller.scrollTop += off;
    });
  }

  dark.addEventListener("change", apply);
  app.on("selection", follow);
  app.on("document", follow);
  apply();

  return {
    apply,
    set,
    toggle: (key) => set(key, app.prefs.get(key) === "1" ? "0" : "1"),
    cycleTheme() {
      const at = THEMES.findIndex(([id]) => id === (app.prefs.get("theme") || "auto"));
      const [id, label] = THEMES[(at + 1) % THEMES.length];
      set("theme", id);
      app.message("Theme: " + label);
    },
  };
}
