//! The commands `buddy hatch`, `buddy rename` and `buddy status`: bring the Buddy into the logs, give it
//! another name, and tell who it is.

use std::io::{self, ErrorKind, Write};

use serde::Serialize;

use crate::choice::{Choice, choose};
use crate::events::{Event, Kind, Logs, OwnDevice, SCHEMA, ago};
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

/// Hatches a Buddy unless the logs hold one. Then it writes nothing. `asked` is the species the user chose.
pub fn hatch(name: &str, asked: Option<Species>) -> io::Result<()> {
    let store = open_store()?;
    let species = asked.unwrap_or_default();
    if let Some(text) = present(&store)? {
        return say(&format!("{text} Nothing was changed."));
    }
    // Of two that hatch at once, the second one finds the Buddy of the first.
    let _lock = store.lock_hatch()?;
    if let Some(text) = present(&store)? {
        return say(&format!("{text} Nothing was changed."));
    }
    let kind = Kind::Hatched {
        buddy: store::new_id(),
        name: name.into(),
        species: species.key(),
    };
    let id = append(&store, store::now(), kind)?;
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
        Some(_) => {
            let choice = choose(Some(&store), None, None);
            let hatched = format!("{} has hatched.", title(name, species, &choice));
            say(&match &choice.own {
                Some((id, _)) => format!("{hatched} It is drawn {}.", own_text(id, asked)),
                None => hatched,
            })
        }
        None => Err(io::Error::other(
            "the hatch was recorded, but is not in the logs",
        )),
    }
}

/// Writes an event that belongs to no session, asks for a sync and returns the event's ID.
fn append(store: &Store, at: u64, kind: Kind) -> io::Result<String> {
    let id = store::new_id();
    let device = store.device()?;
    store.append(&Event {
        schema: SCHEMA,
        id: id.clone(),
        device_label: store.device_name(&device),
        device,
        at,
        host: String::new(),
        session: String::new(),
        project: String::new(),
        kind,
    })?;
    sync::request(store);
    Ok(id)
}

/// Gives the Buddy another name. Without a Buddy it fails, and if that is its name already, it writes
/// nothing.
pub fn rename(name: &str) -> io::Result<()> {
    let store = open_store()?;
    let same = || {
        say(&format!(
            "Your Buddy is already called {name}. Nothing was changed."
        ))
    };
    let mut reader = store.reader();
    reader.read()?;
    if find(reader.logs())?.name == name {
        return same();
    }
    // Only one hatch or rename at a time, so each sees the one before.
    let _lock = store.lock_hatch()?;
    reader.read()?;
    let buddy = find(reader.logs())?;
    if buddy.name == name {
        return same();
    }
    let choice = choose(Some(&store), None, None);
    let (id, before) = (
        buddy.id.to_string(),
        title(buddy.name, buddy.species, &choice),
    );
    // Later than the name it replaces, also if that came from a device whose clock runs ahead.
    let after = buddy.renamed.map_or(0, |event| event.at.saturating_add(1));
    let kind = Kind::Renamed {
        buddy: id.clone(),
        name: name.into(),
    };
    append(&store, store::now().max(after), kind)?;
    // As after a hatch, the logs decide.
    reader.read().map_err(|e| {
        let text = format!("the name {name} was recorded, but may not count: {e}");
        io::Error::new(e.kind(), text)
    })?;
    let buddy = find(reader.logs())?;
    if buddy.id == id && buddy.name == name {
        return say(&format!("{before} is now called {name}."));
    }
    say(&format!(
        "Your Buddy is {}. The new name counts for nothing.",
        title(buddy.name, buddy.species, &choice)
    ))
}

fn find(logs: &Logs) -> io::Result<Buddy<'_>> {
    let none = "there is no Buddy yet, hatch one with `buddy hatch [NAME]`";
    Buddy::find(logs).ok_or_else(|| io::Error::other(none))
}

/// What to say if there is a Buddy already. Fails if a log that may hold one cannot be read.
fn present(store: &Store) -> io::Result<Option<String>> {
    let mut reader = store.reader();
    reader.read()?;
    Ok(Buddy::find(reader.logs()).map(|buddy| already_here(store, &buddy)))
}

/// The name, with the species only if that is what the views draw. Beside a pet of the user's own, it would
/// seem to say what that is.
fn title(name: &str, species: Species, choice: &Choice) -> String {
    match choice.own {
        Some(_) => name.into(),
        None => format!("{name} the {}", species.key()),
    }
}

/// `species` stands in for the pet, for example on a device that does not have it.
fn own_text(id: &str, species: Option<Species>) -> String {
    let instead = species.map(|species| {
        let species = species.key();
        format!(", and as the {species} where that cannot be drawn")
    });
    format!("as your own pet {id}{}", instead.unwrap_or_default())
}

fn already_here(store: &Store, buddy: &Buddy) -> String {
    format!(
        "{} is already here, {}.",
        title(buddy.name, buddy.species, &choose(Some(store), None, None)),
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
        (Some((id, _)), _) => {
            let species = buddy.map(|buddy| buddy.species);
            format!("\nDrawn {}", own_text(id, species))
        }
        (None, Some(why)) => format!("\nDrawn as a species: {why}"),
        (None, None) => String::new(),
    };
    let text = match buddy {
        Some(buddy) => format!(
            "{}\n{level}\nIt {}\nID {}",
            title(buddy.name, buddy.species, choice),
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
