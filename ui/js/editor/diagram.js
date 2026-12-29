// Diagrams of Markdown documents, drawn by Mermaid, which is loaded only when
// there is one. A picture is shown as an <img>: nothing in it can run, lead
// anywhere or fetch anything. What a picture's buttons need from outside the
// editor they ask for with events.

const LIBRARY = "/vendor/mermaid.min.js";
// Text of a diagram cannot change these.
const SECURE = ["secure", "securityLevel", "startOnLoad", "maxTextSize", "maxEdges", "theme", "themeVariables",
  "themeCSS", "themeStyle", "fontFamily", "imageLabels", "linkSchemes"];
const AFTER_TYPING = 500;
// Drawing happens in the window itself and cannot be stopped: a diagram beyond
// these is drawn only when asked, or a file could freeze the app at every start.
const LONGEST = 10000;
const MOST_LINES = 300;
const tooLarge = (text) => text.length > LONGEST || text.split(/[\n;]/).length > MOST_LINES;

// The colours of the pages in base.css. The light ones are also what is printed,
// copied and saved: paper is white.
const COLOURS = {
  light: { page: "#ffffff", text: "#1d2229", soft: "#eef2f7", edge: "#8b9db5", line: "#6d7480", group: "#f6f4ef" },
  dark: { page: "#1f2228", text: "#e6e4de", soft: "#2d2f36", edge: "#8d7a50", line: "#9a9da5", group: "#272a31" },
  sepia: { page: "#f9f2e0", text: "#3a2e1f", soft: "#f0e4c6", edge: "#a88b55", line: "#7a6a52", group: "#f4ebd4" },
};
// The page's serif, so that a diagram looks like part of the book. A picture
// can only use the computer's own fonts.
const FONT = 'Georgia, "Times New Roman", serif';

const themeNow = () => (COLOURS[document.documentElement.dataset.theme] ? document.documentElement.dataset.theme : "light");

function config(theme) {
  const c = COLOURS[theme];
  const scale = {};
  // Timelines and mind maps colour their branches from these.
  for (let i = 0; i < 12; i++) {
    scale["cScale" + i] = i % 2 ? c.group : c.soft;
    scale["cScaleLabel" + i] = c.text;
    scale["cScaleInv" + i] = c.edge;
    scale["cScalePeer" + i] = c.edge;
  }
  return {
    startOnLoad: false, securityLevel: "strict", imageLabels: false, secure: SECURE, theme: "base", fontFamily: FONT,
    themeVariables: {
      darkMode: theme === "dark", fontFamily: FONT, background: c.page, mainBkg: c.soft, primaryColor: c.soft, primaryTextColor: c.text,
      primaryBorderColor: c.edge, nodeBorder: c.edge, nodeTextColor: c.text, lineColor: c.line, arrowheadColor: c.line,
      textColor: c.text, titleColor: c.text, clusterBkg: c.group, clusterBorder: c.edge, edgeLabelBackground: c.page,
      secondaryColor: c.group, tertiaryColor: c.group, ...scale,
    },
  };
}

let loading = null;
function mermaid() {
  return (loading ||= new Promise((resolve, reject) => {
    const script = document.createElement("script");
    script.src = LIBRARY;
    script.onload = () => resolve(window.mermaid);
    script.onerror = () => {
      loading = null;
      script.remove();
      reject(new Error("not loaded"));
    };
    document.head.append(script);
  }));
}

// What is left of a picture is only shapes and words: a saved file must not
// run or fetch anything either, wherever it is opened.
const REMOVED = ["script", "style", "image", "foreignObject", "iframe", "feImage"];
const outside = (value) => /url\(\s*(?!["']?#)/i.test(value);
function clean(text) {
  const svg = new DOMParser().parseFromString(text, "image/svg+xml").documentElement;
  if (svg.localName !== "svg") throw new Error("no picture");
  for (const el of [...svg.querySelectorAll("*")]) {
    if (REMOVED.includes(el.localName)) el.remove();
    else if (el.localName === "a") el.replaceWith(...el.childNodes);
  }
  for (const el of [svg, ...svg.querySelectorAll("*")]) {
    for (const { name, value } of [...el.attributes]) {
      if (/^on/i.test(name) || (/(^|:)href$/i.test(name) && !value.startsWith("#")) || outside(value)) el.removeAttribute(name);
    }
  }
  // Softer boxes. Mermaid draws with attributes, and its styles are removed above.
  for (const rect of svg.querySelectorAll(".node rect, .cluster rect")) {
    rect.setAttribute("rx", "10");
    rect.setAttribute("ry", "10");
  }
  // The heavy axis of a timeline is made calm.
  for (const line of svg.querySelectorAll('line[stroke-width="4"], line[stroke-dasharray]')) line.setAttribute("stroke-width", "1.2");
  const [, , width, height] = (svg.getAttribute("viewBox") || "0 0 300 150").split(/[\s,]+/).map(Number);
  svg.setAttribute("width", Math.ceil(width));
  svg.setAttribute("height", Math.ceil(height));
  svg.style.removeProperty("max-width");
  return { svg: new XMLSerializer().serializeToString(svg), width, height };
}

// One at a time: the settings of Mermaid are one for all.
let queue = Promise.resolve(), drawn = 0;
export function draw(source, theme = "light") {
  const made = queue.then(async () => {
    const library = await mermaid();
    library.initialize(config(theme));
    const { svg } = await library.render("vi-diagram-" + ++drawn, source);
    return clean(svg);
  });
  queue = made.catch(() => {});
  return made;
}

const address = (svg) => "data:image/svg+xml;charset=utf-8," + encodeURIComponent(svg);

// Twice the size, on white, to stay sharp in a printed page.
export async function png({ svg, width, height }) {
  const image = new Image();
  image.src = address(svg);
  await image.decode();
  const scale = Math.min(2, 8000 / Math.max(width, height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.ceil(width * scale);
  canvas.height = Math.ceil(height * scale);
  const context = canvas.getContext("2d");
  context.fillStyle = COLOURS.light.page;
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  return new Promise((resolve, reject) => canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error("no picture"))), "image/png"));
}

function mistake(error) {
  if (error.message === "not loaded") return "The diagram could not be drawn. Reload the page to try again.";
  const line = /line (\d+)/i.exec(error.message)?.[1];
  return `This diagram has a mistake${line ? " in line " + line : ""}.`;
}

const element = (tag, className, attributes = {}) => {
  const el = document.createElement(tag);
  el.className = className;
  for (const [name, value] of Object.entries(attributes)) el.setAttribute(name, value);
  return el;
};

let pictures = 0;
const alive = new Set();

// The figure of one diagram of a document. set() takes its lines as they are
// now; edit() is called when the picture is clicked.
export function picture(edit) {
  const id = ++pictures;
  const dom = element("figure", "vi-diagram", { contenteditable: "false" });
  const open = element("button", "vi-diagram-open", { type: "button", "aria-label": "Diagram. Edit its text" });
  const image = element("img", "vi-diagram-screen", { alt: "Diagram" });
  const paper = element("img", "vi-diagram-paper", { alt: "Diagram" });
  const problem = element("p", "vi-diagram-problem", { role: "status" });
  const anyway = element("button", "vi-diagram-anyway", { type: "button" });
  anyway.textContent = "Draw it anyway";
  const tools = element("div", "vi-diagram-tools", { role: "toolbar", "aria-label": "Diagram" });
  const code = element("pre", "vi-diagram-code");
  open.append(image);
  open.hidden = problem.hidden = tools.hidden = true;
  anyway.hidden = true;
  dom.append(tools, open, paper, problem, anyway, code);

  let source = null, theme = null, good = null, timer = 0, turn = 0, asked = false;

  async function render() {
    const mine = ++turn, wanted = theme, text = source;
    anyway.hidden = asked || !tooLarge(text);
    if (!anyway.hidden) {
      good = null;
      paper.removeAttribute("src");
      open.hidden = tools.hidden = true;
      problem.textContent = "This diagram is very large, so it was not drawn: drawing it could freeze the window for a while.";
      problem.hidden = false;
      code.textContent = text;
      dom.dataset.state = "large";
      return;
    }
    try {
      const shown = await draw(text, wanted);
      const light = wanted === "light" ? shown : await draw(text, "light");
      if (mine !== turn) return;
      good = light;
      image.src = address(shown.svg);
      paper.src = address(light.svg);
      open.hidden = tools.hidden = false;
      problem.hidden = true;
      dom.dataset.state = "drawn";
    } catch (error) {
      if (mine !== turn) return;
      problem.textContent = mistake(error) + (good ? " The picture is from before." : "");
      problem.hidden = false;
      dom.dataset.state = "mistake";
    }
    // Printed in place of a picture there is not.
    code.textContent = good ? "" : text;
  }

  function set(text, editing = false) {
    const now = themeNow();
    if (text === source && now === theme) return;
    const typed = editing && source !== null && now === theme;
    source = text;
    theme = now;
    turn++;
    dom.dataset.state = "drawing";
    clearTimeout(timer);
    timer = setTimeout(render, typed ? AFTER_TYPING : 0);
  }

  const act = (label, run) => {
    const button = element("button", "", { type: "button" });
    button.textContent = label;
    button.onclick = () => run().catch(() => say("That did not work.", "error"));
    tools.append(button);
  };
  const ask = (name, detail) => dom.dispatchEvent(new CustomEvent(name, { bubbles: true, detail }));
  const say = (text, kind) => ask("vi-diagram-said", { text, kind });
  act("Copy picture", async () => {
    // The clipboard is given a promise, so that Safari still knows who asked.
    await navigator.clipboard.write([new ClipboardItem({ "image/png": png(good) })]);
    say("Copied the picture.", "done");
  });
  act("Save as PNG", async () => ask("vi-diagram-save", { kind: "png", blob: await png(good) }));
  act("Save as SVG", async () => ask("vi-diagram-save", { kind: "svg", blob: new Blob([good.svg], { type: "image/svg+xml" }) }));

  anyway.onclick = () => {
    asked = true;
    anyway.hidden = problem.hidden = true;
    dom.dataset.state = "drawing";
    render();
  };

  // A click must not take the focus from the text: the lines would move.
  dom.addEventListener("mousedown", (e) => e.preventDefault());
  open.onclick = () => edit();

  const self = { id, dom, set, redraw: () => source !== null && set(source) };
  alive.add(new WeakRef(self));
  return self;
}

// A change of the theme redraws what is on the screen.
new MutationObserver(() => {
  for (const ref of alive) {
    const p = ref.deref();
    if (!p) alive.delete(ref);
    else if (p.dom.isConnected) p.redraw();
  }
}).observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
