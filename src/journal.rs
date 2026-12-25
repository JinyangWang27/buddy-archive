//! What the beach remembers: the work of today and of the seven days before, counted from the event logs.
//!
//! Nothing here is stored. Where a day starts comes from the caller, because it depends on the time zone.

use crate::events::{Logs, finishes};

/// Days that are remembered, without today.
pub const PAST: usize = 7;
/// How many stages the sandcastle has. The last one has a flag.
pub const STAGES: usize = 6;
/// The finished turns that each stage takes. The steps get wider, so that a light day and a heavy one both
/// have something to build.
const THRESHOLDS: [u64; STAGES] = [1, 3, 10, 30, 60, 120];
/// From this many finished turns on, a past day leaves a starfish instead of a shell.
const BIG_DAY: u64 = 100;

/// When each remembered day starts, oldest first, then today, then tomorrow, in milliseconds since the Unix
/// epoch. Days can have 23 or 25 hours.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Days([u64; PAST + 2]);

impl Days {
    pub fn starting(starts: [u64; PAST + 2]) -> Self {
        Self(starts)
    }

    /// The days of UTC, for a device whose time zone cannot be found.
    pub fn utc(now: u64) -> Self {
        const DAY: u64 = 24 * 60 * 60_000;
        let tomorrow = now / DAY + 1;
        Self(std::array::from_fn(|i| {
            tomorrow.saturating_sub((PAST + 1 - i) as u64) * DAY
        }))
    }

    /// The index of the day that `at` belongs to, where `PAST` is today.
    fn find(&self, at: u64) -> Option<usize> {
        self.0
            .windows(2)
            .position(|day| (day[0]..day[1]).contains(&at))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shell {
    Scallop,
    Starfish,
}

/// How many turns finished on each day, oldest first, today last.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Journal([u64; PAST + 1]);

impl Journal {
    /// Counts what earns XP as a finished turn. A turn belongs to the day on which it first said so, by the
    /// clock of its device. One from tomorrow or later waits until then.
    pub fn fold(logs: &Logs, days: &Days) -> Self {
        let mut journal = Self::default();
        for event in finishes(logs) {
            if let Some(day) = days.find(event.at) {
                journal.0[day] += 1;
            }
        }
        journal
    }

    /// How far the sandcastle of today is, from 0 for none to `STAGES`.
    pub fn castle(&self) -> usize {
        THRESHOLDS.partition_point(|threshold| *threshold <= self.0[PAST])
    }

    /// The shell of each day before today, oldest first. A day without work has none.
    pub fn shells(&self) -> [Option<Shell>; PAST] {
        std::array::from_fn(|day| match self.0[day] {
            0 => None,
            BIG_DAY.. => Some(Shell::Starfish),
            _ => Some(Shell::Scallop),
        })
    }
}

#[cfg(test)]
impl Journal {
    /// The days before, oldest first, and today.
    pub fn of(counts: [u64; PAST + 1]) -> Self {
        Self(counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Event, Kind, SCHEMA};

    const DAY: u64 = 86_400_000;
    const NOW: u64 = 100 * DAY + 1;

    /// Turns of a session of their own each, at the same time.
    fn turns(device: &str, at: u64, count: usize) -> Vec<Event> {
        let turn = |n| event(device, &format!("{device}-{at}-{n}"), at, Kind::Finished);
        (0..count).map(turn).collect()
    }

    fn event(device: &str, id: &str, at: u64, kind: Kind) -> Event {
        Event {
            schema: SCHEMA,
            id: id.into(),
            device: device.into(),
            device_label: "test".into(),
            at,
            host: "claude".into(),
            session: id.into(),
            project: "buddy".into(),
            kind,
        }
    }

    fn counts(events: Vec<Event>, days: &Days) -> [u64; PAST + 1] {
        Journal::fold(&Logs::from([("a".into(), events)]), days).0
    }

    #[test]
    fn the_castle_grows_with_the_turns_of_today() {
        for (stage, threshold) in [(1, 1), (2, 3), (3, 10), (4, 30), (5, 60), (6, 120)] {
            for (count, expected) in [
                (threshold - 1, stage - 1),
                (threshold, stage),
                (threshold + 1, stage),
            ] {
                let logs = Logs::from([("a".into(), turns("a", NOW, count))]);
                let journal = Journal::fold(&logs, &Days::utc(NOW));
                assert_eq!(journal.castle(), expected, "{count}");
                assert_eq!(journal.shells(), [None; PAST]);
            }
        }
        assert_eq!(Journal::of([0, 0, 0, 0, 0, 0, 0, 5000]).castle(), STAGES);
    }

    #[test]
    fn a_week_leaves_its_shells_in_any_read_order() {
        let days = Days::utc(NOW);
        let ago = |n: u64| NOW - n * DAY;
        // Too old, the oldest, a gap, a big day of two devices, and yesterday.
        let mut a = turns("a", ago(8), 30);
        a.extend(turns("a", ago(7), 1));
        a.extend(turns("a", ago(4), 60));
        a.extend(turns("a", ago(1), 99));
        let mut b = turns("b", ago(4), 40);
        b.extend(turns("b", NOW, 4));
        let (small, big) = (Some(Shell::Scallop), Some(Shell::Starfish));
        // Which file is read first follows from its name. Copies of a sync tool add nothing.
        for (first, second) in [("a", "b"), ("b", "a")] {
            let of = |name| if name == "a" { a.clone() } else { b.clone() };
            for names in [["a", "b"], ["0", "1"]] {
                let mut logs = Logs::from([
                    (names[0].to_owned(), of(first)),
                    (names[1].to_owned(), of(second)),
                ]);
                logs.insert("a copy".into(), a.clone());
                let journal = Journal::fold(&logs, &days);
                let expected = [small, None, None, big, None, None, small];
                assert_eq!(journal.shells(), expected);
                assert_eq!(journal.castle(), 2);
            }
        }
    }

    #[test]
    fn a_turn_that_ends_twice_counts_on_the_day_of_its_first_end() {
        let mut events = vec![
            event("a", "1", NOW - DAY, Kind::Finished),
            event("a", "2", NOW, Kind::Finished),
            event("a", "3", NOW, Kind::Working),
            event("a", "4", NOW, Kind::Finished),
        ];
        for event in &mut events {
            event.session = "s".into();
        }
        assert_eq!(counts(events, &Days::utc(NOW)), [0, 0, 0, 0, 0, 0, 1, 1]);
    }

    #[test]
    fn a_day_ends_where_the_next_one_starts() {
        // The day before today has 23 hours.
        let mut starts: [u64; PAST + 2] = std::array::from_fn(|i| (100 + i as u64) * DAY);
        for start in &mut starts[PAST..] {
            *start -= DAY / 24;
        }
        let (days, today, tomorrow) = (Days::starting(starts), starts[PAST], starts[PAST + 1]);
        for (at, expected) in [
            (starts[0] - 1, None),
            (starts[0], Some(0)),
            (today - 1, Some(PAST - 1)),
            (today, Some(PAST)),
            (tomorrow - 1, Some(PAST)),
            (tomorrow, None),
        ] {
            let found = counts(turns("a", at, 1), &days);
            assert_eq!(found.iter().position(|n| *n > 0), expected, "{at}");
        }
    }

    #[test]
    fn days_of_utc_need_no_zone() {
        assert_eq!(Days::utc(NOW).0[PAST..], [100 * DAY, 101 * DAY]);
        assert_eq!(Days::utc(100 * DAY).0[PAST], 100 * DAY);
        assert_eq!(Days::utc(100 * DAY - 1).0[PAST], 99 * DAY);
        assert_eq!(Days::utc(0).0[PAST..], [0, DAY]);
    }
}
