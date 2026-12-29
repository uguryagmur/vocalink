// The first run: language, models, download, and a page to try it on.

import { dialog } from "../core/dialogs.js";
import { h, size } from "../core/dom.js";
import { icon } from "../core/icons.js";
import * as models from "./models.js";

export function createSetup(app) {
  let running = false;

  async function show() {
    if (running) return;
    running = true;
    // A failure must not stop it from being opened again.
    try {
      await steps();
    } finally {
      running = false;
    }
  }

  async function steps() {
    const computer = await app.api("/api/hardware");
    let lang = app.settings.language || navigator.language.slice(0, 2);
    if (!app.languages.some((l) => l.code === lang)) lang = "en";
    let step = 1, engines = null, picked = {}, wanted = [];

    await dialog({ title: "Set up VocalInk", className: "setup" }, (el, close) => {
      const body = h("div", { class: "card" });
      el.append(body);
      // Only the buttons end the first run.
      el.addEventListener("cancel", (e) => e.preventDefault());
      // A browser closes it anyway on the second or third Esc: not let through.
      el.addEventListener("keydown", (e) => e.key === "Escape" && e.preventDefault());

      async function finish(start) {
        await app.changeSettings({ setup_done: true, language: lang });
        await app.refreshEngines();
        off();
        close();
        if (start && !app.docs.current) await app.run("new_document");
      }
      const skip = () => h("button", { class: "link", onclick: () => finish(false).catch(app.report) }, "Skip for now");

      function languageStep() {
        const list = h("ul", { class: "languages" });
        const search = h("input", { type: "search", placeholder: "Search", "aria-label": "Search languages", autofocus: true });
        const render = () => {
          const q = search.value.trim().toLocaleLowerCase();
          list.replaceChildren(...app.languages.filter((l) => `${l.name} ${l.native} ${l.code}`.toLocaleLowerCase().includes(q)).map((l) =>
            h("li", {}, h("button", { "aria-pressed": String(l.code === lang), "data-lang": l.code,
              onclick: () => {
                lang = l.code;
                render();
                list.querySelector(`[data-lang="${l.code}"]`).focus();
              },
              ondblclick: () => next().catch(app.report),
            }, h("span", { dir: l.rtl ? "rtl" : "ltr", lang: l.code }, l.native), h("small", {}, l.name)))));
        };
        search.oninput = render;
        render();
        return [
          h("h1", {}, "Welcome to VocalInk"),
          h("p", {}, "Which language do you speak and write?"),
          search, list,
          h("div", { class: "buttons" }, skip(), h("button", { class: "primary", onclick: () => next().catch(app.report) }, "Continue")),
        ];
      }

      async function next() {
        await app.changeSettings({ language: lang });
        engines = await app.api(`/api/engines?lang=${lang}`);
        picked = { speech: engines.recommended.speech || engines.speech[0]?.id, assistant: engines.recommended.assistant || "" };
        step = 2;
        render();
      }

      const card = (kind, m) => [h("label", { class: "choice" },
        h("input", { type: "radio", name: kind, value: m.id, checked: picked[kind] === m.id, onchange: () => ((picked[kind] = m.id), render()) }),
        h("span", {}, h("b", {}, m.name), m.id === engines.recommended[kind] && h("span", { class: "badge" }, "Recommended"),
          m.downloaded && h("span", { class: "badge used" }, "Already here"), h("small", {}, models.facts(m, lang)), models.explain(m))),
      // Outside the label: a button of its own.
      m.partial > 0 && h("p", { class: "note" }, `${size(m.partial)} of ${m.name} is here from a download that did not finish. `, models.discard(app, m))];

      function group(kind, title, list, none) {
        const main = list.filter((m) => m.id === picked[kind]);
        const more = list.filter((m) => m.id !== picked[kind] && m.fit !== "too_big");
        return h("section", {}, h("h2", {}, title),
          main.map((m) => card(kind, m)),
          none && h("label", { class: "choice" }, h("input", { type: "radio", name: kind, value: "", checked: !picked[kind], onchange: () => ((picked[kind] = ""), render()) }), h("span", {}, h("b", {}, none))),
          more.length > 0 && h("details", {}, h("summary", {}, "More choices"), more.map((m) => card(kind, m))));
      }

      function modelStep() {
        const chosen = [...engines.speech, ...engines.assistant].filter((m) => m.id === picked.speech || m.id === picked.assistant);
        const missing = chosen.filter((m) => !m.downloaded);
        const total = missing.reduce((n, m) => n + m.bytes, 0);
        return [
          h("h1", {}, "Choose what runs on this computer"),
          h("p", { class: "computer" }, "Your computer: " + computer.summary),
          group("speech", "Writes down what you say", engines.speech),
          engines.assistant.length > 0 && group("assistant", "Understands instructions, like “delete the last sentence”", engines.assistant, "Without it"),
          missing.length > 0 && h("p", { class: "note" }, "Downloading contacts huggingface.co, which will see your IP address. Nothing else is sent, and afterwards everything works offline."),
          h("div", { class: "buttons" },
            h("button", { class: "link", onclick: () => ((step = 1), render()) }, "Back"), skip(),
            engines.apple.available && h("button", { onclick: () => (app.prefs.set("engine", "apple"), finish(true).catch(app.report)) }, "Use Apple dictation"),
            h("button", { class: "primary", autofocus: true, onclick: () => start(chosen, missing).catch(app.report) }, missing.length ? `Download (${size(total)})` : "Continue")),
        ];
      }

      function choose() {
        app.prefs.set("engine", "local");
        app.prefs.set("model." + lang, picked.speech);
        app.prefs.set("assistant", picked.assistant || "off");
      }

      async function start(chosen, missing) {
        wanted = chosen.map((m) => m.id);
        choose();
        if (missing.length) {
          await app.changeSettings({ language: lang });
          if (!(await models.download(app, missing))) return;
          engines = await app.api(`/api/engines?lang=${lang}`);
          step = 3;
        } else step = 4;
        render();
      }

      function progressStep() {
        const all = [...engines.speech, ...engines.assistant].filter((m) => wanted.includes(m.id));
        const done = all.every((m) => m.downloaded);
        return [
          h("h1", {}, done ? "Ready" : "Downloading"),
          h("ul", { class: "models" }, all.map((m) => models.row(h("li", { class: "model", "data-id": m.id },
            h("div", { class: "about" }, h("b", {}, m.name), m.error && h("small", { class: "bad" }, m.error)),
            h("div", { class: "actions" }, m.downloaded ? h("span", { class: "badge used" }, "Done")
              : m.progress != null ? [models.progressBar(m), h("button", { "aria-label": `Cancel ${m.name}`, onclick: () => models.cancel(app, m).then(() => ((step = 2), next())).catch(app.report) }, "Cancel")]
                : [h("button", { "aria-label": `Retry ${m.name}`, onclick: () => models.download(app, [m]).catch(app.report) }, "Retry"), models.discard(app, m)]))))),
          h("div", { class: "buttons" }, skip(), h("button", { class: "primary", disabled: !done, onclick: () => ((step = 4), render()) }, "Continue")),
        ];
      }

      function tryStep() {
        return [
          h("h1", {}, "Try it for a minute"),
          h("p", {}, "Press the big microphone at the bottom, then say:"),
          h("p", { class: "sample" }, "“The morning was bright comma and the harbour was quiet period new paragraph”"),
          h("p", {}, "Then try “scratch that”, or ask: “delete the last sentence”. Every change is one Undo away."),
          h("div", { class: "buttons" }, h("button", { class: "primary", autofocus: true, onclick: () => finish(true).catch(app.report) }, icon("mic"), "Open a page and try it")),
        ];
      }

      // While it downloads only what changed is drawn: the keyboard stays.
      let drawn = "";
      function update() {
        const nodes = [languageStep, modelStep, progressStep, tryStep][step - 1]().filter(Boolean);
        const next = h("div", {}, nodes);
        if (step === 3 && models.updateRows(body, [...next.querySelectorAll("li.model")])) {
          body.querySelector("h1").textContent = next.querySelector("h1").textContent;
          body.querySelector(".buttons .primary").disabled = next.querySelector(".buttons .primary").disabled;
        } else if (step !== 2 || next.innerHTML !== drawn) render();
      }

      function render() {
        const active = document.activeElement;
        const keep = body.contains(active) && active.matches("input[type=radio]") ? [active.name, active.value] : null;
        const more = [...body.querySelectorAll("details")].map((d) => d.open);
        body.dataset.step = step;
        body.replaceChildren(...[languageStep, modelStep, progressStep, tryStep][step - 1]().filter(Boolean));
        drawn = body.innerHTML;
        body.querySelectorAll("details").forEach((d, i) => (d.open = Boolean(more[i])));
        if (keep) body.querySelector(`input[name="${keep[0]}"][value="${keep[1]}"]`)?.focus();
        else body.querySelector("[autofocus]")?.focus();
      }
      const off = app.on("engines", () => {
        if (step !== 2 && step !== 3) return;
        app.api(`/api/engines?lang=${lang}`).then((found) => ((engines = found), update())).catch(app.report);
      });
      render();
    });
  }

  return { show };
}
