// Turkish instructions; see en.js.

export const stems = "sil|kaldır|yap|yaz|değiştir|kısalt|ekle|al|oku|bırak|durdur|kapat|kaydet|aç|geç|ortala|taşı|seç|git|bul|say|kaç|kim|ne|çiz|cümle|paragraf|kelime|belge|satır|sayfa|geri|bölüm".split("|");

export const filler = /^((tamam|şimdi|lütfen) )+|( lütfen)+$/g;

const NUMBERS = { bir: 1, iki: 2, üç: 3, dört: 4, beş: 5, altı: 6, yedi: 7, sekiz: 8, dokuz: 9, on: 10 };
const number = (word) => (word ? NUMBERS[word] || +word : 1);
const UNITS = { cümle: "sentence", kelime: "word", sözcü: "word", paragraf: "paragraph", bölüm: "section" };
const call = (tool, args = {}) => [{ tool, args }];
const MARKS = { "kalın yap": "bold", "italik yap": "italic", "eğik yap": "italic", "altını çiz": "underline" };

export const fixed = [
  [/^geri al$/, () => call("undo")],
  [/^(yinele|ileri al)$/, () => call("redo")],
  [/^(dikteyi|yazmayı|dinlemeyi) (durdur|bitir|bırak)$/, () => call("stop_dictating")],
  [/^okumayı (durdur|bitir|bırak)$/, () => call("stop_reading")],
  [/^((belgeyi|dosyayı) )?kaydet$/, () => call("save")],
  [/^son (?:(bir|iki|üç|dört|beş|altı|yedi|sekiz|dokuz|on|\d{1,2}) )?(cümle|kelime|sözcü|paragraf)(?:yi|yü|ü|ğü|ı) sil$/,
    (m) => call("delete", { target: { unit: UNITS[m[2]], which: "last", count: number(m[1]) } })],
  [/^(sesli oku|bunu (bana )?oku)$/, () => call("read_aloud")],
  [/^bunu(n)? (kalın yap|italik yap|eğik yap|altını çiz)$/, (m, that) => call("format", { target: that, mark: MARKS[m[2]] })],
  [/^bunun üstünü çiz$/, (m, that) => call("format", { target: that, mark: "strikethrough" })],
  [/^bunu (madde işaretli|numaralı) liste yap$/, (m, that) => call("list", { target: that, kind: m[1] === "numaralı" ? "numbers" : "bullets" })],
  [/^bunu (büyük|küçük) harf(?:lerle)? yap$/, (m, that) => call("change_case", { target: that, to: m[1] === "büyük" ? "capitals" : "small" })],
  // Opens the dialog of AI Editing; nothing is changed by it.
  [/^(?:(bu|son) (paragraf|bölüm|cümle)(?:taki|deki) |(?:bu )?(?:belge|metin)deki )?yazım hatalarını (?:bul|düzelt|göster)$/,
    (m) => call("edit_with_ai", { ruleset: "proofreading", target: m[2] ? { unit: UNITS[m[2]], which: m[1] === "son" ? "last" : "current" } : { unit: "document", which: "all" } })],
];

// Answers to what the page offers; each is a passage of its own.
export const answers = {
  use: /^(bunu kullan)$/, keep: /^(eskisi kalsın)$/, again: /^(tekrar dene)$/, yes: /^(evet yap)$/,
};
