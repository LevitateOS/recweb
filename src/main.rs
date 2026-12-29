//! recweb: the desktop apps in a browser, plus the pages a server needs.

mod admin;
mod html;
mod ops;
mod server;
mod session;
mod ui;
mod wire;

use clap::{Parser, Subcommand};
/// This program, for a helper or a run; and a run, which is recmcp's.
use recmcp::{program, run};

/// Close this process to every other program of the same account: none may
/// open its pipes through `/proc`, trace it or dump its memory. The person's
/// helper holds the pipe to root's helper, and what is written there runs as
/// root, so without this any program of theirs has administrator access while
/// it is on. What this process starts is not closed in the same way.
fn keep_to_itself() -> anyhow::Result<()> {
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        anyhow::bail!(
            "could not close this process to other programs: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

#[derive(Parser)]
#[command(
    name = "recweb",
    version,
    about = "The web console of LevitateOS, EmberOS and AcornOS"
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

/// Whose run it is, as the helper that starts it says (`session.rs`).
fn whose() -> run::Whose {
    run::Whose {
        root: std::env::var("RECWEB_RUN_ROOT").as_deref() == Ok("1"),
        user: std::env::var("RECWEB_RUN_USER").ok(),
        root_runs: std::env::var_os("RECWEB_RUNS").map(Into::into),
    }
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    // First, for every process of this program: the server, the helpers and a run.
    keep_to_itself()?;
    recmcp::remember_program()?;
    match cli.command {
        Some(Command::Session { root, dev }) => session::enter(root, dev),
        Some(Command::Run) => run::main(whose()),
        None => server::serve(cli.bind, cli.idle_exit_secs, cli.dev),
    }
}
