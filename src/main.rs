mod beach;
mod events;
mod frames;
mod hook;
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
    /// Stream the Buddy alone and the sessions' state as JSON lines, for a program that draws them.
    Frames {
        #[arg(long, value_enum, default_value_t = Species::Sprout)]
        species: Species,
        /// Show the pet in this folder of `pets/` in the data directory instead of the species.
        #[arg(long, value_name = "ID")]
        pet: Option<String>,
    },
    /// Record one agent hook payload from stdin. The host is `claude`.
    Hook {
        // Accept anything. A usage error exits with 2, which tells Claude Code to block.
        #[arg(
            value_name = "HOST",
            trailing_var_arg = true,
            allow_hyphen_values = true
        )]
        args: Vec<String>,
    },
}

fn main() -> io::Result<()> {
    match Cli::parse().command {
        Command::Watch { species } => watch::run(species),
        Command::Frames { species, pet } => frames::run(species, pet.as_deref()),
        Command::Hook { args } => {
            hook::run(args.first().map(String::as_str));
            Ok(())
        }
    }
}
