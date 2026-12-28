// The sidebar: the library and the headings of the document.

import { $, h } from "../core/dom.js";
import { icon } from "../core/icons.js";

export function when(ms) {
  const date = new Date(ms);
  const today = new Date().toDateString() === date.toDateString();
  return today ? date.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : date.toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" });
}

export function createSidebar(app) {
  let part = "library", docs = [], timer = null;
  const search = $("#search");
  const shown = () => !document.body.classList.contains("no-sidebar");

  function renderLibrary() {
    const wanted = search.value.trim().toLocaleLowerCase();
    const found = docs.filter((d) => (d.title || "Untitled").toLocaleLowerCase().includes(wanted));
    $("#library").replaceChildren(...found.map((d) => {
      const title = d.title || "Untitled";
      return h("li", { class: d.id === app.docs.current?.id ? "on" : "" },
        h("button", { class: "item", onclick: () => app.docs.open(d.id).catch(app.report) },
          h("span", { class: "name", title }, h("span", {}, title), d.unsaved && h("span", { class: "dot", title: "Not saved" })),
          h("small", {}, when(d.modified), d.home.kind === "file" ? " · " + d.home.path.split("/").at(-1) : d.home.kind === "draft" ? " · draft" : "")),
        h("button", { class: "plain small trash", "aria-label": `Delete ${title}`, title: "Move to the trash", onclick: () => app.docs.remove(d.id).catch(app.report) }, icon("trash")));
    }));
    $("#library-empty").hidden = found.length > 0;
    $("#library-empty").textContent = docs.length ? "Nothing found." : "Nothing written yet.";
  }

  function renderOutline() {
    const headings = app.editor.outline();
    $("#outline").replaceChildren(...headings.map((o) => h("li", {},
      h("button", {
        class: "item h" + o.level,
        onclick: () => {
          app.editor.select({ from: o.from });
          app.editor.focus();
          document.getSelection().anchorNode?.parentElement?.scrollIntoView({ block: "start" });
        },
      }, o.text || "(empty heading)"))));
    $("#outline-empty").hidden = headings.length > 0;
  }

  async function refresh() {
    clearTimeout(timer);
    timer = null;
    if (!shown()) return;
    if (part === "outline") return renderOutline();
    docs = await app.api("/api/docs");
    renderLibrary();
  }
  const soon = () => (timer ||= setTimeout(() => refresh().catch(app.report), 500));

  function choose(name) {
    part = name;
    for (const b of document.querySelectorAll("#sidebar [data-part]")) b.setAttribute("aria-selected", String(b.dataset.part === name));
    $("#library-part").hidden = name !== "library";
    $("#outline-part").hidden = name !== "outline";
    refresh().catch(app.report);
  }
  for (const b of document.querySelectorAll("#sidebar [data-part]")) b.onclick = () => choose(b.dataset.part);
  search.oninput = renderLibrary;
  app.on("documents", soon);
  app.on("changed", soon);
  app.on("document", soon);

  return {
    toggle() {
      app.view.toggle("sidebar");
      choose(part);
    },
    show(name) {
      if (!shown()) app.view.set("sidebar", "1");
      choose(name);
      if (name === "library") search.focus();
    },
    start: () => choose(part),
  };
}
