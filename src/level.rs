//! The command `buddy level`: XP and level for a person or a program.

use std::io::{self, ErrorKind, Write};

use serde::Serialize;

use crate::progression::{Progress, RULES};
use crate::store::Store;

/// The answer with `--json`.
#[derive(Serialize)]
struct Answer {
    /// Number of the rule set that gave these totals.
    rules: u32,
    level: u64,
    xp: u64,
    level_xp: u64,
    next_level_xp: u64,
    finished: u64,
    answered: u64,
    opened: u64,
}

impl From<Progress> for Answer {
    fn from(progress: Progress) -> Self {
        Self {
            rules: RULES,
            level: progress.level,
            xp: progress.xp,
            level_xp: progress.level_xp,
            next_level_xp: progress.next_level_xp,
            finished: progress.counts.finished,
            answered: progress.counts.answered,
            opened: progress.counts.opened,
        }
    }
}

/// Reads the logs once and writes nothing but the answer.
pub fn run(json: bool) -> io::Result<()> {
    let store = Store::from_env().ok_or_else(|| io::Error::other("no home directory"))?;
    let mut reader = store.reader();
    reader.poll();
    let progress = Progress::fold(reader.logs());
    let mut text = if json {
        serde_json::to_string(&Answer::from(progress))?
    } else {
        describe(&progress)
    };
    text.push('\n');
    match io::stdout().write_all(text.as_bytes()) {
        // The reader left early, which is fine.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn describe(progress: &Progress) -> String {
    let count = |n: u64, thing: &str| format!("{n} {thing}{}", if n == 1 { "" } else { "s" });
    let Progress {
        counts, xp, level, ..
    } = progress;
    format!(
        "Level {level}\n{xp} XP, {} more for level {}\n{} finished, {} answered, {} opened",
        progress.next_level_xp - xp,
        level + 1,
        count(counts.finished, "turn"),
        count(counts.answered, "request"),
        count(counts.opened, "bottle"),
    )
}
