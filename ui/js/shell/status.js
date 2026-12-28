// The status line: how much is written, whether it is stored, language, network.

import { $ } from "../core/dom.js";
import { createProgress, readingTime } from "./progress.js";

export function createStatus(app) {
  const progress = createProgress(app);
  let timer = null;

  function render() {
    clearTimeout(timer);
    timer = null;
    const doc = app.docs.current;
    for (const el of document.querySelectorAll("#status .of-doc")) el.hidden = !doc;
    if (doc) {
      const words = progress.count();
      $("#count").textContent = `${words.toLocaleString()} word${words === 1 ? "" : "s"}`;
      $("#minutes").textContent = readingTime(words);
      $("#saved").textContent = app.docs.failed() ? "NOT SAVED" : doc.pending ? "Saving…" : !doc.unsaved ? "Saved" : doc.home.kind === "file" ? "Not saved to the file" : "Draft";
      $("#saved").classList.toggle("bad", app.docs.failed());
    }
    const language = app.languages?.find((l) => l.code === app.lang);
    $("#language").textContent = language?.native || app.lang;
    const on = app.settings?.network;
    $("#network").textContent = on ? "Network on" : "Network off";
    $("#network").classList.toggle("on", Boolean(on));
    const goal = +app.prefs.get("goal") || 0;
    const done = progress.today();
    $("#goal-text").textContent = goal ? `${done.toLocaleString()} / ${goal.toLocaleString()} words${done >= goal ? " ✓" : ""}` : "Set a goal";
    $("#goal meter").hidden = !goal;
    $("#goal meter").value = goal ? Math.min(1, done / goal) : 0;
  }
  const soon = () => (timer ||= setTimeout(render, 200));

  $("#goal").onclick = async () => {
    const answer = await app.ask({
      title: "Words to write today",
      text: "Words you type or dictate in a day. Leave empty for no goal.",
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
  app.on("document", () => (progress.rebase(), render()));
  app.on("documents", soon);
  app.on("settings", render);
}
