//! Made-up documents with tables and the edits people make in them: how often
//! do words end up in another cell than the one they were written in?
//!
//! The page does not show cells, but the simulation makes the edits itself, so
//! it knows for each paragraph where it belongs. The file uses nothing of the
//! matching, so that it can be put beside an older version to compare.

use super::*;

/// The same numbers for the same seed.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 33) as usize % n.max(1)
    }

    /// True `n` times out of 100.
    fn of_100(&mut self, n: usize) -> bool {
        self.below(100) < n
    }

    fn word(&mut self) -> &'static str {
        const WORDS: [&str; 24] = [
            "Name", "price", "total", "Ann", "Smith", "delivery", "within", "days", "the", "buyer",
            "pays", "apples", "pears", "yes", "no", "Berlin", "contract", "signed", "by", "both",
            "sides", "rent", "monthly", "deposit",
        ];
        WORDS[self.below(WORDS.len())]
    }

    fn words(&mut self, most: usize) -> String {
        let count = 1 + self.below(most);
        let words: Vec<_> = (0..count).map(|_| self.word()).collect();
        words.join(" ")
    }

    fn number(&mut self) -> String {
        const ROUND: [usize; 4] = [1, 5, 10, 100];
        ((1 + self.below(30)) * ROUND[self.below(4)]).to_string()
    }
}

fn paragraph(text: &str) -> String {
    match text {
        "" => "<w:p/>".into(),
        _ => format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"),
    }
}

/// `numbers`: a table of nothing else.
fn cell_text(dice: &mut Dice, numbers: bool, said: &mut Vec<String>) -> String {
    let text = match dice.below(100) {
        0..15 => String::new(),
        15..30 if !said.is_empty() => said[dice.below(said.len())].clone(),
        15..60 => dice.number(),
        _ if numbers => dice.number(),
        _ => dice.words(3),
    };
    said.push(text.clone());
    text
}

fn table(dice: &mut Dice, nested: bool) -> String {
    let (rows, columns) = (1 + dice.below(4), 1 + dice.below(4));
    let numbers = dice.of_100(25);
    let mut said = Vec::new();
    let mut xml = String::from("<w:tbl>");
    for _ in 0..rows {
        xml.push_str("<w:tr>");
        for _ in 0..columns {
            xml.push_str("<w:tc><w:tcPr><w:tcW w:w=\"*\"/>");
            // Merged with the cell above: there, but empty.
            if dice.of_100(4) {
                xml.push_str("<w:vMerge/></w:tcPr><w:p/></w:tc>");
                continue;
            }
            if dice.of_100(4) {
                xml.push_str("<w:gridSpan w:val=\"2\"/>");
            }
            xml.push_str("</w:tcPr>");
            let first = paragraph(&cell_text(dice, numbers, &mut said));
            match dice.below(100) {
                0..4 => {
                    let _ = write!(xml, "<w:sdt><w:sdtContent>{first}</w:sdtContent></w:sdt>");
                }
                4..7 if !nested => {
                    let _ = write!(xml, "{first}{}<w:p/>", table(dice, true));
                }
                7..20 => {
                    xml.push_str(&first);
                    xml.push_str(&paragraph(&cell_text(dice, numbers, &mut said)));
                }
                _ => xml.push_str(&first),
            }
            xml.push_str("</w:tc>");
        }
        xml.push_str("</w:tr>");
    }
    xml + "</w:tbl>"
}

fn lines(dice: &mut Dice, most: usize, body: &mut String, said: &mut Vec<String>) {
    for _ in 0..1 + dice.below(most) {
        let text = match dice.below(100) {
            0..30 => String::new(),
            30..45 if !said.is_empty() => said[dice.below(said.len())].clone(),
            _ => dice.words(12),
        };
        body.push_str(&paragraph(&text));
        said.push(text);
    }
}

/// `most` lines above, between and below the tables.
fn file(dice: &mut Dice, most: usize) -> Vec<u8> {
    let (mut body, mut said) = (String::new(), Vec::new());
    lines(dice, most, &mut body, &mut said);
    for _ in 0..1 + dice.below(2) {
        body.push_str(&table(dice, false));
        lines(dice, most, &mut body, &mut said);
    }
    // Each cell has its own width, to know it again.
    let mut numbered = String::new();
    for (n, piece) in body.split('*').enumerate() {
        if n > 0 {
            let _ = write!(numbered, "{n}");
        }
        numbered.push_str(piece);
    }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    write!(
        zip,
        r#"<w:document xmlns:w="{W}"><w:body>{numbered}</w:body></w:document>"#
    )
    .unwrap();
    zip.finish().unwrap().into_inner()
}

/// The text of each paragraph and the number of the cell it stands in.
fn standing(bytes: &[u8]) -> Vec<(String, Option<usize>)> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    let mut part = zip.by_name("word/document.xml").unwrap();
    part.read_to_string(&mut xml).unwrap();
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let number = |n: Node| {
        let width = child(child(n, "tcPr")?, "tcW")?;
        width.attribute((W, "w"))?.parse().ok()
    };
    let paragraphs = parsed.descendants().filter(|n| n.has_tag_name((W, "p")));
    paragraphs
        .map(|p| {
            let text = p.descendants().filter(|n| n.has_tag_name((W, "t")));
            let cell = p.ancestors().find_map(number);
            (text.filter_map(|t| t.text()).collect(), cell)
        })
        .collect()
}

/// A paragraph of the page. The row is only known for the edits.
#[derive(Clone)]
struct Line {
    text: String,
    cell: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Edit {
    /// Letters typed or removed in a cell, empty ones too.
    Type,
    Change,
    Empty,
    /// In the middle of a cell's text or behind it, with something typed.
    Enter,
    /// The same at the very end of a table: the page looks as if a line was
    /// added below.
    EnterLast,
    DeleteCellLine,
    DeleteLine,
    AddLine,
    DeleteEmpty,
    /// A row of cells emptied one by one, or selected together and deleted.
    ClearRow,
    TypeOutside,
    /// Up to 20 lines cut on one side of a table and pasted on the other.
    MoveAcross,
    /// All lines on both sides of a table written anew, more or fewer.
    WriteAround,
    /// Up to 30 lines pasted beside a table.
    PasteBeside,
}

use Edit::*;

/// The lines above and below the table that `page[i]` is in.
fn beside(page: &[Line], i: usize) -> (Range<usize>, Range<usize>) {
    let outside = |l: &&Line| l.cell.is_none();
    let first = i - page[..i].iter().rev().take_while(|l| !outside(l)).count();
    let last = i + page[i..].iter().take_while(|l| !outside(l)).count();
    let above = page[..first].iter().rev().take_while(outside).count();
    let below = page[last..].iter().take_while(outside).count();
    (first - above..first, last..last + below)
}

fn written(dice: &mut Dice, count: usize) -> Vec<Line> {
    let line = |_| Line {
        text: dice.words(12),
        cell: None,
    };
    (0..count).map(line).collect()
}

fn put(dice: &mut Dice, text: &mut String) {
    let typed = match dice.of_100(50) {
        true => dice.word().to_string(),
        false => dice.number(),
    };
    if text.is_empty() {
        *text = typed;
        return;
    }
    let at = dice.below(text.len() + 1);
    match dice.below(3) {
        0 => text.insert_str(at, &typed),
        1 => text.insert_str(at, &typed[..1]),
        _ => {
            let end = text.len().min(at + 1 + dice.below(3));
            text.replace_range(at..end, "");
        }
    }
    *text = text.trim().to_string();
}

fn edit(page: &mut Vec<Line>, kind: Edit, dice: &mut Dice) {
    let last_of_table = |page: &[Line], i: usize| {
        page[i].cell.is_some() && page.get(i + 1).is_none_or(|n| n.cell.is_none())
    };
    let fits = |i: &usize| {
        let line = &page[*i];
        let empty = line.text.is_empty();
        match kind {
            Type | DeleteCellLine | ClearRow | MoveAcross | WriteAround | PasteBeside => {
                line.cell.is_some()
            }
            Change | Empty | Enter => line.cell.is_some() && !empty,
            EnterLast => last_of_table(page, *i),
            DeleteLine | TypeOutside => line.cell.is_none() && !empty,
            DeleteEmpty => line.cell.is_none() && empty,
            AddLine => line.cell.is_none(),
        }
    };
    let fitting: Vec<usize> = (0..page.len()).filter(fits).collect();
    if fitting.is_empty() {
        return;
    }
    let i = fitting[dice.below(fitting.len())];
    let cell = page[i].cell;
    match kind {
        Type | TypeOutside => put(dice, &mut page[i].text),
        Change => {
            let numeric = page[i].text.bytes().all(|b| b.is_ascii_digit());
            page[i].text = match numeric {
                true => dice.number(),
                false => dice.words(3),
            };
        }
        Empty => page[i].text.clear(),
        Enter => {
            let inner = page[i].text.len() > 1 && dice.of_100(50);
            let text = if inner || last_of_table(page, i) {
                let at = page[i].text.len().div_ceil(2);
                page[i].text.split_off(at)
            } else {
                dice.words(2)
            };
            page.insert(i + 1, Line { text, cell });
        }
        EnterLast => {
            let text = dice.words(2);
            page.insert(i + 1, Line { text, cell });
        }
        // The page always has a paragraph.
        DeleteCellLine | DeleteLine | DeleteEmpty if page.len() > 1 => {
            page.remove(i);
        }
        DeleteCellLine | DeleteLine | DeleteEmpty => {}
        AddLine => {
            let text = match dice.of_100(20) {
                true => String::new(),
                false => dice.words(8),
            };
            // Above or below a line outside: beside a table too.
            let at = i + dice.below(2);
            page.insert(at, Line { text, cell: None });
        }
        MoveAcross => {
            let (above, below) = beside(page, i);
            let (from, to) = match dice.of_100(50) {
                true => (above, below),
                false => (below, above),
            };
            let count = from.len().min(1 + dice.below(20));
            let start = from.start + dice.below(from.len() - count + 1);
            let place = to.start + dice.below(to.len() + 1);
            let cut: Vec<_> = page.drain(start..start + count).collect();
            let place = if place > start { place - count } else { place };
            page.splice(place..place, cut);
        }
        WriteAround => {
            let (above, below) = beside(page, i);
            let (first, second) = (1 + dice.below(10), 1 + dice.below(10));
            page.splice(below, written(dice, second));
            page.splice(above, written(dice, first));
        }
        PasteBeside => {
            let (above, below) = beside(page, i);
            let place = match dice.of_100(50) {
                true => above.start + dice.below(above.len() + 1),
                // Right behind the table it looks like more of its last cell.
                false => below
                    .end
                    .min(below.start + 1 + dice.below(below.len().max(1))),
            };
            let count = 5 + dice.below(26);
            page.splice(place..place, written(dice, count));
        }
        ClearRow => {
            let row = 1 + dice.below(4);
            let end = (i + row).min(page.len());
            let end = (i..end).find(|&k| page[k].cell.is_none()).unwrap_or(end);
            if dice.of_100(50) {
                page[i..end].iter_mut().for_each(|l| l.text.clear());
            } else {
                page[i].text.clear();
                page.drain(i + 1..end);
            }
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct Count {
    /// Documents with words in a wrong cell, told and not told.
    told: usize,
    silent: usize,
    /// Told although all is right.
    needless: usize,
}

const KINDS: [(&str, &[Edit]); 15] = [
    ("type in a cell", &[Type]),
    ("change a cell", &[Change]),
    ("empty a cell", &[Empty]),
    ("Enter in a cell", &[Enter]),
    ("delete a cell's line", &[DeleteCellLine]),
    ("add lines", &[AddLine]),
    ("delete lines", &[DeleteLine]),
    ("delete empty lines", &[DeleteEmpty]),
    ("clear a row", &[ClearRow]),
    ("add and delete lines", &[AddLine, DeleteEmpty, DeleteLine]),
    (
        "all of these",
        &[
            Type,
            Type,
            Type,
            Change,
            Change,
            Empty,
            Enter,
            DeleteCellLine,
            DeleteLine,
            AddLine,
            AddLine,
            DeleteEmpty,
            ClearRow,
            TypeOutside,
            TypeOutside,
        ],
    ),
    ("Enter, table's end", &[EnterLast]),
    ("move lines across", &[MoveAcross]),
    ("write around it anew", &[WriteAround]),
    ("paste beside it", &[PasteBeside]),
];

fn one(seed: u64, edits: &[Edit], count: &mut Count, show: bool) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5bd1_e995);
    // Text that moves in larger pieces needs longer documents.
    let large = edits
        .iter()
        .any(|e| matches!(e, MoveAcross | WriteAround | PasteBeside));
    let original = file(&mut dice, if large { 14 } else { 4 });
    let (mut doc, _) = read(&original, "t").unwrap();
    let before = standing(&original);
    assert_eq!(before.len(), doc.blocks.len());
    let line = |(text, cell): &(String, _)| Line {
        text: text.clone(),
        cell: *cell,
    };
    let mut page: Vec<Line> = before.iter().map(line).collect();
    for _ in 0..if large { 1 } else { 1 + dice.below(5) } {
        let kind = edits[dice.below(edits.len())];
        edit(&mut page, kind, &mut dice);
    }
    let block = |line: &Line| Block {
        style: "p".into(),
        runs: (!line.text.is_empty())
            .then(|| Run {
                text: line.text.clone(),
                ..Run::default()
            })
            .into_iter()
            .collect(),
        ..Block::default()
    };
    doc.blocks = page.iter().map(block).collect();
    let (bytes, notes) = write(&doc, Some(&original)).unwrap();
    let mut now = standing(&bytes);
    now.retain(|p| !p.0.is_empty());
    let wanted = page.iter().filter(|l| !l.text.is_empty());
    let wanted: Vec<_> = wanted.map(|l| (l.text.clone(), l.cell)).collect();
    // No word is lost; the order may be wrong where a table was torn apart.
    let texts = |v: &[(String, Option<usize>)]| {
        let mut texts: Vec<_> = v.iter().map(|p| p.0.clone()).collect();
        texts.sort();
        texts
    };
    assert_eq!(texts(&now), texts(&wanted), "seed {seed}");
    match (now == wanted, notes.is_empty()) {
        (true, true) => return,
        (true, false) => count.needless += 1,
        (false, true) => count.silent += 1,
        (false, false) => count.told += 1,
    }
    if show {
        println!(
            "seed {seed} {notes:?}\n  was    {before:?}\n  wanted {wanted:?}\n  got    {now:?}"
        );
    }
}

/// Counts for each kind of edit, several kinds side by side.
fn counts(seeds: Range<u64>, threads: usize) -> Vec<Count> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(vec![Count::default(); KINDS.len()]);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some((_, edits)) = KINDS.get(k) else {
                    break;
                };
                let mut count = Count::default();
                for seed in seeds.clone() {
                    one(seed, edits, &mut count, false);
                }
                out.lock().unwrap()[k] = count;
            });
        }
    });
    out.into_inner().unwrap()
}

/// The count below for fewer documents: what was reached, so that no change
/// makes it worse unseen. 0.2.0 put words into a wrong cell, without a note, in
/// one of 12 documents where cells had been changed.
#[test]
fn words_stay_in_their_cells() {
    // Wrong and told, wrong and not told, told without need.
    const REACHED: [(usize, usize, usize); 15] = [
        (1, 0, 7),
        (1, 1, 13),
        (0, 0, 0),
        (38, 55, 115),
        (313, 12, 290),
        (0, 0, 6),
        (0, 0, 0),
        (0, 0, 0),
        (74, 1, 123),
        (1, 2, 3),
        (129, 82, 132),
        (18, 3984, 0),
        (23, 292, 19),
        (72, 8, 18),
        (5, 11, 7),
    ];
    let found = counts(0..4000, 4);
    let mut worse = Vec::new();
    for (((name, _), c), (told, silent, needless)) in KINDS.iter().zip(found).zip(REACHED) {
        let better = c.told + c.silent <= told + silent && c.silent <= silent;
        if !better || c.needless > needless {
            worse.push(format!("{name}: {c:?}"));
        }
    }
    assert!(worse.is_empty(), "{worse:#?}");
}

/// `cargo test --release --lib -- --ignored --nocapture how_many_words_leave`.
/// `VOCALINK_SHOW=KIND` prints the first cases of that kind.
#[test]
#[ignore = "a measurement"]
fn how_many_words_leave_their_cell() {
    if let Ok(kind) = std::env::var("VOCALINK_SHOW") {
        let edits = KINDS[kind.parse::<usize>().unwrap()].1;
        let mut count = Count::default();
        (0..300).for_each(|seed| one(seed, edits, &mut count, true));
        return;
    }
    let from = std::env::var("VOCALINK_SEED").map_or(1_000_000, |s| s.parse().unwrap());
    println!("of 10000 documents        wrong, told   wrong, not told   needless note");
    for ((name, _), c) in KINDS.iter().zip(counts(from..from + 10_000, 4)) {
        println!("{name:24} {:12} {:17} {:15}", c.told, c.silent, c.needless);
    }
}
