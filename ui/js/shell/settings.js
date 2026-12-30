// Settings: language and models, voice, network, looks, the document, keys.

import { openLink } from "../actions.js";
import { dialog } from "../core/dialogs.js";
import { h, size } from "../core/dom.js";
import { assistantInUse } from "../core/engines.js";
import { LARGER, PAPERS, READS, RECORDINGS, THEMES, fontsWith, sizesWith, zoomsWith } from "../core/options.js";
import * as models from "./models.js";

const SECTIONS = [["models", "Language & models"], ["voice", "Voice"], ["editing", "AI Editing"], ["network", "Network & cloud"], ["look", "Look"], ["document", "Document"], ["shortcuts", "Shortcuts"]];
const RELEASES = "https://github.com/uguryagmur/vocalink/releases";

const row = (label, control, note) => h("label", { class: "row" }, h("span", {}, label), control, note && h("small", {}, note));
const select = (id, options, value, change) => {
  const el = h("select", { id }, options.map(([v, text, off]) => h("option", { value: v, disabled: off }, text)));
  el.value = value;
  el.onchange = () => change(el.value);
  return el;
};
const check = (id, label, checked, change, note) => h("label", { class: "check" },
  h("input", { id, type: "checkbox", checked, onchange: (e) => change(e.target.checked) }), h("span", {}, label, note && h("small", {}, note)));

export function createSettings(app) {
  let open = null;
  // The unfolded model rows, and the model being measured.
  const unfolded = new Set();
  let measuring = null;
  // The forms of services with something typed and not saved, until the settings close.
  const unsaved = new Map();
  let redraw = () => {};
  // Another package adds it; without it there is no section for it.
  const sectionsShown = () => SECTIONS.filter(([id]) => id !== "editing" || app.editing);

  const stopMeasuring = () => app.api(`/api/models/${measuring}/measure`, { method: "DELETE" }).catch(app.report);

  async function measure(m) {
    measuring = m.id;
    redraw();
    try {
      await app.api(`/api/models/${m.id}/measure?lang=${app.lang}`, { method: "POST" });
    } catch (e) {
      if (e.code !== "cancelled") app.report(e);
    }
    measuring = null;
    await app.refreshEngines().catch(app.report);
    redraw();
  }

  // "When I say … write …": the server keeps the list, as it is the user's text.
  function ownCommands() {
    const list = app.settings.phrases || [];
    const save = (next) => app.changeSettings({ phrases: next }).catch((e) => (app.report(e), Promise.reject(e)));
    const say = h("input", { id: "phrase-say", type: "text", dir: "auto", maxlength: "100", placeholder: "my sign off" });
    const write = h("textarea", { id: "phrase-write", dir: "auto", rows: "3", maxlength: "5000", placeholder: "Kind regards, …" });
    // The one being changed, if any.
    let old = null;
    const change = (p) => {
      old = p;
      say.value = p.say;
      write.value = p.write;
      say.focus();
    };
    const remove = async (p) => {
      await save(list.filter((x) => x !== p));
      app.message(`Deleted the command “${p.say}”.`, { actions: [{ label: "Undo", run: () => save([...(app.settings.phrases || []), p]) }] });
    };
    return [
      h("h3", {}, "When I say … write …"),
      h("p", { class: "muted" }, "Said on its own, or as a sentence of its own: a signature, an address, a clause. No model is needed."),
      h("ul", { class: "phrases" }, list.map((p) => h("li", {},
        h("b", { dir: "auto" }, p.say), h("span", { class: "muted", dir: "auto" }, p.write.split("\n")[0]),
        h("button", { type: "button", onclick: () => change(p) }, "Change"),
        h("button", { type: "button", class: "danger-text", onclick: () => void remove(p).catch(() => {}) }, "Delete")))),
      h("form", { class: "phrase", onsubmit: (e) => {
        e.preventDefault();
        const next = { say: say.value, write: write.value };
        // So that the list is drawn again.
        document.activeElement?.blur();
        const at = list.indexOf(old);
        save(at < 0 ? [...list, next] : list.map((p, i) => (i === at ? next : p))).catch(() => {});
      } },
        row("When I say", say), row("Write", write), h("div", { class: "buttons" }, h("button", { type: "submit" }, "Save"))),
    ];
  }

  const pref = (key, value) => {
    app.prefs.set(key, value);
    app.emit("settings");
  };

  // The one that is used when none was chosen.
  const chosen = (key, list, recommended) => {
    const wanted = app.prefs.get(key);
    if (wanted === "cloud" || wanted === "off") return wanted;
    const ready = list.filter((m) => m.downloaded);
    return (ready.find((m) => m.id === wanted) || ready.find((m) => m.id === recommended) || ready[0])?.id || "";
  };

  // Said once for each model: the assistant recommended for this computer now
  // measured better than the one in use.
  function suggest() {
    const { engines } = app;
    if (!engines?.recommended.assistant || !engines.helper.available || !app.settings?.setup_done) return;
    const best = engines.recommended.assistant;
    const used = assistantInUse(app);
    // "off" and "cloud" are not in the list.
    const [mine, other] = [used, best].map((id) => engines.assistant.find((m) => m.id === id));
    if (!mine || mine === other || app.prefs.get("suggested") === best) return;
    // Never on a guess: both measured, and clearly apart. A model that is no
    // longer offered and was never measured (Qwen 3.5 2B) is far behind.
    const better = mine.right == null ? mine.retired : other?.right - mine.right >= 3;
    if (!better) return;
    app.prefs.set("suggested", best);
    app.message("A better assistant is available for your computer.", {
      kind: "info", sticky: true, actions: [{ label: "Show it", run: () => show("models") }],
    });
  }
  app.on("engines", suggest);

  // Tokens at once: the choice, and what each costs.
  function contextChoice(m) {
    if (!m.contexts?.length) return null;
    const wait = (s) => (s == null ? "" : s < 90 ? `, ${s} s to read` : `, ${Math.round(s / 60)} min to read`);
    const choose = async (tokens) => {
      await app.changeSettings({ context: { [m.id]: tokens } });
      await app.refreshEngines();
    };
    const id = `context-${m.id}`;
    return [
      h("label", { class: "context", for: id }, "How much it reads at once"),
      h("select", { id, onchange: (e) => choose(+e.target.value).catch(app.report) }, m.contexts.map((c) =>
        h("option", { value: String(c.tokens), selected: c.tokens === m.context, "data-chosen": c.tokens === m.context },
          `${models.count(c.words)} ${models.unit(app.lang)}: ${size(c.memory)} of memory${wait(c.wait)}`))),
      h("small", {}, "The time is for reading that much before the first word of an answer."),
      h("small", { class: "note" }, `This model could read ${models.count(m.context_max)} tokens. VocalInk gives it ${models.count(m.context)}: ` +
        "more needs memory and time, and models answer worse from very long texts. Long documents are edited piece by piece, so nothing is left out."),
    ];
  }

  function measureButton(m) {
    if (!m.downloaded || m.purpose !== "assistant") return null;
    const id = `measure-${m.id}`;
    if (measuring === m.id) {
      return h("div", { class: "measure" }, h("progress", { "aria-label": `Measuring ${m.name}` }), h("span", { role: "status" }, "Measuring, about 15 seconds…"),
        h("button", { id, type: "button", "aria-label": `Stop measuring ${m.name}`, onclick: stopMeasuring }, "Cancel"));
    }
    const busy = app.voiceBusy();
    return h("div", { class: "measure" }, h("button", { id, type: "button", disabled: busy || measuring != null,
      title: busy ? "Stop dictating first." : null, onclick: () => void measure(m) }, "Measure on this computer"));
  }

  function details(m) {
    const lang = app.lang;
    const assistant = m.purpose === "assistant";
    const { read, write, tokens } = m.speed || {};
    const q = m.quality;
    return h("details", { open: unfolded.has(m.id), ontoggle: (e) => (e.target.open ? unfolded.add(m.id) : unfolded.delete(m.id)) },
      h("summary", { id: `more-${m.id}`, "aria-label": `Details of ${m.name}` }, "Details"),
      write != null && h("small", {}, `Reads ${models.rate(read)} and writes ${models.rate(write)} ${models.unit(lang)} a second, ${models.measuredOr(m)} on this computer ` +
        `(${models.rate(tokens.read)} and ${models.rate(tokens.write)} tokens a second).`),
      measureButton(m),
      assistant && m.own != null && h("small", {}, `Holds ${size(m.own)} of memory` +
        (m.cached ? `, and uses up to ${size(m.cached)} of file cache, which the computer takes back when something else needs it.` : ".")),
      contextChoice(m),
      m.note && h("small", {}, m.note),
      !m.note && q && h("small", {}, `It acted on ${q.story} of ${q.story_of} story sentences made to sound like orders.`),
      h("small", {}, `Licence: ${m.licence}.`));
  }

  function modelItem(m, key, used, recommended, list) {
    const busy = app.voiceBusy();
    return models.row(h("li", { class: "model" + (m.id === recommended ? " best" : ""), "data-id": m.id },
      h("div", { class: "about" },
        h("b", {}, m.name), m.id === recommended && h("span", { class: "badge" }, "Recommended"),
        models.short(m, app.lang), m.id === recommended && h("small", { class: "why" }, models.why(m, list, app.lang)),
        models.licenceWarning(m), m.error && h("small", { class: "bad" }, m.error)),
      h("div", { class: "actions" },
        m.downloaded
          ? [used === m.id ? h("span", { class: "badge used" }, "In use") : h("button", { "aria-label": `Use ${m.name}`, onclick: () => pref(key, m.id) }, "Use"),
            h("button", { class: "danger-text", "aria-label": `Delete ${m.name}`, disabled: busy, title: busy ? "Stop dictating first." : null, onclick: () => models.remove(app, m).catch(app.report) }, "Delete")]
          : m.progress != null
            ? [models.progressBar(m), h("button", { "aria-label": `Cancel ${m.name}`, onclick: () => models.cancel(app, m).catch(app.report) }, "Cancel")]
            : [h("button", { "aria-label": `${m.error ? "Retry" : "Download"} ${m.name}`, onclick: () => models.download(app, [m]).catch(app.report) }, m.error ? "Retry" : "Download"), models.discard(app, m)]),
      details(m)));
  }

  // Models that know the language and do not fit, closed until asked for.
  function tooBig(others) {
    return others.length > 0 && h("details", { class: "too-big", open: unfolded.has(""), ontoggle: (e) => (e.target.open ? unfolded.add("") : unfolded.delete("")) },
      h("summary", { id: "too-big" }, `Too big for this computer (${others.length})`),
      h("ul", {}, others.map((m) => h("li", {}, h("b", {}, m.name), ": " + m.reason + "."))));
  }

  const sections = {
    models() {
      const engines = app.engines;
      const lang = app.lang;
      const language = select("lang", app.languages.map((l) => [l.code, l.native === l.name ? l.name : `${l.native} (${l.name})`]), lang, async (code) => {
        if (app.docs.current) app.docs.change({ lang: code });
        await app.changeSettings({ language: code }).then(() => app.refreshEngines()).catch(app.report);
      });
      const speech = chosen("model." + lang, engines.speech, engines.recommended.speech);
      const engine = app.prefs.get("engine") || "local";
      const assistant = assistantInUse(app);
      const assistants = engines.assistant;
      const others = engines.others || [];
      const unknown = engines.hidden - others.length;
      return [
        row("Language you speak", language, app.docs.current ? "For this document, and new ones." : null),
        row("Speech recognition", select("engine", [["local", "A model on this computer"], ["apple", "Apple dictation" + (engines.apple.available ? "" : ` (${engines.apple.reason})`), !engines.apple.available], ["cloud", "A service on the internet"]], engine, (v) => pref("engine", v))),
        h("h3", {}, "Writes down what you say"),
        h("ul", { class: "models" }, engines.speech.map((m) => modelItem(m, "model." + lang, speech, engines.recommended.speech, engines.speech))),
        h("h3", {}, "Understands instructions"),
        !engines.helper.available && h("p", { class: "muted" }, "Not available: " + engines.helper.reason + "."),
        h("ul", { class: "models" }, assistants.map((m) => modelItem(m, "assistant", assistant, engines.recommended.assistant, assistants))),
        row("Or use", select("assistant-other", [["", "The model above"], ["cloud", "A service on the internet"], ["off", "No assistant"]],
          ["cloud", "off"].includes(assistant) ? assistant : "", (v) => pref("assistant", v || null))),
        tooBig(others),
        unknown > 0 && h("p", { class: "muted" }, `${unknown} more models are not listed: they do not know this language.`),
        h("p", { class: "muted" }, `Free, downloaded once, then used offline. Downloading contacts ${models.HOST}, which will see your IP address.`),
      ];
    },

    editing: () => [app.editing.settings()],

    voice() {
      const lang = app.lang;
      const voice = select("voice", [["", "Default"]], "", (v) => pref("voice." + lang, v || null));
      app.api(`/api/voices?lang=${lang}`).then((list) => {
        voice.replaceChildren(h("option", { value: "" }, "Default"), ...list.map((v) => h("option", { value: v.name }, v.name)));
        voice.value = list.some((v) => v.name === app.prefs.get("voice." + lang)) ? app.prefs.get("voice." + lang) : "";
      }).catch(app.report);
      const rate = app.prefs.get("rate") || "1";
      const shown = h("output", {}, (+rate).toFixed(1) + "×");
      const days = app.settings.recordings;
      const after = (n) => (n === 1 ? "1 day" : `${n} days`);
      return [
        h("h3", {}, "While you dictate"),
        check("commands", "Spoken punctuation", app.prefs.get("commands") !== "0", (on) => pref("commands", on ? "1" : "0"), "“comma”, “new paragraph”, “scratch that” (English and Turkish)."),
        check("join", "Go on with a sentence after a pause", app.prefs.get("join") !== "0", (on) => pref("join", on ? "1" : "0"), "Takes away the full stop and the capital that speech recognition puts wherever you stop to think. Works best with an assistant model on this computer."),
        check("instructions", "Instructions by voice", app.prefs.get("instructions") !== "0", (on) => pref("instructions", on ? "1" : "0"), "“delete the last sentence”, “make this a heading”."),
        check("review", "Show changes before using them", app.prefs.get("review") !== "0", (on) => pref("review", on ? "1" : "0"),
          "After “make this friendlier” you see old and new, and choose."),
        row("Keep recordings", select("recordings", RECORDINGS, String(days),
          (v) => app.changeSettings({ recordings: +v }).catch(app.report)),
          days ? `Recordings are deleted after ${after(days)}. One that could not be written down is kept for 30 days.` : "Recordings are never deleted."),
        ...ownCommands(),
        h("h3", {}, "Reading aloud"),
        row("Voice", voice),
        row("Speed", h("span", { class: "range" }, h("input", { id: "rate", type: "range", min: "0.6", max: "1.6", step: "0.1", value: rate,
          oninput: (e) => (shown.textContent = (+e.target.value).toFixed(1) + "×"), onchange: (e) => pref("rate", e.target.value) }), shown)),
        row("Where the AI suggests a change, read", select("read_changes", READS, app.prefs.get("read_changes") || "old", (v) => pref("read_changes", v))),
      ];
    },

    network() {
      const { network, cloud, services = [] } = app.settings;
      const service = (which, title, kinds, what) => {
        if (unsaved.has(which)) return unsaved.get(which);
        const value = cloud[which];
        const kind = select(`${which}-kind`, [["", "Not used"], ...kinds], value.kind, () => {});
        const url = h("input", { id: `${which}-url`, type: "url", value: value.url, spellcheck: "false" });
        const model = h("input", { id: `${which}-model`, type: "text", value: value.model, spellcheck: "false" });
        const key = h("input", { id: `${which}-key`, type: "password", autocomplete: "off", placeholder: value.has_key ? "A key is saved. Type to replace it." : "" });
        const listed = services.filter((s) => s[which + "_model"] || which === "assistant");
        const used = value.kind ? listed.find((s) => s.url === value.url) : null;
        const fill = select(`${which}-service`, [["", "Choose a service…"], ...listed.map((s) => [s.id, s.name])], used?.id || "", (id) => {
          const s = services.find((x) => x.id === id);
          if (!s) return;
          kind.value = s.kind;
          url.value = s.url;
          model.value = s[which + "_model"] || "";
          help.textContent = s.key_url ? `Get a key at ${s.key_url}` : "No key is needed.";
        });
        const help = h("small", { class: "muted" });
        const patch = async (part) => {
          unsaved.delete(which);
          try {
            await app.changeSettings({ cloud: { [which]: part } });
          } catch (e) {
            // Closed meanwhile: a key is not kept beyond that.
            if (open) unsaved.set(which, form);
            throw e;
          }
          app.message("Saved.", { kind: "done" });
        };
        // For a service from the list these are filled in; one of the user's own needs them.
        const technical = h("details", { open: Boolean(value.kind && !used) }, h("summary", {}, "Details"),
          row("Kind", kind), row("Address", url), row("Model", model));
        const form = h("form", { class: "service", oninput: () => unsaved.set(which, form), onsubmit: (e) => {
          e.preventDefault();
          patch({ kind: kind.value, url: url.value, model: model.value, ...(key.value ? { key: key.value } : {}) }).catch(app.report);
        } },
          h("h3", {}, title), h("p", { class: "muted" }, what),
          row("Service", fill), row("Your access key", key), help, technical,
          h("div", { class: "buttons" },
            value.has_key && h("button", { type: "button", class: "danger-text", onclick: () => patch({ key: "" }).catch(app.report) }, "Forget the key"),
            h("button", { type: "submit" }, "Save")));
        return form;
      };
      return [
        check("network-switch", "Allow the internet", network, (on) => app.changeSettings({ network: on }).catch(app.report),
          "Off by default. While off, nothing leaves this computer: a download or service asks first."),
        h("p", { class: "muted" }, "The AI models themselves can never reach the internet, whatever this says."),
        service("speech", "Writing down speech in the cloud", [["openai", "OpenAI-compatible"]], "Your recordings and the list of names go to this service, which also sees your IP address."),
        service("assistant", "Instructions in the cloud", [["openai", "OpenAI-compatible"], ["anthropic", "Anthropic"]], "What you say, the passage to be changed, the text around the cursor and the title go to this service, which also sees your IP address. For a diagram it is the selection or the whole text."),
      ];
    },

    look() {
      const zoom = app.prefs.get("zoom") || "1";
      return [
        row("Theme", select("theme", THEMES, app.prefs.get("theme") || "auto", (v) => app.view.set("theme", v))),
        row("Interface size", select("size", LARGER, app.prefs.get("size") || "1", (v) => app.view.set("size", v)),
          "Makes everything larger: buttons, menus and the page."),
        row("Page zoom", select("zoom", zoomsWith(zoom), zoom, (v) => app.view.set("zoom", v))),
        app.settings.window === false && check("spelling", "Check spelling", app.prefs.get("spelling") === "1", (on) => pref("spelling", on ? "1" : "0"),
          "Some browsers send what you write to their maker to check it."),
        check("selection-bar", "Bar at selected text", app.prefs.get("selbar") !== "0", (on) => pref("selbar", on ? "1" : "0"), "Bold, italic, read aloud and more, beside what you select. Alt+F10 goes to it."),
        check("focus", "Focus mode", app.prefs.get("focus") === "1", (on) => app.view.set("focus", on ? "1" : "0"), "Dims all but the paragraph you write and hides the bars."),
        check("typewriter", "Typewriter scrolling", app.prefs.get("typewriter") === "1", (on) => app.view.set("typewriter", on ? "1" : "0"), "The line you write stays in the middle."),
        check("mono", "Monospace for plain text", app.prefs.get("mono") === "1", (on) => app.view.set("mono", on ? "1" : "0")),
      ];
    },

    document() {
      const doc = app.docs.current;
      if (!doc) return [h("p", { class: "muted" }, "Open a document first.")];
      const s = doc.settings;
      const set = (key) => (v) => app.docs.change({ [key]: v });
      const rich = doc.mode === "rich";
      return [
        rich && row("Font", select("docfont", fontsWith(s.font).map((f) => [f, f]), s.font, set("font"))),
        rich && row("Size of normal text", select("docsize", sizesWith(s.size).map((n) => [String(n), n + " pt"]), String(s.size), (v) => set("size")(+v))),
        row("Paper", select("page-size", PAPERS, s.page, set("page"))),
        row("Direction", select("orientation", [["p", "Portrait"], ["l", "Landscape"]], s.landscape ? "l" : "p", (v) => set("landscape")(v === "l"))),
        row("Language", select("doclang", app.languages.map((l) => [l.code, l.native]), s.lang, (v) => (set("lang")(v), app.refreshEngines().catch(app.report)))),
        row("Names to spell right", h("input", { id: "names", type: "text", value: s.names || "", placeholder: "Comma separated", onchange: (e) => set("names")(e.target.value) }),
          "Character and place names. Used by models that take them."),
      ];
    },

    shortcuts: () => {
      const table = app.keys.table();
      return [check("wordkeys", "Use Word's keys", app.keys.word(), (on) => (pref("word_keys", on ? "1" : "0"), table.fill?.()),
        "Where VocalInk has a key of its own, Word's meaning wins, and VocalInk's gets another one."), table];
    },
  };

  function show(section = "models") {
    if (!sectionsShown().some(([id]) => id === section)) section = "models";
    if (open) return open.go(section);
    let part = section, body, nav, closing;
    function render() {
      // What is being typed in a field stays.
      const active = body.contains(document.activeElement) ? document.activeElement : null;
      if (active?.matches("input[type=text], input[type=url], input[type=password], textarea") && ["network", "voice", "editing"].includes(part)) return;
      const scroll = body.scrollTop;
      const id = active?.id, model = active?.closest(".model")?.dataset.id;
      body.replaceChildren(h("h2", {}, SECTIONS.find(([s]) => s === part)[1]), ...sections[part]().flat().filter(Boolean));
      body.scrollTop = scroll;
      if (id) body.querySelector("#" + CSS.escape(id))?.focus();
      else if (model) body.querySelector(`.model[data-id="${model}"] button`)?.focus();
      for (const b of nav.querySelectorAll("button[data-section]")) b.setAttribute("aria-current", String(b.dataset.section === part));
      app.decorate(body);
    }
    // A download says how far it is every second: only its row is drawn then.
    // Nothing else shown depends on the models.
    function update() {
      if (part !== "models") return;
      const fresh = h("div", {}, sections.models().flat().filter(Boolean));
      if (!models.updateRows(body, [...fresh.querySelectorAll("li.model")])) render();
    }
    // Measuring is not offered while the user dictates, and gives way.
    let busy = app.voiceBusy();
    const dictation = () => {
      if (app.voiceBusy() === busy) return;
      busy = app.voiceBusy();
      if (busy && measuring) stopMeasuring();
      update();
    };
    const offs = [app.on("settings", () => render()), app.on("engines", update), app.on("dictation", dictation)];
    closing = dialog({ title: "Settings", className: "settings" }, (el, close) => {
      redraw = () => open && update();
      nav = h("nav", { "aria-label": "Sections of the settings" }, sectionsShown().map(([id, title]) =>
        h("button", { "data-section": id, onclick: () => open.go(id), autofocus: id === part }, title)),
        app.settings.version && h("p", { class: "version" }, `VocalInk ${app.settings.version}`,
          h("button", { class: "link", onclick: () => openLink(app, RELEASES).catch(app.report) }, "Releases page")));
      body = h("div", { class: "body" });
      el.append(nav, body, h("button", { class: "close", onclick: () => close() }, "Done"));
      // A click beside it closes. (A property handler returning false would cancel clicks.)
      el.addEventListener("click", (e) => e.target === el && close());
      open = {
        go(to) {
          part = to;
          body.scrollTop = 0;
          render();
        },
      };
      render();
    }).then(() => {
      offs.forEach((off) => off());
      unsaved.clear();
      open = null;
    });
    app.refreshEngines().catch(app.report);
    return closing;
  }

  return { show };
}
