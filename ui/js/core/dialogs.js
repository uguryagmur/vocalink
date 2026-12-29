// Messages and questions. The app's window has no confirm(), prompt() or alert().

import { h } from "./dom.js";
import { icon } from "./icons.js";

// The dialog in front, if one is open: nothing outside it can be used.
const topDialog = () => [...document.querySelectorAll("dialog[open]")].at(-1);

// The cards go where they can be pressed: into the dialog in front.
function place() {
  const box = document.querySelector("#toasts");
  const where = topDialog() || document.body;
  if (box.parentNode !== where) where.append(box);
}

// Back to the writing, for a keyboard that was on a card: never to nowhere.
export function home() {
  const dialog = topDialog();
  if (!dialog) return window.app?.editor.focus();
  dialog.querySelector("[autofocus], input, button:not(.toast button)")?.focus();
}

// One card is in front: where space is short, only that one shows (shell.css).
function front(toast) {
  const box = document.querySelector("#toasts");
  const cards = [...box.children];
  const chosen = toast || cards.at(-1);
  for (const card of cards) {
    card.classList.toggle("front", card === chosen);
    const more = card.querySelector(".more");
    more.hidden = cards.length < 2;
    more.textContent = `+${cards.length - 1} more`;
  }
}

// The card before this one; after the oldest the newest again.
function older(toast) {
  const cards = [...document.querySelector("#toasts").children];
  return cards.at(cards.indexOf(toast) - 1);
}

// To the newest card, and from a card to the one before it. A rewrite to decide
// on comes after the cards.
export function nextCard() {
  const cards = [...document.querySelector("#toasts").children];
  const review = document.querySelector(".review");
  const on = cards.find((c) => c.contains(document.activeElement));
  const next = on ? (on === cards[0] && review) || older(on) : (!review?.contains(document.activeElement) && cards.at(-1)) || review || cards.at(-1);
  if (!next) return;
  if (next !== review) front(next);
  next.querySelector("button:not(.more):not(:disabled)")?.focus();
}

export function escapes(e) {
  if (e.key !== "Escape") return;
  e.preventDefault();
  e.stopPropagation();
  home();
}

// `dismissed` runs when the user closes it without using a button.
export function message(text, { kind = "info", actions = [], sticky = false, dismissed } = {}) {
  const box = document.querySelector("#toasts");
  // Saying the same thing again replaces it.
  for (const old of [...box.children]) if (old.dataset.text === text) remove(old);
  const words = h("span", {}, text);
  const toast = h("div", { class: "toast " + kind, "data-text": text, role: kind === "error" ? "alert" : "status", onkeydown: escapes }, words);
  const close = () => remove(toast);
  // `keep`: the message stays; what it runs closes it once it has worked.
  for (const { label, run, keep } of actions) {
    const press = () => {
      if (!keep) close();
      // What a button does must not fail in silence.
      Promise.resolve(run()).catch((e) => message(e.message, { kind: "error" }));
    };
    toast.append(h("button", { class: "link", onmousedown: (e) => e.preventDefault(), onclick: press }, label));
  }
  toast.append(h("button", { class: "link more", hidden: true, onmousedown: (e) => e.preventDefault(), onclick: () => {
    const next = older(toast);
    const had = toast.contains(document.activeElement);
    front(next);
    if (had) next.querySelector(".more").focus();
  } }),
    h("button", { class: "plain small shut", "aria-label": "Close message", onmousedown: (e) => e.preventDefault(), onclick: () => {
      // Closing one after the other: the keyboard goes on to the next.
      const next = toast.contains(document.activeElement) && box.children.length > 1 && older(toast);
      remove(toast, next);
      dismissed?.();
    } }, icon("close")));
  // What waits to be pressed is never pushed out by what comes after it.
  if ((sticky || kind === "error") && actions.length) toast.dataset.keep = "";
  box.append(toast);
  while (box.children.length > 4) {
    const old = [...box.children].find((card) => card !== toast && !("keep" in card.dataset));
    if (!old) break;
    remove(old);
  }
  front();
  place();
  // Longer texts, and those with something to press, stay longer.
  if (!sticky && kind !== "error") expire(toast, close, Math.max(actions.length ? 9000 : 4000, text.length * 70));
  // `say`: other words on the same card, whose buttons may have the keyboard.
  return { close, say: (now) => void (words.textContent === now || (words.textContent = now)) };
}

// The time stops while the pointer or the keyboard is on the card.
function expire(toast, close, after) {
  let timer = setTimeout(close, after), over = false, inside = false;
  const wait = () => {
    clearTimeout(timer);
    if (!over && !inside) timer = setTimeout(close, after);
  };
  toast.addEventListener("pointerenter", () => ((over = true), wait()));
  toast.addEventListener("pointerleave", () => ((over = false), wait()));
  toast.addEventListener("focusin", () => ((inside = true), wait()));
  toast.addEventListener("focusout", (e) => ((inside = toast.contains(e.relatedTarget)), wait()));
}

// Takes a card away. A keyboard that was on it goes to `next`, else to the text.
function remove(toast, next) {
  if (!toast.isConnected) return;
  const had = toast.contains(document.activeElement);
  toast.remove();
  front(next || undefined);
  if (!had) return;
  // Its ×, not its first button: a second Enter must not undo something.
  if (next) next.querySelector(".shut").focus();
  else home();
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
      // The cards that were in it, back to the dialog or page below.
      const toasts = el.querySelector("#toasts");
      if (toasts) (topDialog() || document.body).append(toasts);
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
    place();
    el.querySelector("[autofocus]")?.focus();
  });
}

export function ask({ title, text, buttons = [{ label: "OK", value: true, kind: "primary" }], input, body }) {
  return dialog({ title, className: "ask question" }, (el, close) => {
    const field = input !== undefined && h("input", { type: "text", value: input, "aria-label": title, autofocus: true });
    const primary = buttons.find((b) => b.kind === "primary" || b.kind === "danger") || buttons[0];
    const answer = (value) => close(field && value !== null ? { value, input: field.value } : value);
    // Read out with the question: it says, for one, who will see the address.
    if (text) el.setAttribute("aria-describedby", "asked");
    el.append(h("form", {
      onsubmit: (e) => {
        e.preventDefault();
        answer(primary.value);
      },
    },
      h("h2", { dir: "auto" }, title),
      text && h("p", { id: "asked" }, text),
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

// A fault of the program that nothing caught: said once, in plain words.
let faulted = false;
function fault(error) {
  // Refusals of the server have said what to do; they are not faults here. Theirs
  // is a word or null, the browser's own errors have a number.
  if (faulted || !error || (error.code !== undefined && typeof error.code !== "number")) return;
  faulted = true;
  console.error("VocalInk fault:", error);
  message("Something went wrong inside VocalInk. If something does not work, quit VocalInk and start it again.", { kind: "error", sticky: true });
}
addEventListener("error", (e) => fault(e.error));
addEventListener("unhandledrejection", (e) => fault(e.reason));

export function makeNetwork(app) {
  async function allowNetwork(host, why) {
    if (app.settings.network) return "always";
    const choice = await ask({
      title: "Use the internet?",
      text: `${why} This contacts ${host}, which will see your IP address. The network is otherwise off.`,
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
