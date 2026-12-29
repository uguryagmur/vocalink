// Looks while writing: theme, zoom, focus mode, typewriter scrolling.

import { $, onPage } from "../core/dom.js";

export const THEMES = [["auto", "Match the computer"], ["light", "Light"], ["dark", "Dark"], ["sepia", "Sepia"]];

export function createView(app) {
  const root = document.documentElement;
  const dark = matchMedia("(prefers-color-scheme: dark)");
  // The paragraph being written stays clear while the others are dimmed.
  const dim = document.head.appendChild(document.createElement("style"));

  // Media queries know nothing of the interface size: their limits grow with it.
  const limits = new Map();
  function resize(size) {
    root.style.setProperty("--size", size);
    for (const sheet of document.styleSheets) {
      for (const rule of sheet.cssRules) {
        if (!(rule instanceof CSSMediaRule)) continue;
        if (!limits.has(rule)) limits.set(rule, rule.media.mediaText);
        const scaled = limits.get(rule).replace(/(-(?:width|height): )(\d+)px/g, (_, name, px) => name + Math.round(px * size) + "px");
        if (rule.media.mediaText !== scaled) rule.media.mediaText = scaled;
      }
    }
  }

  // A browser may send what is written to its maker to check the spelling: off
  // there, until the user says so. The app's own window checks on the computer.
  function spelling() {
    const on = app.settings?.window !== false || app.prefs.get("spelling") === "1";
    for (const el of [document.body, $("#mount .vi-page")]) {
      if (el && el.getAttribute("spellcheck") !== String(on)) el.setAttribute("spellcheck", String(on));
    }
  }
  // The editor sets its own attribute anew with each document.
  new MutationObserver(spelling).observe($("#mount"), { subtree: true, attributeFilter: ["spellcheck"] });

  function apply() {
    const theme = app.prefs.get("theme") || "auto";
    root.dataset.theme = theme === "auto" ? (dark.matches ? "dark" : "light") : theme;
    document.body.classList.toggle("focus", app.prefs.get("focus") === "1");
    document.body.classList.toggle("no-sidebar", app.prefs.get("sidebar") !== "1");
    document.body.classList.toggle("typewriter", app.prefs.get("typewriter") === "1");
    $("#mount").style.zoom = app.prefs.get("zoom") || 1;
    root.classList.toggle("vi-mono", app.prefs.get("mono") === "1");
    resize(+app.prefs.get("size") || 1);
    spelling();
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
      if (Math.abs(off) > 4) scroller.scrollTop += onPage({ top: off }).top;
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
