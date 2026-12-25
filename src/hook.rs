//! Turns one hook payload from an agent host into at most one event.

use std::error::Error;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::Deserialize;

use crate::codex::{self, Processes};
use crate::events::{Event, Kind, SCHEMA, work_is_news};
use crate::pane::Pane;
use crate::store::{self, Store};
use crate::{strip, sync};

/// The only fields Buddy reads. Prompts, messages and tool input are never kept.
#[derive(Deserialize)]
struct Payload {
    hook_event_name: String,
    session_id: String,
    cwd: Option<String>,
    /// Only Claude Code sends it.
    notification_type: Option<String>,
    /// Only compared with the one tool that asks the user something.
    tool_name: Option<String>,
}

/// An agent program that runs `buddy hook`.
#[derive(Clone, Copy)]
enum Host {
    Claude,
    Codex,
}

impl Host {
    fn from_name(name: &str) -> Option<Self> {
        [Self::Claude, Self::Codex]
            .into_iter()
            .find(|host| host.name() == name)
    }

    /// Part of a session's identity, in the log and in the pane record.
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    fn kind(self, payload: &Payload) -> Option<Kind> {
        match self {
            Self::Claude => payload.claude_kind(),
            Self::Codex => payload.codex_kind(),
        }
    }
}

impl Payload {
    fn claude_kind(&self) -> Option<Kind> {
        match self.hook_event_name.as_str() {
            "UserPromptSubmit" | "PostToolUse" | "PostToolUseFailure" => Some(Kind::Working),
            "Notification" => match self.notification_type.as_deref()? {
                // Not `idle_prompt`. It follows every finished turn and would make all of them wave.
                "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog" => {
                    Some(Kind::NeedsYou)
                }
                _ => None,
            },
            "Stop" => Some(Kind::Finished),
            "SessionEnd" => Some(Kind::Ended),
            _ => None,
        }
    }

    fn codex_kind(&self) -> Option<Kind> {
        match self.hook_event_name.as_str() {
            "UserPromptSubmit" | "PostToolUse" => Some(Kind::Working),
            "PermissionRequest" => Some(Kind::NeedsYou),
            // Codex waits for the answers before this tool returns.
            "PreToolUse" if self.tool_name.as_deref() == Some("request_user_input") => {
                Some(Kind::NeedsYou)
            }
            "Stop" => Some(Kind::Finished),
            // The user stopped the turn, so it neither works nor waits, and there is no news to read.
            "Interrupt" | "SessionEnd" => Some(Kind::Ended),
            _ => None,
        }
    }

    fn is_tool_call(&self) -> bool {
        self.hook_event_name.starts_with("PostToolUse")
    }

    /// The last part of the working directory. The rest of the path stays on the device.
    fn project(&self) -> String {
        self.cwd
            .as_deref()
            .and_then(|cwd| Path::new(cwd).file_name())
            .map_or("unknown".into(), |name| name.to_string_lossy().into_owned())
    }
}

/// Never fails and never writes to stdout, because the host reacts to both.
pub fn run(host: Option<&str>) {
    if let Err(e) = record(host) {
        let _ = writeln!(io::stderr(), "buddy hook: {e}");
    }
}

fn record(host: Option<&str>) -> Result<(), Box<dyn Error>> {
    let mut input = Vec::new();
    io::stdin().read_to_end(&mut input)?;
    let name = host.unwrap_or_default();
    let host = Host::from_name(name)
        .ok_or_else(|| format!("unknown host {name:?}, expected claude or codex"))?;
    let payload: Payload = serde_json::from_slice(&input)?;
    let Some(kind) = host.kind(&payload) else {
        return Ok(());
    };
    let store = Store::from_env().ok_or("no home directory")?;
    let device = store.device()?;
    let now = store::now();
    if payload.is_tool_call() {
        let last = store.last_state(&device, host.name(), &payload.session_id);
        if !work_is_news(last.as_ref(), now) {
            return Ok(());
        }
    }
    // Before the event, so that nobody opens the bottle while the record still names an older pane.
    // Whatever goes wrong here must not cost the event, so the error waits until it is written.
    let mut processes = None;
    let mut pane = Pane::from_env().filter(|_| match host {
        Host::Claude => true,
        // Its hooks may run in a server that several terminals share. The server keeps the variables of
        // the terminal that happened to start it.
        Host::Codex => processes.insert(Processes::look()).host_has_terminal(),
    });
    let (name, session) = (host.name(), &payload.session_id);
    let is_over = kind == Kind::Ended;
    let search = match (host, &pane, &payload.cwd) {
        (Host::Codex, None, Some(cwd)) if !is_over => Some((store::new_id(), cwd)),
        _ => None,
    };
    let recorded = match &search {
        Some((id, _)) => store.begin_search(name, session, id),
        None => store.record_pane(name, session, pane.clone()),
    };
    store.append(&Event {
        schema: SCHEMA,
        id: store::new_id(),
        device_label: store.device_name(&device),
        device,
        at: now,
        host: name.into(),
        project: payload.project(),
        session: session.clone(),
        kind,
    })?;
    sync::request(&store);
    // Again, because an older hook of this session may have begun its search right before the event. An
    // ended session must not get a pane back.
    let forgotten = if is_over && pane.is_none() {
        store.record_pane(name, session, None)
    } else {
        Ok(())
    };
    recorded.and(forgotten)?;
    // After the event, which must not wait for this. Until it is done, no pane is on record.
    if let Some((id, cwd)) = search
        && let Some(found) = codex::pane_in(Path::new(cwd), processes)
        && store.end_search(name, session, &id, found.clone())?
    {
        pane = Some(found);
    }
    // A strip that does not find the session on record would close again.
    if let Some(pane) = pane.filter(|_| !is_over) {
        strip::request(&store, &pane);
    }
    Ok(())
}
