//! recweb: the desktop apps in a browser, plus the pages a server needs.

mod admin;
mod ops;
mod run;
mod server;
mod session;
mod wire;

use clap::{Parser, Subcommand};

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
    match cli.command {
        Some(Command::Session { root, dev }) => session::enter(root, dev),
        Some(Command::Run) => run::main(),
        None => server::serve(cli.bind, cli.idle_exit_secs, cli.dev),
    }
}
