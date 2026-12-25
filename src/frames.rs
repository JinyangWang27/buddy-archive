//! The Buddy alone and the state of the sessions as a stream, for a program that draws them itself.
//!
//! One JSON object per line. Everything is sent only when it differs from the last one of its type, and each
//! picture of a pet of the user's own is sent once.

use std::io::ErrorKind::{BrokenPipe, ConnectionReset, NotConnected};
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag;

use crate::beach;
use crate::events::{OwnDevice, State};
use crate::identity::Buddy;
use crate::pet::{self, Mood, Pet};
use crate::progression::{Progress, Rises};
use crate::species::{Look, Species};
use crate::store::{self, Store};
use crate::sync::Receiving;
use crate::watch::hung_up;

/// Version of the messages. A reader refuses one it does not know.
const VERSION: u32 = 1;
const TICK: Duration = Duration::from_millis(125);
/// Ticks between two looks at the event logs.
const POLL: u32 = 2;
/// A state carries at most this many bottles, the most urgent ones, so that its line stays far below
/// what a reader accepts.
const MOST_BOTTLES: usize = 200;
/// The animation starts over after this many seconds, before `f32` gets too coarse for it.
const LOOP: f64 = 86_400.0;

#[derive(Serialize)]
struct Line<'a> {
    v: u32,
    #[serde(flatten)]
    message: &'a Message,
}

#[derive(PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Message {
    Frame {
        width: usize,
        height: usize,
        /// Base64 of four bytes per pixel, red, green, blue and alpha, row by row from the top.
        /// Alpha is 255, or 0 where nothing is drawn.
        pixels: String,
    },
    /// A picture to keep. It is shown when a `Show` names it.
    Picture {
        id: usize,
        width: usize,
        height: usize,
        /// Like those of a frame, with any alpha.
        pixels: String,
    },
    /// Stands for a frame with the pixels of a picture that was sent before.
    Show { picture: usize },
    /// Something the user should know, in one line.
    Notice { text: String },
    /// Who the Buddy is, `None` if it is gone from the logs. Not sent before one has hatched.
    Buddy { name: Option<String> },
    State {
        /// Sessions that wait for the user, also after their bottles were opened.
        waiting: usize,
        working: usize,
        /// Unopened, most urgent first, and no more than `MOST_BOTTLES`.
        bottles: Vec<Bottle>,
    },
    /// How far the Buddy has come. The names are those of `buddy level --json`.
    Level {
        level: u64,
        xp: u64,
        /// The total at which this level started.
        level_xp: u64,
        /// The total at which the next one starts.
        next_level_xp: u64,
        /// This message brings a higher level than any before it. Never the first one of a stream.
        rose: bool,
    },
}

/// What a bottle's text shows, and nothing else about the session.
#[derive(PartialEq, Serialize)]
struct Bottle {
    urgent: bool,
    /// Milliseconds since the Unix epoch.
    at: u64,
    /// The text from complete to shortest.
    lines: Vec<String>,
}

/// What moves.
enum Figure {
    Species {
        look: &'static Look,
        last: Option<Vec<Option<[u8; 3]>>>,
    },
    Pet(Player),
}

/// Plays the pictures of a pet and remembers what the reader has.
struct Player {
    pet: Pet,
    mood: Mood,
    /// When the mood began.
    since: Duration,
    shown: Option<usize>,
    sent: Vec<bool>,
}

impl Player {
    fn new(pet: Pet) -> Self {
        Self {
            mood: Mood::Idle,
            since: Duration::ZERO,
            shown: None,
            sent: vec![false; pet.pictures.len()],
            pet,
        }
    }

    /// What to send now. Every mood starts with its first picture.
    fn messages(&mut self, mood: Mood, now: Duration) -> Vec<Message> {
        if mood != self.mood {
            (self.mood, self.since) = (mood, now);
        }
        let picture = self.pet.picture(mood, now - self.since);
        if self.shown == Some(picture) {
            return Vec::new();
        }
        self.shown = Some(picture);
        let mut messages = Vec::new();
        if !self.sent[picture] {
            self.sent[picture] = true;
            // The reader keeps it from now on.
            let pixels = std::mem::take(&mut self.pet.pictures[picture]);
            messages.push(Message::Picture {
                id: picture,
                width: self.pet.width,
                height: self.pet.height,
                pixels: STANDARD.encode(pixels),
            });
        }
        messages.push(Message::Show { picture });
        messages
    }
}

/// `species` is what the user asked for. Without it, the Buddy in the logs decides. `from` is the Claude Code session that shows the stream. Its own finished bottle is left out.
pub fn run(species: Option<Species>, pet: Option<&str>, from: Option<&str>) -> io::Result<()> {
    // Nothing needs cleaning up, so end right in the handler. That also works while a write
    // blocks because the reader has stopped reading.
    let always = Arc::new(AtomicBool::new(true));
    for signal in [
        SIGINT,
        SIGTERM,
        #[cfg(unix)]
        signal_hook::consts::SIGHUP,
    ] {
        flag::register_conditional_shutdown(signal, 0, Arc::clone(&always))?;
    }
    match stream(species, pet, from) {
        // The reader is gone, which is how a stream ends.
        // A socket whose other end was closed may also say that it is not connected.
        Err(e) if matches!(e.kind(), BrokenPipe | ConnectionReset | NotConnected) => Ok(()),
        result => result,
    }
}

fn stream(species: Option<Species>, pet: Option<&str>, from: Option<&str>) -> io::Result<()> {
    let parent = parent();
    let store = Store::from_env();
    let mut figure = Figure::Species {
        look: species.unwrap_or_default().look(),
        last: None,
    };
    match pet.map(|id| load(store.as_ref(), id)) {
        Some(Ok(pet)) => figure = Figure::Pet(Player::new(pet)),
        Some(Err(text)) => send(&Message::Notice { text })?,
        None => {}
    }
    let start = Instant::now();
    let mut reader = store.as_ref().map(Store::reader);
    let mut receiving = Receiving::default();
    let mut state = State::default();
    let (mut name, mut last_name) = (None, None);
    let (mut progress, mut rises, mut last_progress) =
        (Progress::default(), Rises::default(), None);
    let (mut mood, mut last_news) = (Mood::Idle, None);
    for tick in 0_u32.. {
        let now = store::now();
        if tick % POLL == 0
            && let Some(store) = &store
        {
            receiving.keep_up(store);
        }
        if tick % POLL == 0
            && let Some(reader) = &mut reader
            && reader.poll()
        {
            state = State::fold(reader.logs());
            progress = Progress::fold(reader.logs());
            let buddy = Buddy::find(reader.logs());
            name = buddy.as_ref().map(|buddy| buddy.name.to_string());
            if let Figure::Species { look, .. } = &mut figure {
                let hatched = buddy.map(|buddy| buddy.species);
                *look = species.or(hatched).unwrap_or_default().look();
            }
            // Without an ID, this device has not written any event yet. The first hook creates it.
            if let Some(session) = from
                && let Some(device) = store.as_ref().and_then(Store::known_device)
            {
                state.hide_finished(&device, "claude", session);
            }
        }
        let elapsed = start.elapsed();
        match &mut figure {
            Figure::Species { look, last } => {
                let t = (elapsed.as_secs_f64() % LOOP) as f32;
                let pixels = beach::portrait(t, look, state.needs_you(now));
                if last.as_ref() != Some(&pixels) {
                    send(&frame(&pixels))?;
                    *last = Some(pixels);
                }
            }
            Figure::Pet(player) => {
                if tick % POLL == 0 {
                    mood = self::mood(&state, now);
                }
                player.messages(mood, elapsed).iter().try_for_each(send)?;
            }
        }
        // This and the level come before the first state, after which a reader draws.
        if name != last_name {
            send(&Message::Buddy { name: name.clone() })?;
            last_name.clone_from(&name);
        }
        if tick % POLL == 0 && last_progress != Some(progress) {
            send(&level(&progress, rises.see(progress.level)))?;
            last_progress = Some(progress);
        }
        if tick % POLL == 0 {
            // The user may rename the device at any time.
            let own = store.as_ref().and_then(Store::own_device);
            let news = Some(news(&state, now, own.as_ref()));
            if news != last_news {
                news.iter().try_for_each(send)?;
                last_news = news;
            }
        }
        // Always sleep and only then look, so nothing about stdout can make this loop spin.
        thread::sleep(TICK);
        if hung_up(&io::stdout()) || self::parent() != parent {
            break;
        }
    }
    Ok(())
}

/// A pet from the data directory, or one line that says why the species appears instead.
fn load(store: Option<&Store>, id: &str) -> Result<Pet, String> {
    if !pet::is_id(id) {
        return Err("pet not shown: an ID has only letters, digits, - and _, at most 64".into());
    }
    let read = |name: &str, longest| match store {
        Some(store) => store.pet_file(id, name, longest),
        None => Err("is missing".into()),
    };
    pet::load(read).map_err(|why| format!("pet {id} not shown: {why}"))
}

fn mood(state: &State, now: u64) -> Mood {
    let has_finished = state.bottles(now).iter().any(|bottle| !bottle.needs_you());
    Mood::new(state.needs_you(now), has_finished, state.working(now) > 0)
}

fn send(message: &Message) -> io::Result<()> {
    let v = VERSION;
    let mut line = serde_json::to_vec(&Line { v, message })?;
    line.push(b'\n');
    let mut stdout = io::stdout().lock();
    stdout.write_all(&line)?;
    stdout.flush()
}

fn frame(pixels: &[Option<[u8; 3]>]) -> Message {
    let rgba = |pixel: &Option<[u8; 3]>| pixel.map_or([0; 4], |[r, g, b]| [r, g, b, 255]);
    let bytes: Vec<u8> = pixels.iter().flat_map(rgba).collect();
    let (width, height) = beach::PORTRAIT;
    Message::Frame {
        width,
        height,
        pixels: STANDARD.encode(bytes),
    }
}

fn news(state: &State, now: u64, own: Option<&OwnDevice>) -> Message {
    let bottles = state.bottles(now);
    let bottles = bottles.iter().take(MOST_BOTTLES).map(|bottle| Bottle {
        urgent: bottle.needs_you(),
        at: bottle.at,
        lines: bottle.lines(now, own),
    });
    Message::State {
        waiting: state.waiting(now).len(),
        working: state.working(now),
        bottles: bottles.collect(),
    }
}

fn level(progress: &Progress, rose: bool) -> Message {
    Message::Level {
        level: progress.level,
        xp: progress.xp,
        level_xp: progress.level_xp,
        next_level_xp: progress.next_level_xp,
        rose,
    }
}

/// Changes when the parent is gone. Its end of stdout may live on in another process.
#[cfg(unix)]
fn parent() -> Option<rustix::process::Pid> {
    rustix::process::getppid()
}

#[cfg(not(unix))]
fn parent() {}
