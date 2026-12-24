//! Exchanges event logs with the user's other devices.
//!
//! A transport only moves copies. What leaves this device and what is taken in is decided here, once
//! for every transport.

use std::collections::BTreeMap;
use std::io::{self, ErrorKind, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::value::{RawValue, to_raw_value};
use signal_hook::consts::{SIGINT, SIGTERM};
use signal_hook::flag;

use crate::git::{self, Git};
use crate::store::{Store, is_device_id};

/// Largest log that is sent or taken in. GitHub refuses files above 100 MB.
pub const LARGEST_LOG: u64 = 32 * 1024 * 1024;
/// Most other devices whose logs are taken in.
const MOST_DEVICES: usize = 64;

/// Moves copies of logs between devices. `exchange` calls these in the order they have here. Nothing a
/// transport returns is trusted.
pub trait Transport {
    /// The devices whose logs the other side holds now, also this one.
    fn devices(&mut self) -> io::Result<Vec<String>>;

    /// The log of one of these devices, or why it cannot be taken. The ID was checked.
    fn receive(&mut self, device: &str) -> Result<Vec<u8>, String>;

    /// Replaces the copy of this device's log. Returns `false` if the other side already had it.
    fn send(&mut self, device: &str, log: &[u8]) -> io::Result<bool>;
}

#[derive(Debug, PartialEq)]
enum Outgoing {
    Sent,
    Unchanged,
    /// This device has not recorded anything.
    Empty,
}

#[derive(Debug, PartialEq)]
struct Outcome {
    /// Devices whose logs arrived, and how many of these logs were new or different.
    received: usize,
    changed: usize,
    outgoing: Outgoing,
    /// Devices whose logs were refused, and why.
    refused: Vec<(String, String)>,
}

/// Takes in the logs of the other devices, then sends a copy of this device's log.
fn exchange(store: &Store, transport: &mut dyn Transport) -> io::Result<Outcome> {
    let own = store.device()?;
    let mut others = transport.devices()?;
    // This device's log is never taken from a transport.
    others.retain(|device| is_device_id(device) && *device != own);
    if others.len() > MOST_DEVICES {
        let text = format!("the other side holds logs of more than {MOST_DEVICES} devices");
        return Err(io::Error::new(ErrorKind::InvalidData, text));
    }
    let (mut received, mut changed, mut refused) = (0, 0, Vec::new());
    // One at a time, so that only one log is in memory.
    for device in others {
        let usable = transport.receive(&device).and_then(|log| {
            if log.len() as u64 > LARGEST_LOG {
                return Err("it is too large".into());
            }
            let log = incoming_copy(&log, &device);
            // Nothing usable must not replace what arrived earlier.
            if log.is_empty() {
                return Err("it holds no events of that device".into());
            }
            Ok(log)
        });
        match usable {
            Ok(log) => {
                received += 1;
                changed += usize::from(store.replace_log(&device, &log)?);
            }
            Err(reason) => refused.push((device, reason)),
        }
    }
    let log = outgoing_copy(&store.read_log(&own)?, &own, &store.device_name(&own))?;
    let outgoing = if log.is_empty() {
        Outgoing::Empty
    } else if log.len() as u64 > LARGEST_LOG {
        let text = "this device's log is too large to send, other devices would refuse it";
        return Err(io::Error::new(ErrorKind::InvalidData, text));
    } else if transport.send(&own, &log)? {
        Outgoing::Sent
    } else {
        Outgoing::Unchanged
    };
    Ok(Outcome {
        received,
        changed,
        outgoing,
        refused,
    })
}

/// The fields of a line in a fixed order, each value as it was written. Of a repeated field, the last
/// one counts.
type Fields = BTreeMap<String, Box<RawValue>>;

/// The complete lines of a log that are JSON objects written by `device`, as they are and parsed.
fn lines_of<'a>(log: &'a [u8], device: &'a str) -> impl Iterator<Item = (&'a [u8], Fields)> {
    let is_own = move |fields: &Fields| {
        let written = fields.get("device").map(|value| value.get());
        written
            .and_then(|text| serde_json::from_str::<String>(text).ok())
            .as_deref()
            == Some(device)
    };
    log.split_inclusive(|&b| b == b'\n')
        .filter(|line| line.ends_with(b"\n"))
        .filter_map(|line| Some((line, serde_json::from_slice::<Fields>(line).ok()?)))
        .filter(move |(_, fields)| is_own(fields))
}

/// What may leave this device: its own events, all under its current name. Older lines may hold the
/// host name. All other fields keep their values to the letter, also those this version does not know.
fn outgoing_copy(log: &[u8], device: &str, name: &str) -> io::Result<Vec<u8>> {
    let name = to_raw_value(name)?;
    let mut copy = Vec::new();
    for (_, mut fields) in lines_of(log, device) {
        fields.insert("device_label".into(), name.clone());
        serde_json::to_writer(&mut copy, &fields)?;
        copy.push(b'\n');
    }
    Ok(copy)
}

/// What is taken in: only events of the device the log belongs to.
fn incoming_copy(log: &[u8], device: &str) -> Vec<u8> {
    lines_of(log, device)
        .flat_map(|(line, _)| line)
        .copied()
        .collect()
}

/// The transport to use, as remembered in `sync.json`. It may hold a token, so never print it.
#[derive(Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "snake_case")]
enum Setup {
    Git { url: String },
}

const HINT: &str = "run `buddy sync git <URL>`";

impl Setup {
    fn load(store: &Store) -> io::Result<Self> {
        let Some(text) = store.sync_setup()? else {
            return Err(io::Error::other(format!("sync is not set up, {HINT}")));
        };
        let damaged = || io::Error::other(format!("sync.json is damaged, {HINT}"));
        let Self::Git { url } = serde_json::from_slice(&text).map_err(|_| damaged())?;
        let url = git::parse_url(&url).map_err(|_| damaged())?;
        Ok(Self::Git { url })
    }

    fn open(self, store: &Store, cancelled: Arc<AtomicBool>) -> io::Result<Box<dyn Transport>> {
        let folder = store.sync_folder();
        match self {
            Self::Git { url } => Ok(Box::new(Git::open(folder.join("git"), url, cancelled)?)),
        }
    }
}

/// Remembers a git repository as the transport and exchanges logs with it.
pub fn use_git(store: &Store, url: &str) -> io::Result<()> {
    let url = git::parse_url(url).map_err(io::Error::other)?;
    let _lock = store.lock_sync()?;
    let setup = serde_json::to_vec(&Setup::Git { url })?;
    // First what was fetched, so that it can never be taken for the new repository's.
    store.clear_sync_folder()?;
    store.set_sync_setup(&setup)?;
    run_locked(store)
}

/// Exchanges logs once over the remembered transport.
pub fn run(store: &Store) -> io::Result<()> {
    // Without a setup, nothing is written.
    Setup::load(store)?;
    let _lock = store.lock_sync()?;
    run_locked(store)
}

fn run_locked(store: &Store) -> io::Result<()> {
    // A signal ends the transport's command first, so that it never outlives this one.
    let cancelled = Arc::new(AtomicBool::new(false));
    for signal in [
        SIGINT,
        SIGTERM,
        #[cfg(unix)]
        signal_hook::consts::SIGHUP,
    ] {
        flag::register(signal, Arc::clone(&cancelled))?;
    }
    let mut transport = Setup::load(store)?.open(store, Arc::clone(&cancelled))?;
    let outcome = exchange(store, transport.as_mut())?;
    // A log that could not be read for this reason was not refused.
    if cancelled.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            ErrorKind::Interrupted,
            "stopped by a signal",
        ));
    }
    for (device, reason) in &outcome.refused {
        let _ = writeln!(
            io::stderr(),
            "buddy sync: skipped the log of {device}: {reason}"
        );
    }
    say(&outcome.text())
}

/// Forgets the transport. Received logs and the other side stay as they are.
pub fn off(store: &Store) -> io::Result<()> {
    if store.sync_setup()?.is_none() && !store.sync_folder().exists() {
        return say("Sync is already off.");
    }
    let _lock = store.lock_sync()?;
    store.forget_sync_setup()?;
    store.clear_sync_folder()?;
    say("Sync is off. Logs that arrived stay here, and the remote is unchanged.")
}

impl Outcome {
    fn text(&self) -> String {
        let devices = match self.received {
            1 => "the log of 1 other device".into(),
            count => format!("the logs of {count} other devices"),
        };
        let own = match self.outgoing {
            Outgoing::Sent => "This device's log was sent.",
            Outgoing::Unchanged => "This device's log was unchanged.",
            Outgoing::Empty => "This device has no events to send yet.",
        };
        format!("Received {devices}, {} changed. {own}", self.changed)
    }
}

fn say(text: &str) -> io::Result<()> {
    match writeln!(io::stdout(), "{text}") {
        // The reader left early, which is fine.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{Value, json};
    use tempfile::{TempDir, tempdir};

    use super::*;

    const OTHER: &str = "00000000-0000-4000-8000-00000000000b";

    /// Holds copies in memory, as any transport would elsewhere.
    #[derive(Default)]
    struct Fake {
        copies: BTreeMap<String, Vec<u8>>,
        /// The devices whose logs were read.
        read: Vec<String>,
        sent: usize,
    }

    impl Transport for Fake {
        fn devices(&mut self) -> io::Result<Vec<String>> {
            Ok(self.copies.keys().cloned().collect())
        }

        fn receive(&mut self, device: &str) -> Result<Vec<u8>, String> {
            self.read.push(device.into());
            Ok(self.copies[device].clone())
        }

        fn send(&mut self, device: &str, log: &[u8]) -> io::Result<bool> {
            let old = self.copies.insert(device.into(), log.into());
            let is_new = old.as_deref() != Some(log);
            self.sent += usize::from(is_new);
            Ok(is_new)
        }
    }

    fn store() -> (TempDir, Store) {
        let dir = tempdir().unwrap();
        let store = Store::at(dir.path().join("home"));
        (dir, store)
    }

    fn line(device: &str, id: &str) -> String {
        json!({"v": 1, "id": id, "device": device, "device_label": "old-host.local"}).to_string()
            + "\n"
    }

    fn log(dir: &TempDir, device: &str) -> Option<String> {
        fs::read_to_string(dir.path().join(format!("home/events/{device}.jsonl"))).ok()
    }

    #[test]
    fn the_outgoing_copy_holds_own_complete_lines_under_the_current_name() {
        let newer = json!({"v": 9, "device": OTHER, "later": {"b": [1], "a": null}}).to_string();
        let text = format!(
            "{}garbage\n[\"{OTHER}\"]\n\n{}{newer}\n{}",
            line(OTHER, "1"),
            line("someone-else", "2"),
            line(OTHER, "3").trim_end()
        );
        let copy = outgoing_copy(text.as_bytes(), OTHER, "Büro \"1\"").unwrap();
        let copy = String::from_utf8(copy).unwrap();
        assert!(copy.ends_with('\n') && !copy.contains("old-host"), "{copy}");
        let lines: Vec<Value> = copy
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let expected = [
            json!({"v": 1, "id": "1", "device": OTHER, "device_label": "Büro \"1\""}),
            json!({"v": 9, "device": OTHER, "device_label": "Büro \"1\"", "later": {"b": [1], "a": null}}),
        ];
        assert_eq!(lines, expected);
    }

    #[test]
    fn values_this_version_does_not_know_leave_to_the_letter() {
        let text = [
            r#"{"z":18446744073709551617,"device_label":"host.a","y":0.10000000000000000000000001,"#,
            r#""device":"DEVICE","x":{"b": [1.0, 1E400],"a":"\u00e9\/"},"w":1,"w":2,"#,
            r#""device_label":"host.b"}"#,
            "\n",
        ];
        let expected = [
            r#"{"device":"DEVICE","device_label":"desk","w":2,"x":{"b": [1.0, 1E400],"a":"\u00e9\/"},"#,
            r#""y":0.10000000000000000000000001,"z":18446744073709551617}"#,
            "\n",
        ];
        let [text, expected] =
            [text.concat(), expected.concat()].map(|text| text.replace("DEVICE", OTHER));
        let copy = outgoing_copy(text.as_bytes(), OTHER, "desk").unwrap();
        assert_eq!(String::from_utf8(copy).unwrap(), expected);
        assert_eq!(incoming_copy(text.as_bytes(), OTHER), text.as_bytes());
    }

    #[test]
    fn an_exchange_takes_in_only_what_belongs_to_each_other_device() {
        let (dir, store) = store();
        let own = store.device().unwrap();
        store.replace_log(&own, line(&own, "1").as_bytes()).unwrap();
        let good = line(OTHER, "2");
        // On many disks, a name in capitals would lead to this device's own log.
        let capitals = own.to_uppercase();
        let mut fake = Fake::default();
        for (device, log) in [
            (own.as_str(), line(&own, "forged")),
            (&capitals, line(&capitals, "forged")),
            ("../../escape", line("../../escape", "3")),
            ("copy", line("copy", "4")),
            (
                OTHER,
                format!("{}{good}nonsense\n{{\"device\"", line(&own, "5")),
            ),
        ] {
            fake.copies.insert(device.into(), log.into());
        }
        let mut expected = Outcome {
            received: 1,
            changed: 1,
            outgoing: Outgoing::Sent,
            refused: Vec::new(),
        };
        assert_eq!(exchange(&store, &mut fake).unwrap(), expected);
        // No other log was even read.
        assert_eq!(fake.read, [OTHER]);
        assert_eq!(log(&dir, &own), Some(line(&own, "1")));
        assert_eq!(log(&dir, OTHER), Some(good.clone()));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        let events = dir.path().join("home/events");
        assert_eq!(fs::read_dir(events).unwrap().count(), 2);

        expected.changed = 0;
        expected.outgoing = Outgoing::Unchanged;
        assert_eq!(exchange(&store, &mut fake).unwrap(), expected);
        assert_eq!(fake.sent, 1);

        // Neither a log that is gone nor one without events costs what arrived.
        fake.copies.insert(OTHER.into(), b"nonsense\n".into());
        let outcome = exchange(&store, &mut fake).unwrap();
        assert_eq!((outcome.received, outcome.refused.len()), (0, 1));
        fake.copies.remove(OTHER);
        exchange(&store, &mut fake).unwrap();
        assert_eq!(log(&dir, OTHER), Some(good));
    }

    #[test]
    fn logs_that_are_too_large_or_too_many_are_refused() {
        let (dir, store) = store();
        let mut fake = Fake::default();
        let mut large = line(OTHER, "1").into_bytes();
        large.resize(LARGEST_LOG as usize + 1, b'\n');
        fake.copies.insert(OTHER.into(), large);
        let outcome = exchange(&store, &mut fake).unwrap();
        assert_eq!(outcome.refused.len(), 1);
        assert_eq!(outcome.outgoing, Outgoing::Empty);
        assert_eq!(log(&dir, OTHER), None);

        fake.copies.clear();
        fake.read.clear();
        for n in 0..=MOST_DEVICES {
            let device = format!("00000000-0000-4000-8000-{n:012}");
            fake.copies
                .insert(device.clone(), line(&device, "1").into());
        }
        assert!(exchange(&store, &mut fake).is_err());
        assert!(fake.read.is_empty());
        assert!(!dir.path().join("home/events").exists());
        fake.copies.pop_last();
        let outcome = exchange(&store, &mut fake).unwrap();
        assert_eq!(outcome.received, MOST_DEVICES);
    }

    #[test]
    fn a_log_too_large_to_send_still_lets_others_in() {
        let (dir, store) = store();
        let own = store.device().unwrap();
        let padding = "x".repeat(LARGEST_LOG as usize);
        let large = json!({"device": own, "padding": padding}).to_string() + "\n";
        store.replace_log(&own, large.as_bytes()).unwrap();
        let mut fake = Fake::default();
        fake.copies.insert(OTHER.into(), line(OTHER, "1").into());
        assert!(exchange(&store, &mut fake).is_err());
        assert_eq!(fake.sent, 0);
        assert!(log(&dir, OTHER).is_some());
    }
}
