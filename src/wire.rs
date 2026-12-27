//! The one JSON object per line spoken between the processes of docs/how-it-works.md 2.1.
//! Both ends use these types: the web server, the person's helper and root's
//! helper. What the lines carry of a failure and of a run is recmcp's.

pub use recmcp::wire::{Failure, FailureKind, ListedRun, NewRun, OutputLine, RunEnd, RunTask};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The version the hello carries. A helper that speaks another one is refused.
pub const HELLO_VERSION: u32 = 1;

// ---------------------------------------------------------------- the helper

/// The helper's first line: who it runs as. Root's helper says `root: true`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub hello: u32,
    pub user: String,
    pub uid: u32,
    pub root: bool,
}

/// One thing the server asks the helper to do. `args` is the object of the
/// operations of docs/how-it-works.md 2.2, checked by [`crate::ops`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ask {
    pub id: u64,
    pub op: String,
    #[serde(default)]
    pub args: Value,
}

/// The helper's answer to one [`Ask`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Answer {
    Ok { id: u64, ok: Value },
    Error { id: u64, error: Failure },
}

impl Answer {
    pub fn ok(id: u64, value: impl Into<Value>) -> Self {
        Answer::Ok {
            id,
            ok: value.into(),
        }
    }

    pub fn error(id: u64, failure: Failure) -> Self {
        Answer::Error { id, error: failure }
    }
}

/// A line the helper sends without being asked, after the ask's answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Pushed {
    /// Lines of a run being followed. `watch` is the number the server picked
    /// for the stream that follows it.
    Lines { watch: u64, lines: Vec<OutputLine> },
    /// The end of the run being followed.
    WatchEnd { watch: u64, end: RunEnd },
    /// Terminal bytes, base64 so that every byte survives the line.
    TermData { term: u64, data: String },
    /// Another program than the shell has the terminal.
    TermBusy { term: u64, busy: bool },
    /// The terminal ended with this exit code.
    TermEnd { term: u64, end: i32 },
}

/// The helper's answer to opening a terminal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewTerm {
    pub term: u64,
}
