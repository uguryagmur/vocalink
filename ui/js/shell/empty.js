// What shows when no document is open: a way to start, and what to say.

import { $, h } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { when } from "./sidebar.js";

const TIPS = [
  ["“new paragraph”", "starts a new paragraph"],
  ["“comma”, “question mark”", "writes , and ?"],
  ["“scratch that”", "removes what you said last"],
  ["“delete the last sentence”", "changes the text, one Undo away"],
  ["“read this aloud”", "reads it back to you"],
];

export function createEmpty(app) {
  async function render() {
    const none = !app.docs.current;
    $("#empty").hidden = !none;
    $("#scroll").hidden = none;
    if (!none) return;
    const recent = (await app.api("/api/docs")).slice(0, 5);
    $("#empty").replaceChildren(h("div", { class: "welcome" },
      h("img", { src: "/icon.png", alt: "", class: "mark" }),
      h("h1", {}, "Talk to write"),
      h("p", {}, "Start a page and press the microphone. Your voice and your words stay on this computer."),
      h("div", { class: "buttons" },
        h("button", { class: "primary big", "data-action": "new_document", onclick: () => app.run("new_document") }, icon("plus"), "New document"),
        h("button", { class: "big", "data-action": "open_document", onclick: () => app.run("open_document") }, icon("folder"), "Open a file…")),
      h("p", { class: "muted" }, "You can also drop a file anywhere on this window."),
      h("div", { class: "columns" },
        recent.length > 0 && h("section", {}, h("h2", {}, "Recent"),
          h("ul", { class: "recent" }, recent.map((d) => h("li", {}, h("button", { class: "item", onclick: () => app.docs.open(d.id).catch(app.report) },
            h("span", { class: "name" }, d.title || "Untitled"), h("small", {}, when(d.modified))))))),
        h("section", {}, h("h2", {}, "Say it"),
          h("dl", {}, TIPS.flatMap(([said, does]) => [h("dt", {}, said), h("dd", {}, does)]))))));
    app.decorate($("#empty"));
  }
  app.on("document", () => render().catch(app.report));
}
