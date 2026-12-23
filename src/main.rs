mod beach;
mod species;

use std::io::{self, ErrorKind, IsTerminal, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use signal_hook::consts::SIGTERM;
use signal_hook::flag;

use species::Species;

/// A terminal companion that grows as it helps you work with coding agents.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Watch your Buddy enjoy the beach. Press q, Esc or Ctrl-C to leave.
    Watch {
        // shortcut: read this from storage once `buddy hatch` exists
        #[arg(long, value_enum, default_value_t = Species::Sprout)]
        species: Species,
    },
}

fn main() -> io::Result<()> {
    match Cli::parse().command {
        Command::Watch { species } => watch(species),
    }
}

fn watch(species: Species) -> io::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        // shortcut: the name is fixed, read it from storage once `buddy hatch` exists
        let text = "Levey is enjoying the sunshine on the beach.";
        return match writeln!(io::stdout(), "{text}") {
            // The reader left early, which is fine.
            Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
            result => result,
        };
    }
    // Leave through the loop when killed, so the terminal is restored.
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [
        SIGTERM,
        #[cfg(unix)]
        signal_hook::consts::SIGHUP,
    ] {
        // A second signal exits at once, in case a frozen pane blocks the loop.
        flag::register_conditional_shutdown(signal, 1, Arc::clone(&stop))?;
        flag::register(signal, Arc::clone(&stop))?;
    }

    let start = Instant::now();
    ratatui::run(|terminal| {
        while !stop.load(Ordering::Relaxed) {
            let t = start.elapsed().as_secs_f32();
            let area = terminal
                .draw(|frame| beach::render(frame.area(), frame.buffer_mut(), t, species.look()))?
                .area;
            let pause = if beach::is_quiet(area) { 250 } else { 100 };
            if event::poll(Duration::from_millis(pause))?
                && let Event::Key(key) = event::read()?
                && is_quit(key)
            {
                break;
            }
        }
        Ok(())
    })
}

fn is_quit(key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => true,
        KeyCode::Char('c') => key.modifiers.contains(KeyModifiers::CONTROL),
        _ => false,
    }
}
