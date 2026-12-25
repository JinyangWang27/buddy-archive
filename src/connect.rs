//! `buddy connect` and `buddy disconnect`: add Buddy's hook entries to the settings of an agent host, or
//! remove them, once the user has seen the changes and agreed.

use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::path::{self, PathBuf};

use clap::{Args, ValueEnum};
use serde::Serialize;
use serde_json::ser::{PrettyFormatter, Serializer};
use serde_json::{Map, Value};

use crate::config_file::ConfigFile;
use crate::entries::{self, Change, Entry};
use crate::json::Unique;

/// An agent host whose settings Buddy can change. All that is particular to one is in its `impl`.
#[derive(Clone, Copy, ValueEnum)]
pub enum Host {
    /// Claude Code
    Claude,
    /// Codex
    Codex,
}

impl Host {
    /// The argument of `buddy hook`.
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    /// The user's own settings file.
    fn settings(self) -> io::Result<PathBuf> {
        let (variable, directory, file) = match self {
            Self::Claude => ("CLAUDE_CONFIG_DIR", ".claude", "settings.json"),
            // Codex also reads hooks from its `config.toml`, which Buddy leaves alone.
            Self::Codex => ("CODEX_HOME", ".codex", "hooks.json"),
        };
        let set = env::var_os(variable).filter(|dir: &OsString| !dir.is_empty());
        set.map(PathBuf::from)
            .or_else(|| Some(env::home_dir()?.join(directory)))
            .map(|directory| directory.join(file))
            .ok_or_else(|| io::Error::other("no home directory"))
    }

    fn entries(self) -> &'static [Entry] {
        const fn entry(event: &'static str) -> Entry {
            Entry {
                event,
                matcher: None,
                timeout: Some(5),
            }
        }
        match self {
            Self::Claude => {
                const {
                    &[
                        entry("UserPromptSubmit"),
                        entry("PostToolUse"),
                        entry("PostToolUseFailure"),
                        Entry {
                            matcher: Some(
                                "permission_prompt|elicitation_dialog|elicitation_url_dialog",
                            ),
                            ..entry("Notification")
                        },
                        entry("Stop"),
                        // Claude Code gives it 1.5 seconds.
                        Entry {
                            timeout: None,
                            ..entry("SessionEnd")
                        },
                    ]
                }
            }
            Self::Codex => {
                const {
                    &[
                        entry("UserPromptSubmit"),
                        entry("PostToolUse"),
                        entry("PermissionRequest"),
                        Entry {
                            matcher: Some("^request_user_input$"),
                            ..entry("PreToolUse")
                        },
                        entry("Stop"),
                        // Codex allows these two 3 seconds at most.
                        Entry {
                            timeout: Some(3),
                            ..entry("Interrupt")
                        },
                        Entry {
                            timeout: Some(3),
                            ..entry("SessionEnd")
                        },
                    ]
                }
            }
        }
    }

    /// What to know before agreeing. `moved` names the events in which hooks of others change places.
    fn cautions(self, changes: &[Change], moved: &[String]) -> Vec<String> {
        let mut cautions = Vec::new();
        match self {
            Self::Claude => {}
            // Codex stores a hash of each trusted hook under its file, event and place in the list.
            Self::Codex => {
                if changes.iter().any(|c| matches!(c, Change::Update { .. })) {
                    cautions.push(
                        "Codex skips a changed hook until you trust it again in /hooks.".into(),
                    );
                }
                if !moved.is_empty() {
                    cautions.push(format!(
                        "Hooks of others move up in {}. Codex remembers trust by place, so it may skip \
                         them until you trust them again in /hooks.",
                        moved.join(", ")
                    ));
                }
            }
        }
        cautions
    }

    /// What may still be missing although every entry is there.
    fn reminder(self) -> Option<&'static str> {
        match self {
            Self::Claude => None,
            Self::Codex => Some(
                "Buddy cannot see whether Codex trusts these hooks. If no events arrive, open /hooks in \
                 Codex and trust them.",
            ),
        }
    }

    /// What is left to the user after the change.
    fn next_steps(self, changes: &[Change]) -> Vec<&'static str> {
        match self {
            Self::Claude => {
                let mut steps = vec![
                    "Claude Code sessions that are already open may keep their old hooks until you \
                     restart them or open /hooks in them once.",
                ];
                if cfg!(windows) && !changes.iter().all(|c| matches!(c, Change::Remove { .. })) {
                    steps.push(
                        "These entries need Git Bash, which Claude Code uses for hooks if Git for \
                         Windows is installed. They do not work in PowerShell.",
                    );
                }
                steps
            }
            Self::Codex => {
                let mut steps = Vec::new();
                if !changes.iter().all(|c| matches!(c, Change::Remove { .. })) {
                    steps.push(
                        "Codex skips new and changed hooks until you trust them. It asks at its next \
                         start (\"Hooks need review\"), or open /hooks. Buddy cannot do this for you.",
                    );
                }
                steps.push(
                    "Codex sessions that are already open may keep their old hooks until you restart \
                     them.",
                );
                steps
            }
        }
    }
}

#[derive(Args)]
pub struct Request {
    /// The agent program.
    #[arg(value_name = "HOST", value_enum)]
    host: Host,
    /// Change this settings file instead of your own one, for example `.claude/settings.json` or
    /// `.codex/hooks.json` of a project.
    #[arg(long, value_name = "PATH")]
    file: Option<PathBuf>,
    /// Agree to the changes in advance.
    #[arg(long)]
    yes: bool,
}

pub fn connect(request: &Request) -> io::Result<()> {
    let host = request.host.name();
    if cfg!(windows) && matches!(request.host, Host::Codex) {
        return Err(io::Error::other(
            "Buddy has no entries for Codex on Windows yet. Its own are for a Unix shell",
        ));
    }
    // As it was started, so that a link that survives updates stays in the path. Linux resolves it.
    let program = path::absolute(env::current_exe()?)?;
    let program = program
        .to_str()
        .ok_or_else(|| io::Error::other("the path of this program is not valid UTF-8"))?;
    let command = entries::command(program, host);
    if !entries::is_own(&command, host) {
        return Err(io::Error::other(format!(
            "this program is {program:?}. Buddy recognizes its entries by the file name `buddy`, so \
             rename it first"
        )));
    }
    let entries = request.host.entries();
    change(
        request,
        "Buddy is already connected. Nothing to change in",
        request.host.reminder(),
        |settings| entries::connect(settings, host, entries, &command),
    )
}

pub fn disconnect(request: &Request) -> io::Result<()> {
    change(request, "Buddy has no entries in", None, |settings| {
        entries::disconnect(settings, request.host.name())
    })
}

/// Shows what `edit` would do to the settings, asks, and does it. If that is nothing, it says so, followed
/// by the reminder.
fn change(
    request: &Request,
    nothing_to_do: &str,
    reminder: Option<&str>,
    edit: impl FnOnce(&mut Map<String, Value>) -> Result<Vec<Change>, String>,
) -> io::Result<()> {
    let path = match &request.file {
        Some(path) => path.clone(),
        None => request.host.settings()?,
    };
    let about = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", path.display()));
    let refuse = |why: String| about(io::Error::other(format!("{why}. It was left as it is")));

    let file = ConfigFile::open(&path).map_err(about)?;
    let old = file
        .content()
        .map(|text| str::from_utf8(text).map_err(|_| refuse("it is not valid UTF-8".into())))
        .transpose()?;
    let mut settings: Map<String, Value> = match old {
        Some(text) => match serde_json::from_str(text) {
            Ok(Unique(Value::Object(settings))) => settings,
            Ok(_) => return Err(refuse("it does not hold a JSON object".into())),
            // Valid JSON, but a repeated key would get lost.
            Err(e) if e.is_data() => return Err(refuse(e.to_string())),
            Err(e) => return Err(refuse(format!("it is not valid JSON ({e})"))),
        },
        None => Map::new(),
    };
    let is_laid_out_anew =
        old.is_some_and(|text| render(&settings, text).ok().as_deref() != Some(text.as_bytes()));
    let before = settings.clone();
    let changes = edit(&mut settings).map_err(refuse)?;

    let mut out = io::stdout();
    if changes.is_empty() {
        writeln!(out, "{nothing_to_do} {}.", file.named().display())?;
        if let Some(reminder) = reminder {
            writeln!(out, "{reminder}")?;
        }
        return Ok(());
    }
    let new = render(&settings, old.unwrap_or("\n"))?;
    preview(&mut out, &file, &changes, is_laid_out_anew)?;
    let moved = entries::moved(&before, &settings, request.host.name());
    for caution in request.host.cautions(&changes, &moved) {
        writeln!(out, "{caution}")?;
    }
    if !request.yes {
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            return Err(io::Error::other(
                "nothing was changed, because there is no terminal to ask in. Run this in a terminal, \
                 or add --yes to agree to the changes above",
            ));
        }
        write!(out, "\nChange this file? [y/N] ")?;
        out.flush()?;
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer)? == 0 {
            writeln!(out)?;
        }
        if !["y", "yes"].contains(&answer.trim().to_ascii_lowercase().as_str()) {
            return writeln!(out, "Nothing was changed.");
        }
    }
    file.replace(&new).map_err(about)?;

    // It is done, whether or not someone still reads this.
    let count = match changes.len() {
        1 => "1 entry".into(),
        n => format!("{n} entries"),
    };
    let _ = writeln!(out, "\nChanged {count} in {}.", file.real().display());
    if old.is_some() {
        let backup = file.backup();
        let _ = writeln!(out, "The previous content is in {}.", backup.display());
    }
    for step in request.host.next_steps(&changes) {
        let _ = writeln!(out, "{step}");
    }
    Ok(())
}

fn preview(
    out: &mut impl Write,
    file: &ConfigFile,
    changes: &[Change],
    is_laid_out_anew: bool,
) -> io::Result<()> {
    writeln!(out, "Settings file: {}", file.named().display())?;
    if file.real() != file.named() {
        writeln!(out, "It leads to:   {}", file.real().display())?;
    }
    if file.content().is_none() {
        writeln!(out, "It does not exist yet and will be created.")?;
    }
    writeln!(out)?;
    for change in changes {
        match change {
            Change::Add {
                event,
                matcher,
                timeout,
                command,
            } => {
                writeln!(out, "Add to {event}:")?;
                writeln!(out, "    {command}")?;
                if let Some(matcher) = matcher {
                    writeln!(out, "    only for {matcher}")?;
                }
                if let Some(timeout) = timeout {
                    writeln!(out, "    stopped after {timeout} seconds")?;
                }
            }
            Change::Update { event, from, to } => {
                writeln!(out, "Change in {event}:")?;
                writeln!(out, "    from {from}")?;
                writeln!(out, "    to   {to}")?;
            }
            Change::Remove { event, command } => {
                writeln!(out, "Remove from {event}:")?;
                writeln!(out, "    {command}")?;
            }
        }
    }
    writeln!(out, "\nAll other settings and hooks stay.")?;
    if is_laid_out_anew {
        writeln!(out, "Line breaks and spaces in the file will change.")?;
    }
    Ok(())
}

/// The settings as text, with the indentation and the last line break of the text they came from.
fn render(settings: &Map<String, Value>, like: &str) -> io::Result<Vec<u8>> {
    let indent = like.lines().find_map(|line| {
        let (indent, rest) = line.split_at(line.len() - line.trim_start().len());
        (!indent.is_empty() && !rest.is_empty()).then_some(indent)
    });
    let formatter = PrettyFormatter::with_indent(indent.unwrap_or("  ").as_bytes());
    let mut text = Vec::new();
    settings.serialize(&mut Serializer::with_formatter(&mut text, formatter))?;
    if like.ends_with('\n') {
        text.push(b'\n');
    }
    Ok(text)
}
