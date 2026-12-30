// AI editing: the start dialog, the panel with the suggestions, and keeping the
// server's job and the page's decisions in step. The text itself is changed only
// by the editor, when the author accepts.

import { dialog } from "../core/dialogs.js";
import { $, h } from "../core/dom.js";
import { assistantInUse } from "../core/engines.js";
import { createReview } from "./review.js";
import { rulesetSection } from "./rulesets.js";

const EVERY = 1000;
// A change whose words are being edited may come back with the next key, so the
// server hears that it is gone only after a while.
const GONE_AFTER = 3000;
const MOVING = ["waiting", "running"];
const KINDS = {
  spelling: "Spelling", grammar: "Grammar", punctuation: "Punctuation", wording: "Wording",
  clarity: "Clarity", repetition: "Repetition", consistency: "Consistency", style: "Style",
  question: "Question for you",
};
const isQuestion = (c) => c.kind === "question";
const n = (number) => number.toLocaleString("en");
const many = (number, word) => `${n(number)} ${word}${number === 1 ? "" : "s"}`;

export function about(seconds) {
  if (seconds < 50) return "less than a minute";
  const minutes = Math.round(seconds / 60);
  if (minutes < 90) return `about ${many(minutes, "minute")}`;
  return `about ${many(Math.round(minutes / 60), "hour")}`;
}

const quote = (s) => `“${s.replace(/[\n\f]+/g, " ")}”`;
export const sentence = (c) => isQuestion(c) ? `Question about ${quote(c.old)}` : `${c.new ? `Replace ${quote(c.old)} with ${quote(c.new)}` : `Remove ${quote(c.old)}`}`;
const spoken = (c) => `${sentence(c)}${!c.why ? "" : isQuestion(c) ? `: ${c.why}` : `, because ${c.why}`}`;

export function createEditing(app) {
  // For each document with suggestions: what the server said, the changes by id,
  // and what it was told of each.
  const jobs = new Map();
  let timer = null, asking = false, telling = Promise.resolve();
  let filter = "", framed = 0, unsure = 0;

  // Whether the list beside the page is wanted; the bar above it always comes.
  const listed = () => app.prefs.get("suggestion_list") !== "0";
  const setList = (on) => {
    app.prefs.set("suggestion_list", on ? null : "0");
    // Its choice of kinds is not seen any more.
    if (!on) filter = "";
    draw();
  };
  const review = createReview(app, {
    go: (by) => go(by), accept: (id) => decideOne("accepted", id), reject: (id) => decideOne("rejected", id),
    list: () => setList(!listed()), notes: () => showNotes(), again: () => steer("resume"), say: (text) => say(text), label: (c) => KINDS[c.kind] || c.kind,
  });

  const docId = () => app.docs.current?.id;
  const job = () => jobs.get(docId());

  // ---------------------------------------------------------------- the server

  // Which documents have suggestions is remembered, so that after a reload they
  // are asked for, and others never.
  const remembered = () => {
    try {
      return new Set(JSON.parse(app.prefs.get("editing")) || []);
    } catch {
      return new Set();
    }
  };
  function remember(id, on) {
    const all = remembered();
    if (all.has(id) === on) return;
    if (on) all.add(id);
    else all.delete(id);
    app.prefs.set("editing", all.size ? JSON.stringify([...all].slice(-50)) : null);
  }

  function forget(id) {
    jobs.delete(id);
    // The next job numbers its changes from 1 again.
    if (id === docId()) {
      items.clear();
      list.replaceChildren();
    }
    remember(id, false);
    app.editor.clearChanges(id);
    draw();
  }

  function take(id, answer) {
    if (answer.state === "none") return jobs.has(id) || remembered().has(id) ? forget(id) : undefined;
    // All decided before the page was read anew: there is nothing to come back to.
    if (!jobs.has(id) && answer.state === "done" && answer.changes.length && answer.changes.every((c) => c.state !== "open")) return forget(id);
    const entry = jobs.get(id) || { after: 0, changes: new Map(), told: new Map(), missing: new Map() };
    jobs.set(id, entry);
    remember(id, true);
    const { changes, ...facts } = answer;
    Object.assign(entry, facts);
    for (const change of changes || []) {
      entry.after = Math.max(entry.after, change.id);
      entry.changes.set(change.id, change);
      entry.told.set(change.id, change.state);
    }
    place(id);
    draw();
  }

  // Gives the page what it does not have yet, also after its document was read anew.
  function place(id) {
    const entry = jobs.get(id);
    if (!entry || !app.docs.tabs.some((d) => d.id === id)) return;
    const there = app.editor.changeStates(id);
    const list = [...entry.changes.values()].filter((c) => !there.has(c.id) && entry.told.get(c.id) === "open");
    if (list.length) app.editor.addChanges(id, list);
    tell(id);
  }

  async function ask(id) {
    const entry = jobs.get(id);
    const answer = await app.api(`/api/docs/${id}/editing?after=${entry?.after || 0}`);
    // Stopped or begun anew while the answer was on its way.
    if (jobs.get(id) !== entry) return;
    // Begun anew in another window: the old suggestions go, and all of the new come.
    if (entry && answer.state !== "none" && answer.began !== entry.began) {
      forget(id);
      return ask(id);
    }
    take(id, answer);
  }

  // About once a second, only while a job runs and somebody can see it.
  function follow() {
    if (timer || asking || document.hidden || !MOVING.includes(job()?.state)) return;
    timer = setTimeout(async () => {
      timer = null;
      const id = docId();
      if (document.hidden || !MOVING.includes(job()?.state)) return;
      asking = true;
      try {
        await ask(id);
      } catch (e) {
        // A program that has stopped says so when something is done.
        if (e.code !== "gone" && e.code !== "locked") app.report(e);
      }
      asking = false;
      follow();
    }, EVERY);
  }

  // Tells the server every decision that differs from what it knows.
  function tell(id) {
    const entry = jobs.get(id);
    if (!entry) return;
    const now = app.editor.changeStates(id);
    const list = [];
    let wait = 0;
    for (const [change, state] of now) {
      if (!entry.changes.has(change)) continue;
      let wanted = state;
      if (state === "gone") {
        const since = entry.missing.get(change) ?? Date.now();
        entry.missing.set(change, since);
        const left = since + GONE_AFTER - Date.now();
        if (left > 0) {
          wait = wait ? Math.min(wait, left) : left;
          continue;
        }
        wanted = "rejected";
      } else entry.missing.delete(change);
      if (entry.told.get(change) === wanted) continue;
      list.push({ id: change, state: wanted, was: entry.told.get(change) });
      entry.told.set(change, wanted);
    }
    if (wait) {
      clearTimeout(unsure);
      unsure = setTimeout(() => tell(id), wait + 20);
    }
    if (!list.length) return;
    telling = telling.then(() => jobs.get(id) === entry && app.api(`/api/docs/${id}/editing/decide`, {
      method: "POST", json: { began: entry.began, changes: list.map(({ id, state }) => ({ id, state })) },
    })).catch(async (e) => {
      if (e.code === "other_job" && jobs.get(id) === entry) forget(id);
      // Stopped in another window: its suggestions go here too.
      await ask(id).catch(() => {});
      if (jobs.get(id) !== entry) return follow();
      for (const c of list) entry.told.set(c.id, c.was);
      app.report(e);
    });
  }

  // Whether the job shown is still the server's. One that was stopped or begun
  // anew in another window is shown instead: a button pressed for the one that is
  // gone must not reach the next.
  async function current(id) {
    const entry = jobs.get(id);
    await ask(id);
    if (entry && jobs.get(id) === entry) return true;
    follow();
    app.message("These suggestions were stopped or started anew in another window.");
    return false;
  }

  async function steer(what) {
    const id = docId();
    if (!(await current(id))) return;
    await app.api(`/api/docs/${id}/editing/${what}`, { method: "POST" });
    await ask(id);
    follow();
  }

  async function stop(id = docId(), sure = false) {
    const entry = jobs.get(id);
    if (!entry) return "";
    const open = [...app.editor.changeStates(id).values()].filter((s) => s === "open").length;
    if (open && !sure && !(await app.ask({
      title: `Stop and remove ${many(open, "suggestion")}?`,
      text: "Your text stays as it is. What you have accepted stays too.",
      buttons: [{ label: "Keep them", value: false, kind: "primary" }, { label: "Stop and remove", value: true, kind: "danger-text" }],
    }))) return "";
    await telling;
    if (!(await current(id))) return "";
    await app.api(`/api/docs/${id}/editing`, { method: "DELETE" });
    forget(id);
    app.editor.focus();
    return "";
  }

  // ---------------------------------------------------------------- decisions

  const open = () => {
    const list = app.editor.openChanges();
    return filter ? list.filter((c) => c.change.kind === filter) : list;
  };

  // The next or the previous one, from the chosen one or else from the cursor.
  function step(by) {
    const list = open();
    if (!list.length) return null;
    let at = list.findIndex((c) => c.id === app.editor.currentChange);
    if (at >= 0) at = (at + by + list.length) % list.length;
    else {
      const { pos } = app.editor.blockRange();
      at = by > 0 ? list.findIndex((c) => c.to >= pos) : list.findLastIndex((c) => c.from <= pos);
      if (at < 0) at = by > 0 ? 0 : list.length - 1;
    }
    return list[at];
  }

  function choose(id) {
    review.again();
    app.editor.showChange(id);
    mark();
    draw();
  }

  // What the editor noted: names, spelling, what happens, who is who.
  async function showNotes() {
    const { title, markdown } = await app.api(`/api/docs/${docId()}/editing/notes`);
    const keep = await dialog({ title: "Notes on your text", className: "ask sheet" }, (el, close) => el.append(
      h("h2", {}, "Notes on your text"),
      h("p", { class: "muted" }, "What the editor keeps in mind while it reads. It can be wrong. The notes are deleted when the suggestions are closed."),
      h("pre", { class: "editor-notes", dir: "auto", tabindex: "0" }, markdown),
      h("div", { class: "buttons" }, h("button", { type: "button", onclick: () => close(true) }, "Keep as a document"),
        h("button", { type: "button", class: "primary", autofocus: true, onclick: () => close() }, "Close"))));
    // The questions go with them, to be answered in peace.
    const asked = app.editor.openChanges().filter((c) => isQuestion(c.change)).map((c) => `- “${c.change.old}”: ${c.change.why}`);
    const text = markdown.trimEnd() + (asked.length ? `\n\n## Questions\n\n${asked.join("\n")}` : "");
    if (keep) await app.docs.create({ title: `Notes on ${title}`, mode: "markdown", blocks: text.split("\n").map((text) => ({ style: "p", runs: text ? [{ text }] : [] })) });
  }

  function go(by) {
    const found = step(by);
    if (!found) throw new Error("There are no suggestions to look at.");
    choose(found.id);
    say(spoken(found.change));
  }

  // Accepts or rejects one and goes on to the next.
  function decideOne(how, id = app.editor.currentChange) {
    // Chosen in the text, whatever kind the list shows.
    if (filter && !open().some((c) => c.id === id) && app.editor.openChanges().some((c) => c.id === id)) filter = "";
    let list = open();
    let at = list.findIndex((c) => c.id === id);
    if (at < 0) {
      const found = step(1);
      if (!found) throw new Error("There are no suggestions to look at.");
      // What is not chosen yet is shown first: nothing is decided unseen.
      choose(found.id);
      return say(spoken(found.change));
    }
    // There is nothing to accept, and it may not have been read yet.
    if (how === "accepted" && isQuestion(list[at].change)) {
      const text = "This is a question about your text. Change the text if you want to, then choose Done.";
      app.message(text, { kind: "info" });
      return say(text);
    }
    const inPanel = panel.contains(document.activeElement);
    app.editor.decideChanges([id], how);
    list = open();
    const next = list[Math.min(at, list.length - 1)];
    if (next) choose(next.id);
    render();
    if (inPanel) focusItem(next?.id);
    say(`${how === "accepted" ? "Accepted" : "Rejected"}. ${next ? spoken(next.change) : "No suggestions left."}`);
  }

  function decideAll(how, kind = filter) {
    const ids = app.editor.openChanges().filter((c) => (kind ? c.change.kind === kind : !isQuestion(c.change))).map((c) => c.id);
    const inPanel = panel.contains(document.activeElement);
    const count = app.editor.decideChanges(ids, how);
    if (!count) throw new Error("There are no suggestions to decide on.");
    filter = "";
    render();
    if (inPanel) focusItem();
    const said = `${how === "accepted" ? "Accepted" : "Rejected"} ${many(count, "suggestion")}.`;
    say(said);
    return said;
  }

  // ---------------------------------------------------------------- panel

  const panel = $("#changes");
  const title = h("h2", { tabindex: "-1", id: "changes-title" }, "Suggestions");
  const status = h("p", { class: "changes-status" });
  const bar = h("progress", { max: "1", "aria-label": "Progress" });
  const notes = h("p", { class: "muted changes-notes" });
  const controls = h("div", { class: "changes-row" });
  const kinds = h("select", { "aria-label": "Which kind", onchange: () => ((filter = kinds.value), render()) });
  const all = h("div", { class: "changes-row" });
  const list = h("ol", { "aria-label": "Suggested changes" });
  const live = h("p", { class: "sr-only", role: "status" });
  panel.append(
    h("header", {}, title, h("button", { class: "link", onclick: () => (setList(false), app.editor.focus()) }, "Hide")),
    status, bar, controls, notes, h("div", { class: "changes-bulk" }, kinds, all), list);
  // Heard also while the panel is hidden.
  document.body.append(live);
  const say = (text) => (live.textContent = text);

  const items = new Map();
  const button = (label, onclick, more = {}) => h("button", { type: "button", onclick: () => {
    try {
      Promise.resolve(onclick()).catch(app.report);
    } catch (e) {
      app.report(e);
    }
  }, ...more }, label);

  function item(c) {
    let li = items.get(c.id);
    if (li) return li;
    const change = c.change;
    li = h("li", { "data-id": c.id },
      h("button", { type: "button", class: "what", tabindex: "-1", "aria-label": `${spoken(change)}. ${KINDS[change.kind] || change.kind}`, onclick: () => choose(c.id) },
        h("span", { class: "words", dir: "auto" }, ...(isQuestion(change) ? [h("q", {}, change.old)] : [h("del", {}, change.old), " ", change.new ? h("ins", {}, change.new) : h("em", {}, "removed")])),
        h("small", { dir: "auto" }, h("b", {}, KINDS[change.kind] || change.kind), change.why ? ` · ${change.why}` : "")),
      h("div", { class: "changes-row" },
        !isQuestion(change) && button("Accept", () => decideOne("accepted", c.id), { tabindex: "-1", "aria-label": `Accept: ${sentence(change)}` }),
        button(isQuestion(change) ? "Done" : "Reject", () => decideOne("rejected", c.id), { tabindex: "-1", "aria-label": `${isQuestion(change) ? "Done" : "Reject"}: ${sentence(change)}` })));
    li.addEventListener("focusin", () => app.editor.currentChange !== c.id && choose(c.id));
    items.set(c.id, li);
    return li;
  }

  // One stop for Tab in the list: the chosen change and its two buttons.
  function mark() {
    const current = app.editor.currentChange;
    const on = items.get(current)?.isConnected ? items.get(current) : list.firstElementChild;
    for (const li of list.querySelectorAll("li[aria-current], li.on")) {
      li.removeAttribute("aria-current");
      li.classList.remove("on");
      for (const b of li.querySelectorAll("button")) b.tabIndex = -1;
    }
    if (!on?.dataset.id) return;
    on.classList.add("on");
    if (+on.dataset.id === current) {
      on.setAttribute("aria-current", "true");
      on.scrollIntoView({ block: "nearest" });
    }
    for (const b of on.querySelectorAll("button")) b.tabIndex = 0;
  }

  function focusItem(id) {
    const li = items.get(id)?.isConnected ? items.get(id) : list.firstElementChild;
    (li?.querySelector("button.what") || title).focus();
  }

  list.addEventListener("keydown", (e) => {
    const li = e.target.closest("li");
    if (!li || e.ctrlKey || e.metaKey || e.altKey) return;
    const to = { ArrowDown: li.nextElementSibling, ArrowUp: li.previousElementSibling, Home: list.firstElementChild, End: list.lastElementChild }[e.key];
    if (to) {
      e.preventDefault();
      choose(+to.dataset.id);
      focusItem(+to.dataset.id);
    }
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    app.editor.focus();
  });

  function progress(entry, count) {
    const { state, words, done } = entry;
    if (state === "waiting") return "Waiting to start…";
    if (state === "failed") {
      const why = entry.error || "something went wrong.";
      return `${why[0].toUpperCase()}${why.slice(1).replace(/\.?$/, ".")}`;
    }
    if (state === "done") {
      if (count) return `Finished. ${many(count, "suggestion")} to decide on.`;
      return entry.changes.size ? "Finished. No suggestions left." : "Nothing to change was found.";
    }
    // A book is read more than once.
    const round = entry.strategy !== "house" ? "" : entry.round === "story" ? "Reading all of it first: " : entry.round === "again" ? (entry.again > 1 ? "Going over what changed: " : "Proofreading: ") : "Editing: ";
    const at = `${round}${n(done)} of ${many(words, "word")}`;
    if (state === "paused") return `Paused at ${at}.`;
    return entry.seconds_left == null ? `${at}.` : `${at}, ${about(entry.seconds_left)} left.`;
  }

  function render() {
    cancelAnimationFrame(framed);
    framed = 0;
    // The button in the format bar is pressed while there is a job.
    app.emit("editing");
    const entry = job();
    const shown = Boolean(entry) && listed();
    panel.hidden = !shown;
    document.body.classList.toggle("suggesting", shown);
    const every = entry ? app.editor.openChanges() : [];
    review.draw(entry ? {
      every, current: app.editor.currentChange, listed: shown, failed: entry.state === "failed" && !shown, noted: ["thorough", "house"].includes(entry.strategy) && entry.state !== "waiting",
      // The list says it in full.
      working: shown ? "" : progress(entry, every.length),
      // In a small window the list already says it, and there is no room for both.
      card: !shown || panel.offsetWidth < document.body.offsetWidth * 0.8,
    } : null);
    if (!shown) return;
    const counts = new Map();
    for (const c of every) counts.set(c.change.kind, (counts.get(c.change.kind) || 0) + 1);
    if (filter && !counts.has(filter)) filter = "";
    const found = filter ? every.filter((c) => c.change.kind === filter) : every;

    const text = progress(entry, every.length);
    if (status.textContent !== text) status.textContent = text;
    bar.hidden = !["running", "paused"].includes(entry.state);
    bar.value = entry.words ? entry.done / entry.words : 0;
    const said = [entry.notes].flat().filter((x) => typeof x === "string" && x).join(" ");
    notes.textContent = said;
    notes.hidden = !said;

    // Buttons are only made anew when others are wanted: one may have the keyboard.
    const wanted = entry.state === "paused" ? ["Resume", "Stop"] : MOVING.includes(entry.state) ? ["Pause", "Stop"]
      : entry.state === "failed" ? ["Try again", "Stop"] : ["Close"];
    if (controls.dataset.is !== wanted.join()) {
      controls.dataset.is = wanted.join();
      const run = { Pause: () => steer("pause"), Resume: () => steer("resume"), "Try again": () => steer("resume"), Stop: () => stop(), Close: () => stop() };
      controls.replaceChildren(...wanted.map((label) => button(label, run[label])));
    }

    all.parentElement.hidden = !every.length;
    const wantedNow = filter ? found : found.filter((c) => !isQuestion(c.change));
    const key = JSON.stringify([...counts]) + every.length;
    if (kinds.dataset.is !== key) {
      kinds.dataset.is = key;
      kinds.replaceChildren(h("option", { value: "" }, `All kinds (${n(every.length)})`),
        ...[...counts].map(([kind, count]) => h("option", { value: kind }, `${KINDS[kind] || kind} (${n(count)})`)));
    }
    kinds.value = filter;
    all.hidden = !wantedNow.length;
    if (all.dataset.is !== filter + wantedNow.length) {
      all.dataset.is = filter + wantedNow.length;
      if (!all.firstChild) all.append(button("", () => void decideAll("accepted")), button("", () => void decideAll("rejected")));
      all.children[0].textContent = `Accept all ${n(wantedNow.length)}`;
      all.children[1].textContent = `Reject all ${n(wantedNow.length)}`;
      all.children[0].hidden = filter === "question";
      if (filter === "question") all.children[1].textContent = `Done with all ${n(wantedNow.length)}`;
    }

    // Only what differs is taken out or put in.
    const keep = new Set(found.map((c) => c.id));
    const active = document.activeElement;
    const had = list.contains(active) ? [...list.children].indexOf(active.closest("li")) : -1;
    if (!keep.size) list.replaceChildren();
    else for (const li of [...list.children]) if (!keep.has(+li.dataset.id)) li.remove();
    let after = list.firstElementChild;
    for (const c of found) {
      const li = item(c);
      if (li === after) after = after.nextElementSibling;
      else list.insertBefore(li, after);
    }
    mark();
    if (had >= 0 && !list.contains(document.activeElement)) focusItem(+list.children[Math.min(had, list.children.length - 1)]?.dataset.id);
  }

  const draw = () => (framed ||= requestAnimationFrame(render));

  // ---------------------------------------------------------------- start

  const local = () => (app.engines?.assistant || []).filter((m) => m.downloaded);
  const model = () => {
    const used = assistantInUse(app);
    return local().find((m) => m.id === used)?.id || local()[0]?.id;
  };

  // args: {ruleset, strategy, target} as far as an instruction named them.
  async function start(args = {}) {
    const doc = app.docs.current;
    if (!doc) throw new Error("Open a document first.");
    const entry = jobs.get(doc.id);
    if (entry) {
      // Nothing left of the last time: it makes room for the next.
      if (entry.state !== "done" || app.editor.openChanges().length) {
        setList(true);
        return render();
      }
      await stop(doc.id, true);
    }
    await app.refreshEngines();
    const what = "Suggest changes";
    if (!local().length) {
      return dialog({ title: what, className: "ask editing" }, (el, close) => {
        el.append(h("form", { onsubmit: (e) => (e.preventDefault(), close(), app.show("settings/models")) },
          h("h2", {}, what),
          h("p", {}, "This needs an assistant model on this computer, and none is downloaded yet."),
          h("div", { class: "buttons" }, h("button", { type: "button", onclick: () => close() }, "Cancel"),
            h("button", { type: "submit", class: "primary", autofocus: true }, "Open Settings"))));
      });
    }
    if (!(await app.docs.flush(doc.id))) return;
    const data = await app.api("/api/editing");
    // Started elsewhere, or forgotten by the page.
    if (data.jobs.some((j) => j.doc === doc.id)) {
      return ask(doc.id).then(follow);
    }
    const range = app.editor.blockRange();
    const scopes = [["document", "The whole text"], !range.empty && ["selection", "The paragraphs you selected"], ["here", "From here to the end"]].filter(Boolean);
    const wanted = (list, value, fallback) => (list.find((x) => x.id === value || x.name.toLowerCase() === String(value || "").toLowerCase())
      || list.find((x) => x.id === fallback) || list[0])?.id;
    const rules = wanted(data.rulesets, args.ruleset, app.prefs.get("ruleset"));
    // One that needs a model which is not here cannot be chosen.
    const usable = data.strategies.filter((s) => !s.needs || s.needs.downloaded);
    const strategy = wanted(usable, args.strategy, app.prefs.get("strategy") || "careful");
    const modelFor = (id) => data.strategies.find((s) => s.id === id)?.needs?.id || model();
    let scope = scopes.some(([id]) => id === args.target) ? args.target : range.empty ? "document" : "selection";
    const span = () => (scope === "selection" ? { from: range.from, to: range.to } : scope === "here" ? { from: range.from } : {});

    const chosen = await dialog({ title: what, className: "ask sheet editing" }, (el, close) => {
      const select = h("select", { id: "editing-ruleset" }, data.rulesets.map((r) => h("option", { value: r.id }, r.name)));
      select.value = rules;
      const note = h("p", { class: "muted", id: "editing-about" });
      select.onchange = () => (note.textContent = data.rulesets.find((r) => r.id === select.value)?.about || "");
      select.onchange();
      select.setAttribute("aria-describedby", "editing-about");
      const times = new Map(data.strategies.map((s) => [s.id, h("small", { class: "time" })]));
      // What the last answers belong to.
      let round = 0;
      async function estimate() {
        const mine = ++round;
        for (const time of times.values()) time.textContent = "";
        for (const s of usable) {
          const answer = await app.api(`/api/docs/${doc.id}/editing/estimate`, { method: "POST", json: { strategy: s.id, model: modelFor(s.id), ...span() } });
          if (mine !== round || !el.isConnected) return;
          if (answer.seconds == null) continue;
          const time = about(answer.seconds);
          times.get(s.id).textContent = `${time[0].toUpperCase()}${time.slice(1)} for ${many(answer.words, "word")}${answer.measured ? "" : " (a first guess)"}.`;
        }
      }
      const radio = (name, value, checked, label, ...more) => h("label", { class: "choice" },
        h("input", { type: "radio", name, value, checked, disabled: name === "strategy" && !usable.some((s) => s.id === value) }), h("span", {}, label, ...more));
      const missing = (s) => !usable.includes(s) && h("small", { class: "needs" }, `Works only with ${s.needs.name}, which is not on this computer. `,
        h("button", { type: "button", class: "link", onclick: () => (close(), app.show("settings/models")) }, "Get it in Settings"));
      const wish = h("input", { type: "text", id: "editing-wish", maxlength: "500", placeholder: "For example: keep my short sentences" });
      el.append(h("form", {
        onsubmit: (e) => {
          e.preventDefault();
          const form = new FormData(e.target);
          close({ ruleset: select.value, strategy: form.get("strategy"), wish: wish.value.trim() });
        },
        onchange: (e) => {
          if (e.target.name !== "scope") return;
          scope = e.target.value;
          estimate().catch(app.report);
        },
      },
        h("h2", {}, what),
        !app.prefs.get("editing_explained") && h("p", { class: "explain" },
          "An assistant on this computer reads your text and suggests changes. Nothing changes until you accept a suggestion, and you can go on writing meanwhile."),
        h("label", { for: "editing-ruleset" }, "Rules"), select, note,
        h("button", { type: "button", class: "link", onclick: () => (close(), app.show("settings/editing")) }, "Change the rules…"),
        h("fieldset", {}, h("legend", {}, "How thoroughly"),
          data.strategies.map((s) => radio("strategy", s.id, s.id === strategy, s.name, h("small", {}, s.about), times.get(s.id), missing(s)))),
        h("fieldset", {}, h("legend", {}, "Which text"), scopes.map(([id, label]) => radio("scope", id, id === scope, label))),
        h("label", { for: "editing-wish" }, "Anything special this time? (optional)"), wish,
        h("div", { class: "buttons" }, h("button", { type: "button", onclick: () => close() }, "Cancel"),
          h("button", { type: "submit", class: "primary", autofocus: true }, what))));
      estimate().catch(app.report);
    });
    if (!chosen) return;
    for (const [key, value] of [["ruleset", chosen.ruleset], ["strategy", chosen.strategy], ["editing_explained", "1"]]) app.prefs.set(key, value);
    if (!(await app.docs.flush(doc.id))) return;
    app.editor.clearChanges(doc.id);
    const { wish, ...rest } = chosen;
    await app.api(`/api/docs/${doc.id}/editing`, { method: "POST", json: { ...rest, ...(wish ? { wish } : {}), model: modelFor(rest.strategy), ...span() } });
    filter = "";
    await ask(doc.id);
    follow();
  }

  // ---------------------------------------------------------------- events

  addEventListener("resize", () => jobs.has(docId()) && draw());
  app.on("document", () => {
    const id = docId();
    items.clear();
    list.replaceChildren();
    filter = "";
    draw();
    if (!id) return;
    if (jobs.has(id)) {
      place(id);
      follow();
    } else if (remembered().has(id)) ask(id).then(follow).catch(app.report);
  });
  app.on("changes", (id) => {
    tell(id);
    if (id === docId()) draw();
  });
  app.on("pick", (id) => {
    render();
    choose(id);
  });
  app.on("renewed", () => [...jobs.keys()].forEach(tell));
  document.addEventListener("visibilitychange", () => {
    clearTimeout(timer);
    timer = null;
    follow();
  });

  return {
    settings: () => [rulesetSection(app, {
      show: async (id) => {
        remember(id, true);
        await app.docs.open(id);
        await ask(id);
        follow();
      },
    })],
    start,
    stop: () => stop(),
    next: () => go(1),
    previous: () => go(-1),
    accept: () => decideOne("accepted"),
    reject: () => decideOne("rejected"),
    acceptAll: () => decideAll("accepted", ""),
    rejectAll: () => decideAll("rejected", ""),
    // Reading, or waiting to go on.
    get busy() {
      return [...MOVING, "paused"].includes(job()?.state);
    },
    get active() {
      return jobs.has(docId());
    },
    get open() {
      return app.editor.openChanges().length;
    },
  };
}
