//! recweb: the desktop apps in a browser, plus the pages a server needs.

mod admin;
mod ops;
mod run;
mod server;
mod session;
mod wire;

use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where this program is, as it was when it started: after an update the
/// kernel names the replaced file, which nothing can start any more.
static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// The program to start for a helper or a run.
pub fn program() -> &'static Path {
    PROGRAM.get().expect("main sets it first")
}

fn find_program() -> anyhow::Result<PathBuf> {
    let path = std::env::current_exe()
        .map_err(|error| anyhow::anyhow!("could not find this program: {error}"))?;
    Ok(path
        .to_str()
        .and_then(|text| text.strip_suffix(" (deleted)"))
        .map(PathBuf::from)
        .unwrap_or(path))
}

#[derive(Parser)]
#[command(
    name = "recweb",
    version,
    about = "The web console for EmberOS, LevitateOS and AcornOS"
)]
struct Cli {
    /// Address to listen on when systemd did not pass a socket.
    #[arg(long, default_value = "0.0.0.0:9090")]
    bind: String,

    /// End after this many seconds with nobody signed in and no open connection;
    /// 0 keeps it running.
    #[arg(long, default_value_t = 0)]
    idle_exit_secs: u64,

    /// Loopback and plain HTTP only, with no sign-in, naming other programs and
    /// facts from RECWEB_* variables.
    #[arg(long)]
    dev: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// The helper the web server talks to for one signed-in person.
    Session {
        /// Pass on what needs root.
        #[arg(long)]
        root: bool,

        /// Read other programs and facts from RECWEB_* variables.
        #[arg(long)]
        dev: bool,
    },

    /// One change: reads its task on standard input, makes its folder and detaches.
    Run,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let _ = PROGRAM.set(find_program()?);
    match cli.command {
        Some(Command::Session { root, dev }) => session::enter(root, dev),
        Some(Command::Run) => run::main(),
        None => server::serve(cli.bind, cli.idle_exit_secs, cli.dev),
    }
}
