//! Turns one hook payload from an agent host into at most one event.

use std::env;
use std::error::Error;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::Deserialize;

use crate::codex::{self, Processes};
use crate::events::{Event, Kind, SCHEMA, work_is_news};
use crate::pane::{Pane, WORKSPACE};
use crate::store::{self, KnownPane, Store};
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
    let (name, session) = (host.name(), &payload.session_id);
    let is_over = kind == Kind::Ended;
    // Finding the pane of a Codex session takes time, in which a later hook may decide about it. So this
    // is on record before anything slow, and the result counts only if it still is. An ended session
    // needs no pane.
    let search = matches!((host, is_over), (Host::Codex, false)).then(store::new_id);
    let mut processes = None;
    let mut pane = None;
    let mut workspace = env::var(WORKSPACE).ok();
    // Before the event, so that nobody opens the bottle while the record still names an older pane.
    // Whatever goes wrong here must not cost the event, so the error waits until it is written.
    let recorded = match &search {
        None => {
            pane = Pane::from_env().filter(|_| matches!(host, Host::Claude));
            store.record_pane(name, session, pane.clone())
        }
        Some(id) => store.begin_search(name, session, id).and_then(|()| {
            // Its hooks may run in a server that several terminals share. The server keeps the variables
            // of the terminal that happened to start it.
            let own = Pane::from_env()
                .filter(|_| processes.insert(Processes::look()).host_has_terminal());
            if let Some(own) = own
                && store.end_search(name, session, id, KnownPane::certain(own.clone()))?
            {
                pane = Some(own);
            }
            Ok(())
        }),
    };
    store.append(&Event {
        schema: SCHEMA,
        id: store::new_id(),
        device_label: store.device_name(&device),
        device: device.clone(),
        at: now,
        host: name.into(),
        project: payload.project(),
        session: session.clone(),
        kind,
    })?;
    sync::request(&store);
    recorded?;
    // After the event, which must not wait for this. Until it is done, no pane is on record.
    if let (Some(id), None) = (search, &pane) {
        let cwd = payload.cwd.as_deref().map(Path::new);
        let found = cwd.and_then(|cwd| codex::pane_in(cwd, processes));
        // A hook that ended the session may have cleared the record right before this one began.
        let last = store.last_state(&device, name, session);
        match found.filter(|_| last.is_none_or(|last| last.kind != Kind::Ended)) {
            Some(found) => {
                let known = KnownPane::inferred(found.pane.clone());
                if store.end_search(name, session, &id, known)? {
                    // Not that of the server.
                    workspace = found.workspace;
                    pane = Some(found.pane);
                }
            }
            None => store.cancel_search(name, session, &id)?,
        }
    }
    // A strip that does not find the session on record would close again.
    if let Some(pane) = pane.filter(|_| !is_over) {
        strip::request(&store, &pane, workspace.as_deref());
    }
    Ok(())
}
