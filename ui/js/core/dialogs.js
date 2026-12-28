// Messages and questions. The app's window has no confirm(), prompt() or alert().

import { h } from "./dom.js";
import { icon } from "./icons.js";

// `dismissed` runs when the user closes it without using a button.
export function message(text, { kind = "info", actions = [], sticky = false, dismissed } = {}) {
  const box = document.querySelector("#toasts");
  // Saying the same thing again replaces it.
  for (const old of box.children) if (old.dataset.text === text) old.remove();
  const toast = h("div", { class: "toast " + kind, "data-text": text, role: kind === "error" ? "alert" : "status" }, h("span", {}, text));
  const close = () => toast.remove();
  // `keep`: the message stays; what it runs closes it once it has worked.
  for (const { label, run, keep } of actions) {
    const press = () => {
      if (!keep) close();
      // What a button does must not fail in silence.
      Promise.resolve(run()).catch((e) => message(e.message, { kind: "error" }));
    };
    toast.append(h("button", { class: "link", onmousedown: (e) => e.preventDefault(), onclick: press }, label));
  }
  toast.append(h("button", { class: "plain small", "aria-label": "Close message", onclick: () => (close(), dismissed?.()) }, icon("close")));
  box.append(toast);
  while (box.children.length > 4) box.firstChild.remove();
  // Longer texts, and those with something to press, stay longer.
  if (!sticky && kind !== "error") setTimeout(close, Math.max(actions.length ? 9000 : 4000, text.length * 70));
  return { close };
}

// A dialog that goes away when closed; resolves with what it was closed with.
export function dialog({ title, className = "" }, build) {
  const el = h("dialog", { class: className, "aria-label": title });
  const before = document.activeElement;
  const selection = getSelection();
  // Focus alone does not bring the cursor back to a page.
  const range = selection.rangeCount ? selection.getRangeAt(0).cloneRange() : null;
  return new Promise((done) => {
    let result = null;
    const close = (value = null) => {
      result = value;
      el.close();
    };
    el.addEventListener("close", () => {
      el.remove();
      if (before?.isConnected) before.focus({ preventScroll: true });
      if (before?.isContentEditable && range && before.contains(range.startContainer)) {
        selection.removeAllRanges();
        selection.addRange(range);
      }
      done(result);
    });
    build(el, close);
    document.body.append(el);
    el.showModal();
    el.querySelector("[autofocus]")?.focus();
  });
}

export function ask({ title, text, buttons = [{ label: "OK", value: true, kind: "primary" }], input, body }) {
  return dialog({ title, className: "ask question" }, (el, close) => {
    const field = input !== undefined && h("input", { type: "text", value: input, "aria-label": title, autofocus: true });
    const primary = buttons.find((b) => b.kind === "primary" || b.kind === "danger") || buttons[0];
    const answer = (value) => close(field && value !== null ? { value, input: field.value } : value);
    el.append(h("form", {
      onsubmit: (e) => {
        e.preventDefault();
        answer(primary.value);
      },
    },
      h("h2", {}, title),
      text && h("p", {}, text),
      body,
      field,
      h("div", { class: "buttons" }, buttons.map((b) =>
        h("button", {
          type: b === primary ? "submit" : "button",
          class: b.kind || "",
          autofocus: b === primary && !field,
          onclick: b === primary ? undefined : () => answer(b.value),
        }, b.label)))));
    field && queueMicrotask(() => field.select());
  });
}

export function makeNetwork(app) {
  async function allowNetwork(host, why) {
    if (app.settings.network) return "always";
    const choice = await ask({
      title: "Use the internet?",
      text: `${why} This contacts ${host}. That service will see your IP address. The network is otherwise off.`,
      buttons: [
        { label: "Not now", value: null },
        { label: "Always", value: "always" },
        { label: "Just this once", value: "once", kind: "primary" },
      ],
    });
    if (choice === "always") await app.changeSettings({ network: true });
    return choice;
  }

  async function withNetwork(host, why, fn) {
    try {
      return await fn(false);
    } catch (e) {
      if (e.code !== "offline") throw e;
      const choice = await allowNetwork(host, why);
      return choice ? fn(choice === "once") : null;
    }
  }

  return { allowNetwork, withNetwork };
}
