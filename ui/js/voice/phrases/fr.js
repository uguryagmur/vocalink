// French: only what makes a passage worth asking the model about; see en.js.

export const stems = "supprim|barre|fais|transforme|efface|annul|mets|met|écri|réécri|remplac|chang|lis|arrête|enregistr|ouvre|ferme|déplac|sélectionn|combien|que|qui|raccourci|tradui|corrig|centre|phrase|paragraphe|mot|ligne|document".split("|");

export const filler = /^((ok|maintenant) )+|( s'il (te|vous) pla[iî]t)+$/g;

const call = (tool, args = {}) => [{ tool, args }];

export const fixed = [
  [/^(?:barre (?:ça|cela)|mets (?:ça|cela) en barré)$/, (m, that) => call("format", { target: that, mark: "strikethrough" })],
  [/^(?:fais|transforme) (?:de )?(?:ça|cela) (?:en )?une liste (numérotée|à puces)$/, (m, that) => call("list", { target: that, kind: m[1] === "numérotée" ? "numbers" : "bullets" })],
  [/^mets (?:ça|cela) en (majuscules|minuscules)$/, (m, that) => call("change_case", { target: that, to: m[1] === "majuscules" ? "capitals" : "small" })],
];

// Answers to what the page offers; each is a passage of its own.
export const answers = {
  use: /^(utilise ça|utilise le nouveau)$/, keep: /^(garde l['’]ancien)$/, again: /^(réessaie|essaie encore)$/, yes: /^(oui fais[- ]le)$/,
};
