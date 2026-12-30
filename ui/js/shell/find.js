// Find and replace, above the page.

import { $ } from "../core/dom.js";
import { around } from "../editor/highlights.js";

export function createFind(app) {
  const bar = $("#findbar"), query = $("#find-text"), replacement = $("#replace-text"), cased = $("#find-case"), whole = $("#find-whole");
  let found = [], at = -1;
  // A search that waits for a pause in typing: in a novel it takes a while.
  let waiting = null, timer = 0;
  // In a short document nothing needs to wait.
  const PAUSE = 300, SHORT = 20000;
  function soon(run) {
    clearTimeout(timer);
    waiting = run;
    if (app.editor.size < SHORT) now();
    else timer = setTimeout(now, PAUSE);
  }
  // What acts on the found places looks first.
  function now() {
    clearTimeout(timer);
    const run = waiting;
    waiting = null;
    run?.();
  }

  function count() {
    $("#find-count").textContent = !query.value ? "" : found.length ? `${at + 1} of ${found.length}` : "Not found";
  }
  function paint(scroll) {
    app.editor.highlightAll({ find: around(found, at), current: at >= 0 ? [found[at]] : [] }, { scroll: scroll && "current" });
    count();
  }
  // Looks again; `near` is where the chosen one should be at or after.
  function search(near, scroll = true) {
    clearTimeout(timer);
    waiting = null;
    found = query.value && app.docs.current ? app.editor.find(query.value, { matchCase: cased.checked, whole: whole.checked }) : [];
    at = found.findIndex((r) => r.from >= near);
    if (at < 0 && found.length) at = 0;
    paint(scroll);
  }
  function step(by) {
    now();
    if (!found.length) return;
    at = (at + by + found.length) % found.length;
    paint(true);
  }

  function replace(all) {
    now();
    if (at < 0) return;
    const targets = all ? [...found].reverse() : [found[at]];
    const from = targets[0].from;
    app.editor.edit((tr) => {
      for (const r of targets) tr.insertText(replacement.value, r.from, r.to);
    });
    search(all ? 0 : from + replacement.value.length);
    if (all) app.message(`Replaced ${targets.length} place${targets.length === 1 ? "" : "s"}.`, { kind: "done" });
  }

  function close() {
    if (bar.hidden) return;
    now();
    bar.hidden = true;
    const chosen = found[at];
    found = [];
    at = -1;
    if (!app.docs.current) return;
    paint(false);
    if (chosen) app.editor.select(chosen);
    app.editor.focus();
  }

  query.oninput = () => soon(() => search(0));
  cased.onchange = whole.onchange = () => search(0);
  $("#find-next").onclick = () => step(1);
  $("#find-prev").onclick = () => step(-1);
  $("#replace-one").onclick = () => replace(false);
  $("#replace-all").onclick = () => replace(true);
  $("#find-close").onclick = close;
  bar.onkeydown = (e) => {
    if (e.key === "Escape") close();
    else if (e.key === "Enter" && e.target === query) step(e.shiftKey ? -1 : 1);
    else if (e.key === "Enter" && e.target === replacement) replace(false);
    else return;
    e.preventDefault();
  };
  app.on("document", () => !bar.hidden && search(0, false));
  app.on("changed", () => !bar.hidden && soon(() => search(found[at]?.from ?? 0, false)));

  return {
    open() {
      if (!app.docs.current) return;
      bar.hidden = false;
      const selected = app.editor.textAround(100).selection;
      if (selected && !selected.includes("\n")) query.value = selected;
      query.select();
      search(0);
    },
    close,
  };
}
