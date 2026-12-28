//! Runs the app's own command rules (src/commands.rs) from the command line.
//!
//!     rustc --edition 2021 -O experiments/commands/eval.rs -o data/eval
//!     data/eval replay experiments/commands/speech_outputs.tsv [JUDGE MODEL] > out.txt
//!     python3 experiments/commands/score.py out.txt
//!     data/eval judge cases.tsv [path/to/vocalink-judge MODEL.gguf]
//!
//! `replay` prints what the rules (and the judge) make of real speech model output. `judge`
//! scores the decisions on doubtful phrases; without a judge, the rules alone.

#[allow(dead_code)]
#[path = "../../src/commands.rs"]
mod commands;

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct Judge {
    child: Child,
    answers: BufReader<std::process::ChildStdout>,
    loading: Duration,
}

impl Judge {
    fn start(program: &str, model: &str) -> Judge {
        let start = Instant::now();
        let mut child = Command::new(program)
            .arg(model)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("cannot start the judge");
        let mut answers = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        answers.read_line(&mut line).unwrap();
        assert!(line.contains("\"ready\":true"), "judge said: {line}");
        Judge {
            child,
            answers,
            loading: start.elapsed(),
        }
    }

    fn ask(&mut self, d: &commands::Doubt) -> bool {
        let request = format!(
            "{{\"lang\":{},\"before\":{},\"phrase\":{},\"after\":{},\"meaning\":{}}}\n",
            quote(d.lang),
            quote(d.before),
            quote(d.phrase),
            quote(d.after),
            quote(d.meaning)
        );
        let input = self.child.stdin.as_mut().unwrap();
        input.write_all(request.as_bytes()).unwrap();
        let mut line = String::new();
        self.answers.read_line(&mut line).unwrap();
        assert!(line.contains("\"command\""), "judge said: {line}");
        line.contains("true")
    }

    /// Peak resident memory in MB (Linux).
    fn peak_mb(&self) -> u64 {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.child.id()));
        status
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix("VmHWM:"))
            .and_then(|v| v.trim().trim_end_matches(" kB").parse::<u64>().ok())
            .map_or(0, |kb| kb / 1024)
    }
}

fn replay(file: &str, mut judge: Option<Judge>) {
    let text = std::fs::read_to_string(file).unwrap();
    let mut seen = std::collections::BTreeMap::new();
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        let (lang, said, heard) = (f[1], f[3], f.get(4).copied().unwrap_or(""));
        // Sentences that only end a quotation are dictated while one is open.
        let open = matches!(said, "end quote" | "close quote" | "unquote")
            || said.ends_with("night of my life end quote");
        let ask = &mut |d: &commands::Doubt| judge.as_mut().map(|j| j.ask(d));
        let out = match commands::apply(heard, lang, open, ask) {
            commands::Outcome::Text(t) => t.replace('\n', "⏎").replace('\u{2029}', "¶"),
            commands::Outcome::Undo => "<undo>".into(),
        };
        *seen
            .entry((said.to_string(), heard.to_string(), out))
            .or_insert(0) += 1;
    }
    let mut last = String::new();
    for ((said, heard, out), n) in seen {
        if said != last {
            println!("## {said}");
            last = said;
        }
        println!("  {n}x {heard}  =>  {out}");
    }
}

/// Cases: lang, the passage with the phrase in [brackets], yes or no.
fn judge(file: &str, mut judge: Option<Judge>) {
    let text = std::fs::read_to_string(file).unwrap();
    let (mut right, mut total, mut asked) = (0, 0, 0);
    let mut by: std::collections::BTreeMap<String, (u32, u32)> = Default::default();
    let mut time = Duration::ZERO;
    for line in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split('\t').collect();
        let (lang, marked, expected) = (f[0], f[1], f[2] == "yes");
        let open = marked.find('[').expect("no phrase marked");
        let close = marked.find(']').expect("no phrase marked");
        let phrase = &marked[open + 1..close];
        let passage = marked.replace(['[', ']'], "");
        let mut decision = None;
        let out = commands::apply(&passage, lang, false, &mut |d| {
            let target = d.before == passage[..open].trim_end() && d.phrase == phrase;
            // Only the marked phrase is scored; others keep the rules' default.
            if !target {
                return None;
            }
            let answer = judge.as_mut().map(|j| {
                let start = Instant::now();
                let answer = j.ask(d);
                time += start.elapsed();
                asked += 1;
                answer
            });
            decision = Some(answer);
            answer
        });
        // Not asked, or no judge: see whether the phrase is still in the text.
        let applied = match decision.flatten() {
            Some(answer) => answer,
            None => {
                let commands::Outcome::Text(out) = out else {
                    panic!("undo in a case: {passage}");
                };
                let count = |s: &str| s.to_lowercase().matches(&phrase.to_lowercase()).count();
                count(&out) < count(&passage)
            }
        };
        let ok = applied == expected;
        total += 1;
        right += u32::from(ok);
        let e = by.entry(format!("{lang} {}", f[2])).or_default();
        e.0 += u32::from(ok);
        e.1 += 1;
        if !ok {
            println!(
                "  wrong: {lang} {marked}  (expected {}{})",
                f[2],
                if decision.is_none() {
                    ", not asked"
                } else {
                    ""
                }
            );
        }
    }
    println!(
        "accuracy {right}/{total} = {:.1}%",
        100.0 * f64::from(right) / f64::from(total)
    );
    for (group, (ok, n)) in by {
        println!("  {group}: {ok}/{n}");
    }
    if let Some(mut j) = judge {
        println!(
            "asked {asked}, {:.2} s per question, load {:.1} s, peak memory {} MB",
            time.as_secs_f64() / f64::from(asked.max(1)),
            j.loading.as_secs_f64(),
            j.peak_mb()
        );
        drop(j.child.stdin.take());
        let _ = j.child.wait();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["replay", file] => replay(file, None),
        ["replay", file, program, model] => replay(file, Some(Judge::start(program, model))),
        ["judge", file] => judge(file, None),
        ["judge", file, program, model] => judge(file, Some(Judge::start(program, model))),
        _ => panic!("usage: eval replay FILE [JUDGE MODEL] | eval judge CASES [JUDGE MODEL]"),
    }
}
