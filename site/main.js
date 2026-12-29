// Everything here is extra: the page reads and downloads without it.
"use strict";

const $ = (selector) => document.querySelector(selector);
const $$ = (selector) => [...document.querySelectorAll(selector)];

// ---------------------------------------------------------------- downloads

/** "mac", "windows", "linux" or "" for a system there is no download for. A
    browser cannot tell an Intel Mac from an Apple one, so the button says which
    it needs. */
function system() {
  const agent = navigator.userAgent;
  // An iPad says it is a Mac; only it has a touch screen.
  if (/Android|iPhone|iPad|CrOS/.test(agent) || navigator.maxTouchPoints > 1 && /Mac/.test(agent)) return "";
  if (/Windows/.test(agent)) return "windows";
  if (/Macintosh|Mac OS X/.test(agent)) return "mac";
  return /Linux (x86_64|amd64)/i.test(agent) ? "linux" : "";
}

function downloads() {
  const mine = system();
  const groups = $$(".system");
  const all = $(".all-systems");
  for (const group of groups) {
    group.hidden = group.dataset.system !== mine;
    group.classList.toggle("only", !group.hidden);
  }
  $(".other-system").hidden = mine !== "";
  all.hidden = false;
  all.onclick = () => {
    for (const group of groups) {
      group.hidden = false;
      group.classList.remove("only");
    }
    all.hidden = true;
    // The button is gone: the keyboard goes on at the first download.
    $(".system .button").focus();
  };
}

// ---------------------------------------------------------------- demo

function demo() {
  const sheet = $(".sheet");
  const title = $(".doc-title");
  const said = $(".said");
  const toggle = $("#demo-toggle");
  const sentences = $$(".s");
  const extra = $$(".s.extra");
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  let paused = false;
  let run = 0; // a new run makes the old one end at its next step

  for (const sentence of sentences) {
    const words = sentence.textContent.trim().split(" ").map((word) => {
      const span = document.createElement("span");
      span.textContent = word + " ";
      return span;
    });
    sentence.replaceChildren(...words);
  }
  const words = $$(".s span");

  async function wait(ms, mine) {
    for (let left = ms; left > 0; left -= 50) {
      await new Promise((done) => setTimeout(done, 50));
      while (paused && mine === run) await new Promise((done) => setTimeout(done, 100));
      if (mine !== run) throw new Error("stopped");
    }
  }

  const say = (text) => {
    said.textContent = text && `“${text}”`;
    sheet.classList.toggle("speaking", text !== "");
  };
  const mark = (name, on) => extra.forEach((s) => s.classList.toggle(name, on));

  function reset() {
    say("");
    title.classList.remove("big-title");
    mark("struck", false);
    mark("fading", false);
    mark("gone", false);
    words.forEach((word) => word.classList.remove("unsaid", "caret"));
  }

  async function command(text, mine, apply) {
    say(text);
    await wait(1300, mine);
    await apply();
    say("");
    await wait(1100, mine);
  }

  async function play() {
    const mine = ++run;
    try {
      for (;;) {
        reset();
        words.forEach((word) => word.classList.add("unsaid"));
        await wait(600, mine);
        for (const sentence of sentences) {
          say(sentence.textContent.trim());
          let last;
          for (const word of sentence.children) {
            await wait(150, mine);
            last?.classList.remove("caret");
            word.classList.remove("unsaid");
            word.classList.add("caret");
            last = word;
          }
          await wait(250, mine);
          last.classList.remove("caret");
        }
        say("");
        await wait(900, mine);
        await command("Remove the last three sentences", mine, async () => {
          mark("struck", true);
          await wait(1100, mine);
          mark("fading", true);
          await wait(600, mine);
          mark("gone", true);
        });
        await command("Make the title bigger", mine, () => title.classList.add("big-title"));
        await command("Undo", mine, () => title.classList.remove("big-title"));
        await command("Undo", mine, () => {
          mark("gone", false);
          mark("fading", false);
          mark("struck", false);
        });
        await wait(2500, mine);
      }
    } catch (error) {
      if (error.message !== "stopped") throw error;
    }
  }

  function start() {
    run++;
    reset();
    paused = false;
    sheet.classList.remove("paused");
    toggle.textContent = "Pause";
    toggle.hidden = still.matches;
    if (still.matches) {
      // One picture that tells the story: an instruction and what it strikes.
      mark("struck", true);
      said.textContent = "“Remove the last three sentences”";
      sheet.classList.add("speaking");
    } else {
      play();
    }
  }

  toggle.onclick = () => {
    paused = !paused;
    sheet.classList.toggle("paused", paused);
    toggle.textContent = paused ? "Play" : "Pause";
  };
  still.addEventListener("change", start);
  start();
}

// ---------------------------------------------------------------- markdown

function markdown() {
  const lines = $$(".md .line");
  function go(line) {
    for (const other of lines) {
      const at = other === line;
      other.classList.toggle("at", at);
      other.tabIndex = at ? 0 : -1;
      other.querySelector(".raw").hidden = !at;
      other.querySelector(".shown").hidden = at;
    }
  }
  lines.forEach((line, i) => {
    const raw = document.createElement("span");
    raw.className = "raw";
    raw.textContent = line.dataset.raw;
    line.append(raw);
    line.onclick = line.onfocus = () => go(line);
    line.onkeydown = (event) => {
      const next = lines[i + ({ ArrowDown: 1, ArrowUp: -1 }[event.key] ?? 0)];
      if (next === line || !next) return;
      event.preventDefault();
      go(next);
      next.focus();
    };
  });
  go($(".md .line.at"));
  $(".md-hint").hidden = false;
}

// ---------------------------------------------------------------- picker

// The rules of src/models/fit.rs and src/hardware.rs; tests/site/run.py compares
// the answers with the program's.
const GB = 2 ** 30;
const SIZES = [8, 16, 24, 32, 48, 64, 96, 128];
const SAME = 0.3;
const ROOMY_GB = 16;
const LIGHT = 1.5e9;

function recommend(models, lang, gb, mac) {
  const memory = gb * GB;
  const budget = !mac ? memory / 2 : memory > 36 * GB ? (memory / 4) * 3 : (memory / 3) * 2;
  // A Mac's graphics chip needs everything in its share. Else what is held goes
  // in half of the memory, and with the file pages in 85 % (3/4 to be good).
  const share = (own, all) =>
    mac ? (all <= budget ? "good" : "no") : own > budget || all > (memory / 100) * 85 ? "no" : all > (memory / 4) * 3 ? "tight" : "good";
  const fits = (model) => (mac || !model.needs_gpu) && share(model.own, model.own + model.cached) !== "no";
  const left = models.filter((m) => m.purpose === "speech" && m.languages?.[lang] !== undefined && fits(m));
  // By error rate; among about equal ones the smaller first.
  const ranked = [];
  while (left.length) {
    const best = Math.min(...left.map((m) => m.languages[lang]));
    const next = left
      .filter((m) => m.languages[lang] - best < SAME - 0.001)
      .reduce((a, b) => (b.own + b.cached < a.own + a.cached ? b : a));
    ranked.push(...left.splice(left.indexOf(next), 1));
  }
  const speech = (gb < ROOMY_GB && ranked.find((m) => m.own + m.cached <= LIGHT)) || ranked[0];
  const assistant = models.find(
    (m) => m.purpose === "assistant" && (mac ? m.from_gb : m.from_gb_cpu) <= gb && fits(m) &&
      share(m.own + (speech?.own ?? 0), m.own + m.cached + (speech ? speech.own + speech.cached : 0)) === "good",
  );
  return { speech, assistant };
}

async function picker() {
  const { languages, models } = await (await fetch("models.json")).json();
  const form = $(".picker");
  const slider = $("#memory");
  const select = $("#language");
  for (const language of languages) {
    select.add(new Option(language.name, language.code));
  }
  if (system()) form.querySelector(`[value="${system()}"]`).checked = true;
  const size = (model) => `${(model.bytes / 1e9).toFixed(1)} GB to download`;

  function show() {
    const gb = SIZES[slider.value];
    const lang = select.value;
    const { speech, assistant } = recommend(models, lang, gb, form.elements.system.value === "mac");
    const unit = ["zh", "ja", "ko"].includes(lang) ? "characters" : "words";
    $("#memory-shown").textContent = `${gb} GB`;
    slider.setAttribute("aria-valuetext", `${gb} GB`);
    $("#pick-speech").textContent = speech?.name ?? "Nothing fits";
    $("#pick-speech-more").textContent = speech
      ? `${size(speech)}. About ${speech.languages[lang].toFixed(1)} of 100 ${unit} wrong.`
      : "";
    $("#pick-assistant").textContent = assistant?.name ?? "None";
    $("#pick-assistant-more").textContent = assistant
      ? `${size(assistant)}. ${assistant.note}`.trim()
      : "Not enough memory for both. Dictation still works.";
  }
  form.oninput = show;
  form.onsubmit = (event) => event.preventDefault();
  show();
  form.hidden = false;
  $(".picks").hidden = false;
  $(".picks-source").hidden = false;
}

downloads();
demo();
markdown();
picker().catch((error) => console.error("the model picker:", error));
