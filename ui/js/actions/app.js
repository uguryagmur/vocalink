// Panels, looks and the program itself.

import { nextCard } from "../core/dialogs.js";
import {
  cycle, subject,
} from "./base.js";

const { list, action } = subject();

for (const [id, title, keys, panel = id, word] of [
  ["palette", "All actions", ["mod+K"], undefined, ["mod+shift+K"]], ["library", "Library: all your documents"], ["sidebar", "Show or hide the sidebar", ["mod+Backslash"]], ["versions", "Earlier versions"],
  ["settings", "Settings", ["mod+Comma"]], ["models", "Language and AI models", undefined, "settings/models"],
  ["shortcuts", "Keyboard shortcuts", ["mod+Slash", "F1"]], ["setup", "Set up VocalInk"],
]) {
  action({ id, title, keys, ...(word ? { word } : {}), palette: true, run: (app) => void app.show(panel) || "" });
}

action({
  id: "theme", title: "Change theme", keys: ["mod+shift+D"], palette: true,
  run: (app) => `Theme: ${{ auto: "like the computer", light: "light", dark: "dark", sepia: "sepia" }[cycle(app, "theme", ["auto", "light", "dark", "sepia"])]}`,
});

action({
  id: "focus_mode", title: "Focus mode", keys: ["mod+shift+F"], palette: true,
  run: (app) => void cycle(app, "focus", ["0", "1"]) || "",
});

action({
  id: "go_to_card", title: "Go to the newest message", keys: ["F6"], palette: true,
  run: () => void nextCard() || "",
});

action({
  id: "quit", title: "Quit VocalInk", palette: true,
  run: async (app) => void (await app.docs.quit()) || "",
});

export default list;
