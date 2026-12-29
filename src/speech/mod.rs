//! From voice to text and back.

use std::{
    io::{Read, Write as _},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

pub mod commands;
pub mod stt;
pub mod tts;

/// Runs a speech program to its end, `input` on its stdin, and ends it when it
/// takes longer than `limit`: a stuck one would hold up every later passage.
/// `None` then.
fn run_within(
    command: &mut Command,
    input: &[u8],
    limit: Duration,
) -> std::io::Result<Option<Output>> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // Fed and drained beside the wait, so that no full pipe stops the program.
    let stdin = child.stdin.take();
    let input = input.to_vec();
    std::thread::spawn(move || stdin.map(|mut s| s.write_all(&input)));
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut all = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut all);
            }
            all
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as _));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as _));
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(Output {
                status,
                stdout: out.join().unwrap_or_default(),
                stderr: err.join().unwrap_or_default(),
            }));
        }
        if start.elapsed() > limit {
            child.kill()?;
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_stuck_speech_program_is_ended() {
        let start = Instant::now();
        let mut stuck = Command::new("sleep");
        stuck.arg("60");
        let done = run_within(&mut stuck, b"", Duration::from_millis(200)).unwrap();
        assert!(done.is_none() && start.elapsed() < Duration::from_secs(10));
        // What is written to it arrives, more than a pipe holds.
        let long = vec![b'a'; 1 << 20];
        let echo = run_within(&mut Command::new("cat"), &long, Duration::from_secs(30));
        assert_eq!(echo.unwrap().unwrap().stdout, long);
    }

    #[test]
    fn what_the_user_wrote_is_on_no_command_line() {
        let stt = include_str!("stt.rs");
        assert!(!stt.contains(".args(names)") && !stt.contains(".arg(names"));
        let helper = include_str!("../../mac/apple-dictation.swift");
        assert!(helper.contains("readLine()"));
        // Every program that is given text or sound is started without network.
        for source in [stt, include_str!("tts.rs")] {
            let shipped = source.split("#[cfg(test)]").next().unwrap();
            assert!(!shipped.contains("Command::new("));
        }
    }
}
