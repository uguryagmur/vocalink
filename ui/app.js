"use strict";

const $ = (s) => document.querySelector(s);
let editor = $("#page");
const FONTS = ["Times New Roman", "Georgia", "Garamond", "Palatino", "Calibri", "Arial", "Helvetica", "Verdana", "Courier New"];
const SIZES = [9, 10, 11, 12, 13, 14, 16, 18, 20, 24, 28, 36];
// Portrait page sizes in inches, the same as the Word export uses.
const PAGES = { a4: [8.27, 11.69], letter: [8.5, 11], a5: [5.83, 8.27], b5: [6.93, 9.84], "6x9": [6, 9] };
const BLOCKS = new Set(["P", "DIV", "H1", "H2", "H3", "H4", "H5", "H6", "LI", "UL", "OL", "BLOCKQUOTE", "TABLE", "TBODY", "TR", "TD", "ARTICLE", "SECTION"]);

// The most accurate model for each language in our measurements (see README).
const BEST = { en: "cohere-transcribe-2.0", tr: "whisper-large-v3-turbo" };

const prefs = {
  get: (k, d) => localStorage.getItem("vocalink." + k) ?? d,
  set: (k, v) => localStorage.setItem("vocalink." + k, v),
};

let doc = null;
let engines = { models: [], command_models: [], apple: { available: false }, judge: { available: false } };

// ---------------------------------------------------------------- theme

// Applied first, so a dark page does not flash white while loading.
const darkMac = matchMedia("(prefers-color-scheme: dark)");
function applyTheme() {
  const theme = prefs.get("theme", "auto");
  $("#theme").value = theme;
  document.documentElement.dataset.theme = theme === "auto" ? (darkMac.matches ? "dark" : "light") : theme;
}
function setTheme(theme) {
  prefs.set("theme", theme);
  applyTheme();
}
darkMac.addEventListener("change", applyTheme);
$("#theme").onchange = (e) => setTheme(e.target.value);
applyTheme();

// ---------------------------------------------------------------- tabs

const tabs = [...document.querySelectorAll('[role="tab"]')];

function showTab(name) {
  if (!tabs.some((t) => t.dataset.tab === name)) name = "file";
  for (const tab of tabs) {
    const on = tab.dataset.tab === name;
    tab.setAttribute("aria-selected", on);
    tab.tabIndex = on ? 0 : -1;
    $("#panel-" + tab.dataset.tab).hidden = !on;
  }
  // Settings is tall: the app does not open on it.
  if (name !== "settings") prefs.set("tab", name);
}

for (const [i, tab] of tabs.entries()) {
  // A click on a tab must not take the cursor out of the page.
  tab.onmousedown = (e) => e.preventDefault();
  tab.onclick = () => showTab(tab.dataset.tab);
  tab.onkeydown = (e) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const to = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: tabs.length - 1 }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const next = tabs[(to + tabs.length) % tabs.length];
    showTab(next.dataset.tab);
    next.focus();
  };
}
showTab(prefs.get("tab", "file").replace("settings", "file"));

// Opens Settings at one of its parts.
function showSettings(section) {
  showTab("settings");
  const panel = $("#panel-settings");
  panel.scrollTop = section ? $(section).offsetTop - panel.offsetTop : 0;
}

// ---------------------------------------------------------------- server

async function api(path, options = {}) {
  options.headers = { "x-vocalink": "1", ...options.headers };
  if (options.json !== undefined) {
    options.body = JSON.stringify(options.json);
    options.headers["content-type"] = "application/json";
  }
  const res = await fetch(path, options);
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    const error = new Error(body.error || `request failed (${res.status})`);
    error.status = res.status;
    throw error;
  }
  return res;
}

function say(text) {
  $("#message").hidden = !text;
  $("#message span").textContent = text || "";
}
const status = (text) => ($("#status").textContent = text);
// Browsers word a failed connection differently, but none of them has a status.
const fail = (e) => say(e instanceof TypeError ? "VocalInk is not running. Do not reload this page: start VocalInk again and your text will be saved." : e.message);
$("#message button").onclick = () => say("");

// ---------------------------------------------------------------- page <-> document

function styleOf(el) {
  if (/^H[1-6]$/.test(el.tagName)) return "h" + Math.min(3, +el.tagName[1]);
  return el.classList?.contains("title") ? "title" : "p";
}

const toPt = (css) => {
  const n = parseFloat(css);
  if (!n) return undefined;
  return Math.round((css.endsWith("px") ? n * 0.75 : n) * 2) / 2;
};

function formatOf(el, base) {
  const f = { ...base };
  const tag = el.tagName;
  if (tag === "B" || tag === "STRONG") f.b = true;
  if (tag === "I" || tag === "EM") f.i = true;
  if (tag === "U") f.u = true;
  const s = el.style;
  if (s) {
    if (s.fontWeight) f.b = s.fontWeight === "bold" || +s.fontWeight >= 600;
    if (s.fontStyle) f.i = s.fontStyle === "italic";
    if (/underline/.test(s.textDecoration || s.textDecorationLine)) f.u = true;
    if (/(pt|px)$/.test(s.fontSize)) f.size = toPt(s.fontSize);
    if (s.fontFamily) f.font = s.fontFamily.split(",")[0].replace(/["']/g, "").trim();
  }
  if (tag === "FONT" && el.face) f.font = el.face.split(",")[0].replace(/["']/g, "");
  return f;
}

const sameFormat = (a, b) => ["b", "i", "u", "size", "font"].every((k) => a[k] === b[k]);

// Whether anything follows within the same paragraph (the last <br> of a
// paragraph is only there to give it height).
function moreAfter(node) {
  for (; node && !node.nextSibling; node = node.parentNode) {
    if (BLOCKS.has(node.parentNode?.tagName) || node.parentNode === editor) return false;
  }
  return Boolean(node);
}

// Turns whatever the browser made of the editable area into clean paragraphs.
function serialize(root, pasted = false, whole = true) {
  const blocks = [];
  let open = null;
  const start = (el) => {
    open = { style: el ? styleOf(el) : "p", runs: [] };
    const align = el?.style.textAlign;
    if (["center", "right", "justify"].includes(align)) open.align = align;
    blocks.push(open);
  };
  const add = (text, format) => {
    if (!open) start(null);
    const last = open.runs.at(-1);
    if (last && sameFormat(last, format)) last.text += text;
    else open.runs.push({ ...format, text });
  };
  const walk = (node, format) => {
    for (const child of node.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        // Pasted HTML (Word's especially) wraps lines that are not line breaks.
        const data = pasted ? child.data.replace(/[ \t\r\n]+/g, " ") : child.data;
        const text = data.replace(/\u00a0/g, " ");
        // Whitespace between pasted tags is layout, not text.
        if (text && (open || text.trim())) add(text, format);
      } else if (child.nodeType !== Node.ELEMENT_NODE || ["STYLE", "SCRIPT", "META", "TITLE"].includes(child.tagName)) {
        continue;
      } else if (child.classList.contains("pagebreak")) {
        add("\f", format);
      } else if (child.tagName === "BR") {
        if (!open) { start(null); open = null; }
        else if (moreAfter(child)) add("\n", format);
        else open.placeholder = true;
      } else if (BLOCKS.has(child.tagName)) {
        const wrapper = [...child.childNodes].some((c) => BLOCKS.has(c.tagName));
        open = null;
        if (!wrapper) start(child);
        walk(child, formatOf(child.tagName.startsWith("H") ? document.createElement("p") : child, format));
        open = null;
      } else {
        walk(child, formatOf(child, format));
      }
    }
  };
  walk(root, {});
  // A final line break shows no line of its own: it only holds up the one
  // before it (Chrome writes it as text, others as the <br> skipped above).
  for (const block of blocks) {
    const last = block.runs.at(-1);
    if (whole && !block.placeholder && last?.text.endsWith("\n")) {
      last.text = last.text.slice(0, -1);
      if (!last.text) block.runs.pop();
    }
    delete block.placeholder;
  }
  // Formatting that only repeats the document's own (browsers add it when
  // pasting) would stop the text following a later change of font or size.
  for (const block of blocks) {
    for (const run of block.runs) {
      if (run.font === undefined || run.font === doc?.settings.font) delete run.font;
      if (run.size === undefined || (block.style === "p" && run.size === doc?.settings.size)) delete run.size;
    }
  }
  return blocks;
}

function pageBreak() {
  const mark = document.createElement("span");
  mark.className = "pagebreak";
  mark.contentEditable = "false";
  return mark;
}

function render(blocks) {
  const out = document.createDocumentFragment();
  for (const block of blocks.length ? blocks : [{ style: "p", runs: [] }]) {
    const el = document.createElement(block.style === "title" ? "p" : block.style);
    if (block.style === "title") el.className = "title";
    if (block.align) el.style.textAlign = block.align;
    for (const run of block.runs) {
      let node = document.createDocumentFragment();
      run.text.split("\f").forEach((part, i) => {
        if (i) node.append(pageBreak());
        if (part) node.append(part);
      });
      for (const [on, tag] of [[run.u, "u"], [run.i, "i"], [run.b, "b"]]) {
        if (!on) continue;
        const wrap = document.createElement(tag);
        wrap.append(node);
        node = wrap;
      }
      if (run.size || run.font) {
        const span = document.createElement("span");
        if (run.size) span.style.fontSize = run.size + "pt";
        if (run.font) span.style.fontFamily = `"${run.font}"`;
        span.append(node);
        node = span;
      }
      el.append(node);
    }
    const empty = !el.textContent && !el.querySelector(".pagebreak");
    if (empty || block.runs.at(-1)?.text.endsWith("\n")) el.append(document.createElement("br"));
    out.append(el);
  }
  return out;
}

function layout() {
  const s = doc.settings;
  let [w, h] = PAGES[s.page] || PAGES.a4;
  if (s.landscape) [w, h] = [h, w];
  const margin = Math.min(w, h) < 7 ? 0.75 : 1;
  Object.assign(editor.style, {
    width: w + "in", minHeight: h + "in", padding: margin + "in",
    fontFamily: `"${s.font}", serif`, fontSize: s.size + "pt",
  });
  $("#pagecss").textContent = `@page { size: ${w}in ${h}in; margin: ${margin}in; }`;
}

// ---------------------------------------------------------------- saving

let changes = 0, savedChanges = 0, saveTimer = null, saving = Promise.resolve();

function changed() {
  changes++;
  $("#saved").textContent = "Not saved yet…";
  clearTimeout(saveTimer);
  saveTimer = setTimeout(save, 800);
  refreshOutline();
}

// Saves run one after another so revisions never race. Resolves to false when
// something is still unsaved; then the page must not be replaced.
function save() {
  clearTimeout(saveTimer);
  saving = saving.then(async () => {
    if (!doc || changes === savedChanges) return;
    const upTo = changes;
    doc.blocks = serialize(editor);
    try {
      const res = await api("/api/docs/" + doc.id, { method: "PUT", json: doc });
      doc.rev = (await res.json()).rev;
      savedChanges = upTo;
      if (changes === upTo) $("#saved").textContent = "Saved";
    } catch (e) {
      $("#saved").textContent = "NOT SAVED";
      if (e.status === 409) await saveAsCopy(upTo).catch(fail);
      else fail(e);
      if (savedChanges < upTo) saveTimer = setTimeout(save, 3000);
    }
  });
  return saving.then(() => {
    if (changes === savedChanges) return true;
    say("Your latest changes could not be saved yet, so the document stays open.");
    return false;
  });
}

// Another window saved this document meanwhile: keep both versions.
async function saveAsCopy(upTo) {
  const res = await api("/api/docs", { method: "POST", json: { ...doc, title: (doc.title || "Untitled") + " (copy)" } });
  const copy = await res.json();
  Object.assign(doc, { id: copy.id, rev: copy.rev, title: copy.title });
  savedChanges = upTo;
  prefs.set("doc", doc.id);
  $("#title").value = doc.title;
  $("#saved").textContent = "Saved";
  say(`This document was also changed in another window. What you see here is now saved separately as “${doc.title}”.`);
  await refreshList();
}

addEventListener("beforeunload", (e) => {
  if (changes === savedChanges && !recording && !pending) return;
  e.preventDefault();
  e.returnValue = true; // Safari
});
document.addEventListener("visibilitychange", () => document.hidden && save());

// ---------------------------------------------------------------- documents

function show(d) {
  stopReading();
  doc = d;
  changes = savedChanges = 0;
  // A new element per document, so Undo can never bring one book's text into another.
  const page = editor.cloneNode(false);
  page.append(render(d.blocks));
  editor.replaceWith(page);
  editor = page;
  bindEditor();
  savedRange = null;
  dictated = [];
  $("#title").value = d.title;
  $("#page-size").value = d.settings.page;
  $("#orientation").value = d.settings.landscape ? "l" : "p";
  setOption($("#docfont"), d.settings.font);
  setOption($("#docsize"), String(d.settings.size));
  $("#lang").value = d.settings.lang;
  $("#names").value = d.settings.names;
  $("#saved").textContent = "Saved";
  prefs.set("doc", d.id);
  layout();
  refreshOutline();
  refreshSpeechChoices();
}

function setOption(select, value) {
  if (![...select.options].some((o) => o.value === value)) select.add(new Option(value, value));
  select.value = value;
}

async function refreshList() {
  const docs = await (await api("/api/docs")).json();
  $("#docs").replaceChildren(...docs.map((d) => new Option(d.title || "(untitled)", d.id)));
  if (doc) $("#docs").value = doc.id;
  return docs;
}

// Our own dialog: the app's window has no confirm() or prompt().
function ask(message, value) {
  const dialog = $("#ask");
  const input = dialog.querySelector("input");
  dialog.querySelector("p").textContent = message;
  input.hidden = value === undefined;
  input.value = value ?? "";
  dialog.returnValue = "";
  dialog.showModal();
  if (!input.hidden) input.select();
  return new Promise((done) =>
    dialog.addEventListener("close", () => done(dialog.returnValue === "ok" ? (input.hidden ? true : input.value) : null), { once: true }));
}

// Leaving a document while words are still on their way would lose them.
function busy() {
  if (recording || pending) {
    say("Stop dictating and wait for the last words to appear first.");
    $("#docs").value = doc.id;
    return true;
  }
  return false;
}

async function open(id) {
  if (doc && busy()) return;
  if (!(await save())) {
    $("#docs").value = doc.id;
    return;
  }
  show(await (await api("/api/docs/" + id)).json());
  await refreshList();
}

async function create(title) {
  if (!(await save())) return;
  const res = await api("/api/docs", { method: "POST", json: { title, settings: doc?.settings, blocks: [] } });
  await open((await res.json()).id);
  editor.focus();
}

$("#docs").onchange = (e) => open(e.target.value).catch(fail);
$("#new").onclick = async () => {
  if (busy()) return;
  const title = await ask("Title of the new document:", "Untitled");
  if (title !== null) create(title).catch(fail);
};
$("#title").oninput = (e) => {
  doc.title = e.target.value;
  const option = $("#docs").selectedOptions[0];
  if (option) option.textContent = doc.title || "(untitled)";
  changed();
};
$("#delete").onclick = async () => {
  if (busy() || !(await ask(`Delete “${doc.title}”? It is moved to the trash folder, not erased.`))) return;
  try {
    if (!(await save())) return;
    await api("/api/docs/" + doc.id, { method: "DELETE" });
    doc = null;
    const docs = await refreshList();
    if (docs.length) await open(docs[0].id);
    else await create("Untitled");
  } catch (e) { fail(e); }
};
$("#import").onclick = () => busy() || $("#file").click();
$("#file").onchange = async (e) => {
  const file = e.target.files[0];
  e.target.value = "";
  if (!file) return;
  try {
    const title = file.name.replace(/\.docx$/i, "");
    const res = await api("/api/import?title=" + encodeURIComponent(title), { method: "POST", body: file });
    const { doc: imported, kept } = await res.json();
    await open(imported.id);
    say(kept.length ? `Opened a copy. Not shown on this screen, but kept when you save as Word: ${kept.join(", ")}.` : "");
  } catch (err) { fail(err); }
};
$("#export").onclick = async () => {
  try {
    if (!(await save())) return;
    const { path, notes } = await (await api(`/api/docs/${doc.id}/export`, { method: "POST" })).json();
    say(`Saved as ${path}` + (notes.length ? `. Note: ${notes.join("; ")}.` : ""));
  } catch (e) { fail(e); }
};
$("#print").onclick = () => (window.ipc ? window.ipc.postMessage("print") : print());
$("#history").onclick = async () => {
  try {
    await save();
    const versions = await (await api(`/api/docs/${doc.id}/versions`)).json();
    $("#history-dialog ul").replaceChildren(...versions.map((v) => {
      const li = document.createElement("li");
      const button = document.createElement("button");
      button.textContent = "Restore " + new Date(+v).toLocaleString();
      button.onclick = async () => {
        if (busy() || !(await save())) return;
        try {
          show(await (await api(`/api/docs/${doc.id}/versions/${v}`, { method: "POST" })).json());
          $("#history-dialog").close();
          await refreshList();
        } catch (e) { fail(e); }
      };
      li.append(button);
      return li;
    }));
    if (!versions.length) $("#history-dialog ul").textContent = "No earlier versions yet. One is kept every 10 minutes of writing.";
    $("#history-dialog").showModal();
  } catch (e) { fail(e); }
};
// Also what closing the app's window does.
async function quitApp() {
  if (quitting) return;
  quitting = true;
  try {
    const failedBefore = failures;
    stopDictation();
    // Passages may still be arriving.
    let last;
    do { last = queue; await last; } while (last !== queue);
    // She has to see that a passage is missing; quitting again then works.
    if (failures !== failedBefore || !(await save())) return;
    await api("/api/quit", { method: "POST" }).catch(() => {});
    document.body.textContent = "VocalInk has stopped. You can close this window.";
  } finally {
    quitting = false;
  }
}
$("#quit").onclick = quitApp;

// ---------------------------------------------------------------- editing

let savedRange = null;
document.addEventListener("selectionchange", () => {
  const sel = getSelection();
  if (!sel.rangeCount || !editor.contains(sel.anchorNode)) return;
  savedRange = sel.getRangeAt(0).cloneRange();
  const block = currentBlock();
  if (block) $("#style").value = styleOf(block);
});

// Where the cursor is, or was before a toolbar control took the focus.
function cursorRange() {
  const sel = getSelection();
  // savedRange is updated late (selectionchange is queued), so a selection
  // still on the page wins over it.
  if (sel.rangeCount && editor.contains(sel.anchorNode)) return sel.getRangeAt(0).cloneRange();
  if (savedRange && editor.contains(savedRange.startContainer)) return savedRange.cloneRange();
  const range = document.createRange();
  const last = editor.lastElementChild || editor;
  range.selectNodeContents(last);
  if (last.lastChild?.nodeName === "BR") range.setEndBefore(last.lastChild);
  range.collapse(false);
  return range;
}

// Puts the cursor back where it was after a toolbar control took the focus.
function focusEditor() {
  savedRange = cursorRange();
  editor.focus({ preventScroll: true });
  getSelection().removeAllRanges();
  getSelection().addRange(savedRange);
}

function currentBlock() {
  let node = savedRange?.startContainer;
  if (!node) return null;
  if (node === editor) node = editor.childNodes[Math.min(savedRange.startOffset, editor.childNodes.length - 1)];
  while (node && node.parentNode !== editor) node = node.parentNode;
  return node?.nodeType === Node.ELEMENT_NODE ? node : null;
}

const exec = (cmd, value) => document.execCommand(cmd, false, value);

for (const button of document.querySelectorAll("[data-cmd]")) {
  button.onmousedown = (e) => e.preventDefault();
  button.onclick = () => { focusEditor(); exec(button.dataset.cmd); changed(); };
}
$("#style").onchange = (e) => {
  focusEditor();
  const style = e.target.value;
  exec("formatBlock", style === "title" ? "p" : style);
  savedRange = getSelection().getRangeAt(0).cloneRange();
  const block = currentBlock();
  if (block) block.className = style === "title" ? "title" : "";
  changed();
};
$("#selfont").onchange = (e) => {
  focusEditor();
  exec("fontName", e.target.value);
  e.target.value = "";
  changed();
};
// execCommand only knows sizes 1–7, so text is marked with 7 and rewritten in
// points. Undo and Redo can bring the mark back, so every input looks for it.
let chosenSize = "", marking = false;
function applyMarkedSize() {
  for (const font of editor.querySelectorAll("font[size]")) {
    const span = document.createElement("span");
    if (chosenSize) span.style.fontSize = chosenSize + "pt";
    if (font.face) span.style.fontFamily = font.face;
    span.append(...font.childNodes);
    span.querySelectorAll("[style]").forEach((n) => (n.style.fontSize = ""));
    font.replaceWith(span);
  }
}

$("#selsize").onchange = (e) => {
  focusEditor();
  if (getSelection().isCollapsed) say("Select some text first. The size of the whole document is under “Page”.");
  else {
    chosenSize = e.target.value;
    marking = true;
    exec("styleWithCSS", false);
    exec("fontSize", "7");
    marking = false;
    applyMarkedSize();
    changed();
  }
  e.target.value = "";
};

const setting = (selector, apply) => ($(selector).onchange = (e) => { apply(e.target.value); layout(); changed(); });
setting("#page-size", (v) => (doc.settings.page = v));
setting("#orientation", (v) => (doc.settings.landscape = v === "l"));
setting("#docfont", (v) => (doc.settings.font = v));
setting("#docsize", (v) => (doc.settings.size = +v));
setting("#names", (v) => (doc.settings.names = v));
setting("#lang", (v) => { doc.settings.lang = v; stopReading(); refreshSpeechChoices(); });

function onInput(e) {
  // Enter at the end of a title continues in normal text.
  if (e.inputType === "insertParagraph") {
    savedRange = getSelection().getRangeAt(0).cloneRange();
    const block = currentBlock();
    if (block?.classList.contains("title") && !block.textContent) block.className = "";
  }
  if (!editor.firstElementChild) {
    exec("formatBlock", "p");
  }
  if (!marking) applyMarkedSize();
  changed();
}

// The selection with the paragraph and character formatting around it.
function selectedBlocks(range) {
  let node = range.cloneContents();
  for (let a = range.commonAncestorContainer; a && a !== editor; a = a.parentNode) {
    if (a.nodeType !== Node.ELEMENT_NODE) continue;
    const wrap = a.cloneNode(false);
    wrap.append(node);
    node = wrap;
  }
  const box = document.createElement("div");
  box.append(node);
  return serialize(box, false, false);
}

// Our own clipboard format, so moving text within the book changes nothing.
function onCopy(e) {
  if (getSelection().isCollapsed) return;
  const blocks = selectedBlocks(getSelection().getRangeAt(0));
  const box = document.createElement("div");
  box.append(render(blocks));
  e.preventDefault();
  e.clipboardData.setData("text/html", `<div data-vocalink="1">${box.innerHTML}</div>`);
  e.clipboardData.setData("text/plain", blocks.map((b) => b.runs.map((r) => r.text).join("")).join("\n"));
  if (e.type === "cut") exec("delete");
}
// Pasted content (from Word, web pages…) is cleaned to what the editor supports.
function onPaste(e) {
  e.preventDefault();
  const html = e.clipboardData.getData("text/html");
  if (!html) return exec("insertText", e.clipboardData.getData("text/plain"));
  const body = new DOMParser().parseFromString(html, "text/html").body;
  const blocks = serialize(body, !body.querySelector("[data-vocalink]"));
  const box = document.createElement("div");
  box.append(render(blocks));
  const inline = box.children.length === 1 && box.firstChild.tagName === "P";
  // The <br> holding up a final line break is not wanted in front of more text.
  if (inline && box.firstChild.lastChild?.nodeName === "BR" && textBeside(getSelection().getRangeAt(0), false).replace(/\n$/, "")) box.firstChild.lastChild.remove();
  exec("insertHTML", inline ? box.firstChild.innerHTML : box.innerHTML);
}

function bindEditor() {
  editor.addEventListener("input", onInput);
  editor.addEventListener("paste", onPaste);
  editor.addEventListener("copy", onCopy);
  editor.addEventListener("cut", onCopy);
  editor.addEventListener("drop", (e) => e.preventDefault());
}

let outlineTimer = null;
function refreshOutline() {
  clearTimeout(outlineTimer);
  outlineTimer = setTimeout(() => {
    $("#outline").replaceChildren(...[...editor.querySelectorAll("h1,h2,h3")].map((h) => {
      const a = document.createElement("a");
      a.className = h.tagName.toLowerCase();
      a.textContent = h.textContent || "(empty heading)";
      a.onclick = () => {
        h.scrollIntoView({ block: "start", behavior: "smooth" });
        editor.focus({ preventScroll: true });
        getSelection().collapse(h, 0);
      };
      return a;
    }));
    const words = (editor.innerText.match(/[\p{L}\p{N}]+(['’][\p{L}]+)*/gu) || []).length;
    $("#count").textContent = words.toLocaleString() + " words";
  }, 400);
}

// ---------------------------------------------------------------- engines and voices

let enginesTimer = null;
async function refreshEngines() {
  clearTimeout(enginesTimer);
  const found = await (await api("/api/engines")).json();
  engines = { command_models: [], judge: { available: false }, ...found };
  refreshModelList();
  refreshSmart();
  refreshModelTables();
  if (allModels().some((m) => m.progress != null)) {
    clearTimeout(enginesTimer);
    enginesTimer = setTimeout(() => refreshEngines().catch(fail), 1000);
  }
}

const allModels = () => [...engines.models, ...engines.command_models];
const size = (bytes) => (bytes >= 1e9 ? (bytes / 1e9).toFixed(1) + " GB" : Math.round(bytes / 1e6) + " MB");
const dictating = () => Boolean(recording || starting || pending);

function refreshModelList() {
  const lang = $("#lang").value;
  const usable = engines.models.filter((m) => m.langs.includes(lang));
  $("#model").replaceChildren(...usable.map((m) => new Option(m.name + (m.downloaded ? "" : " — not downloaded"), m.id)));
  const wanted = prefs.get("model." + lang, "");
  const best = usable.find((m) => m.id === BEST[lang]);
  const pick = usable.find((m) => m.id === wanted) || (best?.downloaded && best) || usable.find((m) => m.downloaded) || best || usable[0];
  if (pick) $("#model").value = pick.id;

  const apple = $('#engine option[value="apple"]');
  apple.disabled = !engines.apple.available;
  apple.textContent = "Apple dictation" + (engines.apple.available ? "" : ` (${engines.apple.reason})`);
  $("#engine").value = engines.apple.available ? prefs.get("engine", "local") : "local";
  $("#model").hidden = $("#models").hidden = $("#engine").value === "apple";
  refreshNames();
}

function refreshNames() {
  const used = $("#engine").value === "apple" || engines.models.find((m) => m.id === $("#model").value)?.names !== false;
  $("#names").disabled = !used;
  $("#names").placeholder = used ? "Names to recognise, comma separated" : "This model ignores names: choose Whisper to use them";
}

// The command model that checks doubtful phrases; "" means none.
function smartModel() {
  const wanted = prefs.get("smart", "");
  const ready = engines.command_models.filter((m) => m.downloaded);
  if (!engines.judge.available || wanted === "off") return "";
  return (ready.find((m) => m.id === wanted) || ready[0])?.id ?? "";
}

function refreshSmart() {
  const ready = engines.command_models.filter((m) => m.downloaded);
  $("#smart").replaceChildren(new Option("Off", "off"), ...ready.map((m) => new Option(m.name, m.id)));
  $("#smart").value = smartModel() || "off";
  const on = $("#commands").checked;
  $("#smart").disabled = !on || !engines.judge.available;
  $("#judge-note").textContent = !engines.judge.available
    ? "Smart check is not available" + (engines.judge.reason ? `: ${engines.judge.reason}` : ".")
    : ready.length ? "Smart check looks again at phrases that may be part of your story." : "To use Smart check, download one of its models under AI models.";
}

function modelRow(m, purpose) {
  const row = document.createElement("li");
  row.dataset.id = m.id;
  const add = (tag, text, className) => {
    const el = document.createElement(tag);
    el.textContent = text;
    if (className) el.className = className;
    row.append(el);
    return el;
  };
  const button = (label, action) => {
    const el = add("button", label);
    el.onclick = () => action().catch(fail);
    return el;
  };
  const about = add("div", "", "about");
  const name = document.createElement("b");
  name.textContent = m.name;
  const detail = document.createElement("div");
  detail.className = "muted";
  detail.textContent = [purpose, m.note].filter(Boolean).join(" · ");
  about.append(name, detail);
  add("span", size(m.bytes), "size");
  if (m.downloaded) {
    add("span", "✓ ready");
    const remove = button("Delete", () => deleteModel(m));
    remove.disabled = dictating();
    if (remove.disabled) remove.title = "Stop dictating first.";
  } else if (m.progress != null) {
    const bar = add("progress", "");
    bar.max = m.bytes;
    bar.value = m.progress;
    add("span", Math.floor((100 * m.progress) / m.bytes) + " %");
    button("Cancel", () => api("/api/models/" + m.id, { method: "DELETE" }).then(refreshEngines));
  } else {
    if (m.error) add("span", m.error, "error");
    button(m.error ? "Retry" : "Download", async () => {
      if (!(await ask(`Download “${m.name}” (${size(m.bytes)}) from huggingface.co? That service will see your IP address.`))) return;
      return api("/api/models/" + m.id + "?once=1", { method: "POST" }).then(refreshEngines);
    });
  }
  return row;
}

function refreshModelTables() {
  const focused = document.activeElement?.closest?.(".models li")?.dataset.id;
  const languages = (m) => (m.langs.includes("tr") ? "English, Turkish" : "English");
  $("#speech-models").replaceChildren(...engines.models.map((m) => modelRow(m, languages(m))));
  $("#command-models").replaceChildren(...engines.command_models.map((m) => modelRow(m, languages(m))));
  if (!engines.command_models.length) $("#command-models").textContent = "None available.";
  const used = allModels().reduce((sum, m) => sum + (m.downloaded ? m.bytes : m.progress || 0), 0);
  $("#disk").textContent = "Disk space used by AI models: " + size(used);
  if (focused) $(`.models li[data-id="${CSS.escape(focused)}"] button`)?.focus();
}

async function deleteModel(m) {
  if (dictating() || !(await ask(`Delete “${m.name}”? This frees ${size(m.bytes)}. You can download it again later.`))) return;
  if (dictating()) return say("Stop dictating before deleting a model.");
  await api("/api/models/" + m.id, { method: "DELETE" });
  // A deleted model must not stay chosen.
  for (const key of ["model.en", "model.tr", "smart"]) {
    if (prefs.get(key, "") === m.id) localStorage.removeItem("vocalink." + key);
  }
  await refreshEngines();
}

$("#commands").checked = prefs.get("commands", "1") === "1";
$("#commands").onchange = (e) => { prefs.set("commands", e.target.checked ? "1" : "0"); refreshSmart(); };
$("#smart").onchange = (e) => prefs.set("smart", e.target.value);

async function refreshVoices() {
  const lang = $("#lang").value;
  const voices = await (await api("/api/voices?lang=" + lang)).json();
  if (lang !== $("#lang").value) return;
  $("#voice").replaceChildren(...voices.map((v) => new Option(v.name, v.name)));
  $("#voice").hidden = !voices.length;
  const wanted = prefs.get("voice." + lang, "");
  if (voices.some((v) => v.name === wanted)) $("#voice").value = wanted;
}

function refreshSpeechChoices() {
  refreshModelList();
  refreshVoices().catch(fail);
  editor.lang = $("#lang").value;
}

$("#model").onchange = (e) => { prefs.set("model." + $("#lang").value, e.target.value); refreshNames(); };
$("#engine").onchange = (e) => { prefs.set("engine", e.target.value); refreshModelList(); };
$("#voice").onchange = (e) => prefs.set("voice." + $("#lang").value, e.target.value);
$("#rate").onchange = (e) => prefs.set("rate", e.target.value);
$("#models").onclick = () => { refreshEngines().catch(fail); showSettings("#models-section"); };

// ---------------------------------------------------------------- dictation

const SILENCE_MS = 900, MAX_MS = 25000, MIN_VOICE_MS = 120;
let recording = null, pending = 0, queue = Promise.resolve(), starting = false, quitting = false, failures = 0;

async function startDictation() {
  if (recording || starting || quitting) return;
  const lang = $("#lang").value;
  if ($("#engine").value === "local") {
    const model = engines.models.find((m) => m.id === $("#model").value);
    if (!model?.downloaded) {
      say("Download the speech model first.");
      showSettings("#models-section");
      return;
    }
  }
  starting = true;
  refreshModelTables();
  stopReading();
  let stream, ctx;
  try {
    stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true } });
    ctx = new AudioContext();
    await ctx.audioWorklet.addModule("/recorder.js");
    const node = new AudioWorkletNode(ctx, "recorder");
    ctx.createMediaStreamSource(stream).connect(node);
    node.connect(ctx.destination);
    await ctx.resume();
    recording = { stream, ctx, before: [], chunk: [], voiced: 0, quiet: 0, length: 0, floor: 0.003, lang, model: $("#model").value };
    node.port.onmessage = (e) => recording && listen(e.data);
    // Headphones disconnecting or the Mac sleeping must not go unnoticed.
    stream.getAudioTracks()[0].onended = () => {
      stopDictation();
      say("The microphone disconnected. Press Dictate to continue.");
    };
    ctx.onstatechange = () => recording?.ctx === ctx && ctx.state !== "running" && ctx.resume();
    $("#dictate").classList.add("on");
    $("#dictate").textContent = "■ Stop dictating";
    say("");
    status("Listening… text appears when you pause." + ($("#commands").checked ? " Say “new paragraph” to start one." : ""));
  } catch (e) {
    stream?.getTracks().forEach((t) => t.stop());
    ctx?.close();
    say("Cannot use the microphone: " + e.message);
  } finally {
    starting = false;
    refreshModelTables();
  }
}

// Cuts the microphone stream at pauses, so each piece is a phrase or sentence.
function listen(samples) {
  const r = recording;
  const ms = (samples.length / r.ctx.sampleRate) * 1000;
  const rms = Math.sqrt(samples.reduce((sum, x) => sum + x * x, 0) / samples.length);
  // The noise floor follows the quietest sound heard and creeps back up.
  r.floor = Math.min(rms, r.floor * 1.02 + 0.00002);
  const speaking = rms > Math.max(r.floor * 3, 0.006);
  $("#level i").style.width = Math.min(100, rms * 600) + "%";

  if (!r.chunk.length && !speaking) {
    r.before.push(samples);
    if (r.before.length > 8) r.before.shift();
    return;
  }
  if (!r.chunk.length) r.chunk = r.before.splice(0);
  r.chunk.push(samples);
  r.length += ms;
  if (speaking) { r.voiced += ms; r.quiet = 0; } else r.quiet += ms;
  if (r.quiet >= SILENCE_MS || r.length >= MAX_MS) flush();
}

function flush() {
  const r = recording;
  const { chunk, voiced } = r;
  r.chunk = [];
  r.voiced = r.quiet = r.length = 0;
  if (voiced >= MIN_VOICE_MS) send(chunk, r.ctx.sampleRate, r.lang, r.model);
}

function stopDictation() {
  if (!recording) return;
  flush();
  recording.stream.getTracks().forEach((t) => t.stop());
  recording.ctx.close();
  recording = null;
  $("#dictate").classList.remove("on");
  $("#dictate").textContent = "🎙 Dictate";
  $("#level i").style.width = "0";
  status(pending ? "Finishing…" : "Ready");
  refreshModelTables();
}

async function toWav(chunk, rate) {
  const length = chunk.reduce((n, c) => n + c.length, 0);
  const source = new AudioBuffer({ length, sampleRate: rate });
  let at = 0;
  for (const c of chunk) { source.copyToChannel(c, 0, at); at += c.length; }
  const offline = new OfflineAudioContext(1, Math.ceil((length * 16000) / rate), 16000);
  const node = new AudioBufferSourceNode(offline, { buffer: source });
  node.connect(offline.destination);
  node.start();
  const samples = (await offline.startRendering()).getChannelData(0);
  const view = new DataView(new ArrayBuffer(44 + samples.length * 2));
  const text = (o, s) => [...s].forEach((ch, i) => view.setUint8(o + i, ch.charCodeAt(0)));
  text(0, "RIFF"); view.setUint32(4, 36 + samples.length * 2, true); text(8, "WAVEfmt ");
  view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
  view.setUint32(24, 16000, true); view.setUint32(28, 32000, true); view.setUint16(32, 2, true); view.setUint16(34, 16, true);
  text(36, "data"); view.setUint32(40, samples.length * 2, true);
  samples.forEach((x, i) => view.setInt16(44 + i * 2, Math.max(-1, Math.min(1, x)) * 32767, true));
  return view.buffer;
}

// Pieces are transcribed one at a time so the text stays in spoken order.
function send(chunk, rate, lang, startModel) {
  pending++;
  // The language is the one recording started with. A model chosen since then
  // is only used if it can write that language.
  const chosen = engines.models.find((m) => m.id === $("#model").value);
  const model = !startModel || (chosen?.downloaded && chosen.langs.includes(lang)) ? $("#model").value : startModel;
  const params = {
    doc: doc.id, lang, engine: $("#engine").value, model, names: doc.settings.names,
    commands: $("#commands").checked ? 1 : 0, smart: $("#commands").checked ? smartModel() : "",
  };
  const wav = toWav(chunk, rate);
  queue = queue.then(async () => {
    try {
      status("Writing…");
      // Asked only now: the passage before this one may have opened a quotation.
      const query = new URLSearchParams({ ...params, quote: quoteOpen() ? 1 : 0 });
      const res = await api("/api/transcribe?" + query, { method: "POST", body: await wav });
      const { text, action, warning } = await res.json();
      await dialogsClosed();
      let problem = "";
      if (action === "undo") problem = undoDictated();
      else insertDictated(text);
      const notes = [problem, warning].filter(Boolean).join(" ");
      if (notes) say(notes);
    } catch (e) {
      failures++;
      // "Scratch that" must not reach past a passage that is missing.
      dictated = [];
      // An HTTP status means the server got the audio and stored it first.
      say(`Could not write one passage (${e.message}). ` + (e.status ? "Its recording is kept in the audio folder." : "Please say it again."));
    } finally {
      pending--;
      if (!pending) {
        status(recording ? "Listening…" : "Ready");
        refreshModelTables();
      }
    }
  });
}

// The page cannot be edited behind an open dialog, so the words wait.
async function dialogsClosed() {
  let open;
  while ((open = document.querySelector("dialog[open]"))) await new Promise((done) => open.addEventListener("close", done, { once: true }));
}

// The text of the current paragraph before or after the cursor, line breaks included.
function textBeside(range, before) {
  const block = currentBlockAt(range);
  const part = range.cloneRange();
  part.collapse(!before);
  if (block) before ? part.setStart(block, 0) : part.setEnd(block, block.childNodes.length);
  const box = part.cloneContents();
  box.querySelectorAll("br, .pagebreak").forEach((br) => br.replaceWith("\n"));
  return box.textContent.replace(/\u00a0/g, " ");
}

function quoteOpen() {
  const range = cursorRange();
  range.collapse(false);
  let before = textBeside(range, true);
  for (let block = currentBlockAt(range)?.previousSibling; block && !/[“”]/.test(before); block = block.previousSibling) before = block.textContent;
  return before.lastIndexOf("“") > before.lastIndexOf("”");
}

// Punctuation that belongs to the word before it, and marks that the next word belongs to.
const CLOSING = /^[.,;:!?…)\]}”’»]/;
const OPENING = /([\s([{“‘«—-]|(^|\s)["'])$/;
// Sentence punctuation, and such a mark at the end of a text, maybe inside quotes.
const MARKS = /^[.,;:!?…]+/;
const END_MARKS = /([.,;:!?…]+)([”’"'»)\]]*)$/;

// Dictated passages of this document that "scratch that" can still take back.
let dictated = [];
const snapshot = () => JSON.stringify(serialize(editor));

// Runs an edit of the page on behalf of dictation, leaving the focus where it was.
function atCursor(edit) {
  const elsewhere = document.activeElement !== editor && document.activeElement?.matches("input, select");
  const back = elsewhere ? document.activeElement : null;
  focusEditor();
  getSelection().collapseToEnd();
  edit();
  savedRange = getSelection().getRangeAt(0).cloneRange();
  getSelection().anchorNode.parentElement?.scrollIntoView({ block: "nearest" });
  back?.focus();
}

// '\n' in the text is a line break and '\u2029' a new paragraph.
function insertDictated(text) {
  text = text.replace(/^[ \t]+|[ \t]+$/g, "");
  if (!text) return wroteNothing();
  atCursor(() => {
    const last = dictated.findLast((p) => !p.empty);
    const sel = getSelection();
    const passage = {
      before: snapshot(), nodes: [...editor.cloneNode(true).childNodes], steps: 0,
      cursor: { path: pathTo(sel.anchorNode), offset: sel.anchorOffset },
    };
    const step = (command, value) => { exec(command, value); passage.steps++; };
    const parts = text.split(/(\n|\u2029)/);
    parts.forEach((part, i) => {
      if (part === "\n") return step("insertLineBreak");
      if (part === "\u2029") return step("insertParagraph");
      part = part.trim();
      if (!part) return;
      let previous = textBeside(sel.getRangeAt(0), true);
      const attaches = CLOSING.test(part) || part.startsWith("—");
      const spaces = attaches ? previous.length - previous.replace(/ +$/, "").length : 0;
      if (attaches) previous = previous.replace(/ +$/, "");
      // A spoken mark replaces the one the speech model ended the last passage
      // with, rather than doubling it.
      const mark = part.match(MARKS)?.[0];
      let [old = "", marks = "", closers = ""] = (mark && last?.after === passage.before && last.end === previous && previous.match(END_MARKS)) || [];
      if (old) {
        // "p.m." keeps its period, and "“Really?”" its question mark.
        const abbreviation = marks === "." && /\p{L}\.\p{L}\.$/u.test(previous);
        if ((closers && (/[?!]/.test(marks) || mark === ".")) || (abbreviation && mark === ".")) {
          part = part.slice(mark.length).trim();
          old = "";
        } else if (abbreviation) old = "";
        else part = mark + closers + part.slice(mark.length);
      }
      if (!part) return;
      for (let n = spaces + old.length; n; n--) step("delete");
      previous = previous.slice(0, previous.length - old.length);
      const space = previous && !CLOSING.test(part) && !part.startsWith("—") && !OPENING.test(previous);
      const glued = i === parts.length - 1 && !OPENING.test(part) && /^[\p{L}\p{N}“]/u.test(textBeside(sel.getRangeAt(0), false));
      step("insertText", (space ? " " : "") + part + (glued ? " " : ""));
    });
    passage.after = snapshot();
    if (passage.after === passage.before) return wroteNothing();
    passage.end = textBeside(sel.getRangeAt(0), true).replace(/ +$/, "");
    dictated = [...dictated.slice(-19), passage];
  });
}

// What she said last left no text (noise, or words not understood). "Scratch
// that" must then not take the words before it without telling her.
function wroteNothing() {
  if (dictated.length && !dictated.at(-1).empty) dictated.push({ empty: true });
}

// The place of a node on the page, as child numbers.
function pathTo(node) {
  const path = [];
  for (; node !== editor; node = node.parentNode) path.unshift([...node.parentNode.childNodes].indexOf(node));
  return path;
}

// Takes back exactly the last dictated passage. Returns why not, if it cannot.
function undoDictated() {
  const passage = dictated.at(-1);
  if (!passage) return "There are no dictated words that can be taken back.";
  if (passage.empty) {
    dictated.pop();
    return "Nothing was written from what you said last, so nothing was removed. Say it again to remove the words before that.";
  }
  if (snapshot() !== passage.after) return "The page was changed after your last dictated words, so they were not removed. Please delete them by hand.";
  dictated.pop();
  atCursor(() => {
    // The browser's own Undo keeps ⌘Z working. It may group edits differently, so check.
    let undone = 0;
    while (undone < passage.steps && snapshot() !== passage.before) { exec("undo"); undone++; }
    if (snapshot() === passage.before) return;
    while (undone--) exec("redo");
    editor.replaceChildren(...passage.nodes);
    const { path, offset } = passage.cursor;
    getSelection().collapse(path.reduce((node, i) => node.childNodes[i], editor), offset);
    changed();
  });
  return "";
}

function currentBlockAt(range) {
  let node = range.startContainer;
  while (node && node.parentNode !== editor) node = node.parentNode;
  return node;
}

$("#dictate").onmousedown = (e) => e.preventDefault();
$("#dictate").onclick = () => (recording ? stopDictation() : startDictation());

// ---------------------------------------------------------------- reading aloud

let audio = null, reading = null;

// The sentences of one paragraph, each with its place on the page.
function sentences(block, lang) {
  const walker = document.createTreeWalker(block, NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT);
  const nodes = [];
  let text = "";
  while (walker.nextNode()) {
    const n = walker.currentNode;
    if (n.nodeType === Node.TEXT_NODE) { nodes.push({ n, at: text.length }); text += n.data; }
    else if (n.tagName === "BR") text += " ";
  }
  const place = (offset, end) => {
    const hit = [...nodes].reverse().find((x) => (end ? x.at < offset : x.at <= offset)) || nodes[0];
    return [hit.n, Math.min(offset - hit.at, hit.n.length)];
  };
  return [...new Intl.Segmenter(lang, { granularity: "sentence" }).segment(text)]
    .filter((s) => /[\p{L}\p{N}]/u.test(s.segment))
    .map((s) => {
      const range = document.createRange();
      range.setStart(...place(s.index));
      range.setEnd(...place(s.index + s.segment.trimEnd().length, true));
      return range;
    });
}

// What to read: a list of sentences and the part of it to start with.
function toRead(scope, lang) {
  const blocks = [...editor.children];
  const cursor = savedRange;
  const block = currentBlock() || blocks[0];
  const at = blocks.indexOf(block);
  const all = (list) => list.flatMap((b) => sentences(b, lang));
  const whole = (list) => ({ list, from: 0, to: list.length });
  if (scope === "selection") {
    if (!cursor || cursor.collapsed) return whole([]);
    return whole(all(blocks.filter((b) => cursor.intersectsNode(b))).flatMap((r) => {
      // Skip sentences that end before the selection or start after it.
      if (r.compareBoundaryPoints(Range.START_TO_END, cursor) <= 0 || r.compareBoundaryPoints(Range.END_TO_START, cursor) >= 0) return [];
      if (r.compareBoundaryPoints(Range.START_TO_START, cursor) < 0) r.setStart(cursor.startContainer, cursor.startOffset);
      if (r.compareBoundaryPoints(Range.END_TO_END, cursor) > 0) r.setEnd(cursor.endContainer, cursor.endOffset);
      return [r];
    }));
  }
  if (scope === "paragraph") return whole(all([block]));
  if (scope === "chapter") {
    let from = at, to = at + 1;
    while (from > 0 && blocks[from].tagName !== "H1") from--;
    while (to < blocks.length && blocks[to].tagName !== "H1") to++;
    return whole(all(blocks.slice(from, to)));
  }
  // "sentence" and "here" start at the sentence under the cursor. The list holds
  // the whole book, so that "previous sentence" can go back.
  const earlier = all(blocks.slice(0, at));
  const here = sentences(block, lang);
  const found = here.findIndex((r) => cursor && r.comparePoint(cursor.startContainer, cursor.startOffset) <= 0);
  const from = earlier.length + (found < 0 ? Math.max(0, here.length - 1) : found);
  const list = [...earlier, ...here, ...all(blocks.slice(at + 1))];
  if (scope === "sentence") return here.length ? { list, from, to: from + 1 } : whole([]);
  return { list, from, to: list.length };
}

const readingControls = (on) => {
  for (const id of ["#prev", "#pause", "#next", "#stop"]) $(id).disabled = !on;
  $("#pause").textContent = "Pause";
};

async function read(scope) {
  if (recording) stopDictation();
  const lang = $("#lang").value;
  const { list, from, to } = toRead(scope, lang);
  stopReading(false);
  if (from >= to) return say(scope === "selection" ? "Select the text to read first." : "There is nothing to read here.");
  // Created and resumed inside the click, which Safari requires.
  audio ??= new AudioContext();
  audio.resume();
  const session = (reading = { list, i: from, to, single: scope === "sentence", moved: false, source: null });
  readingControls(true);
  const voice = $("#voice").value, rate = +$("#rate").value;
  const sounds = new Map();
  const sound = (i) => {
    if (!sounds.has(i)) {
      const text = list[i].toString().trim();
      const fetched = !text ? Promise.resolve(null) : api("/api/speak", { method: "POST", json: { text, lang, voice, rate } })
        .then((res) => res.arrayBuffer()).then((data) => audio.decodeAudioData(data));
      fetched.catch(() => {});
      sounds.set(i, fetched);
    }
    return sounds.get(i);
  };
  try {
    while (session.i < session.to) {
      const i = session.i;
      session.moved = false;
      const buffer = await sound(i);
      if (reading !== session) return;
      if (session.moved) continue;
      // Fetch the following sentence while this one plays, to avoid gaps.
      if (i + 1 < session.to) sound(i + 1);
      if (buffer) {
        const range = list[i];
        if (window.Highlight) CSS.highlights.set("reading", new Highlight(range));
        range.startContainer.parentElement?.scrollIntoView({ block: "nearest", behavior: "smooth" });
        await new Promise((done) => {
          session.source = new AudioBufferSourceNode(audio, { buffer });
          session.source.connect(audio.destination);
          session.source.onended = done;
          session.source.start();
        });
        if (reading !== session) return;
      }
      if (!session.moved) session.i++;
    }
    stopReading(false);
  } catch (e) {
    if (reading === session) { stopReading(false); fail(e); }
  }
}

// Previous (-1) or next (1) sentence.
function skip(by) {
  if (!reading) return;
  const to = Math.max(0, reading.i + by);
  if (reading.single) {
    if (to >= reading.list.length) return;
    reading.to = to + 1;
  }
  reading.i = to;
  reading.moved = true;
  audio.resume();
  $("#pause").textContent = "Pause";
  reading.source?.stop();
}

// Stopping leaves the cursor at the sentence being read, ready to be changed.
function stopReading(moveCursor = true) {
  if (!reading) return;
  const { list, i, source } = reading;
  reading = null;
  source?.stop();
  audio.resume();
  window.CSS?.highlights?.delete("reading");
  readingControls(false);
  const range = list[i];
  if (moveCursor && range && editor.contains(range.startContainer)) {
    editor.focus({ preventScroll: true });
    getSelection().collapse(range.startContainer, range.startOffset);
  }
}

for (const button of document.querySelectorAll("[data-read]")) {
  button.onmousedown = (e) => e.preventDefault();
  button.onclick = () => read(button.dataset.read).catch(fail);
}
for (const id of ["#prev", "#pause", "#next", "#stop"]) $(id).onmousedown = (e) => e.preventDefault();
$("#prev").onclick = () => skip(-1);
$("#next").onclick = () => skip(1);
$("#pause").onclick = () => {
  const paused = $("#pause").textContent === "Resume";
  paused ? audio.resume() : audio.suspend();
  $("#pause").textContent = paused ? "Pause" : "Resume";
};
$("#stop").onclick = () => stopReading();

// ---------------------------------------------------------------- keyboard shortcuts

const MAC = /Mac|iPhone|iPad/.test(navigator.platform);
const click = (selector) => () => $(selector).click();
const toggleDictation = () => (recording ? stopDictation() : startDictation());

function setStyle(style) {
  $("#style").value = style;
  $("#style").dispatchEvent(new Event("change"));
}

function changeRate(by) {
  $("#rate").value = +$("#rate").value + by;
  prefs.set("rate", $("#rate").value);
  status("Voice speed " + (+$("#rate").value).toFixed(1) + (reading ? " (from the next reading)" : ""));
}

function cycleTheme() {
  const order = ["auto", "light", "dark"];
  setTheme(order[(order.indexOf(prefs.get("theme", "auto")) + 1) % order.length]);
  status("Theme: " + $("#theme").selectedOptions[0].text);
}

// Keys are written "mod+shift+Code": mod is ⌘ on a Mac and Ctrl elsewhere,
// ctrl is the Control key of a Mac. `on` names the control that gets the tooltip.
const SHORTCUTS = [
  { name: "Start or stop dictating", keys: [...(MAC ? ["ctrl+Space"] : []), "mod+Space", "mod+D"], run: toggleDictation, on: "#dictate" },
  ...["Sentence", "Paragraph", "Chapter", "From cursor", "Selection"].map((what, i) => {
    const scope = ["sentence", "paragraph", "chapter", "here", "selection"][i];
    return { name: "Read aloud: " + what.toLowerCase(), keys: ["mod+" + (i + 1)], run: () => read(scope).catch(fail), on: `[data-read="${scope}"]` };
  }),
  { name: "Pause or resume reading", keys: ["mod+shift+Space"], run: click("#pause"), on: "#pause" },
  { name: "Stop reading", keys: ["Escape", "mod+Period"], run: () => stopReading(), on: "#stop" },
  { name: "Previous sentence while reading", keys: ["alt+ArrowUp"], run: () => skip(-1), on: "#prev", reading: true },
  { name: "Next sentence while reading", keys: ["alt+ArrowDown"], run: () => skip(1), on: "#next", reading: true },
  { name: "Slower voice", keys: ["mod+shift+Comma"], run: () => changeRate(-0.1), on: "#speed" },
  { name: "Faster voice", keys: ["mod+shift+Period"], run: () => changeRate(0.1), on: "#speed" },
  { name: "Normal text", keys: ["mod+alt+0"], run: () => setStyle("p"), on: "#style" },
  ...[1, 2, 3].map((n) => ({ name: "Heading " + n, keys: ["mod+alt+" + n], run: () => setStyle("h" + n), on: "#style" })),
  { name: "Title", keys: ["mod+alt+T"], run: () => setStyle("title"), on: "#style" },
  ...[["Align left", "L", "justifyLeft"], ["Centre", "E", "justifyCenter"], ["Align right", "R", "justifyRight"], ["Justify", "J", "justifyFull"]]
    .map(([name, key, cmd]) => ({ name, keys: ["mod+shift+" + key], run: click(`[data-cmd="${cmd}"]`), on: `[data-cmd="${cmd}"]` })),
  { name: "Save", keys: ["mod+S"], run: () => save(), on: "#saved" },
  { name: "Save as Word", keys: ["mod+shift+S"], run: click("#export"), on: "#export" },
  { name: "Open Word file", keys: ["mod+O"], run: click("#import"), on: "#import" },
  { name: "Print", keys: ["mod+P"], run: click("#print"), on: "#print" },
  { name: "Settings", keys: ["mod+Comma"], run: () => { showSettings(); $("#tab-settings").focus(); }, on: "#tab-settings" },
  { name: "Keyboard shortcuts", keys: ["mod+Slash"], run: () => showSettings("#shortcuts-section"), on: "#shortcuts-section h2" },
  { name: "Change theme", keys: ["mod+shift+D"], run: cycleTheme, on: "#theme" },
];

function keyLabel(combo) {
  const parts = combo.split("+");
  const key = parts.pop();
  const shown = { Escape: "Esc", Period: ".", Comma: ",", Slash: "/", ArrowUp: "↑", ArrowDown: "↓" }[key] || key;
  const mods = MAC ? { mod: "⌘", ctrl: "⌃", alt: "⌥", shift: "⇧" } : { mod: "Ctrl+", alt: "Alt+", shift: "Shift+" };
  return parts.map((p) => mods[p]).join("") + shown;
}

function showShortcuts() {
  $("#shortcuts").replaceChildren(...SHORTCUTS.map((s) => {
    const row = document.createElement("tr");
    for (const text of [s.name, s.keys.map(keyLabel).join("  or  ")]) row.insertCell().textContent = text;
    return row;
  }));
  const tips = new Map();
  for (const s of SHORTCUTS) {
    const el = $(s.on);
    // A control with several shortcuts says which key does what.
    const several = SHORTCUTS.filter((other) => other.on === s.on).length > 1;
    const keys = s.keys.map(keyLabel).join(", ");
    if (!tips.has(el)) tips.set(el, [el.title || (several ? "" : s.name)]);
    tips.get(el).push(several ? `${s.name}: ${keys}` : `(${keys})`);
  }
  for (const [el, tip] of tips) el.title = tip.filter(Boolean).join(" ");
}

// The combination pressed, or null when the keys are for typing.
function combo(e) {
  // AltGr (and Ctrl+Alt on Windows) types characters such as ₺ or @.
  if (e.getModifierState("AltGraph")) return null;
  if (!MAC && e.metaKey) return null;
  if (!MAC && e.ctrlKey && e.altKey && e.key.length === 1 && !/[a-z0-9]/i.test(e.key)) return null;
  let key = e.code, shift = e.shiftKey;
  // "/" is Shift+7 on a Turkish Q keyboard, and ⇧, and ⇧. print ; and : there.
  if (e.key === "/") [key, shift] = ["Slash", false];
  else if (shift && e.key === ";") key = "Comma";
  else if (shift && e.key === ":" && e.code !== "Semicolon") key = "Period";
  // Letters follow the keyboard layout; with ⌥ the Mac reports another character.
  else if (/^[a-z]$/i.test(e.key)) key = e.key.toUpperCase();
  else if (/^Key[A-Z]$/.test(e.code)) key = e.code.slice(3);
  else if (/^(Digit|Numpad)\d$/.test(e.code)) key = e.code.at(-1);
  else if (e.key === "Escape") key = "Escape";
  // Punctuation by what the key prints, so that ⌘, and ⌘. are where her
  // keyboard (Turkish Q, for one) has them; otherwise by where the key is.
  else if (e.key === ",") key = "Comma";
  else if (e.key === ".") key = "Period";
  const mods = [(MAC ? e.metaKey : e.ctrlKey) && "mod", MAC && e.ctrlKey && "ctrl", e.altKey && "alt", shift && "shift"];
  return [...mods.filter(Boolean), key].join("+");
}

addEventListener("keydown", (e) => {
  if (e.isComposing) return;
  const pressed = combo(e);
  const shortcut = pressed && SHORTCUTS.find((s) => s.keys.includes(pressed));
  if (!shortcut || (shortcut.reading && !reading)) return;
  // Esc also has its usual job, such as closing a dialog.
  if (pressed !== "Escape") e.preventDefault();
  if (e.repeat || (pressed !== "Escape" && document.querySelector("dialog[open]"))) return;
  shortcut.run();
});

// ---------------------------------------------------------------- start

(async function start() {
  bindEditor();
  showShortcuts();
  for (const select of [$("#selfont"), $("#docfont")]) FONTS.forEach((f) => select.add(new Option(f, f)));
  for (const select of [$("#selsize"), $("#docsize")]) SIZES.forEach((s) => select.add(new Option(s, s)));
  document.execCommand("defaultParagraphSeparator", false, "p");
  $("#rate").value = prefs.get("rate", "1");
  await refreshEngines();
  const docs = await refreshList();
  const last = prefs.get("doc", "");
  if (docs.length) await open(docs.some((d) => d.id === last) ? last : docs[0].id);
  else await create("Untitled");
})().catch(fail);
