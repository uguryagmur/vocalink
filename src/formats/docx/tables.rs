//! Real tables: every word stays in the cell it was typed in.

use super::*;

/// A table with a row for each of `rows`, in a cell a paragraph for each line.
/// Each cell has its own width, to show that it stays the same cell.
fn file(rows: &[&[&str]]) -> Vec<u8> {
    lines(&["Before"], rows, &["After"])
}

/// The same between other paragraphs.
fn lines(above: &[&str], rows: &[&[&str]], below: &[&str]) -> Vec<u8> {
    let outside = |lines: &[&str]| -> String {
        let line = |l: &&str| format!("<w:p><w:r><w:t>{l}</w:t></w:r></w:p>");
        lines.iter().map(line).collect()
    };
    let mut body = outside(above) + "<w:tbl>";
    let mut width = 0;
    for row in rows {
        body.push_str("<w:tr>");
        for cell in *row {
            width += 1;
            let _ = write!(body, r#"<w:tc><w:tcPr><w:tcW w:w="{width}"/></w:tcPr>"#);
            for line in cell.split('|') {
                let run = format!(r#"<w:r><w:t xml:space="preserve">{line}</w:t></w:r>"#);
                let run = if line.is_empty() { "" } else { &run };
                let _ = write!(body, "<w:p>{run}</w:p>");
            }
            body.push_str("</w:tc>");
        }
        body.push_str("</w:tr>");
    }
    body.push_str("</w:tbl>");
    body.push_str(&outside(below));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    write!(
        zip,
        r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#
    )
    .unwrap();
    zip.finish().unwrap().into_inner()
}

fn main_part(bytes: &[u8]) -> String {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    read_part(&mut zip, "word/document.xml").unwrap()
}

/// The XML of each cell.
fn cells(xml: &str) -> Vec<&str> {
    let cells = xml.split("<w:tc>").skip(1);
    cells.map(|c| c.split("</w:tc>").next().unwrap()).collect()
}

fn texts(xml: &str) -> Vec<String> {
    let parsed = roxmltree::Document::parse(xml).unwrap();
    let of = |n: Node| -> String {
        let t = n.descendants().filter(|t| t.has_tag_name((W, "t")));
        t.filter_map(|t| t.text()).collect()
    };
    parsed
        .descendants()
        .filter(|n| n.has_tag_name((W, "tc")))
        .map(|cell| {
            let lines = cell.children().filter(|n| n.has_tag_name((W, "p")));
            lines.map(of).collect::<Vec<_>>().join("|")
        })
        .collect()
}

fn blocks(lines: &[&str]) -> Vec<Block> {
    let block = |line: &&str| Block {
        style: "p".into(),
        runs: (!line.is_empty())
            .then(|| Run {
                text: line.to_string(),
                ..Run::default()
            })
            .into_iter()
            .collect(),
        ..Block::default()
    };
    lines.iter().map(block).collect()
}

/// Saves the table with `lines` as the page's paragraphs of it, and returns
/// what the cells then hold. Cells that hold what they did keep every byte.
fn saved(rows: &[&[&str]], lines: &[&str]) -> (Vec<String>, Vec<String>) {
    let original = file(rows);
    let (mut doc, _) = read(&original, "t").unwrap();
    let mut all = vec!["Before"];
    all.extend(lines);
    all.push("After");
    doc.blocks = blocks(&all);
    let (bytes, notes) = write(&doc, Some(&original)).unwrap();
    let (was, xml) = (main_part(&original), main_part(&bytes));
    let now = texts(&xml);
    for (i, (a, b)) in cells(&was).iter().zip(cells(&xml)).enumerate() {
        assert!(b.contains(&format!(r#"w:w="{}""#, i + 1)), "{b}");
        if texts(&was)[i] == now[i] {
            assert_eq!(*a, b, "cell {i}");
        }
    }
    assert_eq!(now.len(), rows.concat().len(), "{xml}");
    (now, notes)
}

/// The cells hold `wanted` after the page's paragraphs became those of it.
fn stays(rows: &[&[&str]], wanted: &[&str]) {
    let lines: Vec<&str> = wanted.iter().flat_map(|c| c.split('|')).collect();
    let (now, notes) = saved(rows, &lines);
    assert_eq!(now, wanted);
    assert!(notes.is_empty(), "{notes:?}");
}

const PRICES: &[&[&str]] = &[&["Apples", "100", "200"], &["Pears", "300", "400"]];

#[test]
fn neighbouring_cells_keep_their_own_words() {
    for wanted in [
        ["Apples", "120", "250", "Pears", "300", "400"],
        ["Green apples", "120", "250", "Pears", "300", "400"],
        ["Apples", "200", "250", "Pears", "300", "400"],
        ["Cherries", "7", "9", "Pears", "300", "400"],
        ["Apples", "100", "200 300", "Ripe pears", "300", "400"],
        ["Apples 100", "200", "", "Pears", "300", "400"],
    ] {
        stays(PRICES, &wanted);
    }
}

#[test]
fn empty_emptied_and_equal_cells() {
    let rows: &[&[&str]] = &[&["one", "", "two"], &["x", "x", "x"]];
    stays(rows, &["", "typed", "two", "x", "x", "x"]);
    stays(rows, &["one two", "", "", "x", "x", "x"]);
    stays(rows, &["one", "", "x", "y", "x", "x"]);
}

#[test]
fn cells_with_several_paragraphs_and_enter() {
    let rows: &[&[&str]] = &[&["first|second", "alpha", "beta"], &["g", "h", "i"]];
    stays(rows, &["first!|2nd", "alphas", "beta", "g", "h", "i"]);
    stays(rows, &["second|third", "first", "beta", "g", "h", "i"]);
    stays(rows, &["first|second", "al|pha", "betas", "g", "h", "i"]);
    stays(
        rows,
        &["first|second", "alpha|more", "betas", "g", "h", "i"],
    );
    stays(rows, &["first|second", "alpha", "beta|more", "g", "h", "i"]);
    stays(rows, &["first second", "alphas", "beta", "g", "h", "i"]);
}

#[test]
fn what_is_deleted_over_cells_is_gone_and_the_table_whole() {
    let (now, notes) = saved(PRICES, &["Apples", "1", "400"]);
    assert_eq!(now.concat(), "Apples1400");
    assert_eq!((now[0].as_str(), now.len()), ("Apples", 6));
    assert!(notes.is_empty(), "{notes:?}");
    let (now, _) = saved(PRICES, &[""]);
    assert_eq!(now, ["", "", "", "", "", ""]);
}

#[test]
fn a_cell_that_had_to_be_guessed_is_told() {
    // Both cells retyped and one paragraph more: it could be either's.
    let rows: &[&[&str]] = &[&["ab", "cd"]];
    let (_, notes) = saved(rows, &["x", "y", "z"]);
    assert_eq!(notes, [UNCLEAR_CELL]);
    // Words moved on by a cell: or was a line added and a cell's removed?
    for (rows, wanted) in [
        (PRICES, ["", "Apples", "200", "Pears", "300", "400"]),
        (
            &[&["one", "", "two"], &["x", "x", "x"]],
            ["", "one", "two", "x", "x", "x"],
        ),
    ] {
        let (now, notes) = saved(rows, &wanted);
        assert_eq!(
            (now.as_slice(), notes.len()),
            (&wanted.map(String::from)[..], 1)
        );
    }
    let rows: &[&[&str]] = &[&["one", "", "two"], &["x", "x", "x"]];
    let (_, notes) = saved(rows, &["one", "x", "", "two", "x", "x"]);
    assert_eq!(notes, [UNCLEAR_CELL]);
    // One of two equal cells removed: which one was it?
    let rows: &[&[&str]] = &[&["100", "100", "end"]];
    let (_, notes) = saved(rows, &["100", "end"]);
    assert_eq!(notes, [UNCLEAR_CELL]);
}

#[test]
fn a_line_added_and_another_removed_shift_nothing() {
    // In the same table, the count unchanged.
    let rows: &[&[&str]] = &[&["a|b", "keep", "also", "end"]];
    let (now, notes) = saved(rows, &["a", "keep", "also", "new", "end"]);
    assert_eq!(now, ["a", "keep", "also|new", "end"]);
    assert!(notes.is_empty(), "{notes:?}");

    // Above the table and below it, or in and beside two of them.
    let people: &[&[&str]] = &[&["Name", "Ann Smith"], &["Born", "1980"]];
    let cells = ["Name", "Ann Smith", "Born", "1980"];
    let new = "A new sentence.";
    let above = [&["Before", new][..], &cells, &["After"]].concat();
    let two = [&["Before", new][..], &cells, &["", "After"]].concat();
    for (below, page) in [
        (&["", "After"][..], &above),
        (&["", "", "After"], &above),
        (&["", "", "After"], &two),
        (&["After"], &above),
    ] {
        let original = lines(&["Before"], people, below);
        let (mut doc, _) = read(&original, "t").unwrap();
        doc.blocks = blocks(page);
        let (bytes, notes) = write(&doc, Some(&original)).unwrap();
        assert_eq!(texts(&main_part(&bytes)), cells, "{below:?}");
        assert!(notes.is_empty(), "{notes:?}");
    }
}

/// Many lines, not in the cells: a table is known by the words that stayed.
#[test]
fn many_lines_beside_a_table_stay_out_of_it() {
    let people: &[&[&str]] = &[&["Name", "Ann Smith"], &["Born", "1980"]];
    let names = ["Name", "Ann Smith", "Born", "1980"];
    let clause = |n| format!("Clause number {n} of this contract, as agreed.");
    let clauses: Vec<String> = (1..=10).map(clause).collect();
    let clauses: Vec<&str> = clauses.iter().map(String::as_str).collect();
    let others: Vec<String> = (1..=10).map(|n| format!("Another sentence {n}.")).collect();
    let others: Vec<&str> = others.iter().map(String::as_str).collect();
    let typed = [
        "Notice to the buyer",
        "The goods arrive in May.",
        "Payment is due in June.",
        "Both sides sign here",
    ];
    // Above and below before, and after.
    type Sides<'a> = (Vec<&'a str>, Vec<&'a str>);
    let cases: [(Sides, Sides); 4] = [
        // It begins like the first cell and ends like it.
        ((vec![], vec!["End"]), (typed.to_vec(), vec!["End"])),
        ((vec![], clauses.clone()), (clauses.clone(), vec![])),
        ((clauses.clone(), vec![]), (vec![], clauses.clone())),
        ((clauses, vec![]), (vec![], others)),
    ];
    for ((above, below), (now_above, now_below)) in cases {
        let original = lines(&[&["Contract"][..], &above].concat(), people, &below);
        let (mut doc, _) = read(&original, "t").unwrap();
        doc.blocks = blocks(&[&["Contract"][..], &now_above, &names, &now_below].concat());
        let (bytes, notes) = write(&doc, Some(&original)).unwrap();
        assert_eq!(
            texts(&main_part(&bytes)),
            names,
            "{now_above:?} {now_below:?}"
        );
        assert!(notes.is_empty(), "{notes:?}");
    }
}
