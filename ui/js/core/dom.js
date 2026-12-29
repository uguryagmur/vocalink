// Small helpers to build the page without ever writing HTML from text.

// h("button", { class: "x", onclick }, "Text", child)
export function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) {
    if (value === undefined || value === null || value === false) continue;
    if (name.startsWith("on")) el.addEventListener(name.slice(2), value);
    else if (name === "value" || name === "checked" || name === "selected") el[name] = value;
    else el.setAttribute(name, value === true ? "" : value);
  }
  el.append(...children.flat(Infinity).filter((c) => c !== null && c !== undefined && c !== false));
  return el;
}

export const $ = (selector) => document.querySelector(selector);

export const size = (bytes) => (bytes >= 1e9 ? (bytes / 1e9).toFixed(1) + " GB" : Math.round(bytes / 1e6) + " MB");

// With a larger interface, rectangles are measured in the screen's pixels and
// places are given in the page's: this turns the first into the second.
export function onPage({ left, right, top, bottom, width, height }) {
  const by = document.body.getBoundingClientRect().width / document.body.offsetWidth || 1;
  return { left: left / by, right: right / by, top: top / by, bottom: bottom / by, width: width / by, height: height / by };
}
