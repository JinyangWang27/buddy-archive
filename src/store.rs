//! The data directory: this device's identity and the event logs of every device.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions, TryLockError};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::ops::Not;
use std::path::{self, Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::daylight::TimeOfDay;
use crate::events::{Event, Logs, OwnDevice};
use crate::journal::{Days, PAST};
use crate::pane::Pane;

/// How much of the log's end to search for a session's last state, so hooks stay fast.
const TAIL: u64 = 64 * 1024;
/// Sessions whose pane is remembered. The one without an event for the longest goes first.
const PANES: usize = 200;
/// Longest session ID a pane is remembered for.
const LONGEST_SESSION: usize = 256;
/// Longest name of a device or a Buddy in characters.
const LONGEST_NAME: usize = 32;
/// Longest file a device name is read from. Room for 32 characters of four bytes and some space.
const LONGEST_NAME_FILE: u64 = 256;

/// How long a hook waits for the pane record. It must not hang because another one does.
const HOOK_PATIENCE: Duration = Duration::from_millis(200);
/// How long a sync waits for another one, which may have started by itself.
const SYNC_PATIENCE: Duration = Duration::from_secs(5);
/// How long `buddy hatch` and `buddy rename` wait for another one, which only has to read the logs and add a line.
const HATCH_PATIENCE: Duration = Duration::from_secs(5);

/// Where a session of this device lives. It stays on the device.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Place {
    host: String,
    session: String,
    #[serde(flatten)]
    seat: Seat,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Seat {
    Known(KnownPane),
    /// No pane is known yet, and the hook that wrote this ID looks for one. Whatever a later hook decides
    /// replaces the ID, and then the search is out of date. Older versions skip such an entry. It stays
    /// only if the hook was stopped.
    Searched {
        search: String,
    },
}

impl Seat {
    fn known(self) -> Option<KnownPane> {
        match self {
            Self::Known(known) => Some(known),
            Self::Searched { .. } => None,
        }
    }
}

/// A pane on record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownPane {
    #[serde(flatten)]
    pub pane: Pane,
    /// Whether it was found by the working directory of the session and could be another one's. Older
    /// versions ignore this field.
    #[serde(default, skip_serializing_if = "Not::not")]
    pub inferred: bool,
}

impl KnownPane {
    /// The pane that the session's own terminal names.
    pub fn certain(pane: Pane) -> Self {
        let inferred = false;
        Self { pane, inferred }
    }

    /// A pane that was found by the session's working directory.
    pub fn inferred(pane: Pane) -> Self {
        let inferred = true;
        Self { pane, inferred }
    }
}

/// Keeps the latest panes, and as many searches. They are counted apart, so that a search never pushes
/// out a pane, and a full record of panes no search.
fn drop_oldest(places: &mut Vec<Place>) {
    for is_known in [true, false] {
        let is_such = |p: &Place| matches!(p.seat, Seat::Known(_)) == is_known;
        let count = places.iter().filter(|p| is_such(p)).count();
        let mut excess = count.saturating_sub(PANES);
        places.retain(|p| {
            let is_excess = excess > 0 && is_such(p);
            excess -= usize::from(is_excess);
            !is_excess
        });
    }
}

pub struct Store {
    home: PathBuf,
}

impl Store {
    pub fn from_env() -> Option<Self> {
        let set = |name| env::var_os(name).filter(|value: &OsString| !value.is_empty());
        let home = if let Some(home) = set("BUDDY_HOME") {
            home.into()
        } else if cfg!(target_os = "macos") {
            env::home_dir()?.join("Library/Application Support/buddy")
        } else if cfg!(windows) {
            // The same for a program that Git Bash starts and one that PowerShell starts.
            let local = set("LOCALAPPDATA").map(PathBuf::from);
            let local = local.or_else(|| Some(env::home_dir()?.join("AppData/Local")));
            local?.join("buddy")
        } else if let Some(data) = set("XDG_DATA_HOME") {
            PathBuf::from(data).join("buddy")
        } else {
            env::home_dir()?.join(".local/share/buddy")
        };
        Some(Self { home })
    }

    #[cfg(test)]
    pub fn at(home: PathBuf) -> Self {
        Self { home }
    }

    /// The only directory that may ever leave the device.
    fn events(&self) -> PathBuf {
        self.home.join("events")
    }

    fn log(&self, device: &str) -> PathBuf {
        self.events().join(format!("{device}.jsonl"))
    }

    /// This device's ID, created on first use. It stays outside `events/`.
    pub fn device(&self) -> io::Result<String> {
        let path = self.home.join("device-id");
        if !path.exists() {
            fs::create_dir_all(&self.home)?;
            // Linking a finished file lets exactly one of several first runs win.
            let draft = self.home.join(format!("device-id.{}", Uuid::new_v4()));
            fs::write(&draft, Uuid::new_v4().to_string())?;
            let linked = fs::hard_link(&draft, &path);
            let _ = fs::remove_file(&draft);
            match linked {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
        }
        self.read_device()
    }

    /// This device's ID if it has one. Creates nothing.
    pub fn known_device(&self) -> Option<String> {
        self.read_device().ok()
    }

    /// This device and its name of now. `None` without an ID, and then no event is its own. Creates
    /// nothing. The name can change at any time, so ask again for every look.
    pub fn own_device(&self) -> Option<OwnDevice> {
        let id = self.known_device()?;
        let name = self.device_name(&id);
        Some(OwnDevice { id, name })
    }

    fn read_device(&self) -> io::Result<String> {
        let id = fs::read_to_string(self.home.join("device-id"))?;
        Uuid::parse_str(id.trim())
            .map(|id| id.to_string())
            .map_err(|_| io::Error::new(ErrorKind::InvalidData, "device-id is not a UUID"))
    }

    fn name_file(&self) -> PathBuf {
        self.home.join("device-name")
    }

    /// The name this device is shown under. Without a usable one from the user, it comes from the
    /// device ID and says nothing about the machine. Never fails, so that it cannot cost an event.
    pub fn device_name(&self, device: &str) -> String {
        let path = self.name_file();
        // Opening anything else than a file could block.
        let text = path.is_file().then(|| {
            let mut text = String::new();
            // A longer file holds no name, and is not worth reading to its end.
            let mut file = File::open(&path).ok()?.take(LONGEST_NAME_FILE + 1);
            file.read_to_string(&mut text).ok()?;
            (text.len() as u64 <= LONGEST_NAME_FILE).then_some(text)
        });
        text.flatten()
            .and_then(|text| parse_name(&text).ok())
            .unwrap_or_else(|| {
                let start: String = device.chars().take(4).collect();
                format!("device-{start}")
            })
    }

    /// Keeps a name that `parse_name` returned. It stays outside `events/`.
    pub fn set_device_name(&self, name: &str) -> io::Result<()> {
        fs::create_dir_all(&self.home)?;
        // Hooks see the old name or the new one, never a part.
        let draft = self.home.join(format!("device-name.{}", Uuid::new_v4()));
        let result = fs::write(&draft, name).and_then(|()| fs::rename(&draft, self.name_file()));
        if result.is_err() {
            let _ = fs::remove_file(&draft);
        }
        result
    }

    /// The last state this device recorded for a session, if it is recent enough to matter.
    pub fn last_state(&self, device: &str, host: &str, session: &str) -> Option<Event> {
        let mut file = File::open(self.log(device)).ok()?;
        let start = file.metadata().ok()?.len().saturating_sub(TAIL);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail).ok()?;
        tail.rsplit(|&b| b == b'\n')
            // What follows the last line break is unfinished, and readers ignore it too.
            .skip(1)
            .filter_map(Event::parse)
            .find(|e| e.host == host && e.session == session && e.kind.is_of_session())
    }

    /// Adds one line to the log of the device that wrote the event.
    pub fn append(&self, event: &Event) -> io::Result<()> {
        fs::create_dir_all(self.events())?;
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(self.log(&event.device))?;
        let mut line = Vec::new();
        // Close a line that an earlier write left unfinished, or this one is lost with it.
        let mut last = *b"\n";
        if file.metadata()?.len() > 0 {
            file.seek(SeekFrom::End(-1))?;
            file.read_exact(&mut last)?;
        }
        if last != *b"\n" {
            line.push(b'\n');
        }
        serde_json::to_writer(&mut line, event)?;
        line.push(b'\n');
        // One write in append mode keeps lines from concurrent hooks whole.
        if file.write(&line)? != line.len() {
            return Err(io::Error::new(ErrorKind::WriteZero, "event was cut short"));
        }
        Ok(())
    }

    /// A device's log as it is, empty if there is none.
    pub fn read_log(&self, device: &str) -> io::Result<Vec<u8>> {
        Ok(read_if_any(&self.log(device))?.unwrap_or_default())
    }

    /// Replaces the log of another device with a copy that arrived. Returns whether it differed. The
    /// caller checks the ID with `is_canonical_id` and holds the lock from `lock_sync`.
    pub fn replace_log(&self, device: &str, log: &[u8]) -> io::Result<bool> {
        let path = self.log(device);
        if read_if_any(&path)?.is_some_and(|old| old == log) {
            return Ok(false);
        }
        fs::create_dir_all(self.events())?;
        // Readers skip hidden files, and see the old log or the new one, never a part.
        let draft = self.events().join(format!(".{device}.new"));
        let result = fs::write(&draft, log).and_then(|()| fs::rename(&draft, path));
        if result.is_err() {
            let _ = fs::remove_file(&draft);
        }
        result.map(|()| true)
    }

    fn sync_file(&self) -> PathBuf {
        self.home.join("sync.json")
    }

    /// What `set_sync_setup` kept, if anything.
    pub fn sync_setup(&self) -> io::Result<Option<Vec<u8>>> {
        read_if_any(&self.sync_file())
    }

    /// Whether `sync_setup` would find anything. Costs a hook one look at the disk.
    pub fn has_sync_setup(&self) -> bool {
        self.sync_file().exists()
    }

    /// Remembers how to sync. An address can hold a token.
    pub fn set_sync_setup(&self, setup: &[u8]) -> io::Result<()> {
        self.replace_private(&self.sync_file(), setup)
    }

    /// Replaces a file that only the user may read. The caller holds the lock that belongs to it.
    fn replace_private(&self, path: &Path, content: &[u8]) -> io::Result<()> {
        let draft = path.with_extension("json.new");
        // One left by a run that was cut short might have other permissions.
        remove_if_any(fs::remove_file(&draft))?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let result = options
            .open(&draft)
            .and_then(|mut file| file.write_all(content))
            .and_then(|()| fs::rename(&draft, path));
        if result.is_err() {
            let _ = fs::remove_file(&draft);
        }
        result
    }

    pub fn forget_sync_setup(&self) -> io::Result<()> {
        remove_if_any(fs::remove_file(self.sync_file()))
    }

    fn sync_status_file(&self) -> PathBuf {
        self.home.join("sync-status.json")
    }

    /// What `set_sync_status` kept, if anything.
    pub fn sync_status(&self) -> io::Result<Option<Vec<u8>>> {
        read_if_any(&self.sync_status_file())
    }

    /// Remembers how the last syncs went.
    pub fn set_sync_status(&self, status: &[u8]) -> io::Result<()> {
        self.replace_private(&self.sync_status_file(), status)
    }

    pub fn forget_sync_status(&self) -> io::Result<()> {
        remove_if_any(fs::remove_file(self.sync_status_file()))
    }

    fn sync_request(&self) -> PathBuf {
        self.home.join("sync.wanted")
    }

    /// Leaves word that this device's log has something to send. Several requests are one.
    pub fn request_sync(&self) -> io::Result<()> {
        File::create(self.sync_request()).map(drop)
    }

    pub fn is_sync_requested(&self) -> bool {
        self.sync_request().exists()
    }

    /// Takes the request away and returns whether there was one. A run does this before it reads the
    /// log, so that whatever is recorded later asks again.
    pub fn take_sync_request(&self) -> io::Result<bool> {
        match fs::remove_file(self.sync_request()) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Where transports keep what they need between runs. All of it can be fetched again.
    pub fn sync_folder(&self) -> PathBuf {
        self.home.join("sync")
    }

    pub fn clear_sync_folder(&self) -> io::Result<()> {
        remove_if_any(fs::remove_dir_all(self.sync_folder()))
    }

    /// Held for a whole run, so that two never mix.
    pub fn lock_sync(&self) -> io::Result<File> {
        fs::create_dir_all(&self.home)?;
        self.lock("sync.lock", SYNC_PATIENCE)
            .map_err(|e| match e.kind() {
                ErrorKind::TimedOut => io::Error::new(e.kind(), "another `buddy sync` is running"),
                _ => e,
            })
    }

    /// Held by the one background process for as long as it runs. `None` if there is one already.
    pub fn lock_background_sync(&self) -> io::Result<Option<File>> {
        let file = File::create(self.home.join("sync-background.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    /// Held from looking for a Buddy until the new one is in the log.
    pub fn lock_hatch(&self) -> io::Result<File> {
        fs::create_dir_all(&self.home)?;
        self.lock("hatch.lock", HATCH_PATIENCE)
    }

    fn strip_switch(&self) -> PathBuf {
        self.home.join("strip-on")
    }

    /// Whether the user wants strips on this device. Costs a hook one look at the disk.
    pub fn is_strip_on(&self) -> bool {
        self.strip_switch().exists()
    }

    pub fn turn_strip_on(&self) -> io::Result<()> {
        File::create(self.strip_switch()).map(drop)
    }

    pub fn turn_strip_off(&self) -> io::Result<()> {
        remove_if_any(fs::remove_file(self.strip_switch()))
    }

    fn strips_file(&self) -> PathBuf {
        self.home.join("strips.json")
    }

    /// What `set_strips` kept, if anything.
    pub fn strips(&self) -> io::Result<Option<Vec<u8>>> {
        read_if_any(&self.strips_file())
    }

    /// Remembers the strips of this device. The caller holds the lock from `lock_strips`.
    pub fn set_strips(&self, strips: &[u8]) -> io::Result<()> {
        self.replace_private(&self.strips_file(), strips)
    }

    /// Held from looking for a strip until the new one is remembered, so that two never open at once.
    pub fn lock_strips(&self, patience: Duration) -> io::Result<File> {
        fs::create_dir_all(&self.home)?;
        self.lock("strips.lock", patience)
    }

    /// The data directory as a path that means the same in every working directory.
    pub fn absolute_home(&self) -> io::Result<PathBuf> {
        path::absolute(&self.home)
    }

    fn panes(&self) -> PathBuf {
        self.home.join("panes.json")
    }

    /// Latest last. A damaged file counts as empty, and the next events fill it again.
    fn places(&self) -> io::Result<Vec<Place>> {
        match fs::read(self.panes()) {
            Ok(text) => {
                // One by one, so that a terminal only a newer version knows costs just its own panes.
                let places: Vec<serde_json::Value> =
                    serde_json::from_slice(&text).unwrap_or_default();
                let known = |place| serde_json::from_value(place).ok();
                Ok(places.into_iter().filter_map(known).collect())
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// The pane this device recorded for one of its own sessions.
    ///
    /// The caller checks that the session belongs to this device. The names are only compared,
    /// because they may come from a synced log.
    pub fn pane(&self, host: &str, session: &str) -> Option<KnownPane> {
        let places = self.places().ok()?;
        let place = places
            .into_iter()
            .find(|p| p.host == host && p.session == session)?;
        place.seat.known().filter(|known| known.pane.is_valid())
    }

    /// The panes of those sessions of this device that `is_wanted` picks by host and session ID.
    pub fn panes_of(&self, is_wanted: impl Fn(&str, &str) -> bool) -> io::Result<Vec<Pane>> {
        let mut places = self.places()?;
        places.retain(|p| is_wanted(&p.host, &p.session));
        let known = places.into_iter().filter_map(|p| p.seat.known());
        Ok(known.map(|known| known.pane).collect())
    }

    /// Remembers where a session lives now, or forgets it when that is unknown.
    pub fn record_pane(&self, host: &str, session: &str, pane: Option<Pane>) -> io::Result<()> {
        let seat = pane.map(|pane| Seat::Known(KnownPane::certain(pane)));
        self.record(host, session, seat, None).map(|_| ())
    }

    /// Forgets the pane of a session until a hook has found it. The search is named by this ID, which has
    /// to be new. It begins before anything slow, so that searches begin in the order of their hooks.
    pub fn begin_search(&self, host: &str, session: &str, search: &str) -> io::Result<()> {
        let search = search.into();
        self.record(host, session, Some(Seat::Searched { search }), None)
            .map(|_| ())
    }

    /// Remembers the pane that this search found. Returns whether it did. Nothing changes if a hook that
    /// started later has decided about the session meanwhile.
    pub fn end_search(
        &self,
        host: &str,
        session: &str,
        search: &str,
        known: KnownPane,
    ) -> io::Result<bool> {
        self.record(host, session, Some(Seat::Known(known)), Some(search))
    }

    /// Ends a search that found nothing. A later decision about the session stays.
    pub fn cancel_search(&self, host: &str, session: &str, search: &str) -> io::Result<()> {
        self.record(host, session, None, Some(search)).map(|_| ())
    }

    /// Returns whether the record says so now. With `search`, only if that search is still on record.
    fn record(
        &self,
        host: &str,
        session: &str,
        seat: Option<Seat>,
        search: Option<&str>,
    ) -> io::Result<bool> {
        let place = seat
            .filter(|_| session.len() <= LONGEST_SESSION)
            .map(|seat| Place {
                host: host.into(),
                session: session.into(),
                seat,
            });
        let is_same = |p: &Place| p.host == host && p.session == session;
        let is_current = |places: &[Place]| match &place {
            Some(place) => places.last() == Some(place),
            None => !places.iter().any(is_same),
        };
        if search.is_none() && is_current(&self.places()?) {
            return Ok(true);
        }
        // Held until the end, so that hooks running at once do not undo each other.
        let _lock = self.lock("panes.lock", HOOK_PATIENCE)?;
        let mut places = self.places()?;
        if let Some(wanted) = search {
            let is_it =
                |p: &Place| matches!(&p.seat, Seat::Searched { search } if search == wanted);
            if !places.iter().any(|p| is_same(p) && is_it(p)) {
                return Ok(false);
            }
        }
        places.retain(|p| !is_same(p));
        places.extend(place);
        drop_oldest(&mut places);
        // Readers see the old file or the new one, never a part.
        let draft = self.home.join("panes.json.new");
        fs::write(&draft, serde_json::to_vec(&places)?)?;
        fs::rename(&draft, self.panes())?;
        Ok(true)
    }

    fn lock(&self, name: &str, patience: Duration) -> io::Result<File> {
        let file = File::create(self.home.join(name))?;
        let deadline = Instant::now() + patience;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(2));
                }
                Err(TryLockError::WouldBlock) => {
                    let text = format!("{name} is busy");
                    return Err(io::Error::new(ErrorKind::TimedOut, text));
                }
                Err(TryLockError::Error(e)) => return Err(e),
            }
        }
    }

    /// A file from the folder of a pet, or why there is none. The ID is checked by the caller. The name
    /// may come from the pet itself, so wherever it leads must be inside that folder.
    pub fn pet_file(&self, id: &str, name: &str, longest: u64) -> Result<Vec<u8>, String> {
        let explain = |e: io::Error| match e.kind() {
            ErrorKind::NotFound => "is missing",
            _ => "cannot be read",
        };
        let folder = fs::canonicalize(self.home.join("pets").join(id)).map_err(explain)?;
        let path = fs::canonicalize(folder.join(name)).map_err(explain)?;
        if !path.starts_with(&folder) {
            return Err("is outside its folder".into());
        }
        // Opening anything else than a file could block.
        if !path.is_file() {
            return Err("is not a file".into());
        }
        let mut content = Vec::new();
        let file = File::open(path).map_err(explain)?;
        file.take(longest + 1)
            .read_to_end(&mut content)
            .map_err(explain)?;
        if content.len() as u64 > longest {
            return Err("is too large".into());
        }
        Ok(content)
    }

    /// The names of the folders in `pets/`, sorted. They are only names, and may be no IDs.
    pub fn pets(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.home.join("pets")) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.'))
            .collect();
        names.sort();
        names
    }

    pub fn reader(&self) -> Reader {
        Reader {
            dir: self.events(),
            files: BTreeMap::new(),
            logs: Logs::new(),
        }
    }
}

pub fn new_id() -> String {
    Uuid::new_v4().to_string()
}

/// Whether a text has the shape of the IDs Buddy makes.
pub fn is_id(text: &str) -> bool {
    text.len() == 36 && Uuid::parse_str(text).is_ok()
}

/// Whether a text is an ID exactly as Buddy writes it. In capitals, a device ID would be another one with
/// the same file on many disks.
pub fn is_canonical_id(text: &str) -> bool {
    is_id(text) && !text.contains(|c: char| c.is_ascii_uppercase())
}

pub fn read_if_any(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// What was gone already is no failure.
fn remove_if_any(removed: io::Result<()>) -> io::Result<()> {
    removed.or_else(|e| match e.kind() {
        ErrorKind::NotFound => Ok(()),
        _ => Err(e),
    })
}

/// The name of a device or a Buddy without the space around it, or what is wrong with it.
pub fn parse_name(text: &str) -> Result<String, &'static str> {
    let name = text.trim();
    if name.is_empty() || name.chars().count() > LONGEST_NAME {
        return Err("expected 1 to 32 characters");
    }
    if name.contains(char::is_control) {
        return Err("control characters are not allowed");
    }
    Ok(name.into())
}

/// Milliseconds since the Unix epoch.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

/// The time of day on the clock of this device, or `None` where its time zone cannot be found.
pub fn time_of_day(now: u64) -> Option<TimeOfDay> {
    // To look at the beach at another time.
    let wanted = env::var("BUDDY_TIME").ok();
    if let Some(time) = wanted.as_deref().and_then(TimeOfDay::parse) {
        return Some(time);
    }
    // Unlike the C library, this reads the zone without a risk for other threads.
    time_in(TimeZone::try_system().ok()?, now)
}

/// Today and the days before on the calendar of this device, or `None` where its time zone cannot be found.
pub fn days(now: u64) -> Option<Days> {
    days_in(TimeZone::try_system().ok()?, now)
}

fn days_in(zone: TimeZone, now: u64) -> Option<Days> {
    let mut date = local(zone.clone(), now)?.date().tomorrow().ok()?;
    let mut starts = [0; PAST + 2];
    for start in starts.iter_mut().rev() {
        // Not always 0:00, some zones skip that hour when summer time begins.
        let midnight = date.to_zoned_datetime(zone.clone()).ok()?;
        *start = midnight.timestamp().as_millisecond().try_into().ok()?;
        date = date.yesterday().ok()?;
    }
    Some(Days::starting(starts))
}

fn local(zone: TimeZone, now: u64) -> Option<ZonedDateTime> {
    let now = Timestamp::from_millisecond(now.try_into().ok()?).ok()?;
    Some(now.to_zoned_datetime(zone))
}

fn time_in(zone: TimeZone, now: u64) -> Option<TimeOfDay> {
    let now = local(zone, now)?;
    let minutes = i32::from(now.hour()) * 60 + i32::from(now.minute());
    Some(TimeOfDay::from_minutes(minutes.try_into().ok()?))
}

/// Follows every log in `events/`, reading only what was added.
pub struct Reader {
    dir: PathBuf,
    files: BTreeMap<String, Position>,
    logs: Logs,
}

#[derive(Default)]
struct Position {
    file: Option<(u64, u64)>,
    offset: u64,
}

impl Reader {
    pub fn logs(&self) -> &Logs {
        &self.logs
    }

    /// Catches up with the directory. Returns whether anything changed. What cannot be read now is tried
    /// again on the next poll.
    pub fn poll(&mut self) -> bool {
        self.catch_up_all().0
    }

    /// Catches up like `poll`, and fails if anything that is there could not be read. The rest is known
    /// then all the same.
    pub fn read(&mut self) -> io::Result<()> {
        self.catch_up_all().1
    }

    fn catch_up_all(&mut self) -> (bool, io::Result<()>) {
        let explain =
            |what: &str, e: io::Error| io::Error::new(e.kind(), format!("cannot read {what}: {e}"));
        let entries = fs::read_dir(&self.dir).and_then(Iterator::collect::<io::Result<Vec<_>>>);
        let paths = match entries {
            Ok(entries) => entries.into_iter().map(|e| e.path()).collect(),
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            // Keep what is known until the directory can be read again.
            Err(e) => return (false, Err(explain("the event logs", e))),
        };
        let mut found = BTreeMap::new();
        for path in paths {
            if let Some(name) = log_name(&path) {
                found.insert(name, path);
            }
        }
        let before = self.logs.len();
        self.logs.retain(|name, _| found.contains_key(name));
        self.files.retain(|name, _| found.contains_key(name));
        let mut changed = self.logs.len() != before;
        let mut result = Ok(());
        for (name, path) in found {
            // Escaped, because a sync tool may have chosen the name.
            let file = format!("the event log {:?}", format!("{name}.jsonl"));
            match self.catch_up(name, &path) {
                Ok(is_new) => changed |= is_new,
                Err(e) => result = result.and(Err(explain(&file, e))),
            }
        }
        (changed, result)
    }

    fn catch_up(&mut self, name: String, path: &Path) -> io::Result<bool> {
        let mut file = File::open(path)?;
        let meta = file.metadata()?;
        let events = self.logs.entry(name.clone()).or_default();
        let position = self.files.entry(name).or_default();
        let mut changed = false;
        if meta.len() < position.offset || position.file != identity(&meta) {
            changed = !events.is_empty();
            events.clear();
            *position = Position {
                file: identity(&meta),
                offset: 0,
            };
        }
        if meta.len() == position.offset {
            return Ok(changed);
        }
        file.seek(SeekFrom::Start(position.offset))?;
        let mut added = Vec::new();
        file.read_to_end(&mut added)?;
        // The last line may still be on its way, so stop at the last line break.
        let complete = added.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        position.offset += complete as u64;
        let known = events.len();
        events.extend(
            added[..complete]
                .split(|&b| b == b'\n')
                .filter_map(Event::parse),
        );
        Ok(changed || events.len() != known)
    }
}

/// The name of a log without its extension. Hidden files are unfinished transfers.
fn log_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let name = name.strip_suffix(".jsonl")?;
    (!name.starts_with('.')).then(|| name.to_string())
}

/// Tells a replaced file from one that grew.
#[cfg(unix)]
fn identity(meta: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn identity(meta: &Metadata) -> Option<(u64, u64)> {
    let created = meta.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((created.as_secs(), created.subsec_nanos().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Kind, SCHEMA, State};
    use tempfile::{TempDir, tempdir};

    const NOW: u64 = 1_800_000_000_000;

    fn store() -> (TempDir, Store) {
        let dir = tempdir().unwrap();
        let home = dir.path().join("home");
        (dir, Store { home })
    }

    #[test]
    fn the_time_of_day_follows_the_zone_and_its_summer_time() {
        // 2027-01-15 08:00 and 2027-07-15 08:00 in UTC.
        let (winter, summer) = (1_800_000_000_000, 1_815_638_400_000);
        let berlin = "CET-1CEST,M3.5.0,M10.5.0/3";
        for (zone, now, time) in [
            ("UTC0", winter, "08:00"),
            (berlin, winter, "09:00"),
            (berlin, summer, "10:00"),
            ("IST-5:30", winter, "13:30"),
            ("XXX-16", winter, "00:00"),
            ("XXX8:01", winter, "23:59"),
        ] {
            let zone = TimeZone::posix(zone).unwrap();
            assert_eq!(time_in(zone, now), TimeOfDay::parse(time), "{time}");
        }
        assert_eq!(time_in(TimeZone::UTC, u64::MAX), None);
    }

    #[test]
    fn days_start_at_local_midnight_also_when_summer_time_changes() {
        const HOUR: u64 = 3_600_000;
        // 2027-03-28 and 2027-10-31, both 00:00 in Berlin, when summer time begins and ends there.
        let (spring, autumn) = (1_806_188_400_000, 1_824_933_600_000);
        let berlin = || TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        for (midnight, hours) in [(spring, 23), (autumn, 25)] {
            let next = midnight + hours * HOUR;
            // The seven days before, today and tomorrow.
            let of_day = std::array::from_fn(|i| midnight - (7 - (i as u64).min(7)) * 24 * HOUR);
            let mut on_the_day: [u64; 9] = of_day;
            on_the_day[8] = next;
            for now in [midnight, next - 1] {
                let days = days_in(berlin(), now);
                assert_eq!(days, Some(Days::starting(on_the_day)), "{now}");
            }
            let mut day_after = [0; 9];
            day_after[..8].copy_from_slice(&on_the_day[1..]);
            day_after[8] = next + 24 * HOUR;
            assert_eq!(days_in(berlin(), next), Some(Days::starting(day_after)));
        }
        // Without a rule for summer time, the zone only moves the days.
        assert_eq!(days_in(TimeZone::UTC, NOW), Some(Days::utc(NOW)));
        assert_ne!(days_in(berlin(), NOW), Some(Days::utc(NOW)));
        assert_eq!(days_in(TimeZone::UTC, u64::MAX), None);
    }

    #[test]
    fn a_pane_of_an_unknown_terminal_does_not_cost_the_others() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        let panes = r#"[
            {"host":"claude","session":"s1","terminal":"from-the-future","anything":1},
            {"host":"claude","session":"s2","terminal":"tmux","pane":"%3","socket":"SOCKET"},
            "not even an object"
        ]"#;
        fs::write(store.panes(), panes.replace("SOCKET", SOCKET)).unwrap();
        assert!(store.pane("claude", "s1").is_none());
        assert!(store.pane("claude", "s2").is_some());
    }

    fn event(device: &str, id: &str, kind: Kind) -> Event {
        Event {
            schema: SCHEMA,
            id: id.into(),
            device: device.into(),
            device_label: "test".into(),
            at: NOW,
            host: "claude".into(),
            session: device.into(),
            project: "buddy".into(),
            kind,
        }
    }

    fn line(event: &Event) -> String {
        serde_json::to_string(event).unwrap() + "\n"
    }

    fn bottles(reader: &Reader) -> Vec<String> {
        let state = State::fold(reader.logs());
        state.bottles(NOW).iter().map(|b| b.id.clone()).collect()
    }

    #[test]
    fn a_log_from_another_device_just_works_in_either_order() {
        let ask = event("a", "1", Kind::NeedsYou);
        let done = event("b", "2", Kind::Finished);
        let bottle = "1".to_string();
        let opened = event("b", "3", Kind::Opened { bottle });
        for order in [[&ask, &done, &opened], [&done, &opened, &ask]] {
            let (_dir, store) = store();
            let mut reader = store.reader();
            assert!(!reader.poll());
            for event in order {
                store.append(event).unwrap();
                assert!(reader.poll());
            }
            assert!(!reader.poll());
            assert_eq!(bottles(&reader), ["2"]);
            assert!(State::fold(reader.logs()).needs_you(NOW));
        }
    }

    #[test]
    fn malformed_lines_are_skipped_and_partial_ones_wait() {
        let (_dir, store) = store();
        fs::create_dir_all(store.events()).unwrap();
        let ask = line(&event("a", "1", Kind::NeedsYou));
        let (start, end) = ask.split_at(40);
        let garbage = format!("not json\n\n{{\"v\":1}}\n{start}");
        fs::write(store.log("a"), garbage).unwrap();
        let mut reader = store.reader();
        reader.poll();
        assert!(bottles(&reader).is_empty());
        let mut file = OpenOptions::new()
            .append(true)
            .open(store.log("a"))
            .unwrap();
        file.write_all(end.as_bytes()).unwrap();
        assert!(reader.poll());
        assert_eq!(bottles(&reader), ["1"]);
    }

    #[test]
    fn shrunk_replaced_and_removed_files_are_noticed() {
        let (_dir, store) = store();
        let ask = event("a", "1", Kind::NeedsYou);
        let work = event("a", "2", Kind::Working);
        store.append(&ask).unwrap();
        store.append(&work).unwrap();
        let mut reader = store.reader();
        reader.poll();
        assert!(bottles(&reader).is_empty());

        fs::write(store.log("a"), line(&ask)).unwrap();
        assert!(reader.poll());
        assert_eq!(bottles(&reader), ["1"]);

        let transfer = store.events().join(".a.tmp");
        let done = event("a", "3", Kind::Finished);
        fs::write(&transfer, line(&ask) + &line(&work) + &line(&done)).unwrap();
        fs::rename(&transfer, store.log("a")).unwrap();
        assert!(reader.poll());
        assert_eq!(bottles(&reader), ["3"]);

        fs::remove_file(store.log("a")).unwrap();
        assert!(reader.poll());
        assert!(bottles(&reader).is_empty());
    }

    #[test]
    fn an_unfinished_line_does_not_swallow_the_next_event() {
        let (_dir, store) = store();
        fs::create_dir_all(store.events()).unwrap();
        fs::write(store.log("a"), "{\"v\":1,").unwrap();
        store.append(&event("a", "1", Kind::NeedsYou)).unwrap();
        let mut reader = store.reader();
        reader.poll();
        assert_eq!(bottles(&reader), ["1"]);
    }

    /// Of tmux. It has to be absolute, also on Windows.
    const SOCKET: &str = if cfg!(windows) {
        "C:/tmp/tmux/default"
    } else {
        "/tmp/tmux/default"
    };

    fn tmux(number: usize) -> Option<Pane> {
        Some(Pane::Tmux {
            pane: format!("%{number}"),
            socket: SOCKET.into(),
        })
    }

    fn pane_of(store: &Store, host: &str, session: &str) -> Option<Pane> {
        store.pane(host, session).map(|known| known.pane)
    }

    fn found(number: usize) -> Pane {
        tmux(number).unwrap()
    }

    #[test]
    fn a_search_that_a_later_hook_overtook_changes_nothing() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        let begin = |search| store.begin_search("codex", "s", search).unwrap();
        let end = |search, number| {
            let known = KnownPane::certain(found(number));
            store.end_search("codex", "s", search, known).unwrap()
        };
        let text = || fs::read_to_string(store.panes()).unwrap();
        // The later hook ended the session.
        begin("old");
        store.record_pane("codex", "s", None).unwrap();
        assert!(!end("old", 1));
        assert_eq!(text(), "[]");
        // It still searches, or searched and found nothing.
        begin("old");
        begin("new");
        assert!(!end("old", 1));
        assert_eq!(pane_of(&store, "codex", "s"), None);
        // It found another pane, before the older one is done and after.
        assert!(end("new", 2));
        assert!(!end("old", 1));
        assert_eq!(pane_of(&store, "codex", "s"), tmux(2));
        // It ran in a terminal and needed no search.
        begin("old");
        store.record_pane("codex", "s", tmux(3)).unwrap();
        assert!(!end("old", 1));
        assert_eq!(pane_of(&store, "codex", "s"), tmux(3));
        // A search belongs to one session, and ends once.
        begin("old");
        let other = store.end_search("codex", "other", "old", KnownPane::inferred(found(1)));
        assert!(!other.unwrap());
        assert!(end("old", 1));
        assert!(!end("old", 2));
        assert_eq!(pane_of(&store, "codex", "s"), tmux(1));
    }

    #[test]
    fn a_search_without_a_result_leaves_nothing_and_erases_no_later_decision() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        let begin = |search| store.begin_search("codex", "s", search).unwrap();
        let cancel = |search| store.cancel_search("codex", "s", search).unwrap();
        begin("old");
        cancel("old");
        assert_eq!(fs::read_to_string(store.panes()).unwrap(), "[]");
        // The later hook still searches when the older one gives up, and then finds a pane.
        begin("old");
        begin("new");
        cancel("old");
        let known = KnownPane::inferred(found(2));
        assert!(store.end_search("codex", "s", "new", known).unwrap());
        cancel("old");
        cancel("new");
        assert_eq!(pane_of(&store, "codex", "s"), tmux(2));
    }

    #[test]
    fn searches_push_out_no_panes_and_panes_no_searches() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        let begin = |session: &str| store.begin_search("codex", session, "id").unwrap();
        // Hooks that were stopped leave these behind.
        begin("first");
        for n in 0..PANES {
            let session = n.to_string();
            store.record_pane("claude", &session, tmux(n)).unwrap();
        }
        for n in 0..PANES {
            begin(&n.to_string());
        }
        let count = |is_known| {
            let is_such = |p: &&Place| matches!(p.seat, Seat::Known(_)) == is_known;
            store.places().unwrap().iter().filter(is_such).count()
        };
        assert_eq!((count(true), count(false)), (PANES, PANES));
        assert_eq!(pane_of(&store, "claude", "0"), tmux(0));
        let end = |session: &str| {
            let known = KnownPane::inferred(found(1));
            store.end_search("codex", session, "id", known).unwrap()
        };
        assert!(!end("first"));
        // Only a pane takes the place of the oldest pane.
        assert!(end("0"));
        assert_eq!(pane_of(&store, "claude", "0"), None);
        assert_eq!(pane_of(&store, "claude", "1"), tmux(1));
        assert_eq!((count(true), count(false)), (PANES, PANES - 1));
    }

    #[test]
    fn a_search_forgets_the_pane_and_leaves_other_records_alone() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        // Written before there were searches.
        let before = r#"[{"host":"claude","session":"c","terminal":"tmux","pane":"%1","socket":"SOCKET"},{"host":"codex","session":"s","terminal":"tmux","pane":"%2","socket":"SOCKET","inferred":true}]"#;
        fs::write(store.panes(), before.replace("SOCKET", SOCKET)).unwrap();
        assert_eq!(pane_of(&store, "codex", "s"), tmux(2));
        store.begin_search("codex", "s", "1").unwrap();
        assert_eq!(pane_of(&store, "codex", "s"), None);
        assert_eq!(pane_of(&store, "claude", "c"), tmux(1));
        assert_eq!(store.panes_of(|_, _| true).unwrap(), [found(1)]);
        // An older version drops the entry when it writes the file. Then the search is refused.
        fs::write(store.panes(), "[]").unwrap();
        assert!(
            !store
                .end_search("codex", "s", "1", KnownPane::inferred(found(2)))
                .unwrap()
        );
    }

    #[test]
    fn an_inferred_pane_says_so_until_a_certain_one_replaces_it() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        let is_inferred = || store.pane("codex", "s").unwrap().inferred;
        store.begin_search("codex", "s", "1").unwrap();
        assert!(
            store
                .end_search("codex", "s", "1", KnownPane::inferred(found(1)))
                .unwrap()
        );
        assert!(is_inferred());
        assert_eq!(pane_of(&store, "codex", "s"), tmux(1));
        let text = fs::read_to_string(store.panes()).unwrap();
        assert!(text.contains(r#""inferred":true"#), "{text}");
        store.record_pane("codex", "s", tmux(1)).unwrap();
        assert!(!is_inferred());
        let text = fs::read_to_string(store.panes()).unwrap();
        assert!(!text.contains("inferred"), "{text}");
    }

    #[test]
    fn a_pane_follows_its_session_and_is_forgotten_when_unknown() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        store.record_pane("claude", "s", None).unwrap();
        assert_eq!(fs::read_dir(&store.home).unwrap().count(), 0);
        for number in [1, 2] {
            store.record_pane("claude", "s", tmux(number)).unwrap();
            assert_eq!(pane_of(&store, "claude", "s"), tmux(number));
        }
        assert_eq!(pane_of(&store, "codex", "s"), None);
        assert_eq!(pane_of(&store, "claude", "../s"), None);
        store.record_pane("claude", "s", None).unwrap();
        assert_eq!(pane_of(&store, "claude", "s"), None);
    }

    #[test]
    fn a_damaged_record_is_replaced() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        fs::write(store.panes(), "[{").unwrap();
        assert_eq!(pane_of(&store, "claude", "s"), None);
        store.record_pane("claude", "s", tmux(1)).unwrap();
        assert_eq!(pane_of(&store, "claude", "s"), tmux(1));
    }

    #[test]
    fn only_the_latest_sessions_keep_their_pane() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        let record = |session: &str, n| store.record_pane("claude", session, tmux(n)).unwrap();
        for n in 0..PANES {
            record(&n.to_string(), n);
        }
        // An event in the oldest session keeps it.
        record("0", 0);
        record("new", 7);
        assert_eq!(store.places().unwrap().len(), PANES);
        assert_eq!(pane_of(&store, "claude", "0"), tmux(0));
        assert_eq!(pane_of(&store, "claude", "1"), None);
        assert_eq!(pane_of(&store, "claude", "new"), tmux(7));
        let endless = "s".repeat(LONGEST_SESSION + 1);
        record(&endless, 1);
        assert_eq!(pane_of(&store, "claude", &endless), None);
    }

    #[test]
    fn concurrent_hooks_keep_each_others_panes() {
        let (_dir, store) = store();
        fs::create_dir_all(&store.home).unwrap();
        let recorded: Vec<bool> = thread::scope(|scope| {
            let hooks: Vec<_> = (0..8)
                .map(|n| {
                    let store = &store;
                    scope.spawn(move || {
                        match store.record_pane("claude", &n.to_string(), tmux(n)) {
                            Ok(_) => true,
                            // A hook does not wait for long, and a slow disk can take longer.
                            Err(e) if e.kind() == ErrorKind::TimedOut => false,
                            Err(e) => panic!("{e}"),
                        }
                    })
                })
                .collect();
            hooks.into_iter().map(|hook| hook.join().unwrap()).collect()
        });
        assert!(recorded.contains(&true));
        for (n, is_recorded) in recorded.into_iter().enumerate() {
            let expected = tmux(n).filter(|_| is_recorded);
            assert_eq!(pane_of(&store, "claude", &n.to_string()), expected);
        }
    }

    #[test]
    fn concurrent_first_runs_agree_on_the_device_and_keep_every_line() {
        let (_dir, store) = store();
        let ids: Vec<String> = thread::scope(|scope| {
            let runs: Vec<_> = (0..8)
                .map(|run| {
                    let store = &store;
                    scope.spawn(move || {
                        let device = store.device().unwrap();
                        for n in 0..25 {
                            let event = event(&device, &format!("{run}-{n}"), Kind::Working);
                            store.append(&event).unwrap();
                        }
                        device
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        assert!(ids.iter().all(|id| *id == ids[0]));
        let mut reader = store.reader();
        reader.poll();
        assert_eq!(reader.logs()[&ids[0]].len(), 200);
        assert_eq!(fs::read_dir(&store.home).unwrap().count(), 2);
    }
}
