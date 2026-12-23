//! Turns one hook payload from an agent host into at most one event.

use std::error::Error;
use std::io::{self, Read, Write};
use std::path::Path;

use serde::Deserialize;

use crate::events::{Event, Kind, SCHEMA, work_is_news};
use crate::pane::Pane;
use crate::store::{self, Store};

/// The only fields Buddy reads. Prompts, messages and tool input are never kept.
#[derive(Deserialize)]
struct Payload {
    hook_event_name: String,
    session_id: String,
    cwd: Option<String>,
    notification_type: Option<String>,
}

impl Payload {
    fn kind(&self) -> Option<Kind> {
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
    let host = host.unwrap_or_default();
    if host != "claude" {
        return Err(format!("unknown host {host:?}, expected claude").into());
    }
    let payload: Payload = serde_json::from_slice(&input)?;
    let Some(kind) = payload.kind() else {
        return Ok(());
    };
    let store = Store::from_env().ok_or("no home directory")?;
    let device = store.device()?;
    let now = store::now();
    if payload.is_tool_call() {
        let last = store.last_state(&device, host, &payload.session_id);
        if !work_is_news(last.as_ref(), now) {
            return Ok(());
        }
    }
    store.append(&Event {
        schema: SCHEMA,
        id: store::new_id(),
        device,
        device_label: store::device_label(),
        at: now,
        host: host.into(),
        project: payload.project(),
        session: payload.session_id.clone(),
        kind,
    })?;
    // Last, so that nothing that goes wrong here can cost the event.
    store.record_pane(host, &payload.session_id, Pane::from_env())?;
    Ok(())
}
