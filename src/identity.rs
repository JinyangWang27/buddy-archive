//! Which Buddy the event logs hold.
//!
//! Nothing here is stored. The same logs name the same Buddy on every device, whatever its clock says.

use crate::events::{Event, Kind, Logs, in_order};
use crate::species::Species;
use crate::store::{is_canonical_id, parse_name};

/// The Buddy and the event it hatched with.
#[derive(Debug, PartialEq)]
pub struct Buddy<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub species: Species,
    pub hatched: &'a Event,
}

impl<'a> Buddy<'a> {
    /// The earliest valid hatch in all logs. The event ID decides between equal times, so that the order in
    /// which logs are read never does. Later ones count for nothing.
    pub fn find(logs: &'a Logs) -> Option<Self> {
        in_order(logs)
            .filter_map(Self::from_event)
            .min_by_key(|buddy| (buddy.hatched.at, buddy.hatched.id.as_str()))
    }

    /// Checks everything, because the event may come from another device.
    fn from_event(event: &'a Event) -> Option<Self> {
        let Kind::Hatched {
            buddy,
            name,
            species,
        } = &event.kind
        else {
            return None;
        };
        let is_valid = is_canonical_id(buddy) && parse_name(name).as_ref() == Ok(name);
        Some(Self {
            id: buddy,
            name,
            species: Species::from_key(species).filter(|_| is_valid)?,
            hatched: event,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::SCHEMA;

    const BUDDY: &str = "00000000-0000-4000-8000-00000000000a";

    fn hatch(device: &str, id: &str, at: u64, name: &str) -> Event {
        Event {
            schema: SCHEMA,
            id: id.into(),
            device: device.into(),
            device_label: "laptop".into(),
            at,
            host: String::new(),
            session: String::new(),
            project: String::new(),
            kind: Kind::Hatched {
                buddy: BUDDY.into(),
                name: name.into(),
                species: "ember".into(),
            },
        }
    }

    fn name(logs: &[(&str, Vec<Event>)]) -> Option<String> {
        let logs = logs.iter().map(|(name, log)| ((*name).into(), log.clone()));
        Buddy::find(&logs.collect()).map(|buddy| buddy.name.into())
    }

    #[test]
    fn the_earliest_hatch_counts_wherever_its_log_sorts() {
        assert_eq!(name(&[]), None);
        for (one, other) in [("a", "b"), ("b", "a")] {
            let early = hatch(one, "9", 5, "Early");
            let late = hatch(other, "1", 6, "Late");
            assert_eq!(
                name(&[(one, vec![early]), (other, vec![late])]).as_deref(),
                Some("Early")
            );
        }
        // Also within one log, after a clock was set back.
        let log = vec![hatch("a", "1", 6, "Late"), hatch("a", "2", 5, "Early")];
        assert_eq!(name(&[("a", log)]).as_deref(), Some("Early"));
    }

    #[test]
    fn the_event_id_decides_between_equal_times() {
        for (one, other) in [("a", "b"), ("b", "a")] {
            let logs = [
                (one, vec![hatch(one, "1", 5, "Low")]),
                (other, vec![hatch(other, "2", 5, "High")]),
            ];
            assert_eq!(name(&logs).as_deref(), Some("Low"));
        }
    }

    #[test]
    fn a_hatch_that_breaks_a_rule_is_none() {
        let with = |change: fn(&mut String, &mut String, &mut String)| {
            let mut event = hatch("a", "1", 1, "Bad");
            if let Kind::Hatched {
                buddy,
                name,
                species,
            } = &mut event.kind
            {
                change(buddy, name, species);
            }
            event
        };
        for bad in [
            with(|_, name, _| name.clear()),
            with(|_, name, _| *name = " Bad".into()),
            with(|_, name, _| *name = "x".repeat(33)),
            with(|_, name, _| *name = "a\x1b[2Jb".into()),
            with(|_, name, _| *name = "a\u{9b}2Jb".into()),
            with(|_, _, species| *species = "dragon".into()),
            with(|_, _, species| *species = "Ember".into()),
            with(|buddy, _, _| *buddy = "../../x".into()),
            with(|buddy, _, _| *buddy = buddy.to_uppercase()),
        ] {
            assert_eq!(name(&[("a", vec![bad.clone()])]), None, "{bad:?}");
            let good = hatch("b", "2", 2, "Good");
            let logs = [("a", vec![bad]), ("b", vec![good])];
            assert_eq!(name(&logs).as_deref(), Some("Good"));
        }
        let longest = "é".repeat(32);
        let log = vec![hatch("a", "1", 1, &longest)];
        assert_eq!(name(&[("a", log)]), Some(longest));
    }
}
