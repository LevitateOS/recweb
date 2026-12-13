//! The operations a browser may ask for: the table of PLAN.md 3.2, and the
//! answers recweb makes itself rather than passing a command's JSON through.
//!
//! Nothing here decides anything about software, roots or releases: each row
//! names the command its app names, in the order its app gives the arguments,
//! and recweb shows what it says.
//!
//! The helper asks two things: [`find`] for the row of a name, whose `who`
//! says which helper runs it, and [`prepare`] for what carries it out:
//!
//! ```ignore
//! match ops::prepare(name, args, dev)? {
//!     ops::Prepared::Run(task) => start it and answer `{"run": id}`,
//!     ops::Prepared::Read(read) => read.read(),
//! }
//! ```
//!
//! A [`Read`] starts its own commands, so that the exit status and standard
//! error are in hand when a command fails: exit 21 is `refused`, exit 13 or
//! recab's class `permission` is `needs-admin`, anything else `failed`, in the
//! command's own words. Every command of a read starts in `/`, under
//! `LC_ALL=C`, with no standard input, in a process group of its own; the time
//! limit (60 seconds, 300 for `recipe.upstream`) is for the whole answer, and
//! a command that writes more than 16 MiB on standard output is killed and
//! answered `failed`. JSON answers are checked for their schema: Recipe's and
//! recab's carry `schema_version`, recupdate's and the release files carry
//! `schema`, and another number, a value that is not a whole number or a
//! missing field is an error that says what came ([`Schema`]).

use crate::wire::{EventSink, Failure, FailureKind, RunTask};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub mod recab;
pub mod recipe;
pub mod system;

// ------------------------------------------------------------------ the table

/// One row of the table: its name, the arguments it takes, who runs it, and
/// how it answers.
#[derive(Debug, Clone, Copy)]
pub struct Op {
    pub name: &'static str,
    pub arguments: &'static [Argument],
    pub who: Who,
    pub answer: Answer,
    /// True for the rows that change something: a browser asks for them with
    /// `POST`, the rest with `GET` (PLAN.md 3.4).
    pub changes: bool,
}

/// One argument of an operation, checked before any command line is built.
#[derive(Debug, Clone, Copy)]
pub struct Argument {
    pub name: &'static str,
    pub kind: Kind,
    /// False when the argument may be left out.
    pub required: bool,
}

impl Argument {
    pub const fn new(name: &'static str, kind: Kind) -> Self {
        Argument {
            name,
            kind,
            required: true,
        }
    }

    /// The same argument, which may be left out.
    pub const fn optional(self) -> Self {
        Argument {
            required: false,
            ..self
        }
    }
}

/// What an argument holds. The checks are the ones PLAN.md 3.2 names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `"me"` or `"everyone"`.
    Place,
    /// A list of names.
    Names,
    /// A name: `[a-z0-9._-]{1,128}`, optionally after `SOURCE:`.
    Name,
    /// A source name: `[a-z0-9._-]{1,128}`.
    Source,
    /// A systemd unit, as `systemctl` writes it (`sshd.service`).
    Unit,
    /// A firewalld zone.
    Zone,
    /// A firewalld service (`ssh`, `dhcpv6-client`).
    Service,
    /// A path, as `recab settings reset` takes one.
    Path,
    /// An address a source is fetched from.
    Address,
    /// A folder, for a source that is one.
    Folder,
    /// A port with its protocol, as in `"8443/tcp"`.
    Port,
    /// A port number, as the server reads it from `Host` for `port_used`.
    PortNumber,
    /// True, false or absent; `keep`, and `open` for a port.
    Bool,
    /// True (false is the same as absent): `only_program`, `discard`,
    /// `reinstall`, `cancel`, `unchecked`.
    Flag,
    /// `"downloads"` or `"build"`.
    Cleanup,
    /// `start`, `stop`, `restart`, `enable` or `disable`.
    Action,
    /// A journal priority, 0 to 7.
    Priority,
    /// A time in journalctl's own form (`yesterday`, `-1h`, `2026-12-13 10:00`),
    /// or `boot`: this start-up, which becomes `--boot`.
    Since,
    /// A journal cursor, for older or newer lines.
    Cursor,
    /// Text to look for.
    Text,
}

/// Who runs an operation.
///
/// The helper dispatches [`Who::Person`], [`Who::Root`] and [`Who::Best`]. The
/// last two name `place`: the helper settles them from the ask's `place`
/// argument before it runs anything, because the same row is the person's for
/// their own software and root's for everyone's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// The person's helper.
    Person,
    /// Root's helper; without administrator access the answer is `needs-admin`.
    Root,
    /// Root's helper when administrator access is on, else the person's.
    Best,
    /// `place` "me" runs in the person's helper; "everyone" goes to root's
    /// helper, which needs administrator access.
    MeOrRoot,
    /// `place` "me" runs in the person's helper; "everyone" in root's helper
    /// when administrator access is on, else the person's.
    MeOrBest,
}

/// How an operation answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// JSON, the command's own or recweb's.
    Json,
    /// A file's text.
    Text,
    /// The command's JSON when it printed JSON, else its text.
    JsonOrText,
    /// A run: the helper answers with its id and the events are followed.
    Run {
        /// Where the command writes its events.
        events: EventSink,
        /// Whether Stop can reach it.
        stoppable: bool,
    },
}

/// Where software for everyone goes, and where the person's own does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Me,
    Everyone,
}

impl Place {
    /// True for `everyone`.
    pub fn everyone(self) -> bool {
        self == Place::Everyone
    }
}

/// The keep option of install, update and build: left as it is remembered, on,
/// or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    AsIs,
    Keep,
    NoKeep,
}

const PLACE: Argument = Argument::new("place", Kind::Place);
const NAME: Argument = Argument::new("name", Kind::Name);
const NAMES: Argument = Argument::new("names", Kind::Names);
const KEEP: Argument = Argument::new("keep", Kind::Bool).optional();

/// The table. recweb refuses every name that is not in it.
pub static OPS: &[Op] = &[
    Op {
        name: "recipe.list",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "recipe.installed",
        arguments: &[PLACE],
        who: Who::MeOrBest,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "recipe.updates",
        arguments: &[PLACE],
        who: Who::MeOrBest,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "recipe.upstream",
        arguments: &[NAMES.optional()],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "recipe.state",
        arguments: &[NAME],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "recipe.storage",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "recipe.history",
        arguments: &[PLACE],
        who: Who::MeOrBest,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "recipe.read",
        arguments: &[NAME],
        who: Who::Person,
        answer: Answer::Text,
        changes: false,
    },
    Op {
        name: "recipe.install",
        arguments: &[PLACE, NAME, KEEP],
        who: Who::MeOrRoot,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: true,
        },
        changes: true,
    },
    Op {
        name: "recipe.download",
        arguments: &[NAME],
        who: Who::Person,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: true,
        },
        changes: true,
    },
    Op {
        name: "recipe.build",
        arguments: &[NAME, KEEP],
        who: Who::Person,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: true,
        },
        changes: true,
    },
    Op {
        name: "recipe.update",
        arguments: &[PLACE, NAMES, KEEP],
        who: Who::MeOrRoot,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: true,
        },
        changes: true,
    },
    Op {
        name: "recipe.remove",
        arguments: &[
            PLACE,
            NAME,
            Argument::new("only_program", Kind::Flag).optional(),
        ],
        who: Who::MeOrRoot,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: true,
        },
        changes: true,
    },
    Op {
        name: "recipe.cleanup",
        arguments: &[
            NAME.optional(),
            Argument::new("what", Kind::Cleanup).optional(),
        ],
        who: Who::Person,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: true,
        },
        changes: true,
    },
    Op {
        name: "recipe.cleanup-logs",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: false,
        },
        changes: true,
    },
    Op {
        name: "recipe.remove-image",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: false,
        },
        changes: true,
    },
    Op {
        name: "recipe.refresh",
        arguments: &[Argument::new("source", Kind::Source).optional()],
        who: Who::Person,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: false,
        },
        changes: true,
    },
    Op {
        name: "recipe.source-add",
        arguments: &[
            Argument::new("address", Kind::Address).optional(),
            Argument::new("folder", Kind::Folder).optional(),
        ],
        who: Who::Root,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: false,
        },
        changes: true,
    },
    Op {
        name: "recipe.source-remove",
        arguments: &[Argument::new("name", Kind::Source)],
        who: Who::Root,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: false,
        },
        changes: true,
    },
    Op {
        name: "recab.status",
        arguments: &[],
        who: Who::Best,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "recab.copy",
        arguments: &[Argument::new("discard", Kind::Flag).optional()],
        who: Who::Root,
        answer: Answer::Run {
            events: EventSink::Stderr,
            stoppable: true,
        },
        changes: true,
    },
    Op {
        name: "recab.update",
        arguments: &[
            Argument::new("reinstall", Kind::Flag).optional(),
            Argument::new("discard", Kind::Flag).optional(),
        ],
        who: Who::Root,
        answer: Answer::Run {
            events: EventSink::Stdout,
            stoppable: true,
        },
        changes: true,
    },
    Op {
        name: "recab.boot-other",
        arguments: &[
            Argument::new("cancel", Kind::Flag).optional(),
            Argument::new("unchecked", Kind::Flag).optional(),
        ],
        who: Who::Root,
        answer: Answer::Json,
        changes: true,
    },
    Op {
        name: "recab.keep",
        arguments: &[],
        who: Who::Root,
        answer: Answer::Json,
        changes: true,
    },
    Op {
        name: "recab.settings-reset",
        arguments: &[Argument::new("path", Kind::Path)],
        who: Who::Root,
        answer: Answer::JsonOrText,
        changes: true,
    },
    Op {
        name: "recab.settings-restore",
        arguments: &[NAME],
        who: Who::Root,
        answer: Answer::JsonOrText,
        changes: true,
    },
    Op {
        name: "release.check",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "release.known",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "release.apply",
        arguments: &[],
        who: Who::Root,
        answer: Answer::Run {
            events: EventSink::Stdout,
            stoppable: false,
        },
        changes: true,
    },
    Op {
        name: "system.about",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "system.who",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "system.restart",
        arguments: &[],
        who: Who::Root,
        answer: Answer::Json,
        changes: true,
    },
    Op {
        name: "services.list",
        arguments: &[Argument::new("port_used", Kind::PortNumber).optional()],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "services.do",
        arguments: &[
            Argument::new("action", Kind::Action),
            Argument::new("unit", Kind::Unit),
        ],
        who: Who::Root,
        answer: Answer::Json,
        changes: true,
    },
    Op {
        name: "logs.read",
        arguments: &[
            Argument::new("unit", Kind::Unit).optional(),
            Argument::new("priority", Kind::Priority).optional(),
            Argument::new("since", Kind::Since).optional(),
            Argument::new("text", Kind::Text).optional(),
            Argument::new("before", Kind::Cursor).optional(),
            Argument::new("after", Kind::Cursor).optional(),
        ],
        who: Who::Best,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "disks.read",
        arguments: &[],
        who: Who::Person,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "network.read",
        arguments: &[Argument::new("port_used", Kind::PortNumber).optional()],
        who: Who::Best,
        answer: Answer::Json,
        changes: false,
    },
    Op {
        name: "network.port",
        arguments: &[
            Argument::new("open", Kind::Bool),
            Argument::new("zone", Kind::Zone),
            Argument::new("port", Kind::Port),
        ],
        who: Who::Root,
        answer: Answer::Json,
        changes: true,
    },
    Op {
        name: "network.service",
        arguments: &[
            Argument::new("open", Kind::Bool),
            Argument::new("zone", Kind::Zone),
            Argument::new("name", Kind::Service),
        ],
        who: Who::Root,
        answer: Answer::Json,
        changes: true,
    },
];

/// The row of an operation, by the name a browser asks for.
pub fn find(name: &str) -> Option<&'static Op> {
    OPS.iter().find(|op| op.name == name)
}

// ------------------------------------------------------------- one checked ask

/// One ask from the server: its row, and its arguments after the checks.
pub struct Call {
    op: &'static Op,
    args: Map<String, Value>,
}

/// Check an ask against the table: the name must be one of [`OPS`], every
/// argument named by it must be one that row takes, and each must hold what
/// its [`Kind`] says. Nothing is run here.
pub fn check(name: &str, args: &Value) -> Result<Call, Failure> {
    let op = find(name).ok_or_else(|| {
        bad_request(format!(
            "`{name}` is not one of the operations this console knows."
        ))
    })?;
    let given = match args {
        Value::Null => Map::new(),
        Value::Object(map) => map.clone(),
        _ => return Err(bad_request("the arguments must be one JSON object")),
    };
    for key in given.keys() {
        if !op.arguments.iter().any(|each| each.name == key) {
            return Err(bad_request(format!(
                "`{}` takes no argument `{key}`.",
                op.name
            )));
        }
    }
    let mut checked = Map::new();
    for argument in op.arguments {
        match given.get(argument.name) {
            None | Some(Value::Null) => {
                if argument.required {
                    return Err(bad_request(format!(
                        "`{}` needs `{}`.",
                        op.name, argument.name
                    )));
                }
            }
            Some(value) => {
                checked.insert(argument.name.to_string(), check_value(op, argument, value)?);
            }
        }
    }
    let call = Call { op, args: checked };
    call.check_together()?;
    Ok(call)
}

impl Call {
    pub fn name(&self) -> &'static str {
        self.op.name
    }

    pub fn place(&self) -> Place {
        if self.args.get("place").and_then(Value::as_str) == Some("everyone") {
            Place::Everyone
        } else {
            Place::Me
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        self.args.get(name).and_then(Value::as_str)
    }

    pub fn texts(&self, name: &str) -> Vec<&str> {
        self.args
            .get(name)
            .and_then(Value::as_array)
            .map(|list| list.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default()
    }

    pub fn flag(&self, name: &str) -> bool {
        self.args.get(name).and_then(Value::as_bool).unwrap_or(false)
    }

    /// `keep`: true, false, or absent.
    pub fn keep(&self) -> Keep {
        match self.args.get("keep").and_then(Value::as_bool) {
            Some(true) => Keep::Keep,
            Some(false) => Keep::NoKeep,
            None => Keep::AsIs,
        }
    }

    /// `open` for a port or a service: true to open, false to close.
    pub fn open(&self) -> Option<bool> {
        self.args.get("open").and_then(Value::as_bool)
    }

    pub fn number(&self, name: &str) -> Option<u16> {
        self.args
            .get(name)
            .and_then(Value::as_u64)
            .and_then(|number| u16::try_from(number).ok())
    }

    /// The checked arguments, as `run.json` keeps them.
    pub fn args(&self) -> Value {
        Value::Object(self.args.clone())
    }

    /// The arguments that only make sense together.
    fn check_together(&self) -> Result<(), Failure> {
        // `keep` is about the person's own material; Recipe refuses it with
        // `--system`, and the page asks before a change, so it is caught here.
        if self.place() == Place::Everyone && self.args.contains_key("keep") {
            return Err(bad_request(format!(
                "`{}` takes `keep` only for your own software (`place` `me`); Recipe refuses it for everyone.",
                self.op.name
            )));
        }
        match self.op.name {
            "recipe.source-add" => {
                let address = self.args.contains_key("address");
                let folder = self.args.contains_key("folder");
                if address == folder {
                    return Err(bad_request(
                        "`recipe.source-add` takes `address` or `folder`, one of the two.",
                    ));
                }
            }
            "recipe.update" => {
                if self.texts("names").is_empty() {
                    return Err(bad_request("`recipe.update` needs at least one name."));
                }
            }
            "recab.boot-other" => {
                if self.flag("cancel") && self.flag("unchecked") {
                    return Err(bad_request(
                        "`recab.boot-other` takes `cancel` or `unchecked`, not both.",
                    ));
                }
            }
            "logs.read" => {
                if self.text("before").is_some() && self.text("after").is_some() {
                    return Err(bad_request(
                        "`logs.read` reads older lines before a cursor, or newer ones after it, not both.",
                    ));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn check_value(op: &'static Op, argument: &Argument, value: &Value) -> Result<Value, Failure> {
    let wrong = |what: &str| {
        bad_request(format!(
            "`{}` needs `{}` to be {what}.",
            op.name, argument.name
        ))
    };
    match argument.kind {
        Kind::Place => match value.as_str() {
            Some("me") => Ok(Value::String("me".into())),
            Some("everyone") => Ok(Value::String("everyone".into())),
            _ => Err(wrong("`me` or `everyone`")),
        },
        Kind::Names => {
            let list = value.as_array().ok_or_else(|| wrong("a list of names"))?;
            if list.len() > MOST_NAMES {
                return Err(bad_request(format!(
                    "`{}` takes at most {MOST_NAMES} names in one ask; {} came.",
                    op.name,
                    list.len()
                )));
            }
            let mut checked = Vec::with_capacity(list.len());
            for item in list {
                let text = item.as_str().ok_or_else(|| wrong("a list of names"))?;
                let name = qualified_name(text).ok_or_else(|| {
                    bad_request(format!("`{text}` is not a recipe name."))
                })?;
                checked.push(Value::String(name));
            }
            Ok(Value::Array(checked))
        }
        Kind::Name => {
            let text = value.as_str().ok_or_else(|| wrong("a name"))?;
            let name =
                qualified_name(text).ok_or_else(|| bad_request(format!("`{text}` is not a name.")))?;
            Ok(Value::String(name))
        }
        Kind::Source => {
            let text = value.as_str().ok_or_else(|| wrong("a source name"))?;
            plain_name(text).ok_or_else(|| bad_request(format!("`{text}` is not a name.")))?;
            Ok(Value::String(text.to_string()))
        }
        Kind::Unit => {
            let text = value.as_str().ok_or_else(|| wrong("a unit"))?;
            if !unit_name(text) {
                return Err(bad_request(format!("`{text}` is not a unit.")));
            }
            Ok(Value::String(text.into()))
        }
        Kind::Zone => {
            let text = value.as_str().ok_or_else(|| wrong("a zone"))?;
            if !simple_name(text, 64) {
                return Err(bad_request(format!("`{text}` is not a zone.")));
            }
            Ok(Value::String(text.into()))
        }
        Kind::Service => {
            let text = value.as_str().ok_or_else(|| wrong("a firewall service"))?;
            if !simple_name(text, 64) {
                return Err(bad_request(format!("`{text}` is not a service.")));
            }
            Ok(Value::String(text.into()))
        }
        Kind::Path => {
            let text = value.as_str().ok_or_else(|| wrong("a path"))?;
            if !path_like(text) {
                return Err(bad_request(format!("`{text}` is not a path.")));
            }
            Ok(Value::String(text.into()))
        }
        Kind::Address => {
            let text = value.as_str().ok_or_else(|| wrong("an address"))?;
            if !address(text) {
                return Err(bad_request(format!("`{text}` is not an address.")));
            }
            Ok(Value::String(text.into()))
        }
        Kind::Folder => {
            let text = value.as_str().ok_or_else(|| wrong("a folder"))?;
            if !folder(text) {
                return Err(bad_request(format!("`{text}` is not a folder.")));
            }
            Ok(Value::String(text.into()))
        }
        Kind::Port => {
            let text = value.as_str().ok_or_else(|| wrong("a port and its protocol"))?;
            if !port(text) {
                return Err(bad_request(format!(
                    "`{text}` is not a port and its protocol, as in `8443/tcp`."
                )));
            }
            Ok(Value::String(text.into()))
        }
        Kind::PortNumber => {
            let number = value.as_u64().ok_or_else(|| wrong("a port number"))?;
            let number = u16::try_from(number)
                .ok()
                .filter(|number| *number != 0)
                .ok_or_else(|| wrong("a port number"))?;
            Ok(Value::from(number))
        }
        Kind::Bool => match value.as_bool() {
            Some(open) => Ok(Value::Bool(open)),
            None => Err(wrong("true or false")),
        },
        Kind::Flag => match value.as_bool() {
            Some(true) => Ok(Value::Bool(true)),
            Some(false) => Ok(Value::Bool(false)),
            None => Err(wrong("true or false")),
        },
        Kind::Cleanup => match value.as_str() {
            Some("downloads") => Ok(Value::String("downloads".into())),
            Some("build") => Ok(Value::String("build".into())),
            _ => Err(wrong("`downloads` or `build`")),
        },
        Kind::Action => match value.as_str() {
            Some(action @ ("start" | "stop" | "restart" | "enable" | "disable")) => {
                Ok(Value::String(action.into()))
            }
            _ => Err(wrong("`start`, `stop`, `restart`, `enable` or `disable`")),
        },
        Kind::Priority => {
            let number = value.as_u64().ok_or_else(|| wrong("a priority from 0 to 7"))?;
            if number > 7 {
                return Err(wrong("a priority from 0 to 7"));
            }
            Ok(Value::from(number))
        }
        Kind::Since => {
            let text = value.as_str().ok_or_else(|| wrong("a time"))?;
            if !readable(text, 128) || text.is_empty() {
                return Err(bad_request(format!("`{text}` is not a time.")));
            }
            Ok(Value::String(text.into()))
        }
        Kind::Cursor => {
            let text = value.as_str().ok_or_else(|| wrong("a cursor"))?;
            if !readable(text, 512) || text.starts_with('-') || text.contains(char::is_whitespace) {
                return Err(bad_request(format!("`{text}` is not a cursor.")));
            }
            Ok(Value::String(text.into()))
        }
        Kind::Text => {
            let text = value.as_str().ok_or_else(|| wrong("text"))?;
            if !readable(text, 512) {
                return Err(wrong("one line of text"));
            }
            Ok(Value::String(text.into()))
        }
    }
}

/// The most names one ask may carry.
const MOST_NAMES: usize = 200;

/// A recipe name: `[a-z0-9._-]{1,128}`, optionally after `SOURCE:`.
fn qualified_name(text: &str) -> Option<String> {
    match text.split_once(':') {
        Some((source, name)) => {
            plain_name(source)?;
            plain_name(name)?;
            Some(text.to_string())
        }
        None => plain_name(text).map(|_| text.to_string()),
    }
}

/// `[a-z0-9._-]{1,128}`, and nothing that starts with `-`. A name made only of
/// dots (`.`, `..`) is a folder, not a name.
fn plain_name(text: &str) -> Option<()> {
    if text.is_empty()
        || text.len() > 128
        || text.starts_with('-')
        || text.bytes().all(|byte| byte == b'.')
    {
        return None;
    }
    text.bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte))
        .then_some(())
}

/// A unit as `systemctl` writes it. It is always given after `--`, and a unit
/// is never a word systemd reads as an option.
fn unit_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 256
        && !text.starts_with('-')
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || b"@._:-+\\".contains(&byte)
        })
}

fn simple_name(text: &str, most: usize) -> bool {
    !text.is_empty()
        && text.len() <= most
        && !text.starts_with('-')
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

/// One line of text that a command may take as an argument: no control
/// characters and no more than `most` bytes.
fn readable(text: &str, most: usize) -> bool {
    text.len() <= most && !text.chars().any(char::is_control)
}

/// A path `recab settings reset` takes: under `/etc` or relative to it, which
/// is recab's own check. recweb only keeps the option out of reach.
fn path_like(text: &str) -> bool {
    !text.is_empty() && text.len() <= 1024 && !text.starts_with('-') && readable(text, 1024)
}

/// An address a source is fetched from. It is one word on the command line.
fn address(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 2048
        && !text.starts_with('-')
        && readable(text, 2048)
        && !text
            .chars()
            .any(|character| character.is_whitespace() || character == '\u{7f}')
}

fn folder(text: &str) -> bool {
    text.starts_with('/') && folder_shape(text)
}

fn folder_shape(text: &str) -> bool {
    text.len() <= 1024 && readable(text, 1024) && !text.starts_with("-/")
}

/// A port with its protocol: `8443/tcp`.
fn port(text: &str) -> bool {
    let Some((number, protocol)) = text.split_once('/') else {
        return false;
    };
    number
        .parse::<u16>()
        .ok()
        .is_some_and(|number| number != 0)
        && matches!(protocol, "tcp" | "udp" | "sctp" | "dccp")
}

// ----------------------------------------------------------------- what to do

/// What one checked ask comes to.
pub enum Prepared {
    /// Start it with `recweb run`; the answer is `{"run": id}`, and the run
    /// itself is what the page follows.
    Run(RunTask),
    /// Run its command here and read the answer.
    Read(Read),
}

/// Check an ask and work out what carries it out: the command line, in the
/// order the app gives the arguments, and how its answer is read.
pub fn prepare(name: &str, args: Value, dev: bool) -> Result<Prepared, Failure> {
    let call = check(name, &args)?;
    let programs = Programs::read(dev);
    let module = call.op.name.split_once('.').map(|(module, _)| module);
    let prepared = match module {
        Some("recipe") => recipe::build(&call, &programs),
        Some("recab") => recab::build(&call, &programs),
        Some("release") | Some("system") | Some("services") | Some("logs") | Some("disks")
        | Some("network") => system::build(&call, &programs),
        _ => Err(bad_request(format!(
            "`{}` is in the table but has no command behind it.",
            call.op.name
        ))),
    }?;
    // The table says how a row answers. A row that says a run and names no
    // change, or the other way round, is a fault in this file.
    let run_in_table = matches!(call.op.answer, Answer::Run { .. });
    match (run_in_table, &prepared) {
        (true, Prepared::Run(_)) | (false, Prepared::Read(_)) => Ok(prepared),
        (true, Prepared::Read(_)) => Err(failed(format!(
            "`{}` is a run in the table but names no change.",
            call.op.name
        ))),
        (false, Prepared::Run(_)) => Err(failed(format!(
            "`{}` is not a run in the table but starts one.",
            call.op.name
        ))),
    }
}

/// A read: how its commands run, how their output becomes the answer, and
/// when to give up on it.
#[derive(Debug)]
pub struct Read {
    /// How long the whole answer is given, in seconds (PLAN.md 3.2: 60, or 300
    /// for `recipe.upstream`). The limit is for all the commands of the answer
    /// together, not for each.
    pub seconds: u64,
    work: Work,
    port_used: Option<u16>,
}

#[derive(Debug)]
enum Work {
    /// The commands of one ask, in order; the last one's output is the answer.
    Solo {
        reading: Single,
        commands: Vec<Vec<String>>,
    },
    /// recweb's own answer, from commands and files.
    Own(Own),
}

/// What a JSON answer says about its own form, and which number this console
/// reads. The apps read these same fields (`gui/kit/release.cpp` reads
/// `schema`, `RecipeClient::query` and recab's client read `schema_version`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Schema {
    /// `schema_version`, a whole number, and it must be this one: Recipe's
    /// answers, and recab's.
    Version(u64),
    /// `schema`, a whole number, and it must be this one: recupdate's answers
    /// and the two release files.
    Plain(u64),
}

impl Schema {
    fn field(self) -> &'static str {
        match self {
            Schema::Plain(_) => "schema",
            _ => "schema_version",
        }
    }
}

/// How one command's output becomes the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Single {
    /// JSON of the named schema.
    Json(Schema),
    /// The command's JSON when it printed a JSON object or list (`recab
    /// settings reset` and `restore` print no schema), else its text.
    JsonOrText,
    /// The command changed something; the answer is `{}`.
    Nothing,
    /// `recipe info`'s text, whose `Recipe:` line names the file to answer.
    RecipeText,
}

/// recweb's own answers of PLAN.md 3.2.
#[derive(Debug)]
pub(crate) enum Own {
    /// `ab`: two roots or one, from `Programs::ab`.
    About { ab: bool },
    Who,
    Services,
    Logs(system::LogQuery),
    Disks,
    Network,
    Release { state: PathBuf, release: PathBuf },
}

impl Read {
    /// A read of one command.
    pub(crate) fn one(reading: Single, command: Vec<String>, limit: Duration) -> Read {
        Read {
            seconds: limit.as_secs(),
            work: Work::Solo {
                reading,
                commands: vec![command],
            },
            port_used: None,
        }
    }

    /// A read of two commands, in order: the answer is the last one's, once
    /// both have run.
    pub(crate) fn two(reading: Single, first: Vec<String>, then: Vec<String>) -> Read {
        Read {
            seconds: READ_LIMIT.as_secs(),
            work: Work::Solo {
                reading,
                commands: vec![first, then],
            },
            port_used: None,
        }
    }

    /// One of recweb's own answers, which runs the commands it needs itself.
    pub(crate) fn own(own: Own, port: Option<u16>) -> Read {
        Read {
            seconds: READ_LIMIT.as_secs(),
            work: Work::Own(own),
            port_used: port,
        }
    }

    /// The answer. The helper calls this and nothing else: every command of
    /// the read starts here, in `/`, under `LC_ALL=C`, with no standard input,
    /// in a process group of its own, and the limit covers them all, so that
    /// a refusal (exit 21), recab's `permission` class (exit 13) and a timeout
    /// carry the `kind` of PLAN.md 3.1.
    pub fn read(&self) -> Result<Value, Failure> {
        let limit = Duration::from_secs(self.seconds.max(1));
        let ctx = Ctx {
            deadline: Instant::now() + limit,
            limit,
            port_used: self.port_used,
        };
        match &self.work {
            Work::Solo { reading, commands } => {
                let mut last = None;
                for argv in commands {
                    last = Some(exec(argv, &ctx).map_err(Trouble::into_failure).and_then(
                        |out| {
                            if out.success() {
                                Ok(out)
                            } else {
                                Err(what_it_said(&out))
                            }
                        },
                    )?);
                }
                let out = last.ok_or_else(|| failed("there was nothing to run"))?;
                answer(*reading, &out.argv, &out.stdout)
            }
            Work::Own(own) => system::compose(own, &ctx),
        }
    }
}

/// What the commands of one read share: when the answer must be there, and
/// the port this page is served on.
pub(crate) struct Ctx {
    deadline: Instant,
    limit: Duration,
    port_used: Option<u16>,
}

impl Ctx {
    pub(crate) fn port_used(&self) -> Option<u16> {
        self.port_used
    }

    /// Run one command; a command that ends with a failure is an `Err` with
    /// its own words.
    pub(crate) fn run(&self, argv: &[&str]) -> Result<Out, Failure> {
        self.run_words(&words(argv))
    }

    pub(crate) fn run_words(&self, argv: &[String]) -> Result<Out, Failure> {
        let out = exec(argv, self).map_err(Trouble::into_failure)?;
        if out.success() {
            Ok(out)
        } else {
            Err(what_it_said(&out))
        }
    }

    /// Run one command and say what happened to it, whatever the exit status:
    /// for commands whose output counts although they ended with 1 (`df`), and
    /// for the ones whose absence is an answer.
    pub(crate) fn try_run(&self, argv: &[&str]) -> Result<Out, Trouble> {
        exec(&words(argv), self)
    }

    pub(crate) fn try_words(&self, argv: &[String]) -> Result<Out, Trouble> {
        exec(argv, self)
    }
}

fn words(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|word| (*word).to_string()).collect()
}

/// Why a command did not give an `Out`.
pub(crate) enum Trouble {
    /// The program is not there.
    Missing(Failure),
    /// It could not be started, was waited on in vain, wrote too much or ran
    /// out of time.
    Other(Failure),
}

impl Trouble {
    pub(crate) fn into_failure(self) -> Failure {
        match self {
            Trouble::Missing(failure) | Trouble::Other(failure) => failure,
        }
    }
}

/// The command's own words, one line, or a text until its end.
fn answer(reading: Single, argv: &[String], stdout: &str) -> Result<Value, Failure> {
    match reading {
        Single::Json(schema) => json_answer(argv, stdout, schema),
        Single::JsonOrText => match serde_json::from_str::<Value>(stdout.trim()) {
            Ok(value) if value.is_object() || value.is_array() => Ok(value),
            _ => Ok(Value::String(stdout.to_string())),
        },
        Single::Nothing => Ok(Value::Object(Map::new())),
        Single::RecipeText => recipe::file_behind_info(argv, stdout),
    }
}

/// A command's JSON answer, checked as the apps check it: what is not JSON
/// and what is JSON of another schema than this console reads, or of none
/// where one is expected, are errors that say what came.
fn json_answer(argv: &[String], stdout: &str, schema: Schema) -> Result<Value, Failure> {
    let text = stdout.trim();
    let value: Value = serde_json::from_str(text).map_err(|_| {
        let said = tail(text);
        let words = describe(argv);
        failed(match said {
            Some(said) if !said.is_empty() => format!(
                "`{words}` gave no answer this console can read: {}",
                first_line(&said)
            ),
            _ => format!("`{words}` gave no answer this console can read."),
        })
        .with_command(argv)
    })?;
    check_schema(&value, schema, "answered").map_err(|problem| {
        failed(format!("`{}` {problem}", describe(argv))).with_command(argv)
    })?;
    Ok(value)
}

/// Check an answer's schema: the sentence completes "`command` …", or "The
/// file … …", and `verb` is what the thing did ("answered", "says").
pub(crate) fn check_schema(value: &Value, schema: Schema, verb: &str) -> Result<(), String> {
    let Some(object) = value.as_object() else {
        return Err(format!(
            "{verb} something that is not a JSON object, which this console cannot read."
        ));
    };
    let field = schema.field();
    let found = object.get(field);
    match schema {
        Schema::Version(expected) | Schema::Plain(expected) => match found {
            None => Err(format!(
                "{verb} with no `{field}`; this console reads `{field}` {expected}."
            )),
            Some(number) => match number.as_u64() {
                Some(got) if got == expected => Ok(()),
                Some(got) => Err(format!(
                    "{verb} in a form this console does not know (`{field}` {got}; it reads `{field}` {expected})."
                )),
                None => Err(format!(
                    "{verb} with `{field}` {}, which is not a whole number; this console reads `{field}` {expected}.",
                    shown_value(number)
                )),
            },
        },
    }
}

/// A JSON value for a sentence, short.
fn shown_value(value: &Value) -> String {
    let text = value.to_string();
    if text.len() > 60 {
        let mut end = 60;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &text[..end])
    } else {
        text
    }
}

// ---------------------------------------------------------------- the programs

/// The programs and facts the operations name. Outside `--dev` these are the
/// system's own; with it, the `RECWEB_*` variables name others, for running
/// against the stand-ins.
#[derive(Debug, Clone)]
pub struct Programs {
    pub recipe: PathBuf,
    pub recab: PathBuf,
    pub recupdate: PathBuf,
    pub reboot: PathBuf,
    /// One root or two: `/usr/lib/recab/immutable` or
    /// `/var/lib/recab/installation.json` exists, as `releaseInstaller()`
    /// in `gui/kit/release.cpp` decides.
    pub ab: bool,
    /// Where Recipe keeps the system's store and its sources: the
    /// `--package-root` of the read-only commands. `--dev` names it with
    /// RECWEB_RECIPE_STORE, as RECIPE_GUI_PACKAGE_ROOT does for the apps.
    pub recipe_store: PathBuf,
    /// The folder `recupdate` keeps `available.json` in.
    pub recupdate_state: PathBuf,
    /// The release file this system was built from.
    pub release_file: PathBuf,
}

/// Where the system's programs are looked for, in this order: the places the
/// apps look, and nowhere else (no `PATH`, which a person's helper inherits).
const PROGRAM_FOLDERS: &[&str] = &[
    "/usr/bin",
    "/usr/sbin",
    "/bin",
    "/sbin",
    "/usr/local/bin",
    "/usr/local/sbin",
];

/// The absolute path of a system program: the first of [`PROGRAM_FOLDERS`]
/// that has it. When none has, the first path, so that the failure names it.
pub(crate) fn tool(name: &str) -> String {
    PROGRAM_FOLDERS
        .iter()
        .map(|folder| format!("{folder}/{name}"))
        .find(|path| std::path::Path::new(path).exists())
        .unwrap_or_else(|| format!("{}/{name}", PROGRAM_FOLDERS[0]))
}

impl Programs {
    /// The programs and facts, read in one place. `dev` is `--dev`: only then
    /// do the `RECWEB_*` variables name anything.
    pub fn read(dev: bool) -> Programs {
        let named = |variable: &str, default: PathBuf| -> PathBuf {
            if dev {
                if let Some(value) = std::env::var_os(variable) {
                    if !value.is_empty() {
                        return PathBuf::from(value);
                    }
                }
            }
            default
        };
        let ab = match (dev, std::env::var("RECWEB_AB").ok().as_deref()) {
            (true, Some("1")) => true,
            (true, Some("0")) => false,
            _ => {
                std::path::Path::new("/usr/lib/recab/immutable").exists()
                    || std::path::Path::new("/var/lib/recab/installation.json").exists()
            }
        };
        Programs {
            recipe: named("RECWEB_RECIPE", PathBuf::from(tool("recipe"))),
            recab: named("RECWEB_RECAB", PathBuf::from(tool("recab"))),
            recupdate: named("RECWEB_RECUPDATE", PathBuf::from(tool("recupdate"))),
            reboot: named("RECWEB_REBOOT", PathBuf::from(tool("reboot"))),
            ab,
            recipe_store: named("RECWEB_RECIPE_STORE", PathBuf::from("/var/lib/recipe")),
            recupdate_state: named(
                "RECWEB_RECUPDATE_STATE",
                PathBuf::from("/var/lib/recupdate"),
            ),
            release_file: named(
                "RECWEB_RELEASE_FILE",
                PathBuf::from("/usr/lib/levitate/release.json"),
            ),
        }
    }
}

// ------------------------------------------------------------------- running

/// The limit of a read of PLAN.md 3.2.
pub(crate) const READ_LIMIT: Duration = Duration::from_secs(60);

/// `recipe.upstream` goes to the network, and takes longer.
pub(crate) const UPSTREAM_LIMIT: Duration = Duration::from_secs(300);

/// One command that ended.
pub(crate) struct Out {
    pub argv: Vec<String>,
    /// The exit status; -1 when a signal ended it.
    pub code: i32,
    /// The signal that ended it, when one did.
    pub signal: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    pub(crate) fn success(&self) -> bool {
        self.code == 0 && self.signal.is_none()
    }
}

/// Run one command and report how it ended.
///
/// It starts in `/` (so that a file in some current folder is not taken for a
/// program or a recipe), under `LC_ALL=C`, with no standard input, in a
/// process group of its own. Giving up, because the answer's time is out or
/// because it wrote too much, kills the whole group: a program the command
/// started would otherwise keep the pipes open and the read would never end.
/// Standard output is read up to 16 MiB: more is an error at once. Standard
/// error is read up to 64 KiB and the rest is thrown away, the command goes
/// on.
fn exec(argv: &[String], ctx: &Ctx) -> Result<Out, Trouble> {
    let Some((program, arguments)) = argv.split_first() else {
        return Err(Trouble::Other(failed("there is no command to run")));
    };
    let mut child = Command::new(program)
        .args(arguments)
        .current_dir("/")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| {
            let failure = failed(format!(
                "`{}` could not be started: {error}",
                describe(argv)
            ))
            .with_command(argv);
            if error.kind() == std::io::ErrorKind::NotFound {
                Trouble::Missing(failure)
            } else {
                Trouble::Other(failure)
            }
        })?;
    let group = child.id() as i32;
    let stdout = child.stdout.take().expect("standard output is piped");
    let stderr = child.stderr.take().expect("standard error is piped");
    let out_fd = stdout.as_raw_fd();
    let err_fd = stderr.as_raw_fd();
    for fd in [out_fd, err_fd] {
        // `read` below only takes what is there when `poll` said so.
        unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) };
    }
    let mut output = Vec::new();
    let mut errors = Vec::new();
    let mut out_open = true;
    let mut err_open = true;
    let mut status = None;
    let mut ended = None;
    let mut timed_out = false;
    let mut too_big = false;
    let mut waited = None;
    loop {
        if status.is_none() && waited.is_none() {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    status = Some(exit);
                    ended = Some(Instant::now());
                }
                Ok(None) => {}
                Err(error) => waited = Some(error),
            }
        }
        if waited.is_some() {
            break;
        }
        if let Some(at) = ended {
            // Everything the command wrote before it ended, then no more.
            if (!out_open && !err_open) || at.elapsed() > GRACE {
                break;
            }
        }
        if Instant::now() >= ctx.deadline {
            timed_out = status.is_none();
            if timed_out {
                break;
            }
        }
        let mut polls = [
            libc::pollfd {
                fd: if out_open { out_fd } else { -1 },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: if err_open { err_fd } else { -1 },
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe { libc::poll(polls.as_mut_ptr(), 2, POLL_MILLIS) };
        if ready > 0 {
            if polls[0].revents != 0 {
                match drain(out_fd, &mut output, STDOUT_CAP, false) {
                    Drain::Open => {}
                    Drain::Closed => out_open = false,
                    Drain::Over => {
                        too_big = true;
                        break;
                    }
                }
            }
            if polls[1].revents != 0 {
                if let Drain::Closed | Drain::Over = drain(err_fd, &mut errors, STDERR_CAP, true) {
                    err_open = false;
                }
            }
        }
    }
    let leftovers = ended.is_some() && (out_open || err_open);
    if timed_out || too_big || waited.is_some() || leftovers {
        // The whole group: a program the command started holds the pipes.
        unsafe { libc::kill(-group, libc::SIGKILL) };
        if status.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    if let Some(error) = waited {
        return Err(Trouble::Other(
            failed(format!(
                "`{}` could not be waited for: {error}",
                describe(argv)
            ))
            .with_command(argv),
        ));
    }
    if too_big {
        return Err(Trouble::Other(
            failed(format!(
                "`{}` wrote more than {} MiB, which this console does not take.",
                describe(argv),
                STDOUT_CAP / (1024 * 1024)
            ))
            .with_command(argv),
        ));
    }
    if timed_out {
        return Err(Trouble::Other(
            failed(no_answer(argv, ctx.limit)).with_command(argv),
        ));
    }
    let status = status.expect("a status when it did not time out");
    Ok(Out {
        argv: argv.to_vec(),
        code: status.code().unwrap_or(-1),
        signal: status.signal(),
        stdout: String::from_utf8_lossy(&output).into_owned(),
        stderr: String::from_utf8_lossy(&errors).into_owned(),
    })
}

/// Standard output is read up to this much and no more: a command that writes
/// more is killed. Standard error is kept up to [`STDERR_CAP`]; what follows
/// is read and thrown away.
const STDOUT_CAP: usize = 16 * 1024 * 1024;
const STDERR_CAP: usize = 64 * 1024;
/// How long `poll` waits before the child is looked at again, in milliseconds.
const POLL_MILLIS: i32 = 20;
/// How long the pipes are still read after the command has ended, when a
/// program it started holds them.
const GRACE: Duration = Duration::from_millis(200);
/// The most one call of [`drain`] takes before the deadline is looked at again.
const DRAIN_AT_MOST: usize = 1024 * 1024;

enum Drain {
    /// Nothing more for now.
    Open,
    /// The command closed it.
    Closed,
    /// More than the cap, and the cap is a limit.
    Over,
}

/// Take what the pipe has. With `discard`, what does not fit under `cap` is
/// read and dropped; without, it is [`Drain::Over`].
fn drain(fd: i32, into: &mut Vec<u8>, cap: usize, discard: bool) -> Drain {
    let mut buffer = [0u8; 16 * 1024];
    let mut taken = 0;
    loop {
        let read = unsafe {
            libc::read(
                fd,
                buffer.as_mut_ptr().cast::<libc::c_void>(),
                buffer.len(),
            )
        };
        if read > 0 {
            let read = read as usize;
            let room = cap.saturating_sub(into.len());
            if read > room && !discard {
                return Drain::Over;
            }
            into.extend_from_slice(&buffer[..read.min(room)]);
            taken += read;
            if taken >= DRAIN_AT_MOST {
                return Drain::Open;
            }
            continue;
        }
        if read == 0 {
            return Drain::Closed;
        }
        let error = std::io::Error::last_os_error();
        match error.kind() {
            std::io::ErrorKind::Interrupted => continue,
            std::io::ErrorKind::WouldBlock => return Drain::Open,
            _ => return Drain::Closed,
        }
    }
}

/// The sentence `RecipeClient::query` gives when a read does not answer.
fn no_answer(argv: &[String], limit: Duration) -> String {
    let seconds = limit.as_secs();
    format!(
        "`{}` gave no answer in {seconds} seconds. It may be waiting for another Recipe run to finish, or for a slow disk or network. Try again, or run the same command in a terminal to see where it waits.",
        describe(argv)
    )
}

/// The error payload recab (and Recipe, where it does) prints on standard
/// error with `--json`: the whole text when it is one JSON object, else the
/// last line that is one, else the last JSON object that runs to the end (a
/// `recab: warning:` line may come before it).
fn error_payload(errors: &str) -> Option<Map<String, Value>> {
    let text = errors.trim();
    let object = |text: &str| match serde_json::from_str::<Value>(text.trim()) {
        Ok(Value::Object(map)) => Some(map),
        _ => None,
    };
    if let Some(map) = object(text) {
        return Some(map);
    }
    for line in text.lines().rev() {
        if line.trim_start().starts_with('{') {
            if let Some(map) = object(line) {
                return Some(map);
            }
        }
    }
    // A payload over several lines: from a line that opens with `{` to the end.
    let mut starts: Vec<usize> = text.match_indices("\n{").map(|(at, _)| at + 1).collect();
    starts.reverse();
    starts.into_iter().find_map(|start| object(&text[start..]))
}

/// Why a command that failed did: its own words whenever it has any. Kinds:
/// exit 21 is `refused`; exit 13, or the class `permission` in its error
/// payload, is `needs-admin` (the password question); everything else is
/// `failed`.
pub(crate) fn what_it_said(out: &Out) -> Failure {
    if let Some(signal) = out.signal {
        return Failure {
            kind: FailureKind::Failed,
            text: format!(
                "`{}` was ended by signal {signal}.",
                describe(&out.argv)
            ),
            command: Some(describe(&out.argv)),
            code: None,
        };
    }
    let mut kind = match out.code {
        21 => FailureKind::Refused,
        13 => FailureKind::NeedsAdmin,
        _ => FailureKind::Failed,
    };
    let mut text = String::new();
    if let Some(payload) = error_payload(&out.stderr) {
        let class = payload
            .get("class")
            .and_then(Value::as_str)
            .or_else(|| {
                payload
                    .get("failure")
                    .and_then(|failure| failure.get("class"))
                    .and_then(Value::as_str)
            });
        if let Some(message) = payload.get("message").and_then(Value::as_str) {
            text = message.to_string();
        }
        if class == Some("permission") || payload.get("code").and_then(Value::as_u64) == Some(13) {
            kind = FailureKind::NeedsAdmin;
        }
    }
    if text.is_empty() {
        text = tail(&out.stderr)
            .or_else(|| tail(&out.stdout))
            .unwrap_or_else(|| {
                format!(
                    "`{}` ended with exit code {}",
                    describe(&out.argv),
                    out.code
                )
            });
    }
    Failure {
        kind,
        text,
        command: Some(describe(&out.argv)),
        code: Some(out.code),
    }
}

/// What the command line looks like on one line, for showing and for
/// `run.json`.
pub(crate) fn describe(argv: &[String]) -> String {
    argv.iter()
        .map(|word| {
            if word.is_empty() || word.chars().any(|character| character.is_whitespace()) {
                format!("'{word}'")
            } else {
                word.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The longest text a failure carries, from its end, where the reason is.
const TAIL_BYTES: usize = 8000;

pub(crate) fn tail(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() <= TAIL_BYTES {
        return Some(trimmed.to_string());
    }
    let mut start = trimmed.len() - TAIL_BYTES;
    while !trimmed.is_char_boundary(start) {
        start += 1;
    }
    Some(format!("…{}", &trimmed[start..]))
}

fn first_line(text: &str) -> String {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// The biggest file a read takes: recipes and the two release files are small.
pub(crate) const FILE_LIMIT: u64 = 1024 * 1024;

/// A regular file's bytes, at most [`FILE_LIMIT`]. It is opened without
/// blocking (a FIFO would otherwise stop the helper), a symbolic link is
/// followed, and what it leads to must be a regular file.
pub(crate) fn read_regular(path: &std::path::Path) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("it is not a regular file".to_string());
    }
    if metadata.len() > FILE_LIMIT {
        return Err(format!(
            "it is larger than {} MiB",
            FILE_LIMIT / (1024 * 1024)
        ));
    }
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > FILE_LIMIT {
        return Err(format!(
            "it is larger than {} MiB",
            FILE_LIMIT / (1024 * 1024)
        ));
    }
    Ok(bytes)
}

// ------------------------------------------------------------------- failures

pub(crate) fn bad_request(text: impl Into<String>) -> Failure {
    Failure::new(FailureKind::BadRequest, text)
}

pub(crate) fn failed(text: impl Into<String>) -> Failure {
    Failure::new(FailureKind::Failed, text)
}

impl Failure {
    pub(crate) fn with_command(mut self, argv: &[String]) -> Self {
        self.command = Some(describe(argv));
        self
    }
}

// ------------------------------------------------- recweb's own six answers

/// `system.about`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct About {
    pub host: String,
    pub os: Os,
    /// One root or two: two when `/usr/lib/recab/immutable` or
    /// `/var/lib/recab/installation.json` exists.
    pub roots: u8,
    pub kernel: String,
    /// Seconds since the machine started.
    pub uptime_secs: u64,
    pub load: [f64; 3],
    pub cpus: u32,
    pub memory: Memory,
    pub swap: Swap,
    /// Units that failed, by name.
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Os {
    pub id: String,
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memory {
    /// Bytes.
    pub total: u64,
    /// Bytes.
    pub available: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Swap {
    /// Bytes.
    pub total: u64,
    /// Bytes.
    pub free: u64,
}

/// `system.who`: every session in the machine's login records (utmp) whose
/// process is still there, this person's own other sessions included. The
/// browser sign-ins of recweb are not in those records, so there is nothing of
/// the asking person's own present session to leave out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhoElseList {
    pub others: Vec<WhoElse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhoElse {
    pub user: String,
    /// The terminal, as `pts/1` or `tty1`.
    pub line: String,
    /// Where from: the host or address, else the terminal.
    pub from: String,
    /// Unix seconds.
    pub since: u64,
}

/// `services.list`: what systemd has, and what of it carries this page.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServicesList {
    Available {
        available: bool,
        services: Vec<Service>,
    },
    /// No systemd, or nothing could be read.
    Missing { available: bool, why: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Service {
    pub unit: String,
    pub description: String,
    pub active: String,
    pub sub: String,
    pub enabled: String,
    /// Stopping or disabling this unit takes this page away.
    pub carries_page: bool,
}

/// `logs.read`: oldest first.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LogsRead {
    Available {
        available: bool,
        /// True when a person sees less than root sees.
        partial: bool,
        lines: Vec<LogLine>,
    },
    /// No journal, or nothing could be read.
    Missing { available: bool, why: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogLine {
    pub cursor: String,
    /// Unix seconds.
    pub at: u64,
    /// 0 to 7, as journalctl numbers them.
    pub priority: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub text: String,
}

/// `disks.read`: lsblk's tree, and what is mounted where.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisksRead {
    /// lsblk's own `blockdevices` tree.
    pub disks: Value,
    pub mounts: Vec<Mount>,
    /// Why `disks` is empty, when `lsblk` failed: its own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mount {
    pub source: String,
    #[serde(rename = "type")]
    pub fs_type: String,
    pub target: String,
    /// Bytes.
    pub size: u64,
    /// Bytes.
    pub used: u64,
    /// Bytes.
    pub free: u64,
}

/// `network.read`: addresses, the gateway, and what the firewall lets in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkRead {
    pub links: Vec<Link>,
    /// The default route's gateway; left out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
    /// Why `links` and `gateway` are empty, when `ip` failed: its own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links_why: Option<String>,
    pub firewall: Firewall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    pub addresses: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Firewall {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The zone the page is changed in: the active zone that has the default
    /// route's interface, else the default zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// What that zone lets in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<Vec<Open>>,
    /// Every active zone, that one first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zones: Option<Vec<Zone>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub zone: String,
    /// True for the firewall's default zone.
    pub default: bool,
    pub interfaces: Vec<String>,
    pub open: Vec<Open>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Open {
    pub kind: OpenKind,
    /// The service's name, or the port as written.
    pub name: String,
    /// The ports this opens, as `"22/tcp"`.
    pub ports: Vec<String>,
    /// Closing this takes this page away.
    pub carries_page: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenKind {
    Service,
    Port,
}
