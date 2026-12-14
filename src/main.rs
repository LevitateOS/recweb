//! recweb: the desktop apps in a browser, plus the pages a server needs.

mod admin;
mod ops;
mod server;
mod session;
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

    /// For an agent in a chat: speaks MCP on standard input and output, as this
    /// person and never as root.
    Mcp {
        /// Refuse every change the person cannot be asked about, instead of
        /// trusting the host's own question.
        #[arg(long)]
        strict: bool,

        /// Pass this variable of the environment on to everything that runs.
        #[arg(long, value_name = "NAME")]
        pass_env: Vec<String>,

        /// Read other programs and facts from RECWEB_* variables.
        #[arg(long)]
        dev: bool,
    },
}

/// Whose run it is, as the helper that starts it says (`session.rs`).
fn whose() -> run::Whose {
    run::Whose {
        root: std::env::var("RECWEB_RUN_ROOT").as_deref() == Ok("1"),
        user: std::env::var("RECWEB_RUN_USER").ok(),
        root_runs: std::env::var_os("RECWEB_RUNS").map(Into::into),
    }
}

/// Where the person gives administrator access themselves: this page in a
/// browser, under the port of `bind`.
fn page_address(bind: &str) -> String {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let host = match host.trim() {
        "" => "localhost",
        host => host,
    };
    let port = bind.rsplit(':').next().unwrap_or("9090");
    format!("https://{host}:{port}")
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    // First, for every process of this program: the server, the helpers, a run
    // and the one an agent talks to.
    keep_to_itself()?;
    recmcp::remember_program()?;
    match cli.command {
        Some(Command::Session { root, dev }) => session::enter(root, dev),
        Some(Command::Run) => run::main(whose()),
        Some(Command::Mcp {
            strict,
            pass_env,
            dev,
        }) => recmcp::mcp::serve(
            ops::SURFACE,
            recmcp::mcp::Options {
                strict,
                pass_env,
                dev,
                admin_at: Some(page_address(&cli.bind)),
            },
        ),
        None => server::serve(cli.bind, cli.idle_exit_secs, cli.dev),
    }
}
