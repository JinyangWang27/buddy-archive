mod beach;
mod events;
mod frames;
mod hook;
mod open;
mod pane;
mod pet;
mod species;
mod store;
mod watch;

use std::io;

use clap::{Parser, Subcommand};

use species::Species;

/// A terminal pet that shows which of your coding agents is waiting for you.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Watch your Buddy on the beach. Press Enter to open a bottle and q, Esc or Ctrl-C to leave.
    Watch {
        // shortcut: read this from storage once `buddy hatch` exists
        #[arg(long, value_enum, default_value_t = Species::Sprout)]
        species: Species,
    },
    /// Open the most urgent bottle and go to its session, like Enter in `buddy watch`. Answers with
    /// one JSON object.
    Open {
        /// The Claude Code session this is called from. Its own bottle opens without a jump.
        #[arg(long, value_name = "ID", value_parser = id)]
        from: Option<String>,
        /// The `id` of the last answer. Without bottles, the next session that waits follows.
        #[arg(long, value_name = "ID", value_parser = id)]
        after: Option<String>,
    },
    /// Stream the Buddy alone and the sessions' state as JSON lines, for a program that draws them.
    Frames {
        #[arg(long, value_enum, default_value_t = Species::Sprout)]
        species: Species,
        /// Show the pet in this folder of `pets/` in the data directory instead of the species.
        #[arg(long, value_name = "ID")]
        pet: Option<String>,
    },
    /// Record one agent hook payload from stdin. The host is `claude` or `codex`.
    Hook {
        // Accept anything. A usage error exits with 2, which tells the host to block.
        #[arg(
            value_name = "HOST",
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        args: Vec<String>,
    },
}

/// IDs are only compared, and yet nothing but an ID gets in.
fn id(text: &str) -> Result<String, &'static str> {
    store::is_id(text)
        .then(|| text.into())
        .ok_or("expected a UUID")
}

fn main() -> io::Result<()> {
    match Cli::parse().command {
        Command::Watch { species } => watch::run(species),
        Command::Open { from, after } => {
            open::run(from.as_deref(), after.as_deref());
            Ok(())
        }
        Command::Frames { species, pet } => frames::run(species, pet.as_deref()),
        Command::Hook { args } => {
            hook::run(args.first().map(String::as_str));
            Ok(())
        }
    }
}
