// The microphone at the bottom of the page, and reading aloud next to it.
// The voice modules do the work; this shows what they say.

import { dialog } from "../core/dialogs.js";
import { $, h } from "../core/dom.js";
import { icon } from "../core/icons.js";

const LABELS = {
  idle: "Click and speak", listening: "Listening… text appears when you pause", thinking: "Writing…",
  instruction: "Listening for an instruction… let go when done", paused: "Paused while reading aloud",
};
// How long the words just heard stay beside the microphone.
const HEARD_FOR = 6000;

export function createMic(app) {
  let state = "idle", paused = false, held = false, fading = null;
  const mic = $("#dictate");

  function render() {
    // Writing down and finishing look like thinking.
    let look = state === "idle" || state === "listening" ? state : "thinking";
    // The microphone is held while something is being read.
    if (app.dictation?.on && app.reading?.on && !paused) look = "paused";
    else if (look === "listening" && held) look = "instruction";
    mic.dataset.state = look;
    mic.setAttribute("aria-pressed", String(Boolean(app.dictation?.on)));
    mic.setAttribute("aria-label", app.dictation?.on ? "Stop dictating" : "Start dictating");
    mic.setAttribute("aria-disabled", String(!app.dictation));
    mic.replaceChildren(icon(look === "instruction" ? "command" : look === "paused" ? "mic" : app.dictation?.on ? "stop" : "mic"));
    $("#level").dataset.state = look;
    $("#mic-label").textContent = app.dictation ? LABELS[look] : "Dictation is not available in this version";
    if (look !== "listening" && look !== "instruction") $("#level").style.setProperty("--level", 0);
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
      clearTimeout(fading);
      fading = setTimeout(() => ($("#heard").hidden = true), HEARD_FOR);
    }
    // The level comes many times a second; the rest is drawn only when it changes.
    const now = `${state} ${app.dictation?.on}`;
    if (now !== drawn || !detail) render();
    drawn = now;
  });
  app.on("reading", (detail) => {
    paused = Boolean(detail?.paused);
    render();
  });
  app.on("instruction", (on) => {
    held = on;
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

  app.voiceBusy = () => Boolean(app.recording || (app.dictation?.busy ?? (app.dictation?.on || state !== "idle")));
  // Shown while the last words of a document are written, with a way out.
  async function writingDown(written) {
    const title = "Writing down the last words…";
    // Else the dialog would put the cursor back to before the new words.
    const writing = $("#mount").contains(document.activeElement);
    if (writing) document.activeElement.blur();
    const done = await dialog({ title, className: "ask" }, (el, close) => {
      el.append(h("h2", {}, title), h("p", {}, "Nothing is closed before they are in the document."),
        h("div", { class: "buttons" }, h("button", { autofocus: true, onclick: () => close(false) }, "Cancel")));
      written.then(close);
    });
    if (writing) app.editor.focus();
    return done === true;
  }

  // Before a document is closed, removed or replaced: stops the voice and waits
  // for its words (all words without an `id`). False: stay, because the user
  // cancelled or a passage could not be written. `own`: the spoken instruction
  // that is asking, which cannot wait for itself.
  app.quietVoice = async (id, own) => {
    if (app.reading?.on) app.reading.stop();
    const voice = app.dictation;
    if (!voice) return true;
    await voice.stop();
    if (own) {
      if (!voice.pending(id, own.ticket)) return true;
      app.message("You went on speaking, so the document stays open.", { kind: "error" });
      return false;
    }
    return !voice.pending(id) || writingDown(voice.finished(id));
  };
}
