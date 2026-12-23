//! The live view: follows the event logs, draws the beach and opens bottles.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, IsTerminal, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event as Input, KeyCode, KeyEvent, KeyModifiers};
use signal_hook::consts::SIGTERM;
use signal_hook::flag;

use crate::beach::{self, Bottle, Scene};
use crate::events::{Event, Kind, SCHEMA, State};
use crate::pane::Jumper;
use crate::species::Species;
use crate::store::{self, Reader, Store};

/// How often to look for new events.
const POLL: Duration = Duration::from_millis(250);
/// Seconds an opened bottle's text stays when no key is pressed.
const READING: f32 = 8.0;

pub fn run(species: Species) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return match write!(io::stdout(), "{}", report()) {
            // The reader left early, which is fine.
            Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
            result => result,
        };
    }
    // Leave through the loop when killed, so the terminal is restored.
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [
        SIGTERM,
        #[cfg(unix)]
        signal_hook::consts::SIGHUP,
    ] {
        // A second signal exits at once, in case a frozen pane blocks the loop.
        flag::register_conditional_shutdown(signal, 1, Arc::clone(&stop))?;
        flag::register(signal, Arc::clone(&stop))?;
    }

    let start = Instant::now();
    let mut watch = Watch::new(Store::from_env());
    ratatui::run(|terminal| {
        while !stop.load(Ordering::Relaxed) {
            let t = start.elapsed().as_secs_f32();
            watch.look_out(t);
            let scene = watch.scene(t);
            let area = terminal
                .draw(|frame| {
                    beach::render(frame.area(), frame.buffer_mut(), t, species.look(), &scene);
                })?
                .area;
            let pause = if beach::is_quiet(area) { 250 } else { 100 };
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
    })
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
    let mut state = State::default();
    if let Some(store) = Store::from_env() {
        let mut reader = store.reader();
        reader.poll();
        state = State::fold(reader.logs());
    }
    let now = store::now();
    let lines: String = state
        .bottles(now)
        .iter()
        .map(|bottle| bottle.lines(now)[0].clone() + "\n")
        .collect();
    if lines.is_empty() {
        // shortcut: the name is fixed, read it from storage once `buddy hatch` exists
        return "Levey is enjoying the sunshine on the beach.\n".into();
    }
    lines
}

struct Watch {
    store: Option<Store>,
    reader: Option<Reader>,
    last_read: Option<Instant>,
    state: State,
    berths: Berths,
    /// The text on screen and when it goes away.
    message: Option<(Vec<String>, f32)>,
    /// The event whose text was shown last.
    shown: Option<String>,
    jumper: Jumper,
}

impl Watch {
    fn new(store: Option<Store>) -> Self {
        Self {
            reader: store.as_ref().map(Store::reader),
            store,
            last_read: None,
            state: State::default(),
            berths: Berths::default(),
            message: None,
            shown: None,
            jumper: Jumper::default(),
        }
    }

    fn look_out(&mut self, t: f32) {
        if self.last_read.is_some_and(|read| read.elapsed() < POLL) {
            return;
        }
        // Bottles from before the view opened already lie on the sand.
        let arrival = self.last_read.map(|_| t);
        self.last_read = Some(Instant::now());
        if let Some(reader) = &mut self.reader
            && reader.poll()
        {
            self.state = State::fold(reader.logs());
        }
        self.berths
            .update(&self.state.bottles(store::now()), arrival);
    }

    fn scene(&self, t: f32) -> Scene {
        let now = store::now();
        Scene {
            waving: self.state.needs_you(now),
            bottles: self.berths.bottles(&self.state.bottles(now)),
            message: match &self.message {
                Some((lines, until)) if t < *until => lines.clone(),
                _ => Vec::new(),
            },
        }
    }

    fn press(&mut self, enter: bool, t: f32) {
        let reading = self.message.take().is_some_and(|(_, until)| t < until);
        if !enter {
            return;
        }
        let now = store::now();
        let bottle = self.state.bottles(now).first().copied();
        let news = bottle.or_else(|| self.still_waiting(reading, now)).cloned();
        let opened = bottle.map_or(Ok(()), |bottle| self.open(bottle, now));
        let lines = match &news {
            Some(event) => match &opened {
                Ok(()) => event.lines(now),
                Err(e) => vec![format!("could not open the bottle: {e}")],
            },
            None if reading => return,
            None => {
                let calm = "nothing waiting".to_string();
                match self.state.working(now) {
                    0 => vec![calm],
                    n => vec![format!("{calm} · {n} working"), calm],
                }
            }
        };
        // An earlier jump must not pull the user away from this text, wherever it leads.
        self.jumper.cancel();
        if let Some(event) = &news
            && opened.is_ok()
        {
            self.jump(event);
        }
        self.shown = news.map(|event| event.id);
        self.message = Some((lines, t + READING));
        // Read the new event back before the next frame.
        self.last_read = self.last_read.and_then(|read| read.checked_sub(POLL));
    }

    /// A session that waits although its bottle was opened. While the text of one is still
    /// on screen, the next one follows, so each of them can be reached.
    fn still_waiting(&self, reading: bool, now: u64) -> Option<&Event> {
        let waiting = self.state.waiting(now);
        let shown = self.shown.as_ref().filter(|_| reading);
        let next = shown
            .and_then(|id| waiting.iter().position(|event| event.id == *id))
            .map_or(0, |i| (i + 1) % waiting.len());
        waiting.get(next).copied()
    }

    /// Goes to the session's pane if the session lives on this device and its pane is known.
    ///
    /// Events may come from other devices. Nothing in them reaches the command, they only select
    /// one of the panes this device recorded itself.
    fn jump(&mut self, event: &Event) {
        if let Some(store) = &self.store
            && store.device().is_ok_and(|device| device == event.device)
            && let Some(pane) = store.pane(&event.host, &event.session)
        {
            self.jumper.jump(pane);
        }
    }

    fn open(&self, bottle: &Event, now: u64) -> io::Result<()> {
        let store = self.store.as_ref().ok_or(ErrorKind::NotFound)?;
        store.append(&Event {
            schema: SCHEMA,
            id: store::new_id(),
            device: store.device()?,
            device_label: store::device_label(),
            at: now,
            host: bottle.host.clone(),
            session: bottle.session.clone(),
            project: bottle.project.clone(),
            kind: Kind::Opened {
                bottle: bottle.id.clone(),
            },
        })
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
