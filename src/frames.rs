//! The Buddy alone and the state of the sessions as a stream, for a program that draws them itself.
//!
//! One JSON object per line, sent only when it differs from the last one of its type.

use std::io::{self, ErrorKind, Write};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag;

use crate::beach;
use crate::events::State;
use crate::species::Species;
use crate::store::{self, Store};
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
    State {
        /// Sessions that wait for the user, also after their bottles were opened.
        waiting: usize,
        working: usize,
        /// Unopened, most urgent first, and no more than `MOST_BOTTLES`.
        bottles: Vec<Bottle>,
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

pub fn run(species: Species) -> io::Result<()> {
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
    match stream(species) {
        // The reader is gone, which is how a stream ends.
        Err(e) if matches!(e.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset) => Ok(()),
        result => result,
    }
}

fn stream(species: Species) -> io::Result<()> {
    let start = Instant::now();
    let parent = parent();
    let mut reader = Store::from_env().map(|store| store.reader());
    let mut state = State::default();
    let (mut last_frame, mut last_news) = (None, None);
    for tick in 0_u32.. {
        let now = store::now();
        if tick % POLL == 0
            && let Some(reader) = &mut reader
            && reader.poll()
        {
            state = State::fold(reader.logs());
        }
        let t = (start.elapsed().as_secs_f64() % LOOP) as f32;
        let pixels = beach::portrait(t, species.look(), state.needs_you(now));
        if last_frame.as_ref() != Some(&pixels) {
            send(&frame(&pixels))?;
            last_frame = Some(pixels);
        }
        if tick % POLL == 0 {
            let news = Some(news(&state, now));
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

fn news(state: &State, now: u64) -> Message {
    let bottles = state.bottles(now);
    let bottles = bottles.iter().take(MOST_BOTTLES).map(|bottle| Bottle {
        urgent: bottle.needs_you(),
        at: bottle.at,
        lines: bottle.lines(now),
    });
    Message::State {
        waiting: state.waiting(now).len(),
        working: state.working(now),
        bottles: bottles.collect(),
    }
}

/// Changes when the parent is gone. Its end of stdout may live on in another process.
#[cfg(unix)]
fn parent() -> Option<rustix::process::Pid> {
    rustix::process::getppid()
}

#[cfg(not(unix))]
fn parent() {}
