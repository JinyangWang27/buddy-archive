//! What the user did with Buddy so far, counted from the event logs, and the level that follows.
//!
//! Nothing here is stored. The same logs give the same result on every device, whatever its clock says.

use std::collections::{BTreeMap, HashSet};

use crate::events::{Kind, Logs, in_order};

// Rule set 1. All numbers of the rules are here. A change gives everyone another total, so it needs
// another number.
pub const RULES: u32 = 1;
const XP_PER_TURN: u64 = 10;
const XP_PER_ANSWER: u64 = 15;
const XP_PER_BOTTLE: u64 = 5;
/// Going from level n to the next one costs n times this.
const XP_PER_LEVEL: u64 = 100;

/// What earns XP.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    /// Turns that finished. An end that was reported twice counts once.
    pub finished: u64,
    /// Times a session needed the user and then went on.
    pub answered: u64,
    /// Bottles that someone opened, on whichever device.
    pub opened: u64,
}

impl Counts {
    fn fold(logs: &Logs) -> Self {
        let mut counts = Self::default();
        let mut last = BTreeMap::new();
        let mut bottles = HashSet::new();
        let mut opened = HashSet::new();
        for event in in_order(logs) {
            if let Kind::Opened { bottle } = &event.kind {
                // It may come before its bottle.
                opened.insert(bottle.as_str());
            }
            if !event.kind.is_of_session() {
                continue;
            }
            let previous = last.insert((&event.device, &event.host, &event.session), &event.kind);
            if event.kind == Kind::Finished && previous != Some(&Kind::Finished) {
                counts.finished += 1;
            }
            if matches!(event.kind, Kind::Working | Kind::Finished)
                && previous == Some(&Kind::NeedsYou)
            {
                counts.answered += 1;
            }
            if matches!(event.kind, Kind::NeedsYou | Kind::Finished) {
                bottles.insert(event.id.as_str());
            }
        }
        counts.opened = bottles.intersection(&opened).count() as u64;
        counts
    }

    fn xp(&self) -> u64 {
        let turns = self.finished.saturating_mul(XP_PER_TURN);
        let answers = self.answered.saturating_mul(XP_PER_ANSWER);
        let bottles = self.opened.saturating_mul(XP_PER_BOTTLE);
        turns.saturating_add(answers).saturating_add(bottles)
    }
}

/// The highest level that a total reaches. The first one is 1, and there is no last one.
fn level(xp: u64) -> u64 {
    // The largest n for which `start(n)` is at most `xp`, solved for n.
    (8 * (xp / XP_PER_LEVEL) + 1).isqrt().div_ceil(2)
}

/// The total at which a level starts.
fn start(level: u64) -> u64 {
    (level * (level - 1) / 2).saturating_mul(XP_PER_LEVEL)
}

/// Everything a view may want to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub counts: Counts,
    pub xp: u64,
    pub level: u64,
    /// The total at which this level started.
    pub level_xp: u64,
    /// The total at which the next one starts.
    pub next_level_xp: u64,
}

impl Default for Progress {
    /// Where everyone starts.
    fn default() -> Self {
        Self::from_counts(Counts::default())
    }
}

impl Progress {
    /// Reads all logs once. A view only needs to ask again when they changed.
    pub fn fold(logs: &Logs) -> Self {
        Self::from_counts(Counts::fold(logs))
    }

    /// How many of `parts` equal steps to the next level are done. All of them would be that level.
    pub fn steps(&self, parts: u64) -> u64 {
        let way = (self.next_level_xp - self.level_xp).max(1);
        (self.xp - self.level_xp).saturating_mul(parts) / way
    }

    fn from_counts(counts: Counts) -> Self {
        let xp = counts.xp();
        let level = level(xp);
        Self {
            counts,
            xp,
            level,
            level_xp: start(level),
            next_level_xp: start(level + 1),
        }
    }
}

/// Tells a running view when the level rose, so that it can say so for a moment.
#[derive(Default)]
pub struct Rises {
    /// The highest level so far. A level that was lost and comes back is no news.
    highest: Option<u64>,
}

impl Rises {
    /// Takes the level of now and returns whether it is a new one. The first one never is.
    pub fn see(&mut self, level: u64) -> bool {
        let rose = self.highest.is_some_and(|highest| level > highest);
        self.highest = self.highest.max(Some(level));
        rose
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{Event, SCHEMA};

    fn event(device: &str, id: &str, kind: Kind) -> Event {
        Event {
            schema: SCHEMA,
            id: id.into(),
            device: device.into(),
            device_label: "test".into(),
            at: 0,
            host: "claude".into(),
            session: "s".into(),
            project: "buddy".into(),
            kind,
        }
    }

    fn counts(kinds: &[Kind]) -> (u64, u64, u64) {
        let events = kinds.iter().enumerate();
        let events = events.map(|(i, kind)| event("a", &i.to_string(), kind.clone()));
        let counts = Counts::fold(&Logs::from([("a".into(), events.collect())]));
        (counts.finished, counts.answered, counts.opened)
    }

    fn opened(bottle: &str) -> Kind {
        let bottle = bottle.into();
        Kind::Opened { bottle }
    }

    #[test]
    fn a_turn_counts_once_until_something_else_happens() {
        use Kind::{Ended, Finished, Working};
        assert_eq!(counts(&[]), (0, 0, 0));
        assert_eq!(counts(&[Working, Working, Ended]), (0, 0, 0));
        assert_eq!(counts(&[Finished]), (1, 0, 0));
        assert_eq!(counts(&[Working, Finished, Finished, Finished]), (1, 0, 0));
        assert_eq!(counts(&[Finished, Working, Finished]), (2, 0, 0));
        assert_eq!(counts(&[Finished, Ended, Finished]), (2, 0, 0));
        // Reading a bottle is no step of the session. Its ID is 0.
        assert_eq!(counts(&[Finished, opened("0"), Finished]), (1, 0, 1));
    }

    #[test]
    fn an_answer_counts_when_the_session_goes_on() {
        use Kind::{Ended, Finished, NeedsYou, Working};
        assert_eq!(counts(&[NeedsYou]), (0, 0, 0));
        assert_eq!(counts(&[NeedsYou, Ended]), (0, 0, 0));
        assert_eq!(counts(&[NeedsYou, Ended, Working]), (0, 0, 0));
        assert_eq!(counts(&[NeedsYou, Working, Working]), (0, 1, 0));
        assert_eq!(counts(&[NeedsYou, Finished]), (1, 1, 0));
        assert_eq!(counts(&[NeedsYou, NeedsYou, Working]), (0, 1, 0));
        assert_eq!(counts(&[NeedsYou, opened("0"), Working]), (0, 1, 1));
    }

    #[test]
    fn only_a_bottle_that_exists_counts_and_only_once() {
        use Kind::{Finished, NeedsYou, Working};
        assert_eq!(counts(&[NeedsYou, opened("0"), opened("0")]), (0, 0, 1));
        // The opening may be read before the bottle.
        assert_eq!(counts(&[opened("1"), Finished]), (1, 0, 1));
        assert_eq!(counts(&[Finished, opened("nowhere")]), (1, 0, 0));
        assert_eq!(counts(&[Working, opened("0")]), (0, 0, 0));
        assert_eq!(counts(&[Finished, opened("0"), opened("1")]), (1, 0, 1));
        assert_eq!(counts(&[opened("0")]), (0, 0, 0));
    }

    #[test]
    fn a_hatch_and_a_rename_earn_nothing_and_stand_between_no_events() {
        use Kind::{Finished, NeedsYou, Working};
        let hatched = Kind::Hatched {
            buddy: "b".into(),
            name: "Levey".into(),
            species: "sprout".into(),
        };
        let renamed = Kind::Renamed {
            buddy: "b".into(),
            name: "Momo".into(),
        };
        for kind in [hatched, renamed] {
            assert_eq!(counts(std::slice::from_ref(&kind)), (0, 0, 0));
            let kinds = [Finished, kind.clone(), Finished, opened("1")];
            assert_eq!(counts(&kinds), (1, 0, 0));
            assert_eq!(counts(&[NeedsYou, kind, Working]), (0, 1, 0));
        }
    }

    #[test]
    fn sessions_are_told_apart_by_device_host_and_id() {
        let mut events = vec![event("a", "1", Kind::Finished)];
        let mut other = event("a", "2", Kind::Finished);
        other.host = "codex".into();
        events.push(other);
        let mut other = event("a", "3", Kind::Finished);
        other.session = "t".into();
        events.push(other);
        let logs = Logs::from([
            ("a".into(), events),
            ("b".into(), vec![event("b", "4", Kind::Finished)]),
        ]);
        assert_eq!(Counts::fold(&logs).finished, 4);
    }

    #[test]
    fn copies_left_by_sync_tools_change_nothing_wherever_they_sort() {
        let full = vec![
            event("b", "1", Kind::NeedsYou),
            event("b", "2", Kind::Working),
            event("b", "3", Kind::Finished),
        ];
        let stale = full[..1].to_vec();
        let expected = Counts::fold(&Logs::from([("b".into(), full.clone())]));
        assert_eq!((expected.finished, expected.answered), (1, 1));
        for (own, copy) in [(&full, &stale), (&stale, &full), (&full, &full)] {
            for name in ["a copy", "c copy"] {
                let logs = Logs::from([("b".into(), own.clone()), (name.into(), copy.clone())]);
                assert_eq!(Counts::fold(&logs), expected);
            }
        }
    }

    #[test]
    fn each_count_has_its_worth_and_a_huge_one_saturates() {
        let xp = |finished, answered, opened| {
            let counts = Counts {
                finished,
                answered,
                opened,
            };
            counts.xp()
        };
        assert_eq!([xp(1, 0, 0), xp(0, 1, 0), xp(0, 0, 1)], [10, 15, 5]);
        assert_eq!(xp(155, 1, 1), 1570);
        assert_eq!(xp(u64::MAX, 0, 0), u64::MAX);
        assert_eq!(xp(u64::MAX / 10, u64::MAX / 15, 1), u64::MAX);
    }

    #[test]
    fn a_level_starts_exactly_at_its_threshold() {
        assert_eq!(
            [1, 2, 3, 4, 5, 6].map(start),
            [0, 100, 300, 600, 1000, 1500]
        );
        assert_eq!(level(0), 1);
        for n in (2..2_000).chain([1_000_000, 600_000_000]) {
            assert_eq!(start(n), 50 * n * (n - 1));
            assert_eq!(level(start(n) - 1), n - 1);
            assert_eq!(level(start(n)), n);
        }
    }

    #[test]
    fn the_way_to_the_next_level_is_cut_into_steps() {
        let steps = |finished| {
            let counts = Counts {
                finished,
                ..Counts::default()
            };
            Progress::from_counts(counts).steps(8)
        };
        // Level 2 goes from 100 to 300 XP, so a step is 25.
        assert_eq!([0, 9, 10, 12, 13, 29, 30].map(steps), [0, 7, 0, 0, 1, 7, 0]);
        // There, the next level is out of reach of the numbers.
        assert_eq!(steps(u64::MAX), 8);
        assert_eq!(Progress::default().level, 1);
    }

    #[test]
    fn only_a_level_above_all_before_it_is_a_rise() {
        let mut rises = Rises::default();
        let seen = [6, 6, 7, 7, 10, 9, 10, 11].map(|level| rises.see(level));
        assert_eq!(seen, [false, false, true, false, true, false, false, true]);
    }

    #[test]
    fn the_largest_total_still_has_a_level() {
        let finished = u64::MAX;
        let progress = Progress::from_counts(Counts {
            finished,
            ..Counts::default()
        });
        assert_eq!(progress.xp, u64::MAX);
        let n = u128::from(progress.level);
        let xp = u128::from(progress.xp);
        assert!(50 * n * (n - 1) <= xp && xp < 50 * n * (n + 1));
        assert!(progress.level_xp <= progress.xp);
        assert_eq!(progress.next_level_xp, u64::MAX);
    }
}
