//! Opens the next bottle and finds its session's pane. `buddy watch` and `buddy open` share this.

use std::io::{self, ErrorKind, Write};
use std::ops::Not;
use std::process;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::Serialize;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag;

use crate::events::{Event, Kind, Next, SCHEMA, State};
use crate::pane::Pane;
use crate::store::{self, Store};
use crate::sync;

/// Version of the answer. A reader refuses one it does not know.
const VERSION: u32 = 1;

/// The event whose text to show, and where its session lives.
pub struct Opened {
    pub event: Event,
    /// Its text from complete to shortest.
    pub lines: Vec<String>,
    /// Whether this opened a bottle. Otherwise the session still waits after its bottle was opened.
    pub is_new: bool,
    pub place: Place,
}

pub enum Place {
    /// Another device wrote the event.
    Elsewhere,
    /// The session is on this device, in a terminal Buddy does not know.
    Unknown,
    Pane {
        pane: Pane,
        /// Whether it was found by the session's working directory and could be another session's.
        inferred: bool,
    },
}

/// Opens the most urgent bottle. Without one, finds the session to return to and records nothing.
///
/// `previous` is the event that was shown last, if the user has just seen it.
pub fn open_next(
    store: &Store,
    state: &State,
    now: u64,
    previous: Option<&str>,
) -> io::Result<Option<Opened>> {
    let (event, is_new) = match state.next(now, previous) {
        Some(Next::Bottle(bottle)) => {
            let device = store.device()?;
            store.append(&Event {
                schema: SCHEMA,
                id: store::new_id(),
                device_label: store.device_name(&device),
                device,
                at: now,
                host: bottle.host.clone(),
                session: bottle.session.clone(),
                project: bottle.project.clone(),
                kind: Kind::Opened {
                    bottle: bottle.id.clone(),
                },
            })?;
            sync::request(store);
            (bottle, true)
        }
        Some(Next::Waiting(event)) => (event, false),
        None => return Ok(None),
    };
    Ok(Some(Opened {
        event: event.clone(),
        lines: event.lines(now, store.own_device().as_ref()),
        is_new,
        place: place(store, event),
    }))
}

/// Events may come from other devices. Nothing in them reaches a command, they only select one of the
/// panes this device recorded itself.
fn place(store: &Store, event: &Event) -> Place {
    if !is_local(store, event) {
        return Place::Elsewhere;
    }
    store
        .pane(&event.host, &event.session)
        .map_or(Place::Unknown, |known| Place::Pane {
            pane: known.pane,
            inferred: known.inferred,
        })
}

fn is_local(store: &Store, event: &Event) -> bool {
    store.device().is_ok_and(|device| device == event.device)
}

#[derive(Serialize)]
struct Line {
    v: u32,
    #[serde(flatten)]
    answer: Answer,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Answer {
    /// A bottle was opened.
    Opened(Shown),
    /// No bottle was left, but this session still waits.
    Waiting(Shown),
    Nothing {
        working: usize,
    },
}

#[derive(Serialize)]
struct Shown {
    /// For `--after`. Left out if it has another shape than the IDs Buddy makes.
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    /// The text from complete to shortest.
    lines: Vec<String>,
    jump: Jump,
    /// Where the pane is, if it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal: Option<&'static str>,
    /// Whether the pane was found by the session's working directory and could be another session's.
    #[serde(skip_serializing_if = "Not::not")]
    inferred: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Jump {
    Done,
    Failed,
    /// It is the session the command was called from.
    Here,
    Elsewhere,
    Unknown,
}

/// Does what Enter does in `buddy watch`, once, and writes one JSON object about it.
pub fn run(from: Option<&str>, after: Option<&str>) {
    let result = answer(from, after).and_then(|answer| {
        let mut line = serde_json::to_vec(&Line { v: VERSION, answer })?;
        line.push(b'\n');
        io::stdout().write_all(&line)
    });
    match result {
        // The reader left early, which is fine.
        Err(e) if e.kind() != ErrorKind::BrokenPipe => {
            let _ = writeln!(io::stderr(), "buddy open: {e}");
            process::exit(1);
        }
        _ => {}
    }
}

fn answer(from: Option<&str>, after: Option<&str>) -> io::Result<Answer> {
    // A signal gives up the jump, so that the terminal's command never outlives this one.
    let cancelled = Arc::new(AtomicBool::new(false));
    for signal in [
        SIGINT,
        SIGTERM,
        #[cfg(unix)]
        signal_hook::consts::SIGHUP,
    ] {
        flag::register(signal, Arc::clone(&cancelled))?;
    }
    let Some(store) = Store::from_env() else {
        return Ok(Answer::Nothing { working: 0 });
    };
    let mut reader = store.reader();
    reader.poll();
    let mut state = State::fold(reader.logs());
    // Its user has just read that reply. It would often be the latest news, and lead nowhere.
    if let Some(session) = from
        && let Some(device) = store.known_device()
    {
        state.hide_finished(&device, "claude", session);
    }
    let now = store::now();
    let is_here = |event: &Event| {
        // Only Claude Code sessions call this. Another host's session may have the same ID.
        event.host == "claude"
            && from.is_some_and(|session| session == event.session)
            && is_local(&store, event)
    };
    // The user is looking at the session they call from, so others that wait come first.
    let waiting = state.waiting(now);
    let here = waiting.iter().find(|event| is_here(event));
    // What was shown last may wait no longer, as a finished session's bottle. Then it says nothing.
    let after = after.filter(|id| waiting.iter().any(|event| event.id == *id));
    let previous = after.or(here.map(|event| event.id.as_str()));
    let Some(opened) = open_next(&store, &state, now, previous)? else {
        let working = state.working(now);
        return Ok(Answer::Nothing { working });
    };
    let event = &opened.event;
    let (jump, terminal) = match &opened.place {
        _ if is_here(event) => (Jump::Here, None),
        Place::Elsewhere => (Jump::Elsewhere, None),
        Place::Unknown => (Jump::Unknown, None),
        Place::Pane { pane, .. } => {
            let jump = match pane.focus(&cancelled) {
                Some(()) => Jump::Done,
                None => Jump::Failed,
            };
            (jump, Some(pane.terminal()))
        }
    };
    let shown = Shown {
        id: Some(event.id.clone()).filter(|id| store::is_id(id)),
        lines: opened.lines,
        jump,
        terminal,
        // Without a jump, it does not matter which pane it would have been.
        inferred: terminal.is_some() && matches!(opened.place, Place::Pane { inferred: true, .. }),
    };
    Ok(if opened.is_new {
        Answer::Opened(shown)
    } else {
        Answer::Waiting(shown)
    })
}
