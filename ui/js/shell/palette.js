// mod+K: every action, open document and heading, found by a few letters.

import { dialog } from "../core/dialogs.js";
import { h } from "../core/dom.js";
import { keysLabel, keysOf } from "./keys.js";
import { showRecordings, showTrash } from "./kept.js";

// How well the letters of `query` are found in `text`, in order; -1 if not all.
export function score(query, text) {
  const hay = text.toLocaleLowerCase();
  let total = 0, at = -1;
  for (const letter of query.toLocaleLowerCase().replaceAll(" ", "")) {
    const next = hay.indexOf(letter, at + 1);
    if (next < 0) return -1;
    // Letters in a row and at the start of words count most.
    total += next === at + 1 ? 5 : next === 0 || hay[next - 1] === " " ? 4 : 1;
    at = next;
  }
  return total - hay.length / 100;
}

// What people look for most comes first; the rest keeps its order.
const FIRST = ["new_document", "open_document", "save", "save_as", "toggle_dictation", "read_aloud", "find", "library", "settings", "models"];
const place = (a) => (FIRST.indexOf(a.id) + 1 || FIRST.length + 1);

function entries(app) {
  const word = app.keys.word();
  const actions = app.actions.filter((a) => a.palette && a.id !== "palette" && (!a.when || a.when(app)))
    .sort((a, b) => place(a) - place(b))
    .flatMap((a) => [a.base === false ? [] : a, a.variants || []].flat().map((entry) =>
      ({ text: entry.title, keys: keysLabel(keysOf(entry, word)), run: () => app.run(a.id, entry.args) })));
  const docs = app.docs.tabs.filter((d) => d.id !== app.docs.current?.id)
    .map((d) => ({ text: "Go to: " + (d.title || "Untitled"), keys: [], run: () => app.docs.show(d.id) }));
  const headings = app.docs.current ? app.editor.outline().map((o) => ({
    text: "Heading: " + o.text, keys: [], run: () => {
      app.editor.select({ from: o.from });
      app.editor.focus();
    },
  })) : [];
  const kept = [["Recently deleted documents", showTrash], ["Recordings not written down", showRecordings]]
    .map(([text, show]) => ({ text, keys: [], run: () => show(app) }));
  // Also without dragging the tabs.
  const at = app.docs.tabs.findIndex((d) => d.id === app.docs.current?.id);
  const moves = [["Move tab left", at - 1], ["Move tab right", at + 1]].filter(([, to]) => at >= 0 && to >= 0 && to < app.docs.tabs.length)
    .map(([text, to]) => ({ text, keys: [], run: () => app.docs.move(app.docs.current.id, to) }));
  return [...actions, ...kept, ...moves, ...docs, ...headings];
}

export function showPalette(app) {
  const all = entries(app);
  return dialog({ title: "Command palette", className: "palette" }, (el, close) => {
    let found = all, at = 0;
    const input = h("input", { type: "text", autofocus: true, placeholder: "What do you want to do?", "aria-label": "Search actions, documents and headings",
      role: "combobox", "aria-expanded": "true", "aria-controls": "palette-list", spellcheck: "false" });
    const list = h("ul", { id: "palette-list", role: "listbox" });
    const run = (entry) => {
      close();
      // After the dialog has given the page its focus back.
      if (entry) setTimeout(() => Promise.resolve(entry.run()).catch(app.report));
    };
    function mark() {
      [...list.children].forEach((li, i) => li.setAttribute("aria-selected", String(i === at)));
      const on = list.children[at];
      on?.scrollIntoView({ block: "nearest" });
      if (on) input.setAttribute("aria-activedescendant", on.id);
    }
    function render() {
      const query = input.value.trim();
      found = query ? all.map((e) => [score(query, e.text), e]).filter(([s]) => s >= 0).sort((a, b) => b[0] - a[0]).map(([, e]) => e) : all;
      at = 0;
      list.replaceChildren(...found.map((entry, i) => h("li", { role: "option", id: "palette-" + i, onclick: () => run(entry), onmousemove: () => at !== i && ((at = i), mark()) },
        h("span", { dir: "auto" }, entry.text), h("span", { class: "keys" }, entry.keys.slice(0, 1).map((k) => h("kbd", {}, k))))));
      if (!found.length) list.replaceChildren(h("li", { class: "none" }, "Nothing found."));
      mark();
    }
    input.oninput = render;
    input.onkeydown = (e) => {
      const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (by && found.length) at = (at + by + found.length) % found.length;
      else if (e.key !== "Enter") return;
      // Also for Enter: it must not go on to press what gets the focus back.
      e.preventDefault();
      if (e.key === "Enter") return run(found[at]);
      mark();
    };
    // A click beside it closes.
    el.addEventListener("click", (e) => e.target === el && close());
    el.append(input, list);
    render();
  });
}
