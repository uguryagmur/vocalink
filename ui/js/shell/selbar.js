// A small bar at selected text: the few things one does with a passage. It never
// lies on the selection, goes away while typing and can be switched off.
// Alt+F10 moves to it (shell/keys.js lists the key).

import { dialog } from "../core/dialogs.js";
import { $, h, onPage } from "../core/dom.js";
import { icon } from "../core/icons.js";

const SETTLE = 200, GAP = 8;
// Keys that make or move a selection; every other one is typing.
const MOVES = ["Shift", "Control", "Alt", "Meta", "Home", "End", "PageUp", "PageDown", "F10", "Tab", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"];
const HOW = ["Make it shorter", "Make it friendlier", "Correct the mistakes"];

async function askHow() {
  const title = "Rewrite the selected text";
  return dialog({ title, className: "ask rewrite" }, (el, close) => {
    const field = h("input", { type: "text", "aria-label": "How to rewrite it", placeholder: "Say how, in your own words", autofocus: true });
    const chip = (label, run) => h("button", { type: "button", class: "chip", onclick: run }, label);
    el.append(h("form", {
      onsubmit: (e) => {
        e.preventDefault();
        if (field.value.trim()) close(field.value.trim());
      },
    },
      h("h2", {}, title),
      h("p", { class: "muted" }, "Only the selected text changes, and one Undo brings it back."),
      h("div", { class: "chips" }, HOW.map((how) => chip(how, () => close(how))),
        chip("Translate…", () => {
          field.value = "Translate into ";
          field.focus();
        })),
      field,
      h("div", { class: "buttons" }, h("button", { type: "button", onclick: () => close() }, "Cancel"), h("button", { type: "submit", class: "primary" }, "Rewrite"))));
  });
}

export function createSelectionBar(app) {
  const scroller = $("#scroll"), mount = $("#mount");
  const bar = h("div", { id: "selbar", role: "toolbar", "aria-label": "Selected text", hidden: true });
  document.body.append(bar);
  let timer = null, pressed = false, closed = false;
  // The page's selection when it was last seen: WebKit drops it as soon as a
  // button of the bar has the keyboard, though the editor still has its own.
  let range = null;

  const selected = () => {
    if (range && bar.contains(document.activeElement)) return range.collapsed ? null : range;
    const s = getSelection();
    return range = app.docs.current && !s.isCollapsed && s.rangeCount && mount.contains(s.anchorNode) && mount.contains(s.focusNode)
      && app.editor.textAround(1).selection ? s.getRangeAt(0).cloneRange() : null;
  };
  const hide = () => {
    clearTimeout(timer);
    bar.hidden = true;
  };

  function button(label, content, run, more = {}) {
    return h("button", {
      type: "button", class: "plain", "aria-label": label, tabindex: "-1", ...more,
      onmousedown: (e) => e.preventDefault(),
      onclick: () => Promise.resolve(run()).catch(app.report),
    }, content);
  }
  // Formatting keeps the selection, so the bar stays to do more.
  const format = (change) => () => {
    // The page takes the focus for the change, or it loses its selection;
    // used with the keyboard, the bar gets it back.
    const inside = bar.contains(document.activeElement) && document.activeElement.getAttribute("aria-label");
    app.editor.focus();
    change();
    selected();
    fill(inside);
    place();
  };

  function fill(focus) {
    const active = app.editor.active();
    const can = active.can;
    const focused = focus || (bar.contains(document.activeElement) && document.activeElement.getAttribute("aria-label"));
    const mark = (name, label, letter) => can[name] &&
      button(label, letter, format(() => app.editor.toggleMark(name)), { class: "plain mark " + name, "aria-pressed": String(active[name]), "data-action": label.toLowerCase() });
    bar.replaceChildren(...[
      mark("b", "Bold", "B"),
      mark("i", "Italic", "I"),
      can.style && button("Heading", "H", format(() => app.editor.setStyle(active.style === "h2" ? "p" : "h2")), { class: "plain mark b", "aria-pressed": String(active.style === "h2"), "data-tip": "Heading" }),
      can.style && button("Bulleted list", "•", format(() => app.editor.toggleList("bullet")), { class: "plain mark b", "aria-pressed": String(active.list === "bullet"), "data-action": "list", "data-variant": "bullets" }),
      app.docs.current.mode !== "text" && button("Link", "Link", () => (hide(), app.run("link")), { "data-action": "link" }),
      button("Read aloud", [icon("speaker"), "Read"], () => (hide(), app.run("read_aloud", { scope: "selection" })), { "data-tip": "Read the selection aloud" }),
      app.assistant?.model && button("Rewrite…", "Rewrite…", async () => {
        hide();
        const instruction = await askHow();
        if (instruction) await app.run("rewrite", { target: { unit: "selection", which: "current" }, instruction });
      }, { "data-tip": "Let the assistant change it" }),
    ].filter(Boolean));
    app.decorate(bar);
    const all = [...bar.children];
    const at = all.find((b) => b.getAttribute("aria-label") === focused);
    (at || all[0]).tabIndex = 0;
    at?.focus();
  }

  // Above the selection, else below it; when it fills the view, above the page.
  function place() {
    const range = selected();
    if (!range) return hide();
    const box = onPage(range.getBoundingClientRect());
    const view = onPage(scroller.getBoundingClientRect());
    if (box.bottom < view.top || box.top > view.bottom) return void (bar.style.visibility = "hidden");
    bar.style.visibility = "";
    const { offsetWidth: width, offsetHeight: height } = bar;
    let top = box.top - height - GAP;
    if (top < view.top) top = box.bottom + GAP + height < view.bottom ? box.bottom + GAP : Math.max(0, view.top - height);
    bar.style.top = top + "px";
    bar.style.left = Math.max(GAP, Math.min(box.left + box.width / 2 - width / 2, document.body.offsetWidth - width - GAP)) + "px";
  }

  function show() {
    if (pressed || closed || app.prefs.get("selbar") === "0" || !selected() || document.querySelector("dialog[open]")) return hide();
    if (!mount.contains(document.activeElement) && !bar.contains(document.activeElement)) return hide();
    fill();
    bar.hidden = false;
    place();
  }
  const soon = () => {
    clearTimeout(timer);
    timer = setTimeout(show, SETTLE);
  };

  app.on("selection", () => {
    closed = false;
    if (!selected()) return hide();
    // While it shows, formatting and the like keep it where it is.
    if (!bar.contains(document.activeElement)) soon();
  });
  app.on("document", hide);
  app.on("settings", () => !bar.hidden && show());
  mount.addEventListener("pointerdown", () => {
    pressed = true;
    hide();
  });
  addEventListener("pointerup", () => {
    if (!pressed) return;
    pressed = false;
    closed = false;
    soon();
  });
  mount.addEventListener("focusout", (e) => !bar.contains(e.relatedTarget) && hide());
  mount.addEventListener("focusin", soon);
  scroller.addEventListener("scroll", () => !bar.hidden && place(), { passive: true });
  addEventListener("resize", () => !bar.hidden && place());

  addEventListener("keydown", (e) => {
    if (e.altKey && e.key === "F10" && selected()) {
      e.preventDefault();
      closed = false;
      clearTimeout(timer);
      pressed = false;
      fill();
      bar.hidden = false;
      place();
      return void bar.querySelector("[tabindex='0']").focus();
    }
    if (bar.contains(e.target)) return;
    if (e.key === "Escape" && !bar.hidden) {
      closed = true;
      return hide();
    }
    if (!MOVES.includes(e.key) && !((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "a")) hide();
  }, true);
  bar.addEventListener("keydown", (e) => {
    const all = [...bar.children];
    const at = all.indexOf(document.activeElement);
    const next = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: all.length - 1 }[e.key];
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      closed = true;
      hide();
      app.editor.focus();
    } else if (next !== undefined) {
      e.preventDefault();
      for (const b of all) b.tabIndex = -1;
      const to = all[(next + all.length) % all.length];
      to.tabIndex = 0;
      to.focus();
    }
  });
}
