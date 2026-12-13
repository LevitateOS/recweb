//! The one JSON object per line spoken between the processes of PLAN.md 3.1,
//! and the files of a run in 3.3. Both ends use these types: the web server,
//! the person's helper, root's helper and `recweb run`.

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
/// operations of PLAN.md 3.2, checked by [`crate::ops`].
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

/// Why an ask did not answer as asked. `text` is the command's own words
/// whenever it has any.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Failure {
    pub kind: FailureKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
}

impl Failure {
    pub fn new(kind: FailureKind, text: impl Into<String>) -> Self {
        Failure {
            kind,
            text: text.into(),
            command: None,
            code: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureKind {
    /// The password was wrong.
    BadPassword,
    /// sudo or the system refused the account.
    NotAllowed,
    /// Root's helper is not on, or it is needed and there is none.
    NeedsAdmin,
    /// The command refused the request in its own words (exit 21).
    Refused,
    /// The command failed.
    Failed,
    /// The request itself was wrong.
    BadRequest,
    /// The run or terminal is no longer there.
    Gone,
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

// --------------------------------------------------------------------- a run

/// The task `recweb run` reads as one JSON line on its standard input.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunTask {
    /// The operation that started it, for `run.json`.
    pub op: String,
    /// The checked arguments of that operation, for `run.json`.
    #[serde(default)]
    pub args: Value,
    /// What the pages call it.
    pub title: String,
    /// The command, program first, as the helper built it.
    pub command: Vec<String>,
    /// Where the command writes its events.
    pub events: EventSink,
    /// Whether Stop can reach it.
    pub stoppable: bool,
}

/// Where a command writes its events: `recipe` and `recab copy` on standard
/// error, `recab update` and `recupdate apply` on standard output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventSink {
    Stderr,
    Stdout,
}

/// The helper's answer to starting a run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewRun {
    pub run: String,
}

/// The helper's answer to opening a terminal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewTerm {
    pub term: u64,
}

/// `run.json`, locked while the run lives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    pub op: String,
    #[serde(default)]
    pub args: Value,
    pub title: String,
    /// The command for showing, as one line.
    pub command: String,
    pub user: String,
    /// Unix seconds.
    pub started: u64,
    pub stoppable: bool,
}

/// One entry of `runs.list`: the run's `run.json`, with its end when there is
/// one. Neither `end` nor `running` means it was cut off.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListedRun {
    #[serde(flatten)]
    pub record: RunRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<RunEnd>,
    /// Its lock is held.
    pub running: bool,
}

/// One line of `output.jsonl`: a JSON event, or anything else the command said.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OutputLine {
    Event { n: u64, at: u64, event: Value },
    Text { n: u64, at: u64, text: String },
}

/// `end.json`: how the run ended and what the command answered.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEnd {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    /// Unix seconds.
    pub ended: u64,
    /// The result the command printed, when it printed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Value>,
}
