//! The live view: follows the event logs, draws the beach and opens bottles.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, IsTerminal, Write};
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{self, Event as Input, KeyCode, KeyEvent, KeyModifiers};
use ratatui::crossterm::execute;
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag;

use crate::beach::{self, Boats, Body, Bottle, LEVEL_STEPS, Level, Scene};
use crate::choice::{self, choose};
use crate::daylight::TimeOfDay;
use crate::events::{Event, State};
use crate::hatch::DEFAULT_NAME;
use crate::identity::Buddy;
use crate::journal::{Days, Journal};
use crate::open::{self, Place};
use crate::pane::Jumper;
use crate::progression::{Progress, Rises};
use crate::species::Species;
use crate::sprite::Sprite;
use crate::store::{self, Reader, Store};
use crate::strip::Tending;
use crate::sync::Receiving;

/// Milliseconds between two pictures of the full beach, of a quiet pane, and of a quiet pane with a pet of
/// the user's own, whose frames are 250 ms apart. Looking just as rarely would now and then miss one.
const PAUSES: [u64; 3] = [100, 250, 125];
/// How often to look for new events.
const POLL: Duration = Duration::from_millis(250);
/// Seconds an opened bottle's text stays when no key is pressed.
const READING: f32 = 8.0;
/// Seconds a new level is announced.
const MOMENT: f32 = 10.0;
/// How often the guard looks at the terminal and the stop flag.
const TICK: Duration = Duration::from_millis(50);
/// How long the loop may take to leave after a signal. It wakes at least every 250 ms.
const GRACE: Duration = Duration::from_millis(400);
/// How long the guard may take to restore a terminal that might be frozen.
const RESTORE: Duration = Duration::from_millis(100);

/// `species` and `pet` are what the user asked for, see `choose`. `is_strip` tells that Buddy opened this view beside agent sessions, so it leaves with them.
pub fn run(species: Option<Species>, pet: Option<&str>, is_strip: bool) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        // Nothing is drawn here, but a pet that is chosen in vain should not stay a secret. A strip has
        // nobody to tell.
        if !is_strip {
            explain(choose(Store::from_env().as_ref(), pet, species).why);
        }
        return match write!(io::stdout(), "{}", report()) {
            // The reader left early, which is fine.
            Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
            result => result,
        };
    }
    // Leave through the loop when killed, so the terminal is restored.
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [
        SIGINT,
        SIGTERM,
        #[cfg(unix)]
        signal_hook::consts::SIGHUP,
    ] {
        flag::register(signal, Arc::clone(&stop))?;
    }

    let start = Instant::now();
    let mut watch = Watch::new(Store::from_env());
    if is_strip && let Some(store) = Store::from_env() {
        lock(&watch.helpers).tending = Tending::start(store, Arc::clone(&stop), || {
            let (_, rows) = ratatui::crossterm::terminal::size().ok()?;
            Some(rows.into())
        });
    }
    let helpers = Arc::clone(&watch.helpers);
    let (guarded, asked) = (Arc::clone(&helpers), Arc::clone(&stop));
    thread::Builder::new().spawn(move || guard(&asked, &guarded))?;
    let choice = choose(watch.store.as_ref(), pet, species);
    let mut own = choice.own.map(|(_, pet)| Sprite::new(pet));
    let mut view = |terminal: &mut ratatui::DefaultTerminal| -> io::Result<()> {
        while !stop.load(Ordering::Relaxed) {
            let t = start.elapsed().as_secs_f32();
            watch.clock.look(store::now(), |now| {
                (store::time_of_day(now), store::days(now))
            });
            watch.look_out(t);
            // `draw` would do this only after the boats have their places, so the number of those
            // without a boat could be that of the size before.
            terminal.autoresize()?;
            watch.moor(beach::boat_room(terminal.get_frame().area()));
            let scene = watch.scene(t);
            let look = species.or(watch.hatched).unwrap_or_default().look();
            let has_own = own.is_some();
            let area = terminal
                .draw(|frame| {
                    let area = frame.area();
                    let body = match &mut own {
                        Some(own) => {
                            Body::Own(own.picture(scene.mood, start.elapsed(), beach::room(area)))
                        }
                        None => Body::Species(look),
                    };
                    beach::render(area, frame.buffer_mut(), t, body, &scene);
                })?
                .area;
            let pause = match (beach::is_quiet(area), has_own) {
                (false, _) => PAUSES[0],
                (true, false) => PAUSES[1],
                (true, true) => PAUSES[2],
            };
            if event::poll(Duration::from_millis(pause))?
                && let Input::Key(key) = event::read()?
                && key.is_press()
            {
                if is_quit(key) {
                    break;
                }
                let t = start.elapsed().as_secs_f32();
                watch.press(key.code == KeyCode::Enter, t);
            }
        }
        Ok(())
    };
    let mut terminal = ratatui::try_init();
    let result = match &mut terminal {
        Ok(terminal) => view(terminal),
        Err(e) => Err(io::Error::other(e.to_string())),
    };
    if hung_up(&io::stdin()) {
        // The guard has not noticed yet. Restoring would fail and panic, as stderr is gone too.
        lock(&helpers).stop();
        process::exit(0);
    }
    ratatui::restore();
    // On the view itself it would leave a mess. Nobody reads what a strip leaves behind.
    if !is_strip {
        explain(choice.why);
    }
    result
}

fn explain(why: Option<String>) {
    if let Some(why) = why {
        // Nothing helps if stderr is closed.
        let _ = writeln!(io::stderr(), "buddy watch: {why}");
    }
}

/// Ends the process when the loop cannot. Crossterm reads a closed terminal forever, waits for the
/// rest of an incomplete key without a limit, and a frozen pane blocks drawing.
fn guard(stop: &AtomicBool, helpers: &Mutex<Helpers>) {
    let mut asked = None;
    let gone = loop {
        // Waiting in `poll` instead would miss a hangup on macOS once a key was pressed.
        thread::sleep(TICK);
        if hung_up(&io::stdin()) {
            break true;
        }
        if stop.load(Ordering::Relaxed) && asked.get_or_insert_with(Instant::now).elapsed() > GRACE
        {
            break false;
        }
    };
    // Kept locked until the end, so no other jump starts.
    let mut helpers = lock(helpers);
    helpers.stop();
    if !gone {
        let (done, restored) = channel();
        // The blocked loop may hold stdout, so this may never finish.
        thread::spawn(move || {
            let _ = ratatui::try_restore();
            let _ = execute!(io::stdout(), Show);
            let _ = done.send(());
        });
        let _ = restored.recv_timeout(RESTORE);
    }
    process::exit(0);
}

/// Whether the other end of a terminal or pipe is closed.
#[cfg(unix)]
pub fn hung_up(end: &impl std::os::fd::AsFd) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    let mut fds = [PollFd::new(end, PollFlags::HUP)];
    poll(&mut fds, Some(&Timespec::default())).is_ok() && fds[0].revents().contains(PollFlags::HUP)
}

#[cfg(not(unix))]
pub fn hung_up<T>(_: &T) -> bool {
    false
}

/// What runs commands of the terminal beside the loop.
#[derive(Default)]
struct Helpers {
    jumper: Jumper,
    /// Only in a strip.
    tending: Option<Tending>,
}

impl Helpers {
    /// Returns once none of their commands is left.
    fn stop(&mut self) {
        self.jumper.stop();
        self.tending = None;
    }
}

fn lock(helpers: &Mutex<Helpers>) -> MutexGuard<'_, Helpers> {
    helpers.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_quit(key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => true,
        KeyCode::Char('c') => key.modifiers.contains(KeyModifiers::CONTROL),
        _ => false,
    }
}

/// Plain text for scripts and terminals without a live view. It opens nothing.
fn report() -> String {
    let (mut state, mut own) = (State::default(), None);
    let mut name = DEFAULT_NAME.to_string();
    if let Some(store) = Store::from_env() {
        let mut reader = store.reader();
        reader.poll();
        state = State::fold(reader.logs());
        own = store.own_device();
        if let Some(buddy) = Buddy::find(reader.logs()) {
            name = buddy.name.into();
        }
    }
    let now = store::now();
    let lines: String = state
        .bottles(now)
        .iter()
        .map(|bottle| bottle.lines(now, own.as_ref())[0].clone() + "\n")
        .collect();
    if lines.is_empty() {
        return format!("{name} is enjoying the sunshine on the beach.\n");
    }
    lines
}

struct Watch {
    store: Option<Store>,
    reader: Option<Reader>,
    last_read: Option<Instant>,
    receiving: Receiving,
    /// The species of the Buddy in the logs. It can arrive or change with a sync.
    hatched: Option<Species>,
    state: State,
    progress: Progress,
    rises: Rises,
    /// The level that was reached last and when that stops being news.
    risen: Option<(u64, f32)>,
    berths: Berths,
    moorings: Moorings,
    /// The text on screen and when it goes away.
    message: Option<(Vec<String>, f32)>,
    clock: Clock,
    journal: Journal,
    /// The days for which `journal` was counted.
    counted: Days,
    /// The event whose text was shown last.
    shown: Option<String>,
    /// Shared with the guard, which has to stop them when the loop cannot.
    helpers: Arc<Mutex<Helpers>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        lock(&self.helpers).stop();
    }
}

impl Watch {
    fn new(store: Option<Store>) -> Self {
        Self {
            reader: store.as_ref().map(Store::reader),
            store,
            last_read: None,
            receiving: Receiving::default(),
            hatched: None,
            state: State::default(),
            progress: Progress::default(),
            rises: Rises::default(),
            risen: None,
            berths: Berths::default(),
            moorings: Moorings::default(),
            message: None,
            clock: Clock::default(),
            journal: Journal::default(),
            counted: Days::default(),
            shown: None,
            helpers: Arc::default(),
        }
    }

    fn look_out(&mut self, t: f32) {
        if self.last_read.is_some_and(|read| read.elapsed() < POLL) {
            return;
        }
        // Bottles from before the view opened already lie on the sand.
        let arrival = self.last_read.map(|_| t);
        self.last_read = Some(Instant::now());
        if let Some(store) = &self.store {
            self.receiving.keep_up(store);
        }
        if let Some(reader) = &mut self.reader {
            let is_new = reader.poll();
            if is_new {
                self.hatched = Buddy::find(reader.logs()).map(|buddy| buddy.species);
                self.state = State::fold(reader.logs());
                self.progress = Progress::fold(reader.logs());
            }
            // The tide takes the castle at midnight, without any news.
            if is_new || self.counted != self.clock.days {
                self.journal = Journal::fold(reader.logs(), &self.clock.days);
                self.counted = self.clock.days;
            }
        }
        if self.rises.see(self.progress.level) {
            self.risen = Some((self.progress.level, t + MOMENT));
        }
        self.berths
            .update(&self.state.bottles(store::now()), arrival);
    }

    /// Gives every session that works its boat, as far as there is `room`.
    fn moor(&mut self, room: usize) {
        self.moorings.update(self.state.at_work(store::now()), room);
    }

    fn scene(&self, t: f32) -> Scene {
        let now = store::now();
        Scene {
            time: self.clock.time,
            mood: choice::mood(&self.state, now),
            bottles: self.berths.bottles(&self.state.bottles(now)),
            message: match &self.message {
                Some((lines, until)) if t < *until => lines.clone(),
                _ => Vec::new(),
            },
            level: Some(Level {
                number: self.progress.level,
                steps: self.progress.steps(LEVEL_STEPS),
                is_new: self
                    .risen
                    .is_some_and(|(level, until)| level == self.progress.level && t < until),
            }),
            boats: self.moorings.boats(),
            journal: self.journal,
        }
    }

    fn press(&mut self, enter: bool, t: f32) {
        let reading = self.message.take().is_some_and(|(_, until)| t < until);
        if !enter {
            return;
        }
        let now = store::now();
        let previous = self.shown.as_deref().filter(|_| reading);
        let opened = match &self.store {
            Some(store) => open::open_next(store, &self.state, now, previous),
            None => Ok(None),
        };
        let lines = match &opened {
            Ok(Some(opened)) => opened.lines.clone(),
            Err(e) => vec![format!("could not open the bottle: {e}")],
            Ok(None) if reading => return,
            Ok(None) => {
                let calm = "nothing waiting".to_string();
                match self.state.working(now) {
                    0 => vec![calm],
                    n => vec![format!("{calm} · {n} working"), calm],
                }
            }
        };
        // An earlier jump must not pull the user away from this text, wherever it leads.
        lock(&self.helpers).jumper.cancel();
        self.shown = None;
        if let Ok(Some(opened)) = opened {
            if let Place::Pane { pane, .. } = opened.place {
                lock(&self.helpers).jumper.jump(pane);
            }
            self.shown = Some(opened.event.id);
        }
        self.message = Some((lines, t + READING));
        // Read the new event back before the next frame.
        self.last_read = self.last_read.and_then(|read| read.checked_sub(POLL));
    }
}

/// The time of day and the days, looked up once a minute.
#[derive(Default)]
struct Clock {
    minute: Option<u64>,
    /// Noon where the time zone cannot be found.
    time: TimeOfDay,
    /// Those of UTC where the time zone cannot be found.
    days: Days,
}

impl Clock {
    fn look(&mut self, now: u64, local: impl Fn(u64) -> (Option<TimeOfDay>, Option<Days>)) {
        let minute = now / 60_000;
        if self.minute.replace(minute) != Some(minute) {
            let (time, days) = local(now);
            self.time = time.unwrap_or_default();
            self.days = days.unwrap_or_else(|| Days::utc(now));
        }
    }
}

/// Where each bottle lies and when it drifted in, so the others stay put as they come and go.
#[derive(Default)]
struct Berths(BTreeMap<String, (usize, Option<f32>)>);

impl Berths {
    fn update(&mut self, bottles: &[&Event], arrival: Option<f32>) {
        self.0.retain(|id, _| bottles.iter().any(|b| b.id == *id));
        for bottle in bottles {
            if !self.0.contains_key(&bottle.id) {
                let taken = |slot: &usize| self.0.values().any(|(other, _)| other == slot);
                let slot = (0..).find(|slot| !taken(slot)).unwrap_or_default();
                self.0.insert(bottle.id.clone(), (slot, arrival));
            }
        }
    }

    fn bottles(&self, bottles: &[&Event]) -> Vec<Bottle> {
        bottles
            .iter()
            .filter_map(|bottle| {
                let &(slot, arrival) = self.0.get(&bottle.id)?;
                Some(Bottle {
                    urgent: bottle.needs_you(),
                    slot,
                    arrival,
                })
            })
            .collect()
    }
}

/// Device, host and ID of a session.
type Session = (String, String, String);

/// Which boat belongs to which session, so the others stay put as they come and go.
#[derive(Default)]
struct Moorings {
    slots: BTreeMap<Session, usize>,
    more: usize,
}

impl Moorings {
    fn update<'a>(&mut self, working: impl Iterator<Item = &'a Event>, room: usize) {
        let working: Vec<Session> = working
            .map(|event| {
                (
                    event.device.clone(),
                    event.host.clone(),
                    event.session.clone(),
                )
            })
            .collect();
        self.slots
            .retain(|session, slot| *slot < room && working.contains(session));
        for session in &working {
            if self.slots.len() == room {
                break;
            }
            if !self.slots.contains_key(session) {
                // Its own place if that is free, else the next one.
                let wanted = hash(session) as usize % room;
                let taken = |slot: &usize| self.slots.values().any(|other| other == slot);
                let mut slots = (0..room).map(|i| (wanted + i) % room);
                if let Some(slot) = slots.find(|slot| !taken(slot)) {
                    self.slots.insert(session.clone(), slot);
                }
            }
        }
        self.more = working.len() - self.slots.len();
    }

    fn boats(&self) -> Boats {
        Boats {
            slots: self.slots.values().copied().collect(),
            more: self.more,
        }
    }
}

/// The same number for the same session in every run, by FNV-1a.
fn hash((device, host, session): &Session) -> u32 {
    let bytes = [device, host, session]
        .into_iter()
        .flat_map(|part| part.bytes().chain([0]));
    bytes.fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Kind, SCHEMA};
    use crate::journal::Shell;
    use crate::pet::Mood;
    use tempfile::tempdir;

    fn record(watch: &Watch, session: usize, kind: Kind) {
        record_at(watch, session, kind, store::now());
    }

    fn record_at(watch: &Watch, session: usize, kind: Kind, at: u64) {
        let event = Event {
            schema: SCHEMA,
            id: store::new_id(),
            device: "a".into(),
            device_label: "test".into(),
            at,
            host: "claude".into(),
            session: session.to_string(),
            project: "buddy".into(),
            kind,
        };
        watch.store.as_ref().unwrap().append(&event).unwrap();
    }

    /// Looks at the logs at `t`, however soon after the last time.
    fn look(watch: &mut Watch, t: f32) -> Scene {
        watch.last_read = watch.last_read.and_then(|read| read.checked_sub(POLL));
        watch.look_out(t);
        watch.scene(t)
    }

    fn level(scene: &Scene) -> (u64, u64, bool) {
        let level = scene.level.as_ref().unwrap();
        (level.number, level.steps, level.is_new)
    }

    /// The session of each boat, by its slot.
    fn boats(watch: &mut Watch, room: usize) -> (BTreeMap<usize, String>, usize) {
        look(watch, 1.0);
        watch.moor(room);
        let boats = watch.scene(1.0).boats;
        let named = watch.moorings.slots.iter();
        let slots: BTreeMap<_, _> = named.map(|((.., id), slot)| (*slot, id.clone())).collect();
        assert_eq!(boats.slots.len(), slots.len(), "two boats in one place");
        assert!(boats.slots.iter().all(|slot| *slot < room));
        (slots, boats.more)
    }

    #[test]
    fn every_working_session_has_a_boat_that_stays_in_its_place() {
        let dir = tempdir().unwrap();
        let store = || Some(Store::at(dir.path().join("home")));
        let mut watch = Watch::new(store());
        assert_eq!(boats(&mut watch, 5), (BTreeMap::new(), 0));
        let mut before = BTreeMap::new();
        for count in 1..=5 {
            record(&watch, count, Kind::Working);
            let (now, more) = boats(&mut watch, 5);
            assert_eq!((now.len(), more), (count, 0));
            assert!(before.iter().all(|(slot, id)| now.get(slot) == Some(id)));
            before = now;
        }
        // Too many for the sea. Nobody gives up a place for them.
        for session in 6..9 {
            record(&watch, session, Kind::Working);
        }
        assert_eq!(boats(&mut watch, 5), (before.clone(), 3));

        // Each of these takes a boat away, and one that had none gets the place.
        for (session, kind) in [(1, Kind::Finished), (2, Kind::Ended), (3, Kind::NeedsYou)] {
            record(&watch, session, kind);
            let (now, more) = boats(&mut watch, 5);
            assert_eq!((now.len(), more), (5, 3 - session));
            assert!(!now.values().any(|id| *id == session.to_string()));
            let left = before.iter().filter(|(_, id)| **id != session.to_string());
            assert!(left.into_iter().all(|(slot, id)| now.get(slot) == Some(id)));
            before = now;
        }
        record(&watch, 4, Kind::Finished);
        let (now, more) = boats(&mut watch, 5);
        assert_eq!((now.len(), more), (4, 0));

        // A smaller pane has fewer places, or none.
        assert_eq!(boats(&mut watch, 2).1, 2);
        assert_eq!(boats(&mut watch, 0), (BTreeMap::new(), 4));

        // A single session has the same place in every view.
        for session in 5..8 {
            record(&watch, session, Kind::Ended);
        }
        let one = boats(&mut watch, 5);
        assert_eq!((one.0.len(), one.1), (1, 0));
        assert_eq!(boats(&mut Watch::new(store()), 5), one);
    }

    #[test]
    fn the_time_of_day_is_looked_up_once_a_minute_and_is_noon_without_a_zone() {
        let looks = std::cell::Cell::new(0);
        let mut clock = Clock::default();
        let evening = TimeOfDay::parse("19:00");
        let local = Days::starting(std::array::from_fn(|i| i as u64));
        for (now, zone, looked, time) in [
            (60_000, evening, 1, evening),
            (60_100, None, 1, evening),
            (119_999, None, 1, evening),
            (120_000, None, 2, Some(TimeOfDay::NOON)),
            (180_000, evening, 3, evening),
        ] {
            clock.look(now, |_| {
                looks.set(looks.get() + 1);
                (zone, zone.map(|_| local))
            });
            assert_eq!((looks.get(), Some(clock.time)), (looked, time), "at {now}");
            let has_zone = time == evening;
            let days = if has_zone { local } else { Days::utc(now) };
            assert_eq!(clock.days, days, "at {now}");
        }
    }

    #[test]
    fn the_castle_is_gone_at_midnight_without_any_news() {
        let dir = tempdir().unwrap();
        let mut watch = Watch::new(Some(Store::at(dir.path().join("home"))));
        // Whenever this runs, the last moment of one day.
        const DAY: u64 = 24 * 60 * 60_000;
        let now = 20_000 * DAY - 1;
        for session in 0..10 {
            record_at(&watch, session, Kind::Finished, now);
        }
        watch.clock.days = Days::utc(now);
        let today = look(&mut watch, 0.0).journal;
        assert_eq!((today.castle(), today.shells()), (3, [None; 7]));
        watch.clock.days = Days::utc(now + 1);
        let next = look(&mut watch, 1.0).journal;
        assert_eq!(next.castle(), 0);
        assert_eq!(next.shells()[6], Some(Shell::Scallop));
    }

    #[test]
    fn a_new_level_is_announced_for_a_moment_beside_a_session_that_waits() {
        let dir = tempdir().unwrap();
        let mut watch = Watch::new(Some(Store::at(dir.path().join("home"))));
        for session in 0..10 {
            record(&watch, session, Kind::Finished);
        }
        // What was there before the view is no news.
        assert_eq!(level(&look(&mut watch, 0.0)), (2, 0, false));
        // Many at once, as from another device, are one moment.
        for session in 10..60 {
            record(&watch, session, Kind::Finished);
        }
        assert_eq!(level(&look(&mut watch, 1.0)), (4, 0, true));
        record(&watch, 99, Kind::NeedsYou);
        let scene = look(&mut watch, 2.0);
        assert_eq!(level(&scene), (4, 0, true));
        assert_eq!(scene.mood, Mood::Waiting);
        assert!(scene.bottles[0].urgent);
        assert_eq!(scene.bottles[0].arrival, Some(2.0));
        // More XP in the same level neither ends the moment nor makes it longer.
        for session in 60..65 {
            record(&watch, session, Kind::Finished);
        }
        assert_eq!(level(&look(&mut watch, 10.9)), (4, 1, true));
        assert_eq!(level(&look(&mut watch, 11.0)), (4, 1, false));
    }
}
