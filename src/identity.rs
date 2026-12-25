//! Which Buddy the event logs hold.
//!
//! Nothing here is stored. The same logs name the same Buddy on every device, whatever its clock says.

use crate::events::{Event, Kind, Logs, in_order};
use crate::species::Species;
use crate::store::{is_canonical_id, parse_name};

/// The Buddy, the event it hatched with and the one that gave it its name since.
#[derive(Debug, PartialEq)]
pub struct Buddy<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub species: Species,
    pub hatched: &'a Event,
    /// `None` if it still has the name it hatched with.
    pub renamed: Option<&'a Event>,
}

impl<'a> Buddy<'a> {
    /// The earliest valid hatch in all logs. The event ID decides between equal times, so that the order in
    /// which logs are read never does. Later ones count for nothing. Its name is that of its latest valid
    /// rename, and here too the event ID decides between equal times.
    pub fn find(logs: &'a Logs) -> Option<Self> {
        let mut buddy = in_order(logs)
            .filter_map(Self::from_event)
            .min_by_key(|buddy| (buddy.hatched.at, buddy.hatched.id.as_str()))?;
        let renames = in_order(logs).filter_map(|event| Some((event, new_name(event, buddy.id)?)));
        if let Some((event, name)) = renames.max_by_key(|(event, _)| (event.at, event.id.as_str()))
        {
            (buddy.name, buddy.renamed) = (name, Some(event));
        }
        Some(buddy)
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
        let is_valid = is_canonical_id(buddy) && is_name(name);
        Some(Self {
            id: buddy,
            name,
            species: Species::from_key(species).filter(|_| is_valid)?,
            hatched: event,
            renamed: None,
        })
    }
}

/// The name an event gives to this Buddy, if it is a valid rename. It may come from another device too.
fn new_name<'a>(event: &'a Event, id: &str) -> Option<&'a str> {
    match &event.kind {
        Kind::Renamed { buddy, name } if buddy == id && is_name(name) => Some(name),
        _ => None,
    }
}

/// Whether a name is as `parse_name` returns it.
fn is_name(name: &String) -> bool {
    parse_name(name).as_ref() == Ok(name)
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

    fn rename(device: &str, id: &str, at: u64, buddy: &str, name: &str) -> Event {
        Event {
            kind: Kind::Renamed {
                buddy: buddy.into(),
                name: name.into(),
            },
            ..hatch(device, id, at, "")
        }
    }

    #[test]
    fn the_latest_rename_counts_wherever_its_log_sorts() {
        for (one, other) in [("a", "b"), ("b", "a")] {
            let born = hatch(one, "0", 5, "Born");
            let named = |first: Event, second: Event| {
                name(&[(one, vec![born.clone(), first]), (other, vec![second])]).unwrap()
            };
            let early = rename(one, "9", 7, BUDDY, "Early");
            let late = rename(other, "1", 8, BUDDY, "Late");
            assert_eq!(named(early.clone(), late), "Late");
            // The higher ID of two at the same time.
            let same = rename(other, "8", 7, BUDDY, "Same");
            assert_eq!(named(early.clone(), same), "Early");
            // A clock behind that of the hatch takes nothing from a rename.
            let before = rename(other, "1", 1, BUDDY, "Before");
            assert_eq!(named(before.clone(), before), "Before");
            for name in ["", " x", "a\x1b[2Jb", &"x".repeat(33)] {
                let bad = rename(other, "1", 9, BUDDY, name);
                assert_eq!(named(early.clone(), bad), "Early", "{name:?}");
            }
        }
    }

    #[test]
    fn a_rename_of_a_buddy_that_does_not_count_changes_nothing() {
        const LOST: &str = "00000000-0000-4000-8000-00000000000b";
        let mut lost = hatch("b", "2", 6, "Lost");
        if let Kind::Hatched { buddy, .. } = &mut lost.kind {
            *buddy = LOST.into();
        }
        let theirs = vec![lost, rename("b", "3", 9, LOST, "New")];
        assert_eq!(name(&[("b", theirs.clone())]).as_deref(), Some("New"));
        let logs = [("a", vec![hatch("a", "1", 5, "Born")]), ("b", theirs)];
        assert_eq!(name(&logs).as_deref(), Some("Born"));
        // Without any hatch it makes no Buddy.
        assert_eq!(name(&[("a", vec![rename("a", "1", 5, BUDDY, "x")])]), None);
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
