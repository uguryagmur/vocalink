//! Spoken commands ("begin quote", "new paragraph") turned into punctuation.
//! The words of the story are never written by a model: rules do the editing,
//! and a small model is only asked whether a doubtful phrase was meant.
//!
//! A phrase is applied by the rules alone when it can hardly be anything else
//! ("open parenthesis", "question mark"). It is doubtful when it is also an
//! ordinary word ("period", "comma", "dash") or the words around it suggest
//! prose ("a new line of work"). Without a model, the doubtful phrase counts as
//! a command unless the words around it look like prose.

/// A phrase that could be a command or part of the story.
pub struct Doubt<'a> {
    pub lang: &'a str,
    pub before: &'a str,
    pub phrase: &'a str,
    pub after: &'a str,
    /// What the phrase would turn into, for example "comma".
    pub meaning: &'static str,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Text to insert: '\n' is a line break, '\u{2029}' a paragraph break.
    Text(String),
    /// "Scratch that": take back the passage inserted last.
    Undo,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// `begin`: "begin quote" and friends; otherwise a bare "quote".
    Open {
        single: bool,
        begin: bool,
    },
    Close {
        single: bool,
    },
    OpenBracket(char),
    CloseBracket(char),
    Mark(char),
    Dash,
    Hyphen,
    Break(char),
}

impl Kind {
    fn meaning(self) -> &'static str {
        match self {
            Kind::Open { single: false, .. } => "open quote",
            Kind::Open { .. } => "open single quote",
            Kind::Close { single: false } => "close quote",
            Kind::Close { .. } => "close single quote",
            Kind::OpenBracket('(') => "open parenthesis",
            Kind::OpenBracket(_) => "open bracket",
            Kind::CloseBracket(')') => "close parenthesis",
            Kind::CloseBracket(_) => "close bracket",
            Kind::Mark(',') => "comma",
            Kind::Mark('.') => "period",
            Kind::Mark('?') => "question mark",
            Kind::Mark('!') => "exclamation mark",
            Kind::Mark(':') => "colon",
            Kind::Mark(';') => "semicolon",
            Kind::Mark(_) => "ellipsis",
            Kind::Dash => "dash",
            Kind::Hyphen => "hyphen",
            Kind::Break('\n') => "new line",
            Kind::Break(_) => "new paragraph",
        }
    }
}

const OPEN: Kind = Kind::Open {
    single: false,
    begin: true,
};
const CLOSE: Kind = Kind::Close { single: false };
const OPEN_SINGLE: Kind = Kind::Open {
    single: true,
    begin: true,
};
const CLOSE_SINGLE: Kind = Kind::Close { single: true };
const PARA: Kind = Kind::Break('\u{2029}');

/// (spoken words, what they mean, whether they are also ordinary words)
type Command = (&'static str, Kind, bool);

const EN: &[Command] = &[
    ("begin quote", OPEN, false),
    ("begin quotes", OPEN, false),
    ("begin quotation", OPEN, false),
    ("open quote", OPEN, false),
    ("open quotes", OPEN, false),
    ("start quote", OPEN, false),
    ("end quote", CLOSE, false),
    ("end quotes", CLOSE, false),
    ("end quotation", CLOSE, false),
    ("close quote", CLOSE, false),
    ("close quotes", CLOSE, false),
    ("unquote", CLOSE, false),
    ("begin single quote", OPEN_SINGLE, false),
    ("open single quote", OPEN_SINGLE, false),
    ("start single quote", OPEN_SINGLE, false),
    ("end single quote", CLOSE_SINGLE, false),
    ("close single quote", CLOSE_SINGLE, false),
    ("open parenthesis", Kind::OpenBracket('('), false),
    ("open parentheses", Kind::OpenBracket('('), false),
    ("close parenthesis", Kind::CloseBracket(')'), false),
    ("close parentheses", Kind::CloseBracket(')'), false),
    ("open bracket", Kind::OpenBracket('['), false),
    ("close bracket", Kind::CloseBracket(']'), false),
    ("comma", Kind::Mark(','), true),
    ("period", Kind::Mark('.'), true),
    ("full stop", Kind::Mark('.'), true),
    ("question mark", Kind::Mark('?'), false),
    ("exclamation mark", Kind::Mark('!'), false),
    ("exclamation point", Kind::Mark('!'), false),
    ("colon", Kind::Mark(':'), true),
    ("semicolon", Kind::Mark(';'), false),
    ("semi colon", Kind::Mark(';'), false),
    ("dot dot dot", Kind::Mark('…'), false),
    ("ellipsis", Kind::Mark('…'), true),
    ("dash", Kind::Dash, true),
    ("hyphen", Kind::Hyphen, true),
    ("new line", Kind::Break('\n'), false),
    ("newline", Kind::Break('\n'), false),
    ("new paragraph", PARA, false),
];

const TR: &[Command] = &[
    ("tırnak aç", OPEN, false),
    ("tırnağı aç", OPEN, false),
    ("tırnak kapat", CLOSE, false),
    ("tırnağı kapat", CLOSE, false),
    ("tek tırnak aç", OPEN_SINGLE, false),
    ("tek tırnak kapat", CLOSE_SINGLE, false),
    ("parantez aç", Kind::OpenBracket('('), false),
    ("parantez kapat", Kind::CloseBracket(')'), false),
    ("köşeli parantez aç", Kind::OpenBracket('['), false),
    ("köşeli parantez kapat", Kind::CloseBracket(']'), false),
    ("virgül", Kind::Mark(','), true),
    ("nokta", Kind::Mark('.'), true),
    ("soru işareti", Kind::Mark('?'), false),
    ("ünlem işareti", Kind::Mark('!'), false),
    ("iki nokta", Kind::Mark(':'), true),
    ("2 nokta", Kind::Mark(':'), true),
    ("iki nokta üst üste", Kind::Mark(':'), false),
    ("noktalı virgül", Kind::Mark(';'), false),
    ("üç nokta", Kind::Mark('…'), true),
    ("3 nokta", Kind::Mark('…'), true),
    ("kısa çizgi", Kind::Hyphen, true),
    ("uzun çizgi", Kind::Dash, true),
    ("yeni satır", Kind::Break('\n'), false),
    ("yeni paragraf", PARA, false),
];

/// What speech models write for "end quote". Only heard as such while a
/// quotation is open.
const MISHEARD: &[(&str, Kind)] = &[
    ("and quote", CLOSE),
    ("end code", CLOSE),
    ("in quote", CLOSE),
    ("and single quote", CLOSE_SINGLE),
    ("in single quote", CLOSE_SINGLE),
];

const UNDO_EN: &[&str] = &["scratch that", "cratch that", "delete that"];
const UNDO_TR: &[&str] = &["bunu sil", "onu sil"];

/// A word before a command phrase that makes it look like prose.
const DETERMINERS_EN: &[&str] = &[
    "a", "an", "the", "this", "that", "these", "those", "his", "her", "my", "your", "their", "our",
    "its", "one", "every", "each", "another", "some", "any", "no", "first", "last", "same",
];
const DETERMINERS_TR: &[&str] = &[
    "bir", "bu", "şu", "o", "her", "son", "aynı", "tek", "hiç", "ilk",
];
/// Before "begin quote", these make "begin" a verb of the story.
const BEFORE_VERB: &[&str] = &[
    "to", "i", "we", "they", "you", "will", "would", "can", "could", "should", "must",
];
/// Words that lose a capital the speech model gave them when a spoken comma
/// turns out to precede them. Names are never in this list.
const SMALL_EN: &[&str] = &[
    "a", "an", "and", "as", "at", "but", "for", "he", "her", "his", "if", "in", "it", "my", "no",
    "not", "of", "on", "or", "our", "she", "so", "that", "the", "their", "then", "there", "they",
    "this", "to", "was", "we", "when", "which", "while", "who", "with", "you",
];
const SMALL_TR: &[&str] = &[
    "ve", "ama", "fakat", "çünkü", "bu", "şu", "o", "bir", "de", "da", "sonra", "ki",
];

const PUNCT: &[char] = &[',', '.', ';', ':', '!', '?', '…'];
const DOUBLE_QUOTES: &[char] = &['"', '“', '”', '„', '«', '»'];

struct Token<'a> {
    lead: &'a str,
    core: &'a str,
    trail: &'a str,
    /// The core in lower case.
    key: String,
    /// Byte range of the core in the text.
    start: usize,
    end: usize,
    /// Cut out of a word written with hyphens, such as "well-hyphen-known".
    hyphenated: bool,
}

fn lower(word: &str, tr: bool) -> String {
    word.chars()
        .flat_map(|c| match c {
            'I' if tr => 'ı'.to_lowercase(),
            'İ' => 'i'.to_lowercase(),
            c => c.to_lowercase(),
        })
        .collect()
}

fn capitalise(word: &str, tr: bool) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = match first {
        'i' if tr => "İ".to_string(),
        c => c.to_uppercase().collect(),
    };
    out.extend(chars);
    out
}

fn tokens(text: &str, tr: bool) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    for chunk in text.split_whitespace() {
        let at = chunk.as_ptr() as usize - text.as_ptr() as usize;
        // "well-hyphen-known" and "semi-colon" are spoken commands too.
        let parts: Vec<&str> = chunk.split('-').collect();
        let spoken_hyphens = parts.len() > 1
            && parts.iter().any(|p| {
                let p = lower(p.trim_matches(|c: char| !c.is_alphanumeric()), tr);
                matches!(p.as_str(), "hyphen" | "dash" | "semi" | "new" | "full")
            });
        let mut offset = at;
        for part in if spoken_hyphens { parts } else { vec![chunk] } {
            let from = part.find(char::is_alphanumeric).unwrap_or(part.len());
            let to = part
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_alphanumeric())
                .map_or(from, |(i, c)| i + c.len_utf8());
            if !part.is_empty() {
                out.push(Token {
                    lead: &part[..from],
                    core: &part[from..to],
                    trail: &part[to..],
                    key: lower(&part[from..to], tr),
                    start: offset + from,
                    end: offset + to,
                    hyphenated: spoken_hyphens,
                });
            }
            offset += part.len() + 1;
        }
    }
    out
}

/// Whether the words of `phrase` start at `tokens[i]`; returns how many.
fn matches_at(tokens: &[Token], i: usize, phrase: &str) -> Option<usize> {
    let mut n = 0;
    for word in phrase.split(' ') {
        let t = tokens.get(i + n)?;
        if t.key != word {
            return None;
        }
        if n > 0 {
            let before = &tokens[i + n - 1];
            // Speech models may put commas inside a command, and periods
            // between "Dot. Dot. Dot."
            let gap_ok = before.trail.is_empty()
                || before.trail == ","
                || (before.trail == "." && word == "dot");
            if !gap_ok || !t.lead.is_empty() {
                return None;
            }
        }
        n += 1;
    }
    Some(n)
}

struct Found {
    at: usize,
    len: usize,
    kind: Kind,
    ordinary: bool,
    misheard: bool,
}

fn find(tokens: &[Token], tr: bool, quote_open: bool) -> Vec<Found> {
    let table = if tr { TR } else { EN };
    let mut found: Vec<Found> = Vec::new();
    let mut open = [quote_open, false];
    let mut i = 0;
    while i < tokens.len() {
        let longest = table
            .iter()
            .filter_map(|&(p, kind, ordinary)| {
                matches_at(tokens, i, p).map(|len| (len, kind, ordinary, false))
            })
            .chain(MISHEARD.iter().filter(|_| !tr).filter_map(|&(p, kind)| {
                let single = kind == CLOSE_SINGLE;
                matches_at(tokens, i, p)
                    .filter(|_| open[usize::from(single)])
                    .map(|len| (len, kind, false, true))
            }))
            .max_by_key(|m| m.0)
            // A bare "quote" or "single quote" opens one.
            .or_else(|| {
                [("single quote", true), ("quote", false)]
                    .into_iter()
                    .filter(|_| !tr)
                    .find_map(|(p, single)| {
                        let kind = Kind::Open {
                            single,
                            begin: false,
                        };
                        matches_at(tokens, i, p).map(|len| (len, kind, true, false))
                    })
            });
        let Some((len, kind, ordinary, misheard)) = longest else {
            i += 1;
            continue;
        };
        match kind {
            Kind::Open { single, .. } => open[usize::from(single)] = true,
            Kind::Close { single } => open[usize::from(single)] = false,
            _ => {}
        }
        found.push(Found {
            at: i,
            len,
            kind,
            ordinary,
            misheard,
        });
        i += len;
    }
    found
}

/// Whether to apply the command at `found[n]` when no model can tell, and
/// whether there is anything to ask a model at all.
fn verdict(
    tokens: &[Token],
    found: &[Found],
    applied: &[bool],
    n: usize,
    tr: bool,
) -> (bool, bool) {
    let f = &found[n];
    let (first, next) = (f.at, f.at + f.len);
    // "well-hyphen-known": the speech model already heard a compound.
    let compound = f.kind == Kind::Hyphen && tokens[first].hyphenated;
    if compound || f.len == tokens.len() && !(f.ordinary && matches!(f.kind, Kind::Open { .. })) {
        return (true, false);
    }
    // The word before, unless it belongs to a command or a pause parts them.
    let previous = |back: usize| {
        let j = first.checked_sub(back)?;
        let parted = tokens[j..first].iter().any(|t| !t.trail.is_empty());
        let command = found[..n]
            .iter()
            .zip(applied)
            .any(|(c, &yes)| yes && (c.at..c.at + c.len).contains(&j));
        (!parted && !command).then(|| tokens[j].key.as_str())
    };
    let determiners = if tr { DETERMINERS_TR } else { DETERMINERS_EN };
    let determined = |back| previous(back).is_some_and(|w| determiners.contains(&w));
    let followed_by_of =
        !tr && tokens[next - 1].trail.is_empty() && tokens.get(next).is_some_and(|t| t.key == "of");
    let mut prose = determined(1) || followed_by_of;
    match f.kind {
        // "the Victorian period", "a long pause and a period".
        Kind::Mark('.') => prose |= !tr && determined(2),
        Kind::Open { begin: true, .. } => {
            prose |= previous(1).is_some_and(|w| !tr && BEFORE_VERB.contains(&w));
        }
        _ => {}
    }
    if let Kind::Open {
        begin: false,
        single,
    } = f.kind
    {
        // "quote ... unquote" belongs together; a lone "quote" is mostly a noun.
        let closed = found[n + 1..]
            .iter()
            .any(|c| c.kind == Kind::Close { single } && c.at > next);
        return (closed && !prose, !closed || prose);
    }
    // The second half of "a quote unquote expert" goes the way of the first.
    let lone_quote = n.checked_sub(1).is_some_and(|m| {
        let q = &found[m];
        matches!(q.kind, Kind::Open { begin: false, .. }) && q.at + q.len == first && !applied[m]
    });
    if lone_quote && f.kind == CLOSE {
        return (false, false);
    }
    if f.misheard {
        let at_end = next == tokens.len() || !tokens[next - 1].trail.is_empty();
        return (at_end, !at_end);
    }
    // "yeni satır eklemeye": a break in the middle of running words. Without a
    // model it counts only if the speech model started a new sentence after it.
    // "new paragraph" is hardly ever part of a story, so without a model it
    // counts anyway; a model may still refuse it.
    let running = matches!(f.kind, Kind::Break(_))
        && previous(1).is_some()
        && tokens[next - 1].trail.is_empty()
        && tokens
            .get(next)
            .is_some_and(|t| t.core.starts_with(char::is_lowercase));
    // An ordinary word is not asked about when it looks said as a command: the
    // passage or a pause ends there, or a sure command follows. Models often
    // said "no" to such a "period" in real speech model output.
    let set_off = next == tokens.len()
        || !tokens[next - 1].trail.is_empty()
        || found
            .get(n + 1)
            .is_some_and(|c| c.at == next && !c.ordinary);
    (
        !prose && (!running || f.kind == PARA),
        prose || running || f.ordinary && !set_off,
    )
}

struct Writer {
    out: String,
    /// Punctuation the speech model put after the last word; the next command
    /// decides whether it stays.
    pending: String,
    glue: bool,
    /// What to do with the first letter of the next word.
    capital: Option<bool>,
    /// For each open quotation, whether it began a sentence of its own.
    quotes: Vec<bool>,
}

impl Writer {
    fn flush(&mut self) {
        self.out.push_str(&self.pending);
        self.pending.clear();
    }

    /// Flushes the pending punctuation without the marks in `drop`.
    fn flush_without(&mut self, drop: &[char]) {
        self.pending.retain(|c| !drop.contains(&c));
        self.flush();
    }

    fn space(&mut self) {
        let joined = self.glue
            || self.out.is_empty()
            || self
                .out
                .ends_with(['\n', '\u{2029}', '(', '[', '“', '‘', '—', '-']);
        if !joined {
            self.out.push(' ');
        }
        self.glue = false;
    }

    fn word(&mut self, t: &Token, lead: &str, trail: &str, tr: bool) {
        self.flush();
        if !t.core.is_empty() || !lead.is_empty() {
            // Closing punctuation standing alone stays with the word before it.
            let closing = t.core.is_empty() && lead.starts_with(PUNCT);
            if !closing {
                self.space();
            }
        }
        self.out.push_str(lead);
        let small = if tr { SMALL_TR } else { SMALL_EN };
        match self.capital {
            Some(true) => self.out.push_str(&capitalise(t.core, tr)),
            Some(false) if small.contains(&t.key.as_str()) => self.out.push_str(&t.key),
            _ => self.out.push_str(t.core),
        }
        if !t.core.is_empty() {
            self.capital = None;
        }
        self.pending.push_str(trail);
    }

    /// `trail` is what the speech model wrote after the command; `more` says
    /// whether words follow it.
    fn command(&mut self, kind: Kind, trail: &str, more: bool) {
        match kind {
            Kind::Open { single, begin } => {
                if begin {
                    self.flush();
                } else {
                    self.flush_without(&[',']);
                }
                let fresh = self.out.is_empty()
                    || begin
                        && self
                            .out
                            .ends_with([',', ':', '.', '?', '!', '\n', '\u{2029}']);
                self.space();
                self.out.push(if single { '‘' } else { '“' });
                self.glue = true;
                if fresh {
                    self.capital = Some(true);
                }
                self.quotes.push(fresh);
            }
            Kind::Close { single } => {
                // A quotation opened in an earlier passage counts as speech.
                let speech = self.quotes.pop().unwrap_or(true);
                let comma = self.pending.contains(',') || trail.contains(',');
                self.pending.retain(|c| c != ',' && c != ';');
                let ended = self.pending.ends_with(['.', '?', '!', '…'])
                    || self.out.ends_with([',', '.', '?', '!', '…', ':', ';']);
                self.flush();
                let end = trail.chars().find(|c| ['.', '?', '!', '…'].contains(c));
                if !ended && speech {
                    if let Some(end) = end.filter(|_| !self.out.is_empty()) {
                        self.out.push(end);
                    } else if comma && more {
                        self.out.push(',');
                    }
                }
                self.out.push(if single { '’' } else { '”' });
                if !ended && !speech {
                    self.pending.extend(end);
                }
                self.glue = false;
                self.capital = None;
            }
            Kind::OpenBracket(c) => {
                self.flush();
                self.space();
                self.out.push(c);
                self.glue = true;
            }
            Kind::CloseBracket(c) => {
                self.flush_without(&[',', '.', ';']);
                self.out.push(c);
                self.pending
                    .extend(trail.chars().filter(|c| PUNCT.contains(c)));
                self.glue = false;
            }
            Kind::Mark(c) => {
                self.flush_without(PUNCT);
                self.out.push(c);
                self.glue = false;
                self.capital = match c {
                    '.' | '?' | '!' => Some(true),
                    '…' => None,
                    _ => Some(false),
                };
            }
            Kind::Dash => {
                self.flush_without(&[',', '.', ';']);
                self.out.push('—');
                self.glue = true;
                self.capital = Some(false);
            }
            Kind::Hyphen => {
                self.flush_without(PUNCT);
                self.out.push('-');
                self.glue = true;
            }
            Kind::Break(c) => {
                self.flush_without(&[',', ';']);
                self.out.push(c);
                self.glue = true;
                self.capital = Some(true);
            }
        }
    }
}

/// Turns the straight double quotes a speech model wrote into curly ones.
fn curl(text: String) -> String {
    let mut before = ' ';
    text.chars()
        .map(|c| {
            let out = match c {
                '"' if before.is_whitespace() || "([—-‘".contains(before) => '“',
                '"' => '”',
                c => c,
            };
            before = c;
            out
        })
        .collect()
}

/// `quote_open` says whether a quotation is still open before this passage.
/// `judge` answers whether a doubtful phrase was meant as a command, or `None`
/// when no model can tell.
pub fn apply(
    text: &str,
    lang: &str,
    quote_open: bool,
    judge: &mut dyn FnMut(&Doubt<'_>) -> Option<bool>,
) -> Outcome {
    let tr = lang == "tr";
    let tokens = tokens(text, tr);
    let said: Vec<&str> = tokens.iter().map(|t| t.key.as_str()).collect();
    let undo = if tr { UNDO_TR } else { UNDO_EN };
    if undo.contains(&said.join(" ").as_str()) {
        return Outcome::Undo;
    }

    let found = find(&tokens, tr, quote_open);
    let mut applied = Vec::with_capacity(found.len());
    for (n, f) in found.iter().enumerate() {
        let (default, doubtful) = verdict(&tokens, &found, &applied, n, tr);
        let yes = if doubtful {
            let (start, end) = (tokens[f.at].start, tokens[f.at + f.len - 1].end);
            judge(&Doubt {
                lang,
                before: text[..start].trim_end(),
                phrase: &text[start..end],
                after: text[end..].trim_start(),
                meaning: f.kind.meaning(),
            })
            .unwrap_or(default)
        } else {
            default
        };
        applied.push(yes);
    }

    let mut w = Writer {
        out: String::new(),
        pending: String::new(),
        glue: false,
        capital: None,
        quotes: Vec::new(),
    };
    let mut commands = found
        .iter()
        .zip(&applied)
        .filter_map(|(f, &yes)| yes.then_some(f))
        .peekable();
    let mut i = 0;
    // Set after a quote command: the speech model's own quote marks around it
    // would double ours.
    let mut after_quote = false;
    while i < tokens.len() {
        if let Some(f) = commands.next_if(|f| f.at == i) {
            let (first, last) = (&tokens[i], &tokens[i + f.len - 1]);
            let quote = matches!(f.kind, Kind::Open { .. } | Kind::Close { .. });
            let mut trail = last.trail.to_string();
            if quote {
                w.pending.retain(|c| !DOUBLE_QUOTES.contains(&c));
                trail.retain(|c| !DOUBLE_QUOTES.contains(&c));
            }
            let lead = first.lead.trim_matches(DOUBLE_QUOTES);
            if !lead.is_empty() {
                w.flush();
                w.space();
                w.out.push_str(lead);
                w.glue = true;
            }
            i += f.len;
            w.command(f.kind, &trail, i < tokens.len());
            after_quote = quote;
            continue;
        }
        let t = &tokens[i];
        let (mut lead, mut trail) = (t.lead.to_string(), t.trail);
        if after_quote {
            lead.retain(|c| !DOUBLE_QUOTES.contains(&c));
        }
        let trimmed;
        if commands.peek().is_some_and(|f| {
            f.at == i + 1 && matches!(f.kind, Kind::Open { .. } | Kind::Close { .. })
        }) {
            trimmed = trail.replace(DOUBLE_QUOTES, "");
            trail = &trimmed;
        }
        w.word(t, &lead, trail, tr);
        after_quote = false;
        i += 1;
    }
    w.flush();
    Outcome::Text(curl(w.out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, lang: &str, open: bool) -> String {
        match apply(text, lang, open, &mut |_| None) {
            Outcome::Text(t) => t,
            Outcome::Undo => "<undo>".into(),
        }
    }

    #[track_caller]
    fn check(lang: &str, open: bool, cases: &[(&str, &str)]) {
        for (said, want) in cases {
            assert_eq!(run(said, lang, open), *want, "said: {said}");
        }
    }

    #[test]
    fn the_owners_example() {
        check(
            "en",
            false,
            &[
                (
                    "begin quote it was a nightmare end quote",
                    "“It was a nightmare”",
                ),
                (
                    "Begin quote it was a nightmare end quote.",
                    "“It was a nightmare.”",
                ),
                (
                    "Begin quote. It was a nightmare. End quote.",
                    "“It was a nightmare.”",
                ),
                (
                    "Begin quote, it was a nightmare, end quote.",
                    "“It was a nightmare.”",
                ),
                (
                    "Begin quote, It was a nightmare, end quote.",
                    "“It was a nightmare.”",
                ),
                (
                    "Begin quote, it was a nightmare end quote.",
                    "“It was a nightmare.”",
                ),
            ],
        );
    }

    // The inputs below are what speech models really wrote for synthetic voices
    // (experiments/commands/speech_outputs.tsv).
    #[test]
    fn quotes() {
        check(
            "en",
            false,
            &[
                (
                    "She said, begin quote, I never want to see you again, end quote.",
                    "She said, “I never want to see you again.”",
                ),
                (
                    "She said, \"Begin quote. I never want to see you again.\" End quote.",
                    "She said, “I never want to see you again.”",
                ),
                (
                    "Open quote, we are leaving at dawn, close quote, he whispered.",
                    "“We are leaving at dawn,” he whispered.",
                ),
                (
                    "Open quote. We are leaving at dawn. Close quote. He whispered.",
                    "“We are leaving at dawn.” He whispered.",
                ),
                (
                    "He called it, quote, a minor setback, unquote, and left.",
                    "He called it “a minor setback” and left.",
                ),
                (
                    "He called it quote a minor setback unquote and left.",
                    "He called it “a minor setback” and left.",
                ),
                (
                    "He called it \"a minor setback\" and left.",
                    "He called it “a minor setback” and left.",
                ),
                ("Single quote home end single quote", "‘Home’"),
                ("Start quote, nobody came, end quote.", "“Nobody came.”"),
                ("Begin quote.", "“"),
                ("End quote.", "”"),
                ("Unquote.", "”"),
                ("Close quote", "”"),
            ],
        );
    }

    #[test]
    fn quotes_split_across_passages() {
        check(
            "en",
            true,
            &[
                (
                    "It was the worst night of my life. End quote.",
                    "It was the worst night of my life.”",
                ),
                (
                    "It was the worst night of my life, end quote.",
                    "It was the worst night of my life.”",
                ),
                (
                    "It was the worst night of my life and quote.",
                    "It was the worst night of my life.”",
                ),
                ("nobody came end code", "nobody came”"),
                ("Start of it in quote", "Start of it”"),
                ("end quote, he said.", ",” he said."),
                ("home and single quote", "home and single quote"),
            ],
        );
        // Without an open quotation a mishearing is just words.
        check("en", false, &[("Read it and quote", "Read it and quote")]);
    }

    #[test]
    fn marks() {
        check(
            "en",
            false,
            &[
                (
                    "When the rain stopped, comma, we went outside, period.",
                    "When the rain stopped, we went outside.",
                ),
                (
                    "Where are you going? Question mark.",
                    "Where are you going?",
                ),
                ("Where are you going question mark?", "Where are you going?"),
                (
                    "Get out of my house! Exclamation mark!",
                    "Get out of my house!",
                ),
                ("Stop exclamation point.", "Stop!"),
                (
                    "There was only one thing left colon the letter. Period.",
                    "There was only one thing left: the letter.",
                ),
                (
                    "He waited semicolon. She did not come period",
                    "He waited; she did not come.",
                ),
                (
                    "I wanted to tell him Dash, but I could not period.",
                    "I wanted to tell him—but I could not.",
                ),
                ("A well-hyphen-known painter.", "A well-known painter."),
                ("A well hyphen known painter.", "A well-known painter."),
                ("Well hyphen known.", "Well-known."),
                (
                    "I thought you loved me dot dot dot",
                    "I thought you loved me…",
                ),
                (
                    "I thought you loved me. Dot. Dot. Dot.",
                    "I thought you loved me…",
                ),
                (
                    "I thought you loved me ellipsis.",
                    "I thought you loved me…",
                ),
                (
                    "open parenthesis. She was lying. Close parenthesis.",
                    "(She was lying).",
                ),
                ("Open bracket sic close bracket", "[sic]"),
                (
                    "The house was empty. Period. New line. He sat down. Period.",
                    "The house was empty.\nHe sat down.",
                ),
                (
                    "The end of summer period new paragraph autumn came early period.",
                    "The end of summer.\u{2029}Autumn came early.",
                ),
                ("New paragraph.", "\u{2029}"),
                ("New Line!", "\n"),
                ("comma", ","),
                ("Period.", "."),
                ("Full stop.", "."),
                ("Question mark.", "?"),
                ("comma and then", ", and then"),
            ],
        );
    }

    #[test]
    fn prose_stays_prose_without_a_model() {
        for said in [
            "I grew up in the Victorian period.",
            "He gave me a quote for the roof.",
            "She started a new line of work.",
            "The car came to a full stop.",
            "You missed a comma in the letter.",
            "He made a dash for the door.",
            "Her colon was inflamed.",
            "We begin quote work on Monday.",
            "I will not delete that photograph.",
            "For a period of time.",
            "Scratch that itch for me.",
            "He called it a quote unquote expert.",
            "They hired new line managers.",
        ] {
            assert_eq!(run(said, "en", false), said);
        }
        for said in [
            "Bu konuda son nokta henüz konmadı.",
            "Lütfen bunu silme.",
            "Şirket yeni satır eklemeye karar verdi.",
            "Noktayı koydu.",
        ] {
            assert_eq!(run(said, "tr", false), said);
        }
    }

    #[test]
    fn a_new_paragraph_needs_no_pause() {
        check(
            "en",
            false,
            &[
                (
                    "the night was long new paragraph the morning came",
                    "the night was long\u{2029}The morning came",
                ),
                ("Start a new paragraph here.", "Start a new paragraph here."),
            ],
        );
    }

    #[test]
    fn undo_only_as_the_whole_passage() {
        for said in [
            "scratch that",
            "Scratch that.",
            "Cratch that!",
            "Delete that",
        ] {
            assert_eq!(run(said, "en", false), "<undo>");
        }
        assert_eq!(run("Bunu sil.", "tr", false), "<undo>");
        assert_eq!(
            run("Please delete that.", "en", false),
            "Please delete that."
        );
    }

    #[test]
    fn turkish() {
        check(
            "tr",
            false,
            &[
                ("tırnak aç bu bir kabustu tırnak kapat", "“Bu bir kabustu”"),
                (
                    "Tırnak aç bu bir kabustu, tırnak kapat.",
                    "“Bu bir kabustu.”",
                ),
                (
                    "Yağmur durunca virgül dışarı çıktık nokta",
                    "Yağmur durunca, dışarı çıktık.",
                ),
                ("Nereye gidiyorsun? Soru işareti.", "Nereye gidiyorsun?"),
                ("Evimden çık ünlem işareti", "Evimden çık!"),
                (
                    "Geriye tek bir şey kalmıştı iki nokta mektup nokta.",
                    "Geriye tek bir şey kalmıştı: mektup.",
                ),
                (
                    "Bekledi noktalı virgül o gelmedi nokta",
                    "Bekledi; o gelmedi.",
                ),
                (
                    "Beni sevdiğini sanmıştım. 3 nokta.",
                    "Beni sevdiğini sanmıştım…",
                ),
                (
                    "parantez aç yalan söylüyordu parantez kapat",
                    "(yalan söylüyordu)",
                ),
                (
                    "Ev boştu nokta yeni satır oturdu nokta.",
                    "Ev boştu.\nOturdu.",
                ),
                (
                    "Yaz bitti nokta yeni paragraf ilkbahar nokta",
                    "Yaz bitti.\u{2029}İlkbahar.",
                ),
                ("Virgül.", ","),
                ("Nokta.", "."),
                ("Yeni Paragraf", "\u{2029}"),
            ],
        );
    }

    #[test]
    fn the_model_is_asked_about_doubts_only() {
        let asked = |text: &str| {
            let mut seen = Vec::new();
            apply(text, "en", false, &mut |d| {
                seen.push(format!(
                    "{}|{}|{}|{}",
                    d.before, d.phrase, d.after, d.meaning
                ));
                None
            });
            seen
        };
        assert!(asked("begin quote it was a nightmare end quote").is_empty());
        assert!(asked("Where are you question mark").is_empty());
        assert_eq!(
            asked("In the Victorian period, we"),
            ["In the Victorian|period|, we|period"]
        );
        assert_eq!(
            asked("He gave me a quote."),
            ["He gave me a|quote|.|open quote"]
        );
    }

    #[test]
    fn the_model_cannot_undo_a_command_that_is_set_off() {
        for (said, want) in [
            ("He sat down. Period.", "He sat down."),
            ("we went outside period", "we went outside."),
            (
                "summer period new paragraph autumn",
                "summer.\u{2029}Autumn",
            ),
            ("A well-hyphen-known painter.", "A well-known painter."),
        ] {
            let got = apply(said, "en", false, &mut |_| Some(false));
            assert_eq!(got, Outcome::Text(want.into()), "said: {said}");
        }
    }

    #[test]
    fn the_models_answer_wins() {
        let yes = apply("the letter period", "en", false, &mut |_| Some(true));
        assert_eq!(yes, Outcome::Text("the letter.".into()));
        let no = apply("we went comma out", "en", false, &mut |_| Some(false));
        assert_eq!(no, Outcome::Text("we went comma out".into()));
    }

    /// No word that is not part of a command is ever lost, changed or moved,
    /// whatever surrounds it and whatever the model answers.
    #[test]
    fn the_authors_words_survive() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        // None of these words is part of any command.
        let en = [
            "Anna",
            "nightmare",
            "was",
            "the",
            "A",
            "of",
            "to",
            "we",
            "I",
            "don't",
            "well-known",
            "1984",
            "scratch",
            "that",
        ];
        let tr = ["Ayşe", "kabus", "bir", "Işık", "İzmir", "o", "son", "bunu"];
        let marks = ["", "", "", ",", ".", "?", "!", "\"", "…"];
        for round in 0..20_000 {
            let lang = if round % 2 == 0 { "en" } else { "tr" };
            let is_tr = lang == "tr";
            let (table, words): (_, &[&str]) = if is_tr { (TR, &tr) } else { (EN, &en) };
            let vocabulary: Vec<&str> = table
                .iter()
                .flat_map(|c| c.0.split(' '))
                .chain(["quote"])
                .collect();
            let (mut said, mut kept) = (Vec::new(), Vec::new());
            for _ in 0..next(9) {
                if next(3) == 0 {
                    let command = table[next(table.len())].0;
                    said.push(format!("{command}{}", marks[next(marks.len())]));
                } else {
                    let word = words[next(words.len())];
                    let quote = if next(12) == 0 { "\"" } else { "" };
                    said.push(format!("{quote}{word}{}", marks[next(marks.len())]));
                    kept.push(lower(word, is_tr));
                }
            }
            let said = said.join(" ");
            let answers = next(3);
            let out = apply(&said, lang, next(2) == 0, &mut |_| match answers {
                0 => None,
                1 => Some(true),
                _ => Some(next(2) == 0),
            });
            let Outcome::Text(out) = out else {
                assert!(kept.len() <= 2, "undo swallowed words: {said}");
                continue;
            };
            // A spoken hyphen or dash joins two words into one, so both sides
            // are compared in the parts between hyphens.
            let parts = |text: &str| -> Vec<String> {
                text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
                    .map(|w| lower(w.trim_matches('\''), is_tr))
                    .filter(|w| !w.is_empty() && !vocabulary.contains(&w.as_str()))
                    .collect()
            };
            let (survived, expected) = (parts(&out), parts(&kept.join(" ")));
            assert_eq!(survived, expected, "said: {said}\nout: {out}");
        }
    }

    #[test]
    fn text_without_commands_is_untouched() {
        for said in [
            "It's 3.5 miles — maybe more...",
            "“Already curled,” she said.",
            "Wait . Really ?",
            "",
        ] {
            let got = run(said, "en", false);
            let squeeze = |s: &str| s.replace(' ', "");
            assert_eq!(squeeze(&got), squeeze(said));
        }
    }
}
