// Spanish: only what makes a passage worth asking the model about; see en.js.

export const stems = "borr|tacha|convierte|elimin|quit|deshaz|haz|pon|escrib|reescrib|cambi|léeme|lee|para|guarda|abre|cierra|mueve|selecciona|cuánt|qué|quién|corrig|traduc|acort|centra|frase|párrafo|palabra|línea|documento".split("|");

export const filler = /^((vale|ahora|por favor) )+|( por favor)+$/g;

const call = (tool, args = {}) => [{ tool, args }];

export const fixed = [
  [/^tacha (?:eso|esto)$/, (m, that) => call("format", { target: that, mark: "strikethrough" })],
  [/^(?:haz|convierte) (?:eso|esto) (?:en )?una lista (numerada|con viñetas)$/, (m, that) => call("list", { target: that, kind: m[1] === "numerada" ? "numbers" : "bullets" })],
  [/^pon (?:eso|esto) en (mayúsculas|minúsculas)$/, (m, that) => call("change_case", { target: that, to: m[1] === "mayúsculas" ? "capitals" : "small" })],
];

// Answers to what the page offers; each is a passage of its own.
export const answers = {
  use: /^(úsalo)$/, keep: /^(deja el anterior|quédate con el anterior)$/, again: /^(inténtalo otra vez|inténtalo de nuevo)$/, yes: /^(sí hazlo)$/,
};
