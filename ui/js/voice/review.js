// New wording is shown before it counts: the old words struck through, the new
// ones marked. Nothing is written into the document until the user chooses, and
// going elsewhere chooses nothing: the old text stays.

import { escapes, home } from "../core/dialogs.js";
import { h } from "../core/dom.js";
import { passage as passageOf, stateOf } from "../actions/base.js";
import { diff } from "../core/diff.js";
import { startsRtl } from "../editor/schema.js";

const RTL = ["ar", "fa", "he", "ur"];

export function createReview(app, { again, used }) {
  // The one offer: {docId, range, old, written, instruction, said, busy}.
  let offer = null, panel = null;

  const here = () => offer && app.docs.current?.id === offer.docId;

  // The card that asked to have a look says what came of it instead.
  const settle = (done, what) => done?.said?.settle?.(done.args, what);
  const KEPT = "Kept the old wording";

  // `args`: only the offer of that instruction, not a newer one.
  function close(args) {
    if (args && offer?.args !== args) return;
    offer = null;
    draw();
  }

  function keep() {
    const kept = offer;
    close();
    settle(kept, KEPT);
  }

  function draw() {
    // Which button the keyboard is on, to stay there or else go to the text.
    const active = document.activeElement;
    const at = panel?.contains(active) ? (active.tagName === "BUTTON" ? active.textContent : panel.dataset.from || "") : null;
    panel?.remove();
    panel = null;
    if (!here()) {
      if (at !== null) home();
      return;
    }
    const button = (label, run, kind = "") => h("button", {
      type: "button", class: kind, disabled: offer.busy, onmousedown: (e) => e.preventDefault(), onclick: () => void run(),
    }, label);
    // The side and language of the new words. A translation into another kind of
    // script than the document's has a language that is not known here.
    const rtl = startsRtl(offer.written);
    panel = h("section", { class: "review", "aria-label": "New wording", onkeydown: escapes },
      h("p", { class: "review-text", tabindex: "0", dir: rtl ? "rtl" : "ltr", lang: rtl === RTL.includes(app.lang) ? app.lang : "" }, diff(offer.old, offer.written, app.lang).map(({ kind, text }) =>
        (kind === "same" ? text : h(kind, {}, text)))),
      h("div", { class: "review-buttons" },
        offer.busy && h("span", { class: "muted", role: "status" }, "Working…"),
        button("Try again", retry), button("Keep the old", keep), button("Use it", use, "primary")));
    document.body.append(panel);
    if (at === null) return;
    const same = [...panel.querySelectorAll("button")].find((b) => b.textContent === at && !b.disabled);
    // While working the buttons are off: the words hold the place.
    if (!same) panel.dataset.from = at;
    (same || panel.querySelector(".review-text")).focus();
  }

  function use() {
    if (!here() || offer.busy) return;
    // Where the passage is now.
    const { range: { from, to }, old, written } = offer;
    const taken = offer;
    let unchanged = false;
    try {
      unchanged = passageOf(app, from, to) === old;
    } catch {
      // The document became shorter than the passage was.
    }
    if (!unchanged) {
      close();
      const why = "The text changed meanwhile, so nothing was replaced";
      if (taken.said?.settle) settle(taken, why);
      else app.message(why + ". Please ask again.", { kind: "error" });
      return;
    }
    const before = stateOf(app);
    close();
    app.editor.select({ from, to });
    app.editor.setTarget({ unit: "selection" }, written);
    const after = stateOf(app);
    // The cursor stays where it was; the new wording is never left selected,
    // where the next words typed would replace it.
    const shift = after.doc.content.size - before.doc.content.size;
    if (before.to <= from) app.editor.select(before);
    else if (before.from >= to) app.editor.select({ from: before.from + shift, to: before.to + shift });
    else app.editor.select({ from: after.to });
    // For its Undo, which only holds while the page is as before.
    if (taken.args) taken.args.used = before.doc;
    // Its own card says it, with its own Undo.
    settle(taken);
    used(taken, before.doc, stateOf(app).doc);
  }

  async function retry() {
    const asked = offer;
    if (!asked || asked.busy) return;
    asked.busy = true;
    draw();
    try {
      asked.attempt = (asked.attempt || 1) + 1;
      const written = await again(asked.instruction, asked.old, asked.attempt);
      if (offer !== asked) return;
      asked.written = written.trim();
    } catch (e) {
      if (e.code !== "cancelled") app.message(e.message, { kind: "error" });
    }
    asked.busy = false;
    if (offer === asked) draw();
  }

  // A closed document takes its offer with it; its text is as it was.
  const look = () => {
    if (offer && !app.docs.tabs.some((d) => d.id === offer.docId)) keep();
    else draw();
  };
  app.on("document", look);
  app.on("documents", look);

  return {
    open(next) {
      // One offer at a time: the older one is dropped.
      settle(offer, KEPT);
      offer = { ...next, busy: false };
      draw();
      return offer;
    },
    close,
    // Whether there is something to decide on the page that is shown.
    get shown() {
      return Boolean(here());
    },
    get offer() {
      return offer;
    },
    use,
    keep,
    again: retry,
  };
}
