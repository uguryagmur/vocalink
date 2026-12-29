// How letters and paragraphs look.

import { address } from "../editor/format.js";
import { isRtl } from "../editor/schema.js";
import { FONTS } from "../core/options.js";
import {
  STYLES, asks, cannot, command, object, onTarget, oneOf, oneStep, open, openLink, named, subject, text,
} from "./base.js";

const { list, action, editing } = subject();

const MARKS = {
  bold: "bold", italic: "italic", underline: "underlined", strikethrough: "struck through",
  subscript: "subscript", superscript: "superscript", plain: "plain",
};

const HELD = { rich: ["b", "i", "u", "s", "sub", "sup"], markdown: ["b", "i", "s"], text: ["b"] };

action({
  id: "format", effect: "text",
  would: ({ target, mark }) => `Make ${named(target)} ${MARKS[mark] || "plain"}`, title: "Bold, italic and other formats", when: open, edits: true,
  voice: { description: "Make text bold, italic, underlined, struck through, subscript, superscript, or plain again.", parameters: onTarget({ mark: oneOf(...Object.keys(MARKS)) }) },
  confirm: asks("Change the format of"),
  run: (app, { target, mark }) => {
    const { mode } = app.docs.current;
    if (mark === "plain") return oneStep(app, () => `Made ${HELD[mode].map((m) => app.editor.formatTarget(target, m, false)).at(-1)} plain`);
    if (mode === "markdown" && ["underline", "subscript", "superscript"].includes(mark) || mode === "text") {
      cannot(app, mark, true);
    }
    return `Made ${app.editor.formatTarget(target, mark, true)} ${MARKS[mark]}`;
  },
});

action({
  id: "style", effect: "text",
  would: ({ target, style }) => `Make ${named(target)} ${{ title: "a title", heading1: "a heading", heading2: "a smaller heading", heading3: "a small heading", normal: "normal text" }[style] || "a heading"}`, title: "Title or heading", when: open, edits: true, palette: true, base: false,
  voice: { description: "Make a paragraph a title, a heading or normal text.", parameters: onTarget({ style: oneOf(...Object.keys(STYLES)) }) },
  variants: [["Normal text", "0", "normal", "mod+shift+N"], ["Heading 1", "1", "heading1"], ["Heading 2", "2", "heading2"], ["Heading 3", "3", "heading3"], ["Title", "T", "title"]]
    .map(([title, key, style, also]) => ({ title, keys: ["mod+alt+" + key, ...(also ? [also] : [])], args: { style } })),
  confirm: asks("Change the style of"),
  run: (app, { target, style }, voice) => {
    if (target) return `Changed the style of ${app.editor.styleTarget(target, STYLES[style])}`;
    if (app.editor.setStyle(STYLES[style])) return "";
    if (voice) throw new Error("Plain text has no styles.");
    return cannot(app, "headings");
  },
});

action({
  id: "align", effect: "text",
  would: ({ target, to }) => `${{ left: "Align", right: "Align", center: "Centre", justify: "Justify" }[to] || "Align"} ${named(target)}${to === "left" || to === "right" ? ` to the ${to}` : ""}`, title: "Align paragraphs", when: open, edits: true, palette: true, base: false,
  voice: { description: "Align paragraphs.", parameters: onTarget({ to: oneOf("left", "center", "right", "justify") }) },
  variants: [["Align left", "L", "left"], ["Centre", "E", "center"], ["Align right", "R", "right"], ["Justify", "J", "justify"]]
    // Word's ⌃⇧L is the bulleted list, so it goes to that with Word's keys.
    .map(([title, key, to]) => ({ title, keys: ["mod+" + key, "mod+shift+" + key], word: ["mod+" + key, ...(key === "L" ? [] : ["mod+shift+" + key])], args: { to } })),
  confirm: asks("Align"),
  run: (app, { target, to }, voice) => {
    if (app.docs.current.mode !== "rich") {
      if (voice) throw new Error("Only rich text can be aligned.");
      return cannot(app, "alignment");
    }
    if (!target) return void app.editor.setAlign(to) || "";
    const found = app.editor.resolve(target);
    app.editor.edit((tr) => {
      for (const { from, to: end } of found) {
        tr.doc.nodesBetween(from, end, (node, pos) => {
          // Its own side is no alignment: the rule of the toolbar.
          if (node.isTextblock) tr.setNodeMarkup(pos, null, { ...node.attrs, align: to === (isRtl(node) ? "right" : "left") ? null : to });
        });
      }
    });
    return to === "justify" ? "Justified the text" : `Aligned the text ${to === "center" ? "in the centre" : "to the " + to}`;
  },
});

const KINDS = { bullets: "bullet", numbers: "number", none: null };

action({
  id: "list", effect: "text",
  would: ({ target, kind }) => kind === "none" ? `Make ${named(target)} normal text` : `Make ${named(target)} a ${kind === "numbers" ? "numbered" : "bulleted"} list`, title: "Bulleted or numbered list", when: open, edits: true, palette: true, base: false,
  voice: { description: "Turn paragraphs into a bulleted or numbered list, or back into normal text.", parameters: onTarget({ kind: oneOf(...Object.keys(KINDS)) }) },
  variants: [
    { title: "Bulleted list", keys: ["mod+shift+8"], word: ["mod+shift+L", "mod+shift+8"], args: { kind: "bullets" } },
    { title: "Numbered list", keys: ["mod+shift+7"], args: { kind: "numbers" } },
  ],
  confirm: asks("Change the list of"),
  run: (app, { target, kind }) => {
    if (!target) return command(app, app.editor.toggleList(KINDS[kind]), "numbered lists");
    const said = app.editor.listTarget(target, KINDS[kind]);
    return kind === "none" ? `Made ${said} normal text` : `Made ${said} a ${kind === "bullets" ? "bulleted" : "numbered"} list`;
  },
});

const CASES = {
  capitals: ["upper", "capitals"], small: ["lower", "small letters"],
  title: ["title", "title case"], sentence: ["sentence", "sentence case"],
};

action({
  id: "change_case", effect: "text",
  would: ({ target, to }) => `Change ${named(target)} to ${CASES[to]?.[1] || "another case"}`, title: "Change case", when: open, edits: true, palette: true, keys: ["shift+F3"],
  voice: { description: "Change text to capitals, small letters, title case or sentence case.", parameters: onTarget({ to: oneOf(...Object.keys(CASES)) }) },
  variants: [{ title: "All capitals", keys: ["mod+shift+A"], args: { to: "capitals" } }],
  confirm: asks("Change the case of"),
  run: (app, { target, to }) => {
    if (!target) return void app.editor.changeCase(CASES[to]?.[0]) || "";
    return `Changed ${app.editor.caseTarget(target, CASES[to][0])} to ${CASES[to][1]}`;
  },
});

for (const [id, title, keys, mark] of [
  ["bold", "Bold", ["mod+B"], "b"], ["italic", "Italic", ["mod+I"], "i"], ["underline", "Underline", ["mod+U"], "u"],
  ["strikethrough", "Strikethrough", ["mod+shift+X"], "s"],
  // Word's Ctrl+= and Ctrl+Shift+= are the zoom of the browser and the window.
  ["subscript", "Subscript", [], "sub"], ["superscript", "Superscript", [], "sup"],
]) {
  action({ id, title, keys, palette: true, when: open, edits: true, effect: "text", ai: { as: "format", args: { mark: id } }, run: (app) => command(app, app.editor.toggleMark(mark), id) });
}

const sized = (by, fine) => (app, args, voice) => command(app, app.editor.growFont(by, fine), "font sizes", voice);

editing("grow_font", "Larger letters", [], sized(1), { word: ["mod+shift+Period"], ai: { does: "Make the letters of the selected text larger." } });

editing("shrink_font", "Smaller letters", [], sized(-1), { word: ["mod+shift+Comma"], ai: { does: "Make the letters of the selected text smaller." } });

editing("grow_font_point", "Letters one point larger", ["mod+BracketRight"], sized(1, true), { ai: { as: "grow_font" } });

editing("shrink_font_point", "Letters one point smaller", ["mod+BracketLeft"], sized(-1, true), { ai: { as: "shrink_font" } });

// The format bar has a list of its own for these two.
action({
  id: "letters", title: "Font and size of the selected text", when: open, edits: true, effect: "text",
  ai: { does: "Give only the selected text another font or size in points.", parameters: object({ font: oneOf(...FONTS), points: { type: "integer", minimum: 6, maximum: 96 } }) },
  run: (app, { font, points }, voice) => {
    if (!font && !points) throw new Error("Say which font or size.");
    return oneStep(app, () => [font && command(app, app.editor.setFont(font), "fonts", voice), points && command(app, app.editor.setSize(points), "font sizes", voice)].find(Boolean) || "");
  },
});

editing("clear_format", "Clear formatting", [], (app) => command(app, app.editor.clearFormat(), "formatting"),
  { word: ["mod+Space"], wordMac: ["ctrl+Space"], ai: { as: "format", args: { mark: "plain" } } });

editing("copy_format", "Copy formatting", ["mod+shift+C", "mod+alt+C"],
  (app, args, voice) => (app.editor.copyFormat() ? "Formatting copied" : cannot(app, "formatting", voice)),
  { effect: "view", ai: { does: "Remember the look of the text at the cursor, to give it to other text." } });

editing("paste_format", "Paste formatting", ["mod+shift+V", "mod+alt+V"], (app, args, voice) => {
  if (!app.editor.hasCopiedFormat) {
    if (voice) throw new Error("Copy formatting first.");
    return "Copy formatting first.";
  }
  return command(app, app.editor.pasteFormat(), "formatting", voice);
}, { ai: { does: "Give the selected text the look that was remembered." } });

editing("indent_more", "Indent more", ["mod+M"], (app, args, voice) => command(app, app.editor.indent(1), "indents", voice),
  { mac: ["ctrl+shift+M"], ai: { does: "Move the paragraph or list item in, away from the margin." } });

editing("indent_less", "Indent less", ["mod+shift+M"], (app, args, voice) => command(app, app.editor.indent(-1), "indents", voice),
  { ai: { does: "Move the paragraph or list item back out, towards the margin." } });

editing("line_spacing", "Line spacing", [], (app, { line }, voice) => command(app, app.editor.setLine(line), "line spacing", voice), {
  base: false,
  ai: { does: "Set the space between the lines of the paragraph; 0 is normal, 2 is double.", parameters: object({ line: oneOf(1, 1.15, 1.5, 2, 0) }, ["line"]) },
  variants: [["Single line spacing", 1, "1"], ["Line spacing 1.15", 1.15], ["Line spacing 1.5", 1.5, "5"], ["Double line spacing", 2, "2"], ["Normal line spacing", 0]]
    // VocalInk reads aloud with ⌃1 to ⌃5 unless Word's keys are chosen.
    .map(([title, line, key]) => ({ title, keys: [], word: key ? ["mod+" + key] : [], args: { line } })),
});

editing("page_break", "Page break", ["mod+Enter"], (app, args, voice) => command(app, app.editor.insertBreak("page"), "page breaks", voice),
  { ai: { does: "Start a new page at the cursor." } });

action({
  id: "link", title: "Link…", keys: ["mod+shift+K"], word: ["mod+K"], palette: true, when: open, edits: true, effect: "text",
  ai: { does: "Turn the selected text into a link; without an address it is asked for.", parameters: object({ to: text }) },
  run: async (app, { to }, voice) => {
    if (app.docs.current.mode === "text") return cannot(app, "links", voice);
    const link = (typed) => {
      const wanted = typed ? address(typed) : null;
      if (wanted === "") throw new Error("A link is a web address like https://example.com, or an e-mail address.");
      app.editor.setLink(wanted);
      return "";
    };
    if (to?.trim()) return link(to.trim());
    const url = app.editor.link();
    const answer = await app.ask({
      title: url ? "Edit link" : "Add a link", input: url, text: "A web address or an e-mail address.",
      buttons: [
        { label: "Cancel", value: null },
        ...(url ? [{ label: "Remove", value: "remove" }, { label: "Open", value: "open" }] : []),
        { label: "Apply", value: "apply", kind: "primary" },
      ],
    });
    if (!answer) return "";
    app.editor.focus();
    if (answer.value === "open") return void await openLink(app, url) || "";
    return link(answer.value === "remove" ? "" : answer.input.trim());
  },
});

export default list;
