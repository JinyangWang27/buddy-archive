//! Which pet is drawn, decided once for every view, and what it does.

use crate::events::State;
use crate::pet::{self, Mood, Pet};
use crate::species::Species;
use crate::store::Store;

/// The user's own pet with its ID, or `None` for a species.
#[derive(Default)]
pub struct Choice {
    pub own: Option<(String, Pet)>,
    /// One line that says why no pet of the user's own is drawn, although there is or was asked for one.
    pub why: Option<String>,
}

/// `pet` and `species` are what the user asked for. A pet by its ID comes first, then a species. Without
/// either, the only readable pet in the data directory is drawn. With none or several, it is a species.
pub fn choose(store: Option<&Store>, pet: Option<&str>, species: Option<Species>) -> Choice {
    let mut choice = Choice::default();
    if let Some(id) = pet {
        match load(store, id) {
            Ok(pet) => choice.own = Some((id.into(), pet)),
            Err(why) => choice.why = Some(why),
        }
        return choice;
    }
    if species.is_some() {
        return choice;
    }
    for id in store.map(Store::pets).unwrap_or_default() {
        match load(store, &id) {
            Ok(_) if choice.own.is_some() => {
                return Choice {
                    own: None,
                    why: Some("no pet of your own shown: there are several, choose one".into()),
                };
            }
            Ok(pet) => {
                choice = Choice {
                    own: Some((id, pet)),
                    why: None,
                }
            }
            Err(why) if choice.own.is_none() => choice.why = choice.why.or(Some(why)),
            Err(_) => {}
        }
    }
    choice
}

/// A pet from the data directory, or one line that says why the species appears instead.
fn load(store: Option<&Store>, id: &str) -> Result<Pet, String> {
    if !pet::is_id(id) {
        return Err("pet not shown: an ID has only letters, digits, - and _, at most 64".into());
    }
    let read = |name: &str, longest| match store {
        Some(store) => store.pet_file(id, name, longest),
        None => Err("is missing".into()),
    };
    pet::load(read).map_err(|why| format!("pet {id} not shown: {why}"))
}

/// What the pet does while the sessions are in this state.
pub fn mood(state: &State, now: u64) -> Mood {
    let has_finished = state.bottles(now).iter().any(|bottle| !bottle.needs_you());
    Mood::new(
        state.needs_you(now),
        state.is_napping(now),
        has_finished,
        state.working(now) > 0,
    )
}
