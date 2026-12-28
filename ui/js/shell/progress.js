// Words written, day by day, and the pop-over at the word count. Only typed and
// dictated words count: what is pasted, dropped or opened is not written here.
// Kept in this computer's browser only.

import { $, h } from "../core/dom.js";

const WORDS_A_MINUTE = 230;
const DAYS = 14, KEPT = 60;

export const readingTime = (words) => `${Math.ceil(words / WORDS_A_MINUTE)} min read`;
const key = (date) => `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
const plural = (n) => `${n.toLocaleString()} word${n === 1 ? "" : "s"}`;

export function createProgress(app) {
  // The words of the shown document when they were last counted.
  let last = null;

  function days() {
    try {
      return JSON.parse(app.prefs.get("progress")) || {};
    } catch {
      return {};
    }
  }
  const today = () => days()[key(new Date())] || 0;

  // From here on: what is there now was not written.
  function rebase() {
    const doc = app.docs.current;
    last = doc && { id: doc.id, words: app.editor.stats().words };
  }

  // Adds what was written since the last count to today. Returns the words now.
  function count() {
    const doc = app.docs.current;
    if (!doc) return 0;
    const words = app.editor.stats().words;
    if (last?.id === doc.id && words !== last.words) {
      const all = days();
      const day = key(new Date());
      all[day] = Math.max(0, (all[day] || 0) + words - last.words);
      app.prefs.set("progress", JSON.stringify(Object.fromEntries(Object.entries(all).sort().slice(-KEPT))));
    }
    last = { id: doc.id, words };
    return words;
  }

  for (const type of ["paste", "cut", "drop"]) {
    $("#mount").addEventListener(type, () => {
      count();
      setTimeout(rebase);
    }, true);
  }

  const panel = $("#progress");
  function render() {
    const words = count();
    const stats = app.editor.stats();
    const all = days();
    const goal = +app.prefs.get("goal") || 0;
    const past = Array.from({ length: DAYS }, (_, i) => {
      const date = new Date();
      date.setDate(date.getDate() - (DAYS - 1 - i));
      return { date, words: all[key(date)] || 0 };
    });
    const top = Math.max(goal, ...past.map((d) => d.words), 1);
    const total = past.reduce((n, d) => n + d.words, 0);
    const written = past.filter((d) => d.words).length;
    panel.replaceChildren(...[
      h("h2", {}, "Today"),
      h("p", { class: "today" }, h("b", {}, today().toLocaleString()), goal ? ` of ${plural(goal)}` : today() === 1 ? " word written" : " words written"),
      goal > 0 && h("meter", { min: "0", max: "1", value: Math.min(1, today() / goal), "aria-label": "Today's goal" }),
      h("div", { class: "chart", role: "img", "aria-label": `Last two weeks: ${plural(total)} on ${written} day${written === 1 ? "" : "s"}` },
        past.map((d) => h("span", { class: goal && d.words >= goal ? "met" : "", title: `${d.date.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" })}: ${plural(d.words)}`, style: `--h: ${d.words / top}` }))),
      h("p", { class: "muted" }, `Last two weeks: ${plural(total)}`),
      h("p", {}, `This document: ${plural(words)}, ${stats.characters.toLocaleString()} characters, ${readingTime(words)}.`),
      h("div", { class: "buttons" }, h("button", { onclick: () => (panel.hidePopover(), $("#goal").click()) }, goal ? "Change the goal" : "Set a goal")),
      h("small", { class: "muted" }, "Counted on this computer only. Pasted and opened text does not count."),
    ].filter(Boolean));
  }
  panel.addEventListener("beforetoggle", (e) => e.newState === "open" && render());

  return { count, rebase, today };
}
