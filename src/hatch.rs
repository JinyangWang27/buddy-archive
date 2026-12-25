//! The commands `buddy hatch` and `buddy status`: bring the Buddy into the logs, and tell who it is.

use std::io::{self, ErrorKind, Write};

use serde::Serialize;

use crate::events::{Event, Kind, OwnDevice, SCHEMA, ago};
use crate::identity::Buddy;
use crate::progression::Progress;
use crate::species::Species;
use crate::store::{self, Store};
use crate::sync;

/// Version of the answer with `--json`. A reader refuses one it does not know.
const VERSION: u32 = 1;

/// The name of a Buddy that was given none.
pub const DEFAULT_NAME: &str = "Levey";

const DAY: u64 = 24 * 60 * 60_000;

/// Hatches a Buddy unless the logs hold one. Then it writes nothing.
pub fn hatch(name: &str, species: Species) -> io::Result<()> {
    let store = open_store()?;
    if let Some(text) = present(&store) {
        return say(&text);
    }
    // Of two that hatch at once, the second one finds the Buddy of the first.
    let _lock = store.lock_hatch()?;
    if let Some(text) = present(&store) {
        return say(&text);
    }
    let device = store.device()?;
    store.append(&Event {
        schema: SCHEMA,
        id: store::new_id(),
        device_label: store.device_name(&device),
        device,
        at: store::now(),
        // It belongs to no session.
        host: String::new(),
        session: String::new(),
        project: String::new(),
        kind: Kind::Hatched {
            buddy: store::new_id(),
            name: name.into(),
            species: species.key(),
        },
    })?;
    sync::request(&store);
    say(&format!("{name} the {} has hatched.", species.key()))
}

/// What to say if there is a Buddy already.
fn present(store: &Store) -> Option<String> {
    let mut reader = store.reader();
    reader.poll();
    let buddy = Buddy::find(reader.logs())?;
    let hatched = hatched(buddy.hatched, store.own_device().as_ref(), store::now());
    Some(format!(
        "{} the {} is already here, {hatched}. Nothing was changed.",
        buddy.name,
        buddy.species.key()
    ))
}

/// The answer with `--json`.
#[derive(Serialize)]
struct Answer<'a> {
    v: u32,
    buddy: Option<Identity<'a>>,
    level: u64,
    xp: u64,
}

#[derive(Serialize)]
struct Identity<'a> {
    id: &'a str,
    name: &'a str,
    species: String,
    /// Milliseconds since the Unix epoch.
    hatched_at: u64,
    /// The name of the device it hatched on.
    hatched_on: String,
}

/// Reads the logs once and writes nothing but the answer.
pub fn status(json: bool) -> io::Result<()> {
    let store = open_store()?;
    let mut reader = store.reader();
    reader.poll();
    let buddy = Buddy::find(reader.logs());
    let progress = Progress::fold(reader.logs());
    let own = store.own_device();
    if !json {
        return say(&describe(
            buddy.as_ref(),
            &progress,
            own.as_ref(),
            store::now(),
        ));
    }
    let buddy = buddy.map(|buddy| Identity {
        id: buddy.id,
        name: buddy.name,
        species: buddy.species.key(),
        hatched_at: buddy.hatched.at,
        hatched_on: buddy.hatched.device_name(own.as_ref()),
    });
    say(&serde_json::to_string(&Answer {
        v: VERSION,
        buddy,
        level: progress.level,
        xp: progress.xp,
    })?)
}

fn describe(
    buddy: Option<&Buddy>,
    progress: &Progress,
    own: Option<&OwnDevice>,
    now: u64,
) -> String {
    let level = format!("Level {}, {} XP", progress.level, progress.xp);
    match buddy {
        Some(buddy) => format!(
            "{} the {}\n{level}\nIt {}\nID {}",
            buddy.name,
            buddy.species.key(),
            hatched(buddy.hatched, own, now),
            buddy.id
        ),
        None => format!("No Buddy yet. Hatch one with `buddy hatch [NAME]`.\n{level}"),
    }
}

/// When and where it hatched. Other times are hours old at most, this one can be years.
fn hatched(event: &Event, own: Option<&OwnDevice>, now: u64) -> String {
    let age = now.saturating_sub(event.at);
    let when = match age / DAY {
        0 => ago(age),
        1 => "1 day ago".into(),
        days => format!("{days} days ago"),
    };
    format!("hatched {when} on {}", event.device_name(own))
}

fn open_store() -> io::Result<Store> {
    Store::from_env().ok_or_else(|| io::Error::other("no home directory"))
}

fn say(text: &str) -> io::Result<()> {
    match io::stdout().write_all(format!("{text}\n").as_bytes()) {
        // The reader left early, which is fine.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}
