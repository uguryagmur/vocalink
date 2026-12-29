// The open documents as tabs.

import { $, h } from "../core/dom.js";
import { icon } from "../core/icons.js";

export function createTabs(app) {
  const list = $("#tabs");
  let dragged = null;

  const select = (id) => app.docs.show(id);
  const closeTab = (id) => app.docs.close(id).catch(app.report);

  function tab(doc, at, currentId) {
    const on = doc.id === currentId;
    const title = doc.title || "Untitled";
    return h("div", { class: "tab" + (on ? " on" : "") + (doc.unsaved ? " unsaved" : ""), "data-id": doc.id, draggable: "true",
      onmousedown: (e) => e.button === 1 && e.preventDefault(),
      onauxclick: (e) => e.button === 1 && closeTab(doc.id),
      ondragstart: (e) => {
        dragged = doc.id;
        e.dataTransfer.setData("text/x-vocalink-tab", doc.id);
      },
      ondragend: () => (dragged = null),
      ondragover: (e) => dragged && e.preventDefault(),
      ondrop: (e) => {
        if (!dragged) return;
        e.preventDefault();
        app.docs.move(dragged, at);
      },
    },
      h("button", {
        role: "tab", class: "name", "aria-selected": String(on), tabindex: on ? "0" : "-1",
        title: doc.home.kind === "file" ? doc.home.path : title,
        "aria-keyshortcuts": "Alt+Shift+ArrowLeft Alt+Shift+ArrowRight",
        onclick: () => select(doc.id),
        ondblclick: () => app.run("rename_document"),
        onkeydown: (e) => {
          const tabs = app.docs.tabs;
          const to = { ArrowLeft: at - 1, ArrowRight: at + 1, Home: 0, End: tabs.length - 1 }[e.key];
          if (to === undefined || e.ctrlKey || e.metaKey) return;
          // With Alt and Shift the tab itself moves; dragging is not for everybody.
          if (e.altKey && e.shiftKey && e.key.startsWith("Arrow")) {
            e.preventDefault();
            if (to >= 0 && to < tabs.length) app.docs.move(doc.id, to);
            return;
          }
          if (e.altKey) return;
          e.preventDefault();
          select(tabs[(to + tabs.length) % tabs.length].id);
          list.querySelector("[aria-selected=true]")?.focus();
        },
      }, h("span", { dir: "auto" }, title), doc.unsaved && h("span", { class: "dot", "aria-label": "not saved", title: "Not saved" })),
      h("button", { class: "shut", "aria-label": `Close ${title}`, title: "Close", tabindex: on ? "0" : "-1", onclick: () => closeTab(doc.id) }, icon("close")));
  }

  // The open tab is never cut off, also after a title grew or the window shrank.
  function reveal() {
    const on = list.querySelector(".tab.on");
    on?.scrollIntoView({ block: "nearest", inline: "nearest" });
    return on;
  }
  new ResizeObserver(reveal).observe(list);

  let shown = "";
  function render() {
    const tabs = app.docs.tabs;
    const currentId = app.docs.current?.id;
    // Typing must not rebuild what has not changed.
    const state = JSON.stringify([currentId, tabs.map((d) => [d.id, d.title, d.unsaved, d.home.path])]);
    if (state === shown) return;
    shown = state;
    const focused = list.contains(document.activeElement);
    list.replaceChildren(...tabs.map((d, at) => tab(d, at, currentId)));
    const on = reveal();
    if (focused) on?.querySelector(".name").focus();
    document.title = app.docs.current ? `${app.docs.current.title || "Untitled"} – VocalInk` : "VocalInk";
  }
  list.addEventListener("wheel", (e) => {
    if (!e.deltaX) list.scrollLeft += e.deltaY;
  }, { passive: true });
  app.on("documents", render);
  app.on("document", render);
  app.on("changed", render);
}
