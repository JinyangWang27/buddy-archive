//! The strip: `buddy watch` in a small pane that opens beside agent sessions and closes with them.
//!
//! Nothing runs in between. A hook starts a short run that opens the strip, and the strip itself looks
//! at its window to know when to leave. Only Rex is known so far, and its commands are in `rex`.

use std::env;
use std::ffi::OsString;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::background::{self, cancelled_by_signals, leave_terminal};
use crate::events::State;
use crate::pane::Pane;
use crate::rex::{Block, Rex, Whereabouts};
use crate::store::{self, Reader, Store};
use crate::sync::say;

/// The hidden command that a hook starts. It calls `open`.
pub const OPEN: &str = "open";
/// The label of the strip's pane, by which it is recognized. The user may change it.
const LABEL: &str = "buddy strip";

/// Rows the strip asks for. The pet with its arm raised is this high, and bottles lie beside it.
const ROWS: u64 = 8;
/// The strip's share of a pane whose height is unknown, in percent.
const USUAL_SHARE: u64 = 20;
/// The most it takes from a low pane. The agent needs the rest.
const LARGEST_SHARE: u64 = 40;

/// How long a run waits for another one that opens a strip. That one gives up earlier.
const OPENING: Duration = Duration::from_secs(10);
/// How long a strip waits to write down how it is. It tries again with the next look, which follows soon
/// if it wants to leave.
const NOTING: Duration = Duration::from_millis(100);
/// How often a strip looks at its window.
const LOOK: Duration = Duration::from_secs(3);
/// How often it looks whether strips are still wanted.
const GLANCE: Duration = Duration::from_millis(500);
/// How long it stays without a session, so that restarting an agent does not make it flicker.
const GRACE: Duration = Duration::from_secs(10);
/// How long it stays without a session if it cannot write down that it is leaving. A run that opens a
/// strip holds the lock for a few seconds, so only something broken takes longer.
const LONGEST_ALONE: Duration = Duration::from_secs(60);
/// Windows remembered. The one whose strip changed the longest ago goes first.
const WINDOWS: usize = 200;

/// What is known about the strip of one window. It stays on the device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Strip {
    window: String,
    block: String,
    state: Condition,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Condition {
    /// It has no reason to leave yet. If its block is gone nevertheless, the user closed it.
    Open,
    /// It was without a session for long enough and exits now, or strips were just turned on again. If
    /// its block is gone, that is no wish of the user. A strip that stays marks itself as open again with
    /// its next look.
    Leaving,
    /// The user closed it and wants none in this window.
    Dismissed,
}

/// Latest last. A damaged file counts as empty.
fn load(store: &Store) -> io::Result<Vec<Strip>> {
    let text = store.strips()?.unwrap_or_default();
    Ok(serde_json::from_slice(&text).unwrap_or_default())
}

/// Replaces what is known about the strip's window. A strip is in one window only, so an entry from
/// before it was moved goes too.
fn with(mut strips: Vec<Strip>, strip: Strip) -> Vec<Strip> {
    strips.retain(|s| s.window != strip.window && s.block != strip.block);
    strips.push(strip);
    strips.drain(..strips.len().saturating_sub(WINDOWS));
    strips
}

/// The caller holds the lock from `lock_strips`.
fn save(store: &Store, strips: &[Strip]) -> io::Result<()> {
    store.set_strips(&serde_json::to_vec(strips)?)
}

/// What to do about a window with an agent session.
#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    /// The strip that was here did not leave by itself.
    Dismiss(Strip),
    Open,
}

fn next_step(strips: &[Strip], window: &str, blocks: &[Block]) -> Step {
    // Either sign is enough. A label can be changed, and the entry of a strip may be missing.
    let is_strip = |b: &Block| b.label == LABEL || strips.iter().any(|s| s.block == b.id);
    if blocks.iter().any(is_strip) {
        return Step::Nothing;
    }
    match strips.iter().find(|s| s.window == window) {
        Some(strip) => match strip.state {
            Condition::Open => Step::Dismiss(Strip {
                state: Condition::Dismissed,
                ..strip.clone()
            }),
            Condition::Leaving => Step::Open,
            Condition::Dismissed => Step::Nothing,
        },
        None => Step::Open,
    }
}

/// Makes sure that the window of this pane gets a strip, if the user wants strips. Never waits and
/// never fails, because hooks call this.
pub fn request(store: &Store, pane: &Pane) {
    if let Pane::Rex { block, server } = pane
        && store.is_strip_on()
    {
        // This process may have inherited those of another pane.
        let variables = [
            ("REX_BLOCK", Some(block.as_str())),
            ("REX_SERVER", server.as_deref()),
        ];
        background::start(store, &["strip", OPEN], &variables);
    }
}

/// Opens a strip in the window of the pane that `request` named, unless there is a reason not to.
/// Prints nothing.
pub fn open(store: &Store) {
    if !leave_terminal() || !store.is_strip_on() {
        return;
    }
    if let (Some(pane), Ok(cancelled)) = (Pane::rex_from_env(), cancelled_by_signals()) {
        // The next event tries again.
        let _ = open_beside(store, &pane, &cancelled);
    }
}

fn open_beside(store: &Store, pane: &Pane, cancelled: &AtomicBool) -> Option<()> {
    let _lock = store.lock_strips(OPENING).ok()?;
    let rex = Rex::of(pane, cancelled)?;
    let Whereabouts::Window(window) = rex.whereabouts() else {
        return None;
    };
    let blocks = rex.blocks(&window)?;
    let strips = load(store).ok()?;
    match next_step(&strips, &window, &blocks) {
        Step::Nothing => {}
        Step::Dismiss(strip) => save(store, &with(strips, strip)).ok()?,
        Step::Open => {
            let share = share(rex.rows());
            let command = [
                env::current_exe().ok()?.into(),
                "watch".into(),
                "--strip".into(),
            ];
            let mut home = OsString::from("BUDDY_HOME=");
            home.push(store.absolute_home().ok()?);
            // It starts without a shell, so it may lack what the shell of the session set up. The strip
            // needs `rex`, and syncing needs git and the keys of the user's SSH agent.
            let env = [home, "PATH".into(), "SSH_AUTH_SOCK".into()];
            // The user may have turned strips off meanwhile.
            if !store.is_strip_on() {
                return None;
            }
            let block = rex.split_below(share, LABEL, &env, &command)?;
            let state = Condition::Open;
            let strip = Strip {
                window,
                block,
                state,
            };
            // The strip also does this itself, in case Rex answered too late.
            save(store, &with(strips, strip)).ok()?;
        }
    }
    Some(())
}

/// The strip's part of a pane with this many rows, in percent.
fn share(rows: Option<u64>) -> u64 {
    rows.filter(|&rows| rows > 0)
        .map_or(USUAL_SHARE, |rows| (ROWS * 100).div_ceil(rows))
        .clamp(1, LARGEST_SHARE)
}

/// Looks after a strip while it is shown, on a thread of its own so that the view never waits. Dropping
/// it stops the command that still runs.
pub struct Tending {
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Tending {
    /// Sets `leave` when the view should end.
    pub fn start(store: Store, leave: Arc<AtomicBool>) -> Option<Self> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&cancelled);
        let worker = thread::Builder::new().spawn(move || {
            if tend(&store, &stopped) {
                leave.store(true, Ordering::Relaxed);
            }
        });
        Some(Self {
            cancelled,
            worker: Some(worker.ok()?),
        })
    }
}

impl Drop for Tending {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

/// Returns whether the strip should leave, or `false` once it is cancelled.
fn tend(store: &Store, cancelled: &AtomicBool) -> bool {
    // Without a block of its own it cannot look around, and only leaves when strips are turned off.
    let pane = Pane::rex_from_env();
    let mut reader = store.reader();
    let mut state = State::default();
    let mut looked: Option<Instant> = None;
    let mut grace = Grace::default();
    let mut is_leaving = false;
    while !cancelled.load(Ordering::Relaxed) {
        if !store.is_strip_on() {
            return true;
        }
        let is_due = looked.is_none_or(|looked| looked.elapsed() >= LOOK);
        if let Some(pane @ Pane::Rex { block, .. }) = &pane
            && (is_due || is_leaving)
        {
            let sight = look(store, pane, &mut reader, &mut state, cancelled);
            looked = Some(Instant::now());
            let alone = grace.alone(&sight, Instant::now());
            is_leaving = alone >= GRACE;
            let is_noted = match sight {
                Sight::Gone => return !cancelled.load(Ordering::Relaxed),
                Sight::Unknown => false,
                Sight::Sessions(window) | Sight::Nobody(window) => {
                    // Not before the grace is over. Until then the user may still close it.
                    let state = if is_leaving {
                        Condition::Leaving
                    } else {
                        Condition::Open
                    };
                    let block = block.clone();
                    let strip = Strip {
                        window,
                        block,
                        state,
                    };
                    note(store, strip).is_ok()
                }
            };
            if may_leave(alone, is_noted) {
                return !cancelled.load(Ordering::Relaxed);
            }
        }
        thread::park_timeout(GLANCE);
    }
    false
}

/// What a strip sees in its window.
#[derive(Debug, PartialEq)]
enum Sight {
    /// With the ID of the window, like the next one.
    Sessions(String),
    Nobody(String),
    /// Its own block does not exist.
    Gone,
    /// Rex gave no answer, or no window shows the strip. Neither says anything about the sessions.
    Unknown,
}

fn look(
    store: &Store,
    pane: &Pane,
    reader: &mut Reader,
    state: &mut State,
    cancelled: &AtomicBool,
) -> Sight {
    let Some(rex) = Rex::of(pane, cancelled) else {
        return Sight::Unknown;
    };
    let window = match rex.whereabouts() {
        Whereabouts::Window(window) => window,
        Whereabouts::Gone => return Sight::Gone,
        Whereabouts::NoWindow | Whereabouts::Unknown => return Sight::Unknown,
    };
    let Some(blocks) = rex.blocks(&window) else {
        return Sight::Unknown;
    };
    // Read after Rex answered, so that a session that just started counts.
    if reader.poll() {
        *state = State::fold(reader.logs());
    }
    let (now, Some(device)) = (store::now(), store.known_device()) else {
        return Sight::Unknown;
    };
    let is_live = |host: &str, session: &str| state.is_live(&device, host, session, now);
    let Ok(panes) = store.panes_of(is_live) else {
        return Sight::Unknown;
    };
    let is_here = |pane: &Pane| match pane {
        Pane::Rex { block, .. } => blocks.iter().any(|b| b.id == *block),
        Pane::Tmux { .. } | Pane::Cmux { .. } => false,
    };
    if panes.iter().any(is_here) {
        Sight::Sessions(window)
    } else {
        Sight::Nobody(window)
    }
}

/// Writes down how this strip is, if that is news.
fn note(store: &Store, strip: Strip) -> io::Result<()> {
    if load(store)?.contains(&strip) {
        return Ok(());
    }
    let _lock = store.lock_strips(NOTING)?;
    save(store, &with(load(store)?, strip))
}

/// Since when a strip has been without a session, without a doubt in between.
#[derive(Default)]
struct Grace(Option<Instant>);

impl Grace {
    /// For how long there has been nobody.
    fn alone(&mut self, sight: &Sight, now: Instant) -> Duration {
        if !matches!(sight, Sight::Nobody(_)) {
            self.0 = None;
            return Duration::ZERO;
        }
        now.duration_since(*self.0.get_or_insert(now))
    }
}

/// Leaving without a word would look as if the user had closed the strip, so it waits longer for that.
fn may_leave(alone: Duration, is_noted: bool) -> bool {
    alone >= if is_noted { GRACE } else { LONGEST_ALONE }
}

/// Lets strips open on this device, also where the user closed one.
pub fn on(store: &Store) -> io::Result<()> {
    let _lock = store.lock_strips(OPENING)?;
    let mut strips = load(store)?;
    strips.retain(|s| s.state != Condition::Dismissed);
    // Those that are still there must be recognized, whatever they are called now. Those that are not
    // went with `off`, or the user closed them before this.
    for strip in &mut strips {
        strip.state = Condition::Leaving;
    }
    save(store, &strips)?;
    store.turn_strip_on()?;
    say("The strip is on. In Rex, it opens below an agent session with the session's next event.")
}

pub fn off(store: &Store) -> io::Result<()> {
    store.turn_strip_off()?;
    say("The strip is off. Strips that are open close within seconds.")
}

pub fn status(store: &Store) -> io::Result<()> {
    say(if store.is_strip_on() {
        "The strip is on. Turn it off with `buddy strip off`."
    } else {
        "The strip is off. Turn it on with `buddy strip on`."
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(window: &str, block: &str, state: Condition) -> Strip {
        Strip {
            window: window.into(),
            block: block.into(),
            state,
        }
    }

    fn block(id: &str, label: &str) -> Block {
        Block {
            id: id.into(),
            label: label.into(),
        }
    }

    #[test]
    fn a_window_gets_a_strip_unless_it_has_one_or_the_user_closed_it() {
        use Condition::{Dismissed, Leaving, Open};
        let agent = || block("agent", "shell");
        let known = |state| vec![strip("w", "s", state)];
        let gone = [agent()];
        let shown = [agent(), block("s", "renamed")];
        let dismissed = strip("w", "s", Dismissed);
        for (strips, blocks, expected) in [
            (vec![], &gone, Step::Open),
            (known(Leaving), &gone, Step::Open),
            (known(Open), &gone, Step::Dismiss(dismissed)),
            (known(Dismissed), &gone, Step::Nothing),
            // The one in another window says nothing about this one.
            (vec![strip("other", "s", Dismissed)], &gone, Step::Open),
        ] {
            assert_eq!(next_step(&strips, "w", blocks), expected, "{strips:?}");
        }
        for state in [Open, Leaving, Dismissed] {
            assert_eq!(next_step(&known(state), "w", &shown), Step::Nothing);
        }
        // Without an entry, the label tells.
        let labelled = [agent(), block("s", LABEL)];
        assert_eq!(next_step(&[], "w", &labelled), Step::Nothing);
    }

    #[test]
    fn a_strip_has_one_entry_and_the_list_stays_short() {
        let open = |window: &str, block: &str| strip(window, block, Condition::Open);
        let moved = with(vec![open("a", "1"), open("b", "2")], open("b", "1"));
        assert_eq!(moved, [open("b", "1")]);
        let many = (0..=WINDOWS).fold(Vec::new(), |strips, n| {
            with(strips, open(&n.to_string(), &n.to_string()))
        });
        assert_eq!(many.len(), WINDOWS);
        assert_eq!(many[0].window, "1");
    }

    #[test]
    fn the_time_alone_starts_over_with_every_doubt() {
        let start = Instant::now();
        let mut grace = Grace::default();
        let nobody = || Sight::Nobody("w".into());
        for (second, sight, alone) in [
            (0, nobody(), 0),
            (9, nobody(), 9),
            // A session came back.
            (10, Sight::Sessions("w".into()), 0),
            (12, nobody(), 0),
            // Rex did not answer.
            (20, Sight::Unknown, 0),
            (23, nobody(), 0),
            (33, nobody(), 10),
        ] {
            let now = start + Duration::from_secs(second);
            assert_eq!(grace.alone(&sight, now), Duration::from_secs(alone));
        }
    }

    #[test]
    fn a_strip_that_cannot_say_that_it_leaves_stays_for_a_minute() {
        for (seconds, is_noted, leaves) in [
            (9, true, false),
            (10, true, true),
            (59, false, false),
            (60, false, true),
        ] {
            assert_eq!(may_leave(Duration::from_secs(seconds), is_noted), leaves);
        }
    }

    #[test]
    fn the_share_gives_eight_rows_and_leaves_the_agent_most_of_a_low_pane() {
        for (rows, percent) in [(66, 13), (40, 20), (24, 34), (12, 40), (1, 40), (5000, 1)] {
            assert_eq!(share(Some(rows)), percent, "{rows}");
        }
        assert_eq!(share(None), USUAL_SHARE);
        assert_eq!(share(Some(0)), USUAL_SHARE);
    }
}
