// The AI models as the settings and the first run show them.

import { h, size } from "../core/dom.js";

// Who sees the IP address of a download.
export const HOST = "huggingface.co and its download servers";

// Chinese, Japanese and Korean are measured by the character.
const characters = (lang) => ["zh", "ja", "ko"].includes(lang);
export const accuracy = (m, lang) => (m.error_rate == null ? ""
  : `about ${Math.round(100 - m.error_rate)} of 100 ${characters(lang) ? "characters" : "words"} right`);
export const count = (n) => Math.round(n).toLocaleString("en-US");
// Speech is counted in words; Chinese and Japanese speed in characters.
export const unit = (lang) => (["zh", "ja"].includes(lang) ? "characters" : "words");
export const rate = (n) => count(n >= 10 ? n : Math.max(1, n));
export const measuredOr = (m) => (m.speed.measured ? "measured" : "expected");

// How good it is, out of 100.
function quality(m, lang) {
  if (m.purpose !== "assistant") return accuracy(m, lang) && `${accuracy(m, lang)} in a standard reading test; your voice will differ`;
  const q = m.quality;
  if (!q) return "not tested here";
  const per = (n) => Math.round((100 * n) / q.of);
  return `understands ${per(q.at_once)} of 100 instructions at once, offers ${per(q.offered)} more`;
}

const speed = (m, lang) => (m.speed?.write == null ? ""
  : `writes ${rate(m.speed.write)} ${unit(lang)} a second here (${measuredOr(m)})`);

// What somebody choosing needs to know: how good, how quick, what it costs.
export function short(m, lang) {
  const sentence = (parts) => parts.filter(Boolean).join(" · ").replace(/^./, (c) => c.toUpperCase());
  const fit = { tight: "a tight fit: close other programs", too_big: "too large for this computer" }[m.fit];
  const good = sentence([quality(m, lang)]);
  return [
    good && h("small", { class: "quality" }, good),
    h("small", {}, sentence([speed(m, lang), `needs ${size(m.memory)} of memory`, `${size(m.bytes)} download`, fit])),
  ];
}

// Why the recommended one of `list` is the one for this computer.
export function why(m, list, lang) {
  const fits = list.filter((x) => x.fit !== "too_big");
  if (m.purpose !== "assistant") {
    return fits.every((x) => m.error_rate - (x.error_rate ?? 100) < 0.3)
      ? "Recommended because it makes the fewest mistakes in your language of the models for this computer."
      : "Recommended because it is nearly as accurate as the best here, and light enough for this computer.";
  }
  const done = (x) => x.quality?.at_once ?? 0;
  return fits.every((x) => done(x) <= done(m))
    ? "Recommended because it understands the most instructions of the models that suit this computer."
    : "Recommended because it balances understanding, care with your story, speed and memory best on this computer.";
}

// Licences under which anybody may use a model for anything.
const OPEN = /^(Apache-2\.0|MIT|BSD-|GPL-|CC0-|CC-BY-4\.0|CC-BY-SA-|OpenMDW-)/;
const TERMS = { "LFM Open License 1.0": "free unless a company earns 10 million dollars a year or more" };

export const licenceWarning = (m) => m.licence && !OPEN.test(m.licence)
  && h("small", {}, `Not an open-source licence${TERMS[m.licence] ? ": " + TERMS[m.licence] : ""}.`);

export const progressBar = (m) => [
  h("progress", { max: m.bytes, value: m.progress, "aria-label": "Download of " + m.name }),
  h("span", { class: "percent" }, Math.floor((100 * m.progress) / m.bytes) + " %"),
];

// For a download that stopped half way: what it left can go.
export const discard = (app, m) => m.partial > 0
  && h("button", { class: "danger-text", "aria-label": `Delete ${m.name}`, onclick: () => remove(app, m).catch(app.report) }, "Delete");

// Starts a download, asking first when the network is off. False: not wanted.
export async function download(app, models) {
  const total = models.reduce((n, m) => n + m.bytes, 0);
  const what = models.map((m) => `“${m.name}”`).join(" and ");
  const choice = await app.allowNetwork(HOST, `Download ${what} (${size(total)}) once; afterwards it works offline.`);
  if (!choice) return false;
  for (const m of models) {
    await app.api(`/api/models/${m.id}${choice === "once" ? "?once=1" : ""}`, { method: "POST" });
  }
  await app.refreshEngines();
  return true;
}

export const cancel = async (app, m) => {
  await app.api(`/api/models/${m.id}`, { method: "DELETE" });
  await app.refreshEngines();
};

export async function remove(app, m) {
  const yes = await app.ask({
    title: `Delete “${m.name}”?`,
    text: `This frees ${size(m.partial || m.bytes)}. You can download it again later.`,
    buttons: [{ label: "Cancel", value: false }, { label: "Delete", value: true, kind: "danger" }],
  });
  if (!yes) return;
  // Half a download is in nobody's use, and stays chosen for the next try.
  if (!m.downloaded) return cancel(app, m);
  if (app.voiceBusy()) return app.message("Stop dictating before deleting a model.", { kind: "error" });
  await cancel(app, m);
  // A deleted model must not stay chosen.
  for (const key of ["assistant", ...app.languages.map((l) => "model." + l.code)]) {
    if (app.prefs.get(key) === m.id) app.prefs.set(key, null);
  }
  app.emit("settings");
}

// What a row shows, without how far its download has got: while that is the
// same, only the progress changes, and focus and fields stay as they are.
const signature = (row) => {
  const copy = row.cloneNode(true);
  // Unfolding is the user's doing, not a change.
  copy.querySelector("details")?.removeAttribute("open");
  copy.querySelector("progress")?.removeAttribute("value");
  copy.querySelector(".percent")?.replaceChildren();
  return copy.outerHTML;
};
export const row = (li) => ((li.dataset.sig = signature(li)), li);

// The model rows under `root` as `fresh` has them. False when they are not the
// same models, and the whole list has to be drawn again.
export function updateRows(root, fresh) {
  const old = [...root.querySelectorAll("li.model")];
  if (old.length !== fresh.length || old.some((li, i) => li.dataset.id !== fresh[i].dataset.id)) return false;
  old.forEach((li, i) => {
    if (li.dataset.sig === fresh[i].dataset.sig) {
      const bar = li.querySelector("progress");
      if (bar) bar.value = fresh[i].querySelector("progress").value;
      li.querySelector(".percent")?.replaceChildren(fresh[i].querySelector(".percent").textContent);
      return;
    }
    const active = li.contains(document.activeElement) && document.activeElement;
    const [id, had] = active ? [active.id, active.textContent] : ["", false];
    li.replaceWith(fresh[i]);
    if (had === false) return;
    const buttons = [...fresh[i].querySelectorAll("button:not(:disabled)")];
    ((id && fresh[i].querySelector("#" + CSS.escape(id))) || buttons.find((b) => b.textContent === had) || buttons[0])?.focus();
  });
  return true;
}
