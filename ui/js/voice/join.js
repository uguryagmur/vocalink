// A pause is not the end of a sentence. A speech model hears one passage at a
// time, ends each with a full stop and begins the next with a capital; whether
// the sentence went on is only seen when both are there. Then that stop and
// that capital go again: only marks the speech model made up at the pause, never
// a word, and never a mark that was typed or spoken.
//
// The assistant model on this computer says which way reads like something
// somebody wrote (experiments/joins). Without one a few plain rules decide, and
// in doubt the stop stays.

import { abbreviated } from "../editor/sentences.js";

// As measured: characters of the text before, and words of the new passage.
const BEFORE = 160, WORDS = 6;
// How much likelier another way has to be before the full stop goes.
const MARGIN = 2;
// The words are not held back longer than this, in milliseconds.
const PATIENCE = 4000;

// These write without a full stop of this kind, or without spaces.
const OTHERS = ["zh", "ja", "th", "hi", "bn", "yue"];
const COMMA = { ar: "،", fa: "،", ur: "،" };

// After these no sentence ends. Not "with" or "while": "Come with me", "for a while".
const DANGLING = {
  en: "the a an of to and or but nor into onto because although if than as my your our their whose every",
  de: "der die den dem des und oder weil dass ob wenn als für im am zum zur beim mein",
  tr: "ve veya ama fakat çünkü bir ile en hem eğer",
  fr: "le la les des du de et ou mais car dans sur que qui parce mon ma mes son sa ses très",
  es: "el la los las un de del al y o pero porque con para por que mi mis su sus muy en",
  it: "il lo la i gli le un di del della al alla e o ma perché con per che in",
  pt: "o a os as de do da dos das e ou mas porque com para por que em",
  nl: "de een en of want omdat dat als mijn hun zeer",
  pl: "i oraz lub ale bo ponieważ że z ze w we na do dla od przy mój",
  ru: "и или но потому что с со в во на до для от при очень",
};
// After these comes a thing, not a name: what follows is written small.
const BEFORE_THINGS = {
  en: "the a an my your our their whose every", tr: "bir", fr: "le la les des du mon ma mes son sa ses",
  es: "el la los las un mi mis su sus", it: "il lo la i gli le un", pt: "o a os as", nl: "de een mijn",
};
// Never a name, nor a noun: without a model only these lose their capital.
const SMALL = {
  en: "he she it we they you his her its this that these those there here then who what where when while how why so only just even still again also perhaps maybe some any each both not no yes is are was were be been had has have did do does would could should can must at by for from in on after before until since through over under around about against away back down up out off with without between during very once almost don't didn't doesn't isn't wasn't can't couldn't won't wouldn't it's he's she's that's there's we're they're you're we've they've you've let's",
  de: "das ein eine einen einem einer aber denn mit von zu sein seine ihr ihre meine sehr er es sie wir ich du man auch noch nur nicht dann da so wie was wer wo nach bei aus auf über unter vor hinter neben zwischen durch gegen ohne um bis seit ist war",
  tr: "bu şu o ben sen biz siz onlar daha çok sonra önce gibi için kadar ne nasıl neden",
  fr: "il elle on nous vous ils elles je tu ce cette ces un une avec pour sans puis alors quand où comme ne pas plus",
  es: "él ella ellos ellas nosotros yo tú este esta ese esa una unos unas cuando donde como no más sin sobre entonces",
  it: "lui lei noi voi loro io tu questo questa una uno quando dove come non più senza poi",
  pt: "ele ela eles elas nós eu este esta um uma quando onde como não mais sem então",
  nl: "het hij zij wij ze we ik je dit deze die toen waar wanneer hoe niet met van voor naar maar zonder dan",
  pl: "on ona ono my wy oni ja ty to ten ta kiedy gdzie jak nie bardzo bez potem",
  ru: "он она оно мы вы они я ты это этот эта когда где как не без потом",
};
const has = (table, lang, word) => Boolean(table[lang]?.split(" ").includes(word));
const isSmall = (written, lang, word = written.replace(/’/g, "'")) => has(SMALL, lang, word) || has(DANGLING, lang, word) || has(BEFORE_THINGS, lang, word);

const FIRST = /^[\p{L}\p{N}’'-]+/u;
const STOP = /(?:\.{1,3}|…)$/;
const letters = (s) => s.toLocaleLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

// Whether the stop at the end of `text` is the speech model's own: "period" said
// aloud is there in `raw` as a word. "Mr." and "p.m." have theirs anyway.
export function ownStop(raw, text, lang) {
  if (abbreviated(text, lang) || !STOP.test(text.trim()) || !STOP.test(raw.trim())) return false;
  const last = (s) => letters(s.trim().split(/\s+/).at(-1));
  return Boolean(last(text)) && last(raw) === last(text);
}

const small = (word, lang) => word[0].toLocaleLowerCase(lang) + word.slice(1);

// "I", "I'm", "NATO", "McKay": no sentence start made these large.
function fixedCase(word, lang) {
  if (!/^\p{Lu}/u.test(word)) return true;
  if (lang === "en" && /^I(?:['’]|$)/.test(word)) return true;
  return /\p{Lu}/u.test(word.slice(1));
}

// Words are letters, digits, apostrophes and hyphens: nothing to escape.
// Whether `word` is large inside a sentence of `around`, or one of the names.
function isName(word, { names = "", around = "" }) {
  if (names.split(/[,\s]+/).includes(word)) return true;
  return new RegExp(`[\\p{Ll},;] ${word}(?![\\p{L}\\p{N}])`, "u").test(around);
}
// Whether the text has it in small letters: then it is a word like others.
const isWord = (word, around = "") => new RegExp(`(?<![\\p{L}\\p{N}])${word}(?![\\p{L}\\p{N}])`, "u").test(around);

// What the page has where the words go, and the ways to write them there:
// [{how, text, drop}], the way they were heard first. One way: nothing to ask.
// `seam`: {before, after, old, stopped} of the editor.
export function ways(words, seam, lang, known = {}) {
  const asHeard = { how: "heard", text: words, drop: false };
  const first = words.match(FIRST)?.[0];
  const before = seam.before.trimEnd();
  if (seam.fresh || !first || OTHERS.includes(lang) || !/\p{L}/u.test(before)) return [asHeard];
  const cases = fixedCase(first, lang) || isName(first, known) ? [words] : [small(words, lang), words];
  if (seam.stopped) {
    const comma = COMMA[lang] || ",";
    return [asHeard, ...cases.flatMap((text) => [{ how: "comma", text: `${comma} ${text}`, drop: true }, { how: "none", text, drop: true }])];
  }
  // In the middle of a sentence. A name in the place of a name stays large.
  if (!/[\p{L}\p{N},;]$/u.test(before) || /^\p{Lu}/u.test(seam.old || "") || cases.length < 2) return [asHeard];
  return [asHeard, { how: "small", text: cases[0], drop: false }];
}

// Whether the speech model itself heard the sentence go on.
const heardOn = (way) => /^\p{Ll}/u.test(way.text);
const lastWord = (text, lang) => text.trimEnd().replace(STOP, "").match(/[\p{L}'’]+$/u)?.[0].toLocaleLowerCase(lang);

// The words it takes the place of began small: so do these. No German noun does.
const smallPlace = (seam, lang) => !seam.stopped && lang !== "de" && /^\p{Ll}/u.test(seam.old || "");

// Without a model: another way only on plain evidence, and a capital that may be
// a name's stays.
export function byRule(list, seam, lang) {
  if (list.length < 2) return list[0];
  const heard = list[0], last = lastWord(seam.before, lang);
  const first = small(heard.text, lang).match(FIRST)[0];
  const less = heardOn(heard) || smallPlace(seam, lang) || has(BEFORE_THINGS, lang, last) || isSmall(first, lang)
    || (lang !== "de" && isWord(first, seam.around));
  if (!seam.stopped) return less ? list[1] : heard;
  if (!heardOn(heard) && !has(DANGLING, lang, last)) return heard;
  const plain = list.filter((w) => w.how === "none");
  return less ? plain[0] : plain.at(-1);
}

// What the model is asked: the text before, and each way as it would go on.
export function question(list, seam) {
  const whole = seam.before.trimEnd();
  const before = seam.stopped ? whole.replace(STOP, "") : whole;
  const cut = (text) => text.split(/\s+/).slice(0, WORDS).join(" ");
  return {
    before: before.slice(-BEFORE),
    options: list.map(({ how, text, drop }) => (how === "comma" ? "" : how === "heard" && seam.stopped && !drop ? ". " : " ") + cut(text)),
  };
}

export function byScores(list, scores, seam) {
  let best = 0;
  scores.forEach((score, i) => i && score > (best ? scores[best] : scores[0] + (seam.stopped ? MARGIN : 0)) && (best = i));
  return list[best];
}

export function createJoin(app) {
  // Whether the model has answered since dictation began, and how often in a row
  // it was too slow.
  let warm = false, slow = 0, jobs = 0;
  const on = () => app.prefs.get("join") !== "0";
  // Never a service on the internet: this is asked at every pause.
  const model = () => (app.assistant.model && app.assistant.model !== "cloud" ? app.assistant.model : "");

  async function ask(json) {
    const job = `join${++jobs}`;
    const answer = app.api("/api/assistant/join", { method: "POST", json: { ...json, model: model(), job } });
    let timer;
    const late = new Promise((done) => (timer = setTimeout(done, PATIENCE)));
    try {
      const reply = await Promise.race([answer, late]);
      if (reply) {
        slow = 0;
        return reply.scores;
      }
      slow++;
      answer.catch(() => {}); // cancelled
      app.api(`/api/assistant/jobs/${job}`, { method: "DELETE" }).catch(() => {});
      return null;
    } finally {
      clearTimeout(timer);
    }
  }

  return {
    // The model is loaded: from now on it is asked. `false`: not yet.
    ready(now) {
      warm = now;
      slow = 0;
    },
    get wanted() { return on() && Boolean(model()); },
    // `words` as they belong at the place where they go: {text, drop, stop}.
    // `drop`: the stop before them goes. `stop`: theirs is the speech model's own.
    async fit(words, passage, over) {
      const { raw = words, lang, docId } = passage;
      const stop = ownStop(raw, words, lang);
      const asHeard = { text: words, drop: false, stop };
      if (!on() || /^[\n\u2029]/.test(words)) return asHeard;
      const place = () => (app.docs.current?.id === docId ? app.editor.seam(over) : null);
      const seam = place();
      if (!seam) return asHeard;
      let text = words, ends = stop;
      // The sentence goes on behind them.
      if (stop && /^\s*(?:\p{Ll}|[,;:).!?…])/u.test(seam.after)) {
        text = words.trimEnd().replace(STOP, "");
        ends = false;
      }
      const names = app.docs.current.settings?.names || "";
      const list = ways(text, seam, lang, { names, around: seam.around });
      let way = byRule(list, seam, lang);
      if (list.length > 1 && !heardOn(list[0]) && !smallPlace(seam, lang) && warm && slow < 2 && model()) {
        try {
          const scores = await ask(question(list, seam));
          const now = place();
          // Typed on meanwhile: the answer is about another place.
          if (scores?.length === list.length && now?.before === seam.before && now.stopped === seam.stopped) way = byScores(list, scores, seam);
        } catch {
          slow++; // the stop stays, which needs no message
        }
      }
      return { text: way.text, drop: way.drop, stop: ends };
    },
  };
}
