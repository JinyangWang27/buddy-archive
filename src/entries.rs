//! Buddy's entries among the hooks of an agent host: which ones are its own, and how to add, update and
//! remove them without touching anything else. Knows no files and no terminal.

use serde_json::{Map, Value, json};

type Object = Map<String, Value>;

/// What a command may end with, so that a missing binary never breaks a session.
const TAIL: &str = " 2>/dev/null || true";

/// One entry that a host needs to run `buddy hook`.
pub struct Entry {
    pub event: &'static str,
    /// What the event must be about. Without one, every such event counts.
    pub matcher: Option<&'static str>,
    /// In seconds. Without one, the host's own limit applies.
    pub timeout: Option<u32>,
}

/// One difference between the settings as they were and as they should be.
#[derive(Debug, PartialEq)]
pub enum Change {
    Add {
        event: String,
        matcher: Option<String>,
        timeout: Option<u32>,
        command: String,
    },
    Update {
        event: String,
        from: String,
        to: String,
    },
    Remove {
        event: String,
        command: String,
    },
}

/// The command of an entry that runs this program.
pub fn command(program: &str, host: &str) -> String {
    format!("{} hook {host}{TAIL}", quoted(program))
}

/// A text as one word of a shell command. In fish, that only holds without a backslash in it.
pub fn quoted(text: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+,@%:".contains(c);
    if text.chars().all(is_plain) {
        text.into()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// Whether a command does nothing but run a program called `buddy` with the arguments `hook` and the
/// host, with or without the tail. Mentioning Buddy is not enough.
pub fn is_own(command: &str, host: &str) -> bool {
    let command = command.trim();
    let command = command.strip_suffix(TAIL).unwrap_or(command);
    words(command).is_some_and(|words| match words.as_slice() {
        [program, hook, name] => is_buddy(program, cfg!(windows)) && hook == "hook" && name == host,
        _ => false,
    })
}

/// Whether a path leads to a program called `buddy`. On Windows it may have backslashes, and has an ending.
fn is_buddy(program: &str, is_windows: bool) -> bool {
    if !is_windows {
        return program.rsplit('/').next() == Some("buddy");
    }
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
    ["buddy", "buddy.exe"].contains(&name.to_ascii_lowercase().as_str())
}

/// The words of a simple shell command. `None` if the shell would do more with it than run a program.
fn words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        let literal = match (quote, c) {
            (_, c) if c.is_control() && c != '\t' => return None,
            (Some(open), c) if c == open => {
                quote = None;
                continue;
            }
            (Some('"'), '`' | '\\') => return None,
            (Some('"'), '(') if word.as_ref().is_some_and(|w| w.ends_with('$')) => return None,
            (Some(_), c) => c,
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_default();
                continue;
            }
            (None, ' ' | '\t') => {
                words.extend(word.take());
                continue;
            }
            (None, '\\') => chars.next().filter(|c| !c.is_control())?,
            (None, c) if ";&|<>()`#=*?[!".contains(c) => return None,
            (None, c) => c,
        };
        word.get_or_insert_default().push(literal);
    }
    words.extend(word);
    quote.is_none().then_some(words)
}

/// Refuses settings whose hooks are not laid out as Buddy knows them.
fn check(settings: &Object) -> Result<(), String> {
    let Some(hooks) = settings.get("hooks") else {
        return Ok(());
    };
    let hooks = hooks.as_object().ok_or("`hooks` is not an object")?;
    for (event, groups) in hooks {
        let groups = groups
            .as_array()
            .ok_or_else(|| format!("`hooks.{event}` is not a list"))?;
        for group in groups {
            let list = group.get("hooks").and_then(Value::as_array);
            let list = list
                .ok_or_else(|| format!("`hooks.{event}` has an entry without a list of `hooks`"))?;
            if !list.iter().all(Value::is_object) {
                return Err(format!("`hooks.{event}` has a hook that is not an object"));
            }
        }
    }
    Ok(())
}

/// The events in which a hook of someone else is at another place than before. A host may remember a
/// hook by its place.
pub fn moved(before: &Object, after: &Object, host: &str) -> Vec<String> {
    fn places<'a>(settings: &'a Object, host: &str) -> Vec<(&'a str, usize, usize)> {
        let mut places = Vec::new();
        let hooks = settings.get("hooks").and_then(Value::as_object);
        for (event, groups) in hooks.into_iter().flatten() {
            for (i, group) in groups.as_array().into_iter().flatten().enumerate() {
                let list = group.get("hooks").and_then(Value::as_array);
                for (j, hook) in list.into_iter().flatten().enumerate() {
                    if own_command(hook, host).is_none() {
                        places.push((event.as_str(), i, j));
                    }
                }
            }
        }
        places
    }
    // Their order never changes, so the same hook has the same number in both.
    let pairs = places(before, host).into_iter().zip(places(after, host));
    let mut events: Vec<String> = pairs
        .filter(|(old, new)| old != new)
        .map(|((event, ..), _)| event.into())
        .collect();
    events.dedup();
    events
}

/// The command of a hook if it is Buddy's.
fn own_command<'a>(hook: &'a Value, host: &str) -> Option<&'a str> {
    if hook.get("type")? != "command" {
        return None;
    }
    hook.get("command")?
        .as_str()
        .filter(|command| is_own(command, host))
}

/// Makes every entry of Buddy run `command`, and adds those that are missing. An entry that is there
/// keeps its matcher and its timeout, which the user may have chosen.
pub fn connect(
    settings: &mut Object,
    host: &str,
    entries: &[Entry],
    command: &str,
) -> Result<Vec<Change>, String> {
    check(settings)?;
    let mut changes = Vec::new();
    let mut found = Vec::new();
    let hooks = settings.get_mut("hooks").and_then(Value::as_object_mut);
    for (event, groups) in hooks.into_iter().flatten() {
        let groups = groups.as_array_mut().into_iter().flatten();
        let lists = groups.filter_map(|group| group.get_mut("hooks")?.as_array_mut());
        for hook in lists.flatten() {
            let Some(old) = own_command(hook, host).map(String::from) else {
                continue;
            };
            found.push(event.clone());
            if old != command {
                hook["command"] = command.into();
                changes.push(Change::Update {
                    event: event.clone(),
                    from: old,
                    to: command.into(),
                });
            }
        }
    }
    for entry in entries {
        if found.iter().any(|event| event == entry.event) {
            continue;
        }
        let mut hook = json!({"type": "command", "command": command});
        if let Some(timeout) = entry.timeout {
            hook["timeout"] = timeout.into();
        }
        let mut group = Object::new();
        if let Some(matcher) = entry.matcher {
            group.insert("matcher".into(), matcher.into());
        }
        group.insert("hooks".into(), json!([hook]));
        settings
            .entry("hooks")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .and_then(|hooks| {
                let groups = hooks.entry(entry.event).or_insert_with(|| json!([]));
                groups.as_array_mut()
            })
            .ok_or("`hooks` has an unknown shape")?
            .push(group.into());
        changes.push(Change::Add {
            event: entry.event.into(),
            matcher: entry.matcher.map(String::from),
            timeout: entry.timeout,
            command: command.into(),
        });
    }
    Ok(changes)
}

/// Removes every entry of Buddy, and what only they filled. What was empty before stays.
pub fn disconnect(settings: &mut Object, host: &str) -> Result<Vec<Change>, String> {
    check(settings)?;
    let mut changes = Vec::new();
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Ok(changes);
    };
    hooks.retain(|event, groups| {
        let Some(groups) = groups.as_array_mut() else {
            return true;
        };
        let before = groups.len();
        groups.retain_mut(|group| {
            let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
                return true;
            };
            let before = list.len();
            list.retain(|hook| {
                let Some(command) = own_command(hook, host) else {
                    return true;
                };
                changes.push(Change::Remove {
                    event: event.clone(),
                    command: command.into(),
                });
                false
            });
            list.len() == before || !list.is_empty()
        });
        groups.len() == before || !groups.is_empty()
    });
    if !changes.is_empty() && hooks.is_empty() {
        // Plain `remove` would move the last key here.
        settings.shift_remove("hooks");
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_command_that_just_runs_buddy_is_its_own() {
        for command in [
            "buddy hook claude",
            "  buddy  hook claude ",
            "buddy hook claude 2>/dev/null || true",
            "/usr/local/bin/buddy hook claude",
            "~/.cargo/bin/buddy hook claude",
            "\"$HOME/.cargo/bin/buddy\" hook claude",
            "'/My Tools (new)/buddy' hook claude 2>/dev/null || true",
            "\"/My Tools (new)/buddy\" hook claude",
            r"/My\ Tools/buddy hook claude",
        ] {
            assert!(is_own(command, "claude"), "{command}");
        }
        for command in [
            "",
            "buddy",
            "buddy hook",
            "buddy hook codex",
            "buddy hook claude --more",
            "buddy watch",
            "my-buddy hook claude",
            "/opt/buddy/run hook claude",
            "buddy.sh hook claude",
            "echo buddy hook claude",
            "notify 'buddy hook claude'",
            "'buddy hook claude'",
            "buddy hook claude; say done",
            "buddy hook claude && say done",
            "buddy hook claude || true",
            "buddy hook claude > log",
            "buddy hook claude\nsay done",
            "tee log | buddy hook claude",
            "NAME=/a/buddy hook claude",
            "\"$(pick)/buddy\" hook claude",
            "`pick`/buddy hook claude",
            "'buddy hook claude",
        ] {
            assert!(!is_own(command, "claude"), "{command}");
        }
    }

    #[test]
    fn the_program_has_an_ending_only_on_windows() {
        for (program, on_windows, elsewhere) in [
            ("buddy", true, true),
            ("/c/tools/buddy", true, true),
            ("buddy.exe", true, false),
            (r"C:\My Tools\buddy.exe", true, false),
            (r"C:\tools\Buddy.EXE", true, false),
            (r"C:\buddy\run.exe", false, false),
            (r"C:\tools\my-buddy.exe", false, false),
            ("buddy.exe.sh", false, false),
        ] {
            assert_eq!(is_buddy(program, true), on_windows, "{program}");
            assert_eq!(is_buddy(program, false), elsewhere, "{program}");
        }
    }

    #[test]
    fn hooks_of_others_move_only_if_an_own_one_before_them_goes() {
        let own = json!({"type": "command", "command": "buddy hook codex"});
        let other = json!({"type": "command", "command": "say done"});
        let settings = json!({"hooks": {
            "Group": [{"hooks": [own]}, {"hooks": [other]}, {"hooks": [other]}],
            "Same": [{"hooks": [own, other]}],
            "Last": [{"hooks": [other, own]}, {"hooks": [own]}],
            "Kept": [{"hooks": [other]}],
        }});
        let before = settings.as_object().unwrap();
        let mut after = before.clone();
        disconnect(&mut after, "codex").unwrap();
        assert_eq!(moved(before, &after, "codex"), ["Group", "Same"]);
        let mut after = before.clone();
        connect(&mut after, "codex", &[], "/new/buddy hook codex").unwrap();
        assert!(moved(before, &after, "codex").is_empty());
    }

    #[test]
    fn a_command_for_any_path_is_recognized_again() {
        for program in ["/bin/buddy", "/My Tools/buddy", "/it's $1 \"a\"=`b`/buddy"] {
            let command = command(program, "claude");
            assert!(is_own(&command, "claude"), "{command}");
            let words = words(command.strip_suffix(TAIL).unwrap()).unwrap();
            assert_eq!(words[0], program);
        }
        assert!(!is_own(&command("/bin/buddy-dev", "claude"), "claude"));
    }
}
