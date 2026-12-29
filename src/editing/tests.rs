//! The loop, one step at a time, with a shell script in the place of the model.

use super::*;
use crate::doc::{Block, Doc, Run};

const MODEL: &str = "gemma-4-e4b";

struct Desk {
    dir: PathBuf,
    store: Store,
    models: Models,
    assistant: Assistant,
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl Desk {
    fn new(name: &str, script: &str) -> Desk {
        let dir = std::env::temp_dir().join(format!("vocalink-loop-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let models = Models::new(dir.join("models"));
        let spec = models::spec(MODEL).unwrap();
        let file = models.path(spec);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, script).unwrap();
        // A file of the right size counts as downloaded.
        let handle = fs::File::options().write(true).open(&file).unwrap();
        handle.set_len(spec.files[0].bytes).unwrap();
        Desk {
            store: Store::open(&dir).unwrap(),
            models,
            assistant: Assistant::new(Some("/bin/sh".into())),
            dir,
        }
    }

    fn tools(&self) -> Tools<'_> {
        Tools {
            store: &self.store,
            models: &self.models,
            assistant: &self.assistant,
        }
    }

    /// A job for a text of so many pieces; the document.
    fn begin(&self, editing: &Editing, pieces: usize) -> String {
        let text = "He went on along the road. ".repeat(50);
        let block = Block {
            style: "p".into(),
            runs: vec![Run {
                text,
                ..Run::default()
            }],
            ..Block::default()
        };
        let doc = self.store.create(Doc {
            blocks: vec![block; pieces],
            ..Doc::default()
        });
        let id = doc.unwrap().id;
        let wish = json!({ "ruleset": "proofreading", "strategy": "careful", "model": MODEL });
        let wish = serde_json::from_value(wish).unwrap();
        editing.start(self.tools(), &id, wish).unwrap();
        id
    }
}

fn code(error: &anyhow::Error) -> Option<&'static str> {
    error.downcast_ref::<Fault>().map(|f| f.code)
}

#[test]
fn a_job_paused_before_its_question_asks_nothing() {
    let desk = Desk::new("paused", "echo '{\"ready\":true}'\nexit 0\n");
    let editing = Editing::open(&desk.store);
    let id = desk.begin(&editing, 1);
    let job = editing.take(&desk.store).unwrap();
    editing.pause(&desk.assistant, &id).unwrap();
    let error = editing.read(desk.tools(), &job).err().unwrap();
    assert_eq!(
        (code(&error), desk.assistant.starts()),
        (Some(CANCELLED), 0)
    );
    editing.resume(&id).unwrap();
    let job = editing.take(&desk.store).unwrap();
    editing.stop(&desk.assistant, &id).unwrap();
    let error = editing.read(desk.tools(), &job).err().unwrap();
    assert_eq!(
        (code(&error), desk.assistant.starts()),
        (Some(CANCELLED), 0)
    );
}

#[test]
fn a_restart_does_not_begin_the_tries_anew() {
    let desk = Desk::new("tries", "echo '{\"ready\":true}'\nexit 0\n");
    let editing = Editing::open(&desk.store);
    let id = desk.begin(&editing, 4);
    for piece in 0..2 {
        // As if the program was ended after each try.
        for next in [piece, piece + 1] {
            let editing = Editing::open(&desk.store);
            assert!(editing.work(desk.tools()));
            assert_eq!(editing.jobs().open[&id].next, next);
        }
    }
    let editing = Editing::open(&desk.store);
    assert_eq!(editing.jobs().open[&id].skipped, [0, 1]);
}

#[test]
fn a_piece_cut_in_two_keeps_the_numbers_of_the_skipped_ones() {
    let desk = Desk::new("halves", "");
    let editing = Editing::open(&desk.store);
    let id = desk.begin(&editing, 4);
    let mut jobs = editing.jobs();
    let mut job = jobs.open[&id].clone();
    (job.round, job.next, job.skipped) = (Round::Again, 1, vec![0, 3]);
    let error = Fault::new(TOO_LONG, "too long").into();
    assert!(Editing::failed(&mut jobs, &mut job, &error));
    assert_eq!((job.pieces.len(), job.skipped), (5, vec![0, 4]));
}
