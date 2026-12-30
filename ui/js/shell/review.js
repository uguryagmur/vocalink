// Reviewing suggestions in the text itself, as with tracked changes: a bar above
// the page with the way to the next one, how the page shows them and which words
// are read aloud, and a small window at the change that was chosen. Deciding is
// done by editing.js; without suggestions nothing of this is there.

import { $, h, onPage } from "../core/dom.js";
import { icon } from "../core/icons.js";

const VIEWS = [["marked", "All changes", "Old words struck through, new ones underlined"],
  ["new", "New", "As the text would be with every suggestion"], ["old", "Old", "Your text without the suggestions"]];
const VOICES = [["old", "Old words", "Read aloud what stands in your text"], ["new", "New words", "Read aloud with the suggested words"]];
const GAP = 8;

// `on`: what editing.js does: {go, accept, reject, list, notes, again, say, label}.
export function createReview(app, on) {
  const mount = $("#mount"), scroller = $("#scroll");
  let view = "marked", closed = null;

  const button = (label, content, run, more = {}) => h("button", {
    type: "button", "aria-label": label, title: label,
    onclick: () => Promise.resolve().then(run).catch(app.report), ...more,
  }, content);
  // A few choices next to each other, of which one is pressed.
  const choice = (label, list, now, set) => {
    const el = h("span", { class: "segments", role: "group", "aria-label": label });
    el.append(...list.map(([id, name, title]) => h("button", { type: "button", title, "data-is": id, onclick: () => set(id) }, name)));
    el.show = () => {
      for (const b of el.children) b.setAttribute("aria-pressed", String(b.dataset.is === now()));
    };
    return el;
  };

  // ---------------------------------------------------------------- the bar

  const count = h("span", { class: "count" });
  const work = h("span", { class: "muted work" });
  function setView(id) {
    view = id;
    mount.dataset.suggestions = id;
    views.show();
    place();
  }
  const views = choice("Show", VIEWS, () => view, setView);
  const voice = () => (app.prefs.get("read_changes") === "new" ? "new" : "old");
  const voices = choice("Read aloud", VOICES, voice, (id) => {
    app.prefs.set("read_changes", id);
    app.emit("settings");
  });
  const accept = button("Accept this suggestion", "Accept", () => on.accept(), { class: "yes" });
  const reject = button("Reject this suggestion", "Reject", () => on.reject());
  const list = button("List of suggestions", "List", () => on.list());
  const notes = button("Notes of the editor about your text", "Notes", () => on.notes());
  const again = button("Try again", "Try again", () => on.again());
  const steps = h("span", { class: "steps" }, button("Previous suggestion", icon("up"), () => on.go(-1), { class: "plain" }),
    button("Next suggestion", icon("down"), () => on.go(1), { class: "plain" }), count);
  const decide = h("span", { class: "steps" }, accept, reject);
  const bar = h("div", { id: "reviewbar", role: "region", "aria-label": "Review suggestions", hidden: true },
    steps, decide, work, again, h("span", { class: "gap" }),
    h("span", { class: "steps" }, h("span", { class: "muted", "aria-hidden": "true" }, "Show"), views),
    h("span", { class: "steps" }, h("span", { class: "muted", "aria-hidden": "true" }, icon("speaker"), " Read"), voices), notes, list);
  scroller.before(bar);

  // ---------------------------------------------------------------- the window at a change

  const card = h("div", { id: "change-card", role: "dialog", "aria-label": "Suggestion", hidden: true });
  document.body.append(card);
  let shown = null, focusAfter = null;

  function hide() {
    const had = card.contains(document.activeElement);
    card.hidden = true;
    shown = null;
    // The keyboard never ends up nowhere.
    if (had) app.editor.focus();
  }
  function shut() {
    closed = shown;
    hide();
  }

  function place() {
    if (card.hidden) return;
    // Its old or its new words may be hidden.
    const rect = [...mount.querySelectorAll(`[data-change="${shown}"]`)].flatMap((el) => [...el.getClientRects()])[0];
    const frame = onPage(scroller.getBoundingClientRect());
    const box = rect && onPage(rect);
    // Its words are not shown in this view, or were scrolled away.
    if (!box || box.bottom < frame.top || box.top > frame.bottom) return void (card.style.visibility = "hidden");
    card.style.visibility = "";
    const { offsetWidth: width, offsetHeight: height } = card;
    const below = box.bottom + GAP;
    card.style.top = (below + height < frame.bottom ? below : Math.max(GAP, box.top - height - GAP)) + "px";
    card.style.left = Math.max(GAP, Math.min(box.left, document.body.offsetWidth - width - GAP)) + "px";
  }

  // `found`: {id, change} of the chosen one, or nothing.
  function open(found) {
    if (!found || closed === found.id) return hide();
    closed = null;
    const { id, change } = found;
    if (shown !== id) {
      const question = change.kind === "question";
      const had = card.contains(document.activeElement) && document.activeElement.getAttribute("aria-label");
      const hear = (which) => () => app.reading?.say(app.editor.changeTexts(id)[which]);
      card.replaceChildren(
        h("p", { dir: "auto" }, h("b", {}, on.label(change)), change.why ? ` · ${change.why}` : ""),
        h("div", { class: "changes-row" }, ...(question
          ? [button("Done with this question", "Done", () => on.reject(id), { class: "yes" })]
          : [button("Accept this suggestion", "Accept", () => on.accept(id), { class: "yes" }),
            button("Reject this suggestion", "Reject", () => on.reject(id)),
            button("Old: hear the sentence as it is", [icon("speaker"), "Old"], hear("old"), { class: "plain" }),
            button("New: hear the sentence with the change", [icon("speaker"), "New"], hear("new"), { class: "plain" })]),
        button("Close", icon("close"), () => {
          shut();
          app.editor.focus();
        }, { class: "plain shut" })));
      if (had) focusAfter = () => ([...card.querySelectorAll("button")].find((b) => b.getAttribute("aria-label") === had) || card.querySelector("button")).focus();
    }
    shown = id;
    card.hidden = false;
    focusAfter?.();
    focusAfter = null;
    place();
  }
  // The words stay selected and the keyboard with the page.
  for (const el of [bar, card]) el.addEventListener("mousedown", (e) => e.target.closest("button") && e.preventDefault());
  card.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    shut();
    app.editor.focus();
  });
  // Nobody changes words that are not shown: writing shows all of them again,
  // and what would delete some does only that.
  mount.addEventListener("keydown", (e) => {
    if (e.key === "Escape") return void (card.hidden || shut());
    if (view === "marked" || bar.hidden || e.isComposing) return;
    const command = e.ctrlKey || e.metaKey;
    const erases = ["Backspace", "Delete"].includes(e.key) || (command && e.key.toLowerCase() === "x");
    const writes = e.key === "Enter" || (e.key.length === 1 && !command) || (command && e.key.toLowerCase() === "v");
    if (!erases && !writes) return;
    setView("marked");
    on.say("All changes are shown again.");
    if (!erases && !app.editor.selected()) return;
    e.preventDefault();
    e.stopPropagation();
  }, true);
  scroller.addEventListener("scroll", place, { passive: true });
  addEventListener("resize", place);
  app.on("settings", () => {
    voices.show();
    requestAnimationFrame(place);
  });
  app.on("document", hide);

  views.show();
  voices.show();

  return {
    // `state`: {every, current, working, listed, noted, failed, card} or null when there is nothing.
    draw(state) {
      bar.hidden = !state;
      document.body.classList.toggle("reviewing", Boolean(state));
      if (!state) {
        view = "marked";
        delete mount.dataset.suggestions;
        views.show();
        return hide();
      }
      mount.dataset.suggestions = view;
      const { every, current, working, listed, noted, failed } = state;
      const had = bar.contains(document.activeElement) && document.activeElement;
      const at = every.findIndex((c) => c.id === current);
      const text = !every.length ? "" : at < 0 ? every.length.toLocaleString("en") : `${(at + 1).toLocaleString("en")} of ${every.length.toLocaleString("en")}`;
      if (count.textContent !== text) count.textContent = text;
      steps.hidden = decide.hidden = !every.length;
      accept.hidden = at >= 0 && every[at].change.kind === "question";
      reject.textContent = accept.hidden ? "Done" : "Reject";
      reject.title = accept.hidden ? "Done with this question" : "Reject this suggestion";
      reject.setAttribute("aria-label", reject.title);
      again.hidden = !failed;
      if (work.textContent !== working) work.textContent = working;
      list.setAttribute("aria-pressed", String(listed));
      notes.hidden = !noted;
      if (state.card && at >= 0) open(every[at]);
      else hide();
      if (had && !had.getClientRects().length) (decide.hidden ? list : reject).focus();
    },
    // Chosen by a click or a key: the window comes back.
    again: () => (closed = null),
    get view() { return view; },
  };
}
