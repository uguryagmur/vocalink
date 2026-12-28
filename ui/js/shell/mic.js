// The microphone at the bottom of the page, and reading aloud next to it.
// The voice modules do the work; this shows what they say.

import { $ } from "../core/dom.js";
import { icon } from "../core/icons.js";

const LABELS = { idle: "Click and speak", listening: "Listening… text appears when you pause", thinking: "Writing…" };

export function createMic(app) {
  let state = "idle", paused = false;
  const mic = $("#dictate");
  const waiting = [];

  function render() {
    // Writing down and finishing look like thinking.
    const look = state === "idle" || state === "listening" ? state : "thinking";
    mic.dataset.state = look;
    mic.setAttribute("aria-pressed", String(Boolean(app.dictation?.on)));
    mic.setAttribute("aria-label", app.dictation?.on ? "Stop dictating" : "Start dictating");
    mic.setAttribute("aria-disabled", String(!app.dictation));
    mic.replaceChildren(icon(app.dictation?.on ? "stop" : "mic"));
    $("#mic-label").textContent = app.dictation ? LABELS[look] : "Dictation is not available in this version";
    $("#level").style.setProperty("--level", look === "listening" ? $("#level").style.getPropertyValue("--level") : 0);
    const reading = Boolean(app.reading?.on);
    $("#read").hidden = reading;
    for (const id of ["#prev", "#pause", "#next", "#stop"]) $(id).hidden = !reading;
    $("#pause").replaceChildren(icon(paused ? "play" : "pause"));
    $("#pause").setAttribute("aria-label", paused ? "Resume reading" : "Pause reading");
    $("#read").setAttribute("aria-disabled", String(!app.reading));
    $("#dock").hidden = !app.docs.current;
  }

  let drawn = "";
  app.on("dictation", (detail) => {
    if (detail?.state) state = detail.state;
    else if (!detail) state = app.dictation?.on ? "listening" : "idle";
    if (detail?.level !== undefined) $("#level").style.setProperty("--level", Math.min(1, detail.level));
    if (detail?.heard !== undefined) {
      $("#heard").textContent = detail.heard;
      $("#heard").hidden = !detail.heard;
    }
    // The level comes many times a second; the rest is drawn only when it changes.
    const now = `${state} ${app.dictation?.on}`;
    if (now !== drawn || !detail) render();
    drawn = now;
    if (state === "idle") for (const done of waiting.splice(0)) done();
  });
  app.on("reading", (detail) => {
    paused = Boolean(detail?.paused);
    render();
  });
  app.on("document", () => {
    $("#heard").hidden = true;
    render();
  });

  for (const el of $("#dock").querySelectorAll("button")) el.onmousedown = (e) => e.preventDefault();
  mic.onclick = () => app.run("toggle_dictation");
  $("#read").onclick = () => app.run("read_aloud", { scope: "here" });
  $("#pause").onclick = () => app.run("pause_reading");
  $("#stop").onclick = () => app.run("stop_reading");
  $("#prev").onclick = () => app.run("read_previous");
  $("#next").onclick = () => app.run("read_next");

  app.voiceBusy = () => Boolean(app.dictation?.busy ?? (app.dictation?.on || state !== "idle"));
  // Stops the voice and waits for words still on their way. False: some could
  // not be written, which the user has to see before anything goes.
  app.quietVoice = async () => {
    if (app.reading?.on) app.reading.stop();
    if (!app.voiceBusy()) return true;
    // An instruction is being carried out: waiting here would wait for itself.
    const inside = state === "thinking";
    if (app.dictation.on) await app.dictation.stop();
    if (inside) return true;
    if (app.dictation.finished) return app.dictation.finished();
    if (state !== "idle") await new Promise((done) => waiting.push(done));
    return true;
  };
}
