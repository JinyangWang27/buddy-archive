//! The commands `buddy hatch` and `buddy status`: bring the Buddy into the logs, and tell who it is.

use std::io::{self, ErrorKind, Write};

use serde::Serialize;

use crate::choice::{Choice, choose};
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
    if let Some(text) = present(&store)? {
        return say(&format!("{text} Nothing was changed."));
    }
    // Of two that hatch at once, the second one finds the Buddy of the first.
    let _lock = store.lock_hatch()?;
    if let Some(text) = present(&store)? {
        return say(&format!("{text} Nothing was changed."));
    }
    let id = store::new_id();
    let device = store.device()?;
    store.append(&Event {
        schema: SCHEMA,
        id: id.clone(),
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
    // The logs decide who it is. An older hatch may have come with a sync, or was a last line without its
    // line break, which counts only since another line follows it.
    let mut reader = store.reader();
    reader.read().map_err(|e| {
        let text = format!("{name} was recorded, but may not be your Buddy: {e}");
        io::Error::new(e.kind(), text)
    })?;
    match Buddy::find(reader.logs()) {
        Some(buddy) if buddy.hatched.id != id => say(&format!(
            "{} The new hatch counts for nothing.",
            already_here(&store, &buddy)
        )),
        Some(_) => say(&format!("{name} the {} has hatched.", species.key())),
        None => Err(io::Error::other(
            "the hatch was recorded, but is not in the logs",
        )),
    }
}

/// What to say if there is a Buddy already. Fails if a log that may hold one cannot be read.
fn present(store: &Store) -> io::Result<Option<String>> {
    let mut reader = store.reader();
    reader.read()?;
    Ok(Buddy::find(reader.logs()).map(|buddy| already_here(store, &buddy)))
}

fn already_here(store: &Store, buddy: &Buddy) -> String {
    format!(
        "{} the {} is already here, {}.",
        buddy.name,
        buddy.species.key(),
        hatched(buddy.hatched, store.own_device().as_ref(), store::now())
    )
}

/// The answer with `--json`.
#[derive(Serialize)]
struct Answer<'a> {
    v: u32,
    buddy: Option<Identity<'a>>,
    level: u64,
    xp: u64,
    /// Left out if the data directory holds no pet of the user's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    own_pet: Option<OwnPet<'a>>,
}

/// What the views draw if they are not asked for anything else.
#[derive(Serialize)]
struct OwnPet<'a> {
    /// Its ID, or `None` if they draw a species.
    drawn: Option<&'a str>,
    why_not: Option<&'a str>,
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

/// Reads the logs once and writes nothing but the answer. What cannot be read is told on stderr, because
/// the answer may be another one without it.
pub fn status(json: bool) -> io::Result<()> {
    let store = open_store()?;
    let mut reader = store.reader();
    if let Err(e) = reader.read() {
        let _ = writeln!(io::stderr(), "buddy status: incomplete, {e}");
    }
    let buddy = Buddy::find(reader.logs());
    let progress = Progress::fold(reader.logs());
    let own = store.own_device();
    let choice = choose(Some(&store), None, None);
    if !json {
        return say(&describe(
            buddy.as_ref(),
            &progress,
            &choice,
            own.as_ref(),
            store::now(),
        ));
    }
    let own_pet = OwnPet {
        drawn: choice.own.as_ref().map(|(id, _)| id.as_str()),
        why_not: choice.why.as_deref(),
    };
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
        own_pet: Some(own_pet).filter(|pet| pet.drawn.or(pet.why_not).is_some()),
    })?)
}

fn describe(
    buddy: Option<&Buddy>,
    progress: &Progress,
    choice: &Choice,
    own: Option<&OwnDevice>,
    now: u64,
) -> String {
    let level = format!("Level {}, {} XP", progress.level, progress.xp);
    let drawn = match (&choice.own, &choice.why) {
        (Some((id, _)), _) => format!("\nDrawn as your own pet {id}"),
        (None, Some(why)) => format!("\nDrawn as a species: {why}"),
        (None, None) => String::new(),
    };
    let text = match buddy {
        Some(buddy) => format!(
            "{} the {}\n{level}\nIt {}\nID {}",
            buddy.name,
            buddy.species.key(),
            hatched(buddy.hatched, own, now),
            buddy.id
        ),
        None => format!("No Buddy yet. Hatch one with `buddy hatch [NAME]`.\n{level}"),
    };
    text + &drawn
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
