// The status line: how much is written, whether it is stored, language, network.

import { $ } from "../core/dom.js";

const WORDS_A_MINUTE = 230;

export function createStatus(app) {
  // Words each document had when it was first seen, to count this session's.
  const start = new Map();
  let timer = null;

  function written() {
    const doc = app.docs.current;
    if (!doc) return 0;
    const words = app.editor.stats().words;
    if (!start.has(doc.id)) start.set(doc.id, { at: words, now: words });
    start.get(doc.id).now = words;
    return words;
  }
  const session = () => [...start.values()].reduce((n, x) => n + Math.max(0, x.now - x.at), 0);

  function render() {
    clearTimeout(timer);
    timer = null;
    const doc = app.docs.current;
    for (const el of document.querySelectorAll("#status .of-doc")) el.hidden = !doc;
    if (doc) {
      const words = written();
      $("#count").textContent = `${words.toLocaleString()} word${words === 1 ? "" : "s"}`;
      $("#minutes").textContent = `${Math.ceil(words / WORDS_A_MINUTE)} min read`;
      $("#saved").textContent = app.docs.failed() ? "NOT SAVED" : doc.pending ? "Saving…" : !doc.unsaved ? "Saved" : doc.home.kind === "file" ? "Not saved to the file" : "Draft";
      $("#saved").classList.toggle("bad", app.docs.failed());
    }
    const language = app.languages?.find((l) => l.code === app.lang);
    $("#language").textContent = language?.native || app.lang;
    const on = app.settings?.network;
    $("#network").textContent = on ? "Network on" : "Network off";
    $("#network").classList.toggle("on", Boolean(on));
    const goal = +app.prefs.get("goal") || 0;
    const done = session();
    $("#goal-text").textContent = goal ? `${done.toLocaleString()} / ${goal.toLocaleString()} words${done >= goal ? " ✓" : ""}` : "Set a goal";
    $("#goal meter").hidden = !goal;
    $("#goal meter").value = goal ? Math.min(1, done / goal) : 0;
  }
  const soon = () => (timer ||= setTimeout(render, 200));

  $("#goal").onclick = async () => {
    const answer = await app.ask({
      title: "Words to write today",
      text: "Counted from when you opened VocalInk. Leave empty for no goal.",
      input: app.prefs.get("goal") || "",
      buttons: [{ label: "Cancel", value: null }, { label: "Set", value: true, kind: "primary" }],
    });
    if (!answer) return;
    app.prefs.set("goal", parseInt(answer.input, 10) > 0 ? parseInt(answer.input, 10) : null);
    render();
  };
  $("#language").onclick = () => app.show("settings/models");
  $("#network").onclick = () => app.show("settings/network");

  app.on("changed", soon);
  app.on("document", () => (written(), render()));
  app.on("documents", soon);
  app.on("settings", render);
}
