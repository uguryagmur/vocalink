// The sidebar: the library and the headings of the document.

import { $, h } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { showRecordings, showTrash } from "./kept.js";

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
      if (d.damaged) return damaged(d);
      const title = d.title || "Untitled";
      return h("li", { class: d.id === app.docs.current?.id ? "on" : "" },
        h("button", { class: "item", onclick: () => app.docs.open(d.id).catch(app.report) },
          h("span", { class: "name", title }, h("span", { dir: "auto" }, title), d.unsaved && h("span", { class: "dot", title: "Not saved" })),
          h("small", {}, when(d.modified), d.home.kind === "file" ? " · " + d.home.path.split("/").at(-1) : d.home.kind === "draft" ? " · draft" : "")),
        h("button", { class: "plain small trash", "aria-label": `Delete ${title}`, title: "Move to the trash", onclick: () => app.docs.remove(d.id).catch(app.report) }, icon("trash")));
    }));
    $("#library-empty").hidden = found.length > 0;
    $("#library-empty").textContent = docs.length ? "Nothing found." : "Nothing written yet.";
  }

  // Its file cannot be read; an earlier version of it may.
  function damaged(d) {
    return h("li", { class: "damaged" },
      h("span", { class: "item" }, h("span", { class: "name" }, "A damaged document"),
        h("small", {}, d.versions ? "It cannot be read." : "It cannot be read, and has no earlier version.")),
      d.versions > 0 && h("button", { class: "link", onclick: () => restore(d.id).catch(app.report) }, "Bring back"));
  }
  async function restore(id) {
    const [newest] = await app.api(`/api/docs/${id}/versions`);
    await app.api(`/api/docs/${id}/versions/${newest}`, { method: "POST" });
    await app.docs.open(id);
  }

  function renderOutline() {
    const headings = app.editor.chapters();
    $("#outline").replaceChildren(...headings.map((o) => h("li", {},
      h("button", {
        class: "item h" + o.level, dir: "auto",
        onclick: () => {
          app.editor.select({ from: o.from });
          app.editor.focus();
          document.getSelection().anchorNode?.parentElement?.scrollIntoView({ block: "start" });
        },
      }, h("span", { class: "text" }, o.text || "(empty heading)"), h("small", { dir: "ltr", title: `${o.words.toLocaleString()} words` }, " ", o.words.toLocaleString(), h("span", { class: "sr-only" }, " words"))))));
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
  $("#deleted").onclick = () => showTrash(app).catch(app.report);
  $("#unwritten").onclick = () => showRecordings(app).catch(app.report);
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
