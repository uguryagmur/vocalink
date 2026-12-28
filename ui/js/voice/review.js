// New wording is shown before it counts: the old words struck through, the new
// ones marked. Nothing is written into the document until the user chooses, and
// going elsewhere chooses nothing: the old text stays.

import { h } from "../core/dom.js";
import { passage as passageOf, stateOf } from "../actions/base.js";
import { diff } from "../core/diff.js";

export function createReview(app, { again, used }) {
  // The one offer: {docId, range, old, written, instruction, said, busy}.
  let offer = null, panel = null;

  const here = () => offer && app.docs.current?.id === offer.docId;

  // `args`: only the offer of that instruction, not a newer one.
  function close(args) {
    if (args && offer?.args !== args) return;
    offer = null;
    draw();
  }

  function draw() {
    panel?.remove();
    panel = null;
    if (!here()) return;
    const button = (label, run, kind = "") => h("button", {
      type: "button", class: kind, disabled: offer.busy, onmousedown: (e) => e.preventDefault(), onclick: () => void run(),
    }, label);
    panel = h("section", { class: "review", "aria-label": "New wording" },
      h("p", { class: "review-text", tabindex: "0" }, diff(offer.old, offer.written, app.lang).map(({ kind, text }) =>
        (kind === "same" ? text : h(kind, {}, text)))),
      h("div", { class: "review-buttons" },
        offer.busy && h("span", { class: "muted", role: "status" }, "Working…"),
        button("Try again", retry), button("Keep the old", close), button("Use it", use, "primary")));
    document.body.append(panel);
  }

  function use() {
    if (!here() || offer.busy) return;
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
      app.message("The text changed meanwhile, so nothing was replaced. Please ask again.", { kind: "error" });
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
    used(taken, before.doc, stateOf(app).doc);
  }

  async function retry() {
    const asked = offer;
    if (!asked || asked.busy) return;
    asked.busy = true;
    draw();
    try {
      const written = await again(asked.instruction, asked.old);
      if (offer !== asked) return;
      asked.written = written.trim();
    } catch (e) {
      app.message(e.message, { kind: "error" });
    }
    asked.busy = false;
    if (offer === asked) draw();
  }

  // A closed document takes its offer with it; its text is as it was.
  const look = () => {
    if (offer && !app.docs.tabs.some((d) => d.id === offer.docId)) offer = null;
    draw();
  };
  app.on("document", look);
  app.on("documents", look);

  return {
    open(next) {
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
    keep: close,
    again: retry,
  };
}
