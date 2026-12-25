mod background;
mod beach;
mod choice;
mod cmux;
mod codex;
mod config_file;
mod connect;
mod daylight;
mod entries;
mod events;
mod frames;
mod git;
mod hatch;
mod hook;
mod identity;
mod journal;
mod json;
mod level;
mod nap;
mod open;
mod pane;
mod pet;
mod program;
mod progression;
mod rex;
mod species;
mod sprite;
mod store;
mod strip;
mod sync;
mod watch;

use std::io::{self, ErrorKind, Write};
use std::process;

use clap::{Parser, Subcommand};

use species::Species;
use store::Store;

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
        /// Without it and `--pet`, the only pet of your own, else the species of the hatched Buddy, else
        /// sprout.
        #[arg(long, value_enum)]
        species: Option<Species>,
        /// Show the pet in this folder of `pets/` in the data directory instead of the species.
        #[arg(long, value_name = "ID")]
        pet: Option<String>,
        /// Leave when no agent session is left beside it. The strip runs this.
        #[arg(long, hide = true)]
        strip: bool,
    },
    /// Open the most urgent bottle and go to its session, like Enter in `buddy watch`: the longest wait,
    /// else what finished last. Answers with one JSON object.
    Open {
        /// The Claude Code session this is called from. Its own finished bottle is left out, and one that
        /// waits opens without a jump.
        #[arg(long, value_name = "ID", value_parser = id)]
        from: Option<String>,
        /// The `id` of the last answer. Without bottles, the next session that waits follows.
        #[arg(long, value_name = "ID", value_parser = id)]
        after: Option<String>,
    },
    /// Stream the Buddy alone and the sessions' state as JSON lines, for a program that draws them.
    Frames {
        /// Without it and `--pet`, the only pet of your own, else the species of the hatched Buddy, else
        /// sprout.
        #[arg(long, value_enum)]
        species: Option<Species>,
        /// Show the pet in this folder of `pets/` in the data directory instead of the species.
        #[arg(long, value_name = "ID")]
        pet: Option<String>,
        /// The Claude Code session that shows the stream. Its own finished bottle is left out.
        #[arg(long, value_name = "ID", value_parser = id)]
        from: Option<String>,
    },
    /// Hatch your Buddy. If there is one already, here or on a device that has synced, it stays as it is.
    Hatch {
        /// 1 to 32 characters.
        #[arg(value_name = "NAME", value_parser = store::parse_name, default_value = hatch::DEFAULT_NAME)]
        name: String,
        /// Sprout if left out. If you have a pet of your own, it is drawn instead where possible.
        #[arg(long, value_enum)]
        species: Option<Species>,
    },
    /// Give your Buddy another name, on all your devices.
    Rename {
        /// 1 to 32 characters.
        #[arg(value_name = "NAME", value_parser = store::parse_name)]
        name: String,
    },
    /// Print who your Buddy is, when and where it hatched, and its level.
    Status {
        /// Print one JSON object instead.
        #[arg(long)]
        json: bool,
    },
    /// Print the level of your Buddy and what earned it, worked out from the event logs.
    Level {
        /// Print one JSON object instead.
        #[arg(long)]
        json: bool,
    },
    /// Print the name this device is shown under, or set it. Other devices will see it.
    DeviceName {
        /// 1 to 32 characters. Without it, the current name is printed.
        #[arg(value_name = "NAME", value_parser = store::parse_name)]
        name: Option<String>,
    },
    /// Exchange event logs with your other devices now. Once a transport is set up, this also happens
    /// by itself.
    Sync {
        #[command(subcommand)]
        action: Option<SyncAction>,
    },
    /// Let `buddy watch` open by itself in a small pane below agent sessions, once per window. Only in
    /// Rex. Without a subcommand, print whether it does.
    Strip {
        #[command(subcommand)]
        action: Option<StripAction>,
    },
    /// Add Buddy's hook entries to the settings of an agent program. Shows them and asks first.
    Connect(connect::Request),
    /// Remove Buddy's hook entries from the settings of an agent program. Shows them and asks first.
    Disconnect(connect::Request),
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

#[derive(Subcommand)]
enum SyncAction {
    /// Use a git repository, now and by itself from then on. Keep it private, it shows the folder name of each session.
    Git {
        /// https://, ssh://, file://, user@host:path or a local path.
        // Checked later, because a usage error would repeat an address that may hold a token.
        #[arg(value_name = "URL", allow_hyphen_values = true)]
        url: String,
    },
    /// Print whether sync is set up, when it last worked and why it failed. Fails if it does not work.
    Status,
    /// Forget the transport. Logs that arrived stay, and so does the remote.
    Off,
    /// What hooks and views start. Prints nothing.
    #[command(name = sync::BACKGROUND, hide = true)]
    Background,
}

#[derive(Subcommand)]
enum StripAction {
    /// Open strips from now on, also in windows where you closed one.
    On,
    /// Open no strips. Those that are open close within seconds.
    Off,
    /// Print whether strips open.
    Status,
    /// What hooks start. Prints nothing.
    #[command(name = strip::OPEN, hide = true)]
    Open,
}

/// IDs are only compared, and yet nothing but an ID gets in.
fn id(text: &str) -> Result<String, &'static str> {
    store::is_id(text)
        .then(|| text.into())
        .ok_or("expected a UUID")
}

fn device_name(name: Option<String>) -> io::Result<()> {
    let store = Store::from_env().ok_or_else(|| io::Error::other("no home directory"))?;
    let name = match name {
        Some(name) => {
            store.set_device_name(&name)?;
            name
        }
        None => store.device_name(&store.device()?),
    };
    match writeln!(io::stdout(), "{name}") {
        // The reader left early, which is fine.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn sync(action: Option<SyncAction>) -> io::Result<()> {
    let store = Store::from_env().ok_or_else(|| io::Error::other("no home directory"))?;
    match action {
        None => sync::run(&store),
        Some(SyncAction::Git { url }) => sync::use_git(&store, &url),
        Some(SyncAction::Status) => {
            if !sync::status(&store)? {
                process::exit(1);
            }
            Ok(())
        }
        Some(SyncAction::Off) => sync::off(&store),
        Some(SyncAction::Background) => {
            sync::background(&store);
            Ok(())
        }
    }
}

fn strip(action: Option<StripAction>) -> io::Result<()> {
    let store = Store::from_env().ok_or_else(|| io::Error::other("no home directory"))?;
    match action {
        None | Some(StripAction::Status) => strip::status(&store),
        Some(StripAction::On) => strip::on(&store),
        Some(StripAction::Off) => strip::off(&store),
        Some(StripAction::Open) => {
            strip::open(&store);
            Ok(())
        }
    }
}

fn main() -> io::Result<()> {
    match Cli::parse().command {
        Command::Watch {
            species,
            pet,
            strip,
        } => watch::run(species, pet.as_deref(), strip),
        Command::Open { from, after } => {
            open::run(from.as_deref(), after.as_deref());
            Ok(())
        }
        Command::Frames { species, pet, from } => {
            frames::run(species, pet.as_deref(), from.as_deref())
        }
        Command::Hatch { name, species } => {
            if let Err(e) = hatch::hatch(&name, species) {
                let _ = writeln!(io::stderr(), "buddy hatch: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::Rename { name } => {
            if let Err(e) = hatch::rename(&name) {
                let _ = writeln!(io::stderr(), "buddy rename: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::Status { json } => {
            if let Err(e) = hatch::status(json) {
                let _ = writeln!(io::stderr(), "buddy status: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::Level { json } => {
            if let Err(e) = level::run(json) {
                let _ = writeln!(io::stderr(), "buddy level: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::DeviceName { name } => {
            if let Err(e) = device_name(name) {
                let _ = writeln!(io::stderr(), "buddy device-name: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::Sync { action } => {
            if let Err(e) = sync(action) {
                let _ = writeln!(io::stderr(), "buddy sync: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::Strip { action } => {
            if let Err(e) = strip(action) {
                let _ = writeln!(io::stderr(), "buddy strip: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::Connect(request) => {
            if let Err(e) = connect::connect(&request) {
                let _ = writeln!(io::stderr(), "buddy connect: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::Disconnect(request) => {
            if let Err(e) = connect::disconnect(&request) {
                let _ = writeln!(io::stderr(), "buddy disconnect: {e}");
                process::exit(1);
            }
            Ok(())
        }
        Command::Hook { args } => {
            hook::run(args.first().map(String::as_str));
            Ok(())
        }
    }
}
