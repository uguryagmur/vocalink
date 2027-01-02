// The symbols of the page, drawn with lines in the text's colour.

const PATHS = {
  mic: "M12 3.5a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0v-5a3 3 0 0 1 3-3zM6 11a6 6 0 0 0 12 0M12 17v3.5M8.5 20.5h7",
  stop: "M7 7h10v10H7z",
  play: "M8 5.5l10 6.5-10 6.5z",
  pause: "M8.5 5.5v13M15.5 5.5v13",
  prev: "M7 6v12M18 6l-8 6 8 6z",
  next: "M17 6v12M6 6l8 6-8 6z",
  speaker: "M5 9.5h3l4.5-4v13L8 14.5H5zM15.5 9a4 4 0 0 1 0 6M18 6.5a8 8 0 0 1 0 11",
  plus: "M12 5v14M5 12h14",
  minus: "M5 12h14",
  folder: "M3.5 7.5a1.5 1.5 0 0 1 1.5-1.5h4l2 2.5h8a1.5 1.5 0 0 1 1.5 1.5v7a1.5 1.5 0 0 1-1.5 1.5H5a1.5 1.5 0 0 1-1.5-1.5z",
  search: "M11 5a6 6 0 1 1 0 12 6 6 0 0 1 0-12zM15.5 15.5L20 20",
  command: "M5 8l4 4-4 4M12 16.5h7",
  settings: "M12 9.2a2.8 2.8 0 1 1 0 5.6 2.8 2.8 0 0 1 0-5.6zM10.5 5.8L10.6 3.3L13.4 3.3L13.5 5.8L15.3 6.5L17.2 4.9L19.1 6.8L17.5 8.7L18.2 10.5L20.7 10.6L20.7 13.4L18.2 13.5L17.5 15.3L19.1 17.2L17.2 19.1L15.3 17.5L13.5 18.2L13.4 20.7L10.6 20.7L10.5 18.2L8.7 17.5L6.8 19.1L4.9 17.2L6.5 15.3L5.8 13.5L3.3 13.4L3.3 10.6L5.8 10.5L6.5 8.7L4.9 6.8L6.8 4.9L8.7 6.5z",
  // A sun: only for the theme. On the settings button it was taken for the theme's.
  theme: "M12 9a3 3 0 1 1 0 6 3 3 0 0 1 0-6zM12 3v2.5M12 18.5V21M3 12h2.5M18.5 12H21M5.6 5.6l1.8 1.8M16.6 16.6l1.8 1.8M5.6 18.4l1.8-1.8M16.6 7.4l1.8-1.8",
  sidebar: "M4 5h16v14H4zM9.5 5v14",
  close: "M7 7l10 10M17 7L7 17",
  trash: "M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12M10.5 10.5v5M13.5 10.5v5",
  left: "M4 6h16M4 10h10M4 14h16M4 18h10",
  center: "M4 6h16M7 10h10M4 14h16M7 18h10",
  right: "M4 6h16M10 10h10M4 14h16M10 18h10",
  justify: "M4 6h16M4 10h16M4 14h16M4 18h16",
  up: "M6 14.5l6-6 6 6",
  down: "M6 9.5l6 6 6-6",
  globe: "M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM3.5 12h17M12 3.5c-5 5-5 12 0 17M12 3.5c5 5 5 12 0 17",
  offline: "M12 3.5a8.5 8.5 0 1 1 0 17 8.5 8.5 0 0 1 0-17zM6 6l12 12",
  check: "M5 12.5l4.5 4.5L19 7.5",
};

export function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  path.setAttribute("d", PATHS[name]);
  svg.append(path);
  return svg;
}

// Fills the elements of index.html that name a symbol.
export function placeIcons(root = document) {
  for (const el of root.querySelectorAll("[data-icon]")) el.prepend(icon(el.dataset.icon));
}
