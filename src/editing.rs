//! AI Editing: a model on this computer proposes changes to a text of any
//! length. Code leads, the model fills in: it is asked about one piece at a
//! time and always starts fresh; `check` drops what could spoil the text, and a
//! second, blind look throws out what is no clear improvement. Nothing here
//! changes the document: the page shows the changes, the user decides.
//!
//! A job lives in `editing/DOC/` in the data folder until its last change is
//! decided or it is thrown away: `prompt.md` (what the model is told),
//! `memory.md` (the notes) and `progress.json`, written after each piece, from
//! which it goes on after a crash. `settled.json` stays: what was decided about
//! suggestions holds for the next job too.

mod check;
mod job;
mod notes;
mod queries;
mod questions;
mod rules;
mod settled;
mod story;
#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used)] // clippy does not see that these are tests
mod tests;
mod text;
mod voice;

pub use job::{Decision, Wish};
pub use rules::{Level, Patch, Ruleset, Rulesets, Strategy};

use crate::{
    assistant::{Assistant, CANCELLED, TOO_LONG},
    fault::Fault,
    languages,
    models::{self, Models, Purpose},
    store::{write_atomic, Store},
};
use anyhow::{ensure, Context, Result};
use check::{Against, Found};
use job::{count, expected, placed_back, range, Change, Progress, Round, State};
use notes::Notes;
use queries::Query;
use questions::{Piece, Reader};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::ErrorKind,
    panic::{catch_unwind, AssertUnwindSafe},
    path::PathBuf,
    sync::{Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use story::{Fact, Told};
use text::Part;

/// The code of a document that has a job already.
pub const OPEN: &str = "editing";
/// The code of a decision about a job that is not there any more.
pub const OTHER: &str = "other_job";
/// The code of a fault in our own code: trying again would not help.
const BROKEN: &str = "internal";

/// The name of our questions, by which they are cancelled.
const JOB: &str = "editing";
/// Characters.
const WISH: usize = 500;
/// After dictation or an instruction the next question waits this long: more
/// is likely to come.
const QUIET: Duration = Duration::from_secs(5);
/// Before the same is asked again.
const AGAIN: Duration = Duration::from_millis(500);
/// Pieces in a row without an answer before the job stops.
const FAILURES: usize = 3;

/// What a job needs of the program.
#[derive(Clone, Copy)]
pub struct Tools<'a> {
    pub store: &'a Store,
    pub models: &'a Models,
    pub assistant: &'a Assistant,
}

#[derive(Debug, Deserialize)]
pub struct Decided {
    pub id: usize,
    pub state: Decision,
}

#[derive(Default)]
struct Jobs {
    open: BTreeMap<String, Progress>,
    /// Those with nothing left to decide. Their files are gone; they are
    /// remembered while the program runs, so that the page can say how it
    /// ended and Undo can bring a change back.
    over: HashMap<String, Progress>,
    /// Requests that go first, and when the last one ended.
    ahead: usize,
    quiet_since: Option<Instant>,
    /// Pieces that failed in a row.
    failures: usize,
}

pub struct Editing {
    dir: PathBuf,
    pub rulesets: Rulesets,
    jobs: Mutex<Jobs>,
    wake: Condvar,
}

fn spec(tools: Tools, id: &str) -> Result<&'static models::ModelSpec> {
    ensure!(
        id != "cloud",
        "editing works with a model on this computer only"
    );
    let spec = models::spec(id)?;
    ensure!(
        spec.purpose == Purpose::Assistant,
        "{} is not an assistant",
        spec.name
    );
    ensure!(tools.models.downloaded(spec), "download this model first");
    ensure!(tools.assistant.available(), "the assistant is missing");
    Ok(spec)
}

/// While it is held, no new question is asked for a job, and the one in hand
/// is given up.
pub struct Ahead<'a>(&'a Editing);

impl Drop for Ahead<'_> {
    fn drop(&mut self) {
        let mut jobs = self.0.jobs();
        jobs.ahead -= 1;
        jobs.quiet_since = Some(Instant::now());
    }
}

/// What one look at a piece brought.
enum Read {
    /// The notes with those on this piece.
    Story(Box<Notes>),
    /// For each part: changes, and what the author is asked.
    Changes(Vec<(Part, Vec<(Found, bool)>)>, Vec<Query>),
}

/// A panic becomes an error: the thread that edits has to go on with the other
/// jobs. No lock of ours stays shut after one.
fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| {
        Err(Fault::new(BROKEN, "the program could not work with its answer").into())
    })
}

impl Editing {
    /// Jobs that were not finished go on when `work` runs.
    pub fn open(store: &Store) -> Editing {
        let dir = store.editing();
        let mut open = BTreeMap::new();
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            let read = || -> Result<Progress> {
                let data = fs::read(entry.path().join("progress.json"))?;
                Ok(serde_json::from_slice(&data)?)
            };
            match read() {
                Ok(job) if job.doc == id => {
                    open.insert(id, job);
                }
                // No job, only what was decided in earlier ones.
                Err(_)
                    if !entry.path().join("progress.json").exists()
                        && settled::is_there(&entry.path()) => {}
                // The suggestions are lost, the text is not: it is not in there.
                _ => {
                    eprintln!("editing: the job of {id} is damaged and was thrown away");
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        Editing {
            rulesets: Rulesets::new(dir.parent().unwrap_or(&dir)),
            dir,
            jobs: Mutex::new(Jobs {
                open,
                ..Jobs::default()
            }),
            wake: Condvar::new(),
        }
    }

    fn jobs(&self) -> MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Dictation and spoken instructions go first.
    pub fn go_ahead(&self, assistant: &Assistant) -> Ahead<'_> {
        self.jobs().ahead += 1;
        assistant.cancel(JOB);
        Ahead(self)
    }

    fn save(&self, job: &Progress) -> Result<()> {
        let dir = self.dir.join(&job.doc);
        write_atomic(&dir.join("progress.json"), &serde_json::to_vec(job)?)
    }

    fn save_notes(&self, job: &Progress) -> Result<()> {
        let dir = self.dir.join(&job.doc);
        write_atomic(&dir.join("memory.md"), job.notes.markdown().as_bytes())
    }

    /// Ends a job: its files go, what was decided stays.
    fn close(&self, job: &Progress) -> Result<()> {
        if let Err(e) = settled::add(&self.dir.join(&job.doc), job) {
            eprintln!("editing: cannot remember what was decided: {e:#}");
        }
        self.remove(&job.doc)
    }

    fn remove(&self, id: &str) -> Result<()> {
        let dir = self.dir.join(id);
        let gone = |result: std::io::Result<()>| match result {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                Err(e).context("cannot delete the files of the editing job")
            }
            _ => Ok(()),
        };
        if !settled::is_there(&dir) {
            return gone(fs::remove_dir_all(dir));
        }
        // The job itself first: without it the others are nothing. A crash can
        // leave one that was only half written.
        for file in ["progress", "memory", "prompt"] {
            let end = if file == "progress" { "json" } else { "md" };
            gone(fs::remove_file(dir.join(file).with_extension(end)))?;
            gone(fs::remove_file(dir.join(file).with_extension("tmp")))?;
        }
        Ok(())
    }

    /// The editor's notes on a text, as Markdown.
    pub fn notes(&self, store: &Store, id: &str) -> Result<Value> {
        let jobs = self.jobs();
        let job = jobs.open.get(id).or_else(|| jobs.over.get(id));
        let job = job.filter(|_| store.has(id));
        let job = job.context("this document is not being edited")?;
        Ok(json!({ "title": job.title, "markdown": job.notes.markdown() }))
    }

    pub fn jobs_shown(&self, store: &Store) -> Vec<Value> {
        let jobs = self.jobs();
        let here = |j: &&Progress| store.has(&j.doc);
        let shown = |j: &Progress| json!({ "doc": j.doc, "title": j.title, "state": j.state, "open": j.open_changes() });
        jobs.open.values().filter(here).map(shown).collect()
    }

    pub fn shown(&self, store: &Store, id: &str, after: usize) -> Value {
        let jobs = self.jobs();
        let job = jobs.open.get(id).or_else(|| jobs.over.get(id));
        match job.filter(|_| store.has(id)) {
            Some(job) => job.shown(after),
            None => json!({
                "state": "none", "began": null, "ruleset": null, "strategy": null, "model": null, "words": 0,
                "done": 0, "seconds_left": null, "notes": [], "error": null, "changes": [],
            }),
        }
    }

    pub fn estimate(&self, tools: Tools, id: &str, wish: &Wish) -> Result<Value> {
        let doc = tools.store.load(id)?;
        let texts: Vec<String> = doc.blocks.iter().map(text::block_text).collect();
        let pieces = text::pieces(&doc, range(&doc, wish.from, wish.to), text::PIECE);
        let words = count(&pieces, &texts);
        let found = expected(&wish.model, &doc.settings.lang, words, wish.strategy);
        Ok(json!({
            "words": words,
            "seconds": found.map(|(s, _)| s.ceil() as u64),
            "measured": found.is_some_and(|(_, measured)| measured),
        }))
    }

    pub fn start(&self, tools: Tools, id: &str, wish: Wish) -> Result<Value> {
        ensure!(
            wish.wish.trim().chars().count() <= WISH,
            "your wish can have {WISH} characters at most"
        );
        if let Some(needed) = wish.strategy.needs() {
            let name = models::spec(needed)?.name;
            ensure!(
                wish.model == needed,
                "“{}” works only with {name}",
                wish.strategy.name()
            );
        }
        spec(tools, &wish.model)?;
        let rules = self.rulesets.get(&wish.ruleset)?;
        let mut doc = tools.store.load(id)?;
        doc.id = id.to_string();
        let mut jobs = self.jobs();
        ensure!(
            !jobs.open.contains_key(id),
            Fault::new(
                OPEN,
                "this document is being edited already; decide its changes or stop it first"
            )
        );
        let job = Progress::begin(doc, wish, rules, settled::read(&self.dir.join(id)))?;
        let write = || -> Result<()> {
            let dir = self.dir.join(id);
            fs::create_dir_all(&dir)?;
            let brief = questions::brief(&job.rules, &job.wish, job.strategy);
            write_atomic(&dir.join("prompt.md"), brief.as_bytes())?;
            self.save_notes(&job)?;
            self.save(&job)
        };
        if let Err(e) = write() {
            let _ = self.remove(id);
            return Err(e.context("cannot begin: the data folder cannot be written"));
        }
        let shown = job.shown(0);
        jobs.over.remove(id);
        jobs.open.insert(id.to_string(), job);
        drop(jobs);
        self.wake.notify_all();
        Ok(shown)
    }

    /// `began`: the job the changes are of. Every job counts them from 1.
    pub fn decide(
        &self,
        store: &Store,
        id: &str,
        began: Option<u64>,
        decided: &[Decided],
    ) -> Result<Value> {
        let mut jobs = self.jobs();
        let was_over = !jobs.open.contains_key(id);
        let found = jobs.open.get(id).or_else(|| jobs.over.get(id));
        if let Some(began) = began {
            ensure!(
                found.is_some_and(|job| job.began == u128::from(began)),
                Fault::new(
                    OTHER,
                    "this suggestion is from an editing that has ended; nothing was changed"
                )
            );
        }
        let mut job = found.context("this document is not being edited")?.clone();
        for one in decided {
            if let Some(change) = job.changes.iter_mut().find(|c| c.id == one.id) {
                change.state = one.state;
            }
        }
        let over = job.state == State::Done && job.open_changes() == 0;
        if over {
            self.close(&job)?;
        } else {
            if was_over {
                // Undo brought one back.
                ensure!(store.has(id), "this document is not there any more");
                fs::create_dir_all(self.dir.join(id))?;
            }
            self.save(&job)?;
        }
        let shown = job.shown(0);
        jobs.open.remove(id);
        jobs.over.remove(id);
        if over {
            jobs.over.insert(id.to_string(), job);
        } else {
            jobs.open.insert(id.to_string(), job);
        }
        Ok(shown)
    }

    pub fn pause(&self, assistant: &Assistant, id: &str) -> Result<()> {
        self.turn(id, &[State::Waiting, State::Running], State::Paused)?;
        assistant.cancel(JOB);
        Ok(())
    }

    pub fn resume(&self, id: &str) -> Result<()> {
        self.turn(id, &[State::Paused, State::Failed], State::Waiting)?;
        self.wake.notify_all();
        Ok(())
    }

    /// From one of the states to another; from any other nothing happens.
    fn turn(&self, id: &str, from: &[State], to: State) -> Result<()> {
        let mut jobs = self.jobs();
        let job = jobs
            .open
            .get_mut(id)
            .context("this document is not being edited")?;
        if from.contains(&job.state) {
            job.state = to;
            job.error = None;
            job.tries = 0;
            self.save(job)?;
            jobs.failures = 0;
        }
        Ok(())
    }

    /// Ends the job and removes its files.
    pub fn stop(&self, assistant: &Assistant, id: &str) -> Result<()> {
        let mut jobs = self.jobs();
        jobs.over.remove(id);
        if let Some(job) = jobs.open.get(id) {
            self.close(job)?;
            jobs.open.remove(id);
        }
        drop(jobs);
        assistant.cancel(JOB);
        Ok(())
    }

    /// Waits for something to do, for a second at most.
    pub fn wait(&self) {
        let jobs = self.jobs();
        let _ = self.wake.wait_timeout(jobs, Duration::from_secs(1));
    }

    /// The job whose turn it is, now running.
    fn take(&self, store: &Store) -> Option<Progress> {
        let mut jobs = self.jobs();
        // Deleted for good.
        jobs.open.retain(|id, _| self.dir.join(id).is_dir());
        let soon = |since: Instant| since.elapsed() < QUIET;
        if jobs.ahead > 0 || jobs.quiet_since.is_some_and(soon) {
            return None;
        }
        // One whose document is in the trash waits for it to come back.
        let active = |j: &&mut Progress| {
            matches!(j.state, State::Running | State::Waiting) && store.has(&j.doc)
        };
        let ready = jobs.open.values_mut().filter(active);
        let job = ready.min_by_key(|j| (j.state != State::Running, j.began))?;
        job.state = State::Running;
        Some(job.clone())
    }

    /// One question's worth of work; whether there was any.
    pub fn work(&self, tools: Tools) -> bool {
        let Some(job) = self.take(tools.store) else {
            return false;
        };
        if let Err(e) = guarded(|| self.step(tools, &job)) {
            self.give_up(&job, &e);
        }
        true
    }

    /// The job as it is now, unless it was paused, stopped or begun anew.
    fn current<'a>(jobs: &'a Jobs, job: &Progress) -> Option<&'a Progress> {
        let same = |now: &&Progress| now.began == job.began && now.state == State::Running;
        jobs.open.get(&job.doc).filter(same)
    }

    /// For a job that cannot go on, so that the others can.
    fn give_up(&self, job: &Progress, error: &anyhow::Error) {
        eprintln!("editing: {error:#}");
        let mut jobs = self.jobs();
        let Some(mut job) = Self::current(&jobs, job).cloned() else {
            return;
        };
        job.state = State::Failed;
        job.error = Some("something went wrong in VocalInk; stop this and begin again".into());
        self.keep(&mut jobs, job);
    }

    fn step(&self, tools: Tools, job: &Progress) -> Result<()> {
        let began = Instant::now();
        let read = guarded(|| self.read(tools, job));
        let mut jobs = self.jobs();
        // Else this answer is not wanted.
        let Some(current) = Self::current(&jobs, job) else {
            return Ok(());
        };
        if !tools.store.has(&job.doc) {
            return Ok(());
        }
        let mut job = current.clone();
        let share = job.share();
        let went_on = match read {
            Ok(Read::Story(notes)) => {
                job.notes = *notes;
                true
            }
            Ok(Read::Changes(found, queries)) => {
                let parts: Vec<Part> = found.iter().map(|(part, _)| part.clone()).collect();
                for (part, found) in found {
                    job.add(&part, found);
                }
                for query in queries {
                    job.ask(&parts[query.part], query);
                }
                true
            }
            Err(e) => {
                if !Self::failed(&mut jobs, &mut job, &e) {
                    self.keep(&mut jobs, job);
                    drop(jobs);
                    std::thread::sleep(AGAIN);
                    return Ok(());
                }
                false
            }
        };
        if went_on {
            (jobs.failures, job.tries) = (0, 0);
            job.advance();
            job.seconds += began.elapsed().as_secs_f64();
            job.spent_on += (job.share() - share).max(0.0);
        }
        self.keep(&mut jobs, job);
        Ok(())
    }

    /// Stores a job after a step.
    fn keep(&self, jobs: &mut Jobs, mut job: Progress) {
        let id = job.doc.clone();
        if !self.dir.join(&id).is_dir() {
            // Deleted for good.
            jobs.open.remove(&id);
            return;
        }
        if job.state == State::Done && job.open_changes() == 0 && self.close(&job).is_ok() {
            jobs.open.remove(&id);
            jobs.over.insert(id, job);
            return;
        }
        let notes =
            job.strategy.reads_first() && !job.notes.story.is_empty() && job.round != Round::Again;
        let saved = self.save(&job).and_then(|()| match notes {
            true => self.save_notes(&job),
            false => Ok(()),
        });
        if let Err(e) = saved {
            eprintln!("editing: {e:#}");
            job.state = State::Failed;
            job.error =
                Some("the changes cannot be saved; make room on the disk, then go on".into());
        }
        jobs.open.insert(id, job);
    }

    /// What to do after an error. `false`: ask the same again, else the job goes
    /// on elsewhere or has failed.
    fn failed(jobs: &mut Jobs, job: &mut Progress, error: &anyhow::Error) -> bool {
        let code = error.downcast_ref::<Fault>().map(|f| f.code);
        // Somebody went first, the model was let go or the program is ending:
        // the piece is not to blame.
        if code == Some(CANCELLED) {
            return false;
        }
        if code == Some(TOO_LONG) {
            if let Some(halves) = text::halve(&job.pieces[job.next], &job.texts) {
                job.pieces.splice(job.next..=job.next, halves);
                let next = job.next;
                let Notes { story, facts, .. } = &mut job.notes;
                let numbers = story.iter_mut().map(|t| &mut t.piece);
                let numbers = numbers.chain(facts.iter_mut().map(|f| &mut f.piece));
                numbers.filter(|n| **n > next).for_each(|n| *n += 1);
                for skipped in job.skipped.iter_mut().filter(|n| **n > job.next) {
                    *skipped += 1;
                }
                return true;
            }
        }
        // The message can only hold what the helper says, never the text.
        eprintln!("editing: {error:#}");
        job.tries += 1;
        if job.tries < 2 && code != Some(BROKEN) {
            return false;
        }
        job.tries = 0;
        jobs.failures += 1;
        job.skipped.push(job.next);
        if jobs.failures < FAILURES.min(job.pieces.len()) {
            job.advance();
            return true;
        }
        // Not this piece: the helper. Those that failed come again.
        jobs.failures = 0;
        while job.skipped.last() == Some(&job.next) {
            job.skipped.pop();
            if job.next == 0 || job.skipped.last() != Some(&(job.next - 1)) {
                break;
            }
            job.next -= 1;
        }
        job.state = State::Failed;
        job.error = Some(format!("the assistant did not work: {error:#}"));
        true
    }

    /// Asks about the next piece.
    fn read(&self, tools: Tools, job: &Progress) -> Result<Read> {
        let spec = spec(tools, &job.model)?;
        let model = tools.models.path(spec);
        let ticket = tools.assistant.job(JOB);
        // Between taking the job and here somebody may have gone ahead, or the
        // job may have been paused or stopped: that cancelled nothing yet.
        {
            let jobs = self.jobs();
            ensure!(
                jobs.ahead == 0 && Self::current(&jobs, job).is_some(),
                Fault::new(CANCELLED, "cancelled")
            );
        }
        let reader = Reader {
            assistant: tools.assistant,
            model: &model,
            job: &ticket,
        };
        let language = languages::get(&job.lang).name;
        let parts = &job.pieces[job.next];
        if job.round == Round::Story {
            return story(&reader, job, parts, language);
        }
        // The first time the text as it is, then as it would become.
        let again = job.round == Round::Again;
        let now: Vec<_> = parts
            .iter()
            .map(|part| match again {
                true => job.edited(part),
                false => (
                    job.texts[part.block][part.from..part.to].to_string(),
                    Vec::new(),
                ),
            })
            .collect();
        let all: Vec<&str> = now.iter().map(|(text, _)| text.as_str()).collect();
        let previous = job.next.checked_sub(1).and_then(|n| job.pieces[n].last());
        let previous = previous.map(|part| job.edited(part).0).unwrap_or_default();
        let piece = Piece {
            language,
            notes: job.notes.told(&all.join("\n")),
            story: job.notes.told_before(job.next),
            before: &previous,
            paragraphs: all,
        };
        let rules = match job.is_proof() {
            true => questions::proof(&job.rules),
            false => job.rules.clone(),
        };
        let asked = reader.propose(
            &job.lang,
            &questions::brief(&rules, &job.wish, job.strategy),
            &piece,
        )?;
        let whole = job.texts.join("\n").to_lowercase();
        let refused = settled::refused(job);
        let mut out = Vec::new();
        for (i, (part, (text, places))) in parts.iter().zip(&now).enumerate() {
            let against = Against {
                text,
                whole: &whole,
                notes: &job.notes,
                level: rules.level,
                refused: &refused,
            };
            let mut found = Vec::new();
            for one in asked.iter().filter(|a| a.at == i + 1) {
                for mut change in check::check(one, &against).unwrap_or_default() {
                    let Some(place) = placed_back(&change.place, places) else {
                        continue;
                    };
                    let at = part.from + place.start;
                    let known = |c: &Change| (c.p, c.at, &c.new) == (part.block, at, &change.new);
                    if job.doubted.iter().any(known)
                        || settled::decided(job, text, &change.place, &change.new)
                        || settled::worked_over(job, text, &change, rules.level)
                    {
                        continue;
                    }
                    // That one runs with Qwen4 only.
                    let clearly = match job.strategy {
                        Strategy::House => questions::AHEAD,
                        _ => questions::CLEARLY,
                    };
                    // A matter of taste is looked at twice whatever the strategy.
                    let mistake = questions::says_wrong(&change.kind, rules.level);
                    let wanted = (job.strategy == Strategy::Quick && mistake)
                        || reader.agrees(text, &change, rules.level, clearly)?;
                    change.place = place;
                    found.push((change, wanted));
                }
            }
            out.push((part.clone(), found));
        }
        // Asked once, of the text as the author wrote it.
        let mut queries = Vec::new();
        if job.strategy == Strategy::House && !again {
            let known = job.notes.known(&piece.paragraphs.join("\n"), job.next);
            let text = |p: &Part| &job.texts[p.block][p.from..p.to];
            let texts: Vec<Vec<&str>> = job.pieces[..=job.next]
                .iter()
                .map(|parts| parts.iter().map(text).collect())
                .collect();
            let quotes = story::quotes(&texts, &job.notes, job.next);
            let known = [known, quotes];
            let known: Vec<&str> = known.iter().map(String::as_str).collect();
            let known = known.join("\n");
            queries = match reader.wonder(&piece, known.trim()) {
                Ok(queries) => queries,
                // The changes to this piece are not thrown away for it.
                Err(e) if e.downcast_ref::<Fault>().map(|f| f.code) != Some(CANCELLED) => {
                    eprintln!("editing: no questions about a piece: {e:#}");
                    Vec::new()
                }
                Err(e) => return Err(e),
            };
        }
        Ok(Read::Changes(out, queries))
    }
}

/// What happens in a piece, and every digest that can be made with it.
fn story(reader: &Reader, job: &Progress, parts: &[Part], language: &str) -> Result<Read> {
    let text = |p: &Part| job.texts[p.block][p.from..p.to].trim();
    let text: Vec<&str> = parts.iter().map(text).collect();
    let house = job.strategy == Strategy::House;
    let noted = reader.tell(language, &text.join("\n\n"), house)?;
    let mut notes = job.notes.clone();
    let piece = job.next;
    notes.story.push(Told {
        piece,
        text: noted.note,
    });
    let fact = |k: questions::Known| Fact {
        piece,
        who: k.who,
        fact: k.fact.trim().trim_end_matches('.').to_string(),
    };
    notes.facts.extend(noted.facts.into_iter().map(fact));
    while let Some((mut digest, below)) = notes.due() {
        digest.text = reader.digest(language, &below)?;
        notes.digests.push(digest);
    }
    Ok(Read::Story(Box::new(notes)))
}
