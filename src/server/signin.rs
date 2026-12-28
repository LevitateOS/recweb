//! Signing in through `su`, and the password question of administrator access.
//! `su` is asked by the unprivileged account: run by root it accepts anything.
//! A password is written only after `su` asked for one, and nothing follows it
//! but the helper's hello.

use super::{App, Session};
use crate::session::{self, Link, Spawn, StartError};
use crate::wire::{Failure, FailureKind};
use std::collections::HashSet;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The most sign-ins being tried at the same time, in all and from one address.
const AT_ONCE: usize = 32;
const AT_ONCE_EACH: usize = 4;
/// How long every refusal takes to be told. PAM waits up to 3 seconds after a
/// wrong password and not at all for an unknown account, so anything shorter
/// than that tells which accounts there are.
const SLOW: Duration = Duration::from_secs(4);

/// The accounts being tried, by where from. One address tries an account once
/// at a time, and another address has its own turn. An IPv6 /64 counts as one
/// address here (`source`), so the computers of one such network share it.
#[derive(Default)]
pub struct Limits(Mutex<HashSet<(Option<IpAddr>, String)>>);

impl Limits {
    fn enter(&self, peer: Option<IpAddr>, user: &str) -> Option<Trying<'_>> {
        let key = (peer.map(super::source), user.to_string());
        let mut trying = self.0.lock().ok()?;
        let here = trying.iter().filter(|(from, _)| *from == key.0).count();
        if trying.len() >= AT_ONCE || here >= AT_ONCE_EACH || !trying.insert(key.clone()) {
            return None;
        }
        Some(Trying { limits: self, key })
    }
}

struct Trying<'a> {
    limits: &'a Limits,
    key: (Option<IpAddr>, String),
}

impl Drop for Trying<'_> {
    fn drop(&mut self) {
        if let Ok(mut trying) = self.limits.0.lock() {
            trying.remove(&self.key);
        }
    }
}

/// The name an account may be signed in as, and never an option.
fn valid_name(user: &str) -> bool {
    let bytes = user.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_alphanumeric() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

/// What is logged for a name that is not known to be an account: people type
/// their password there.
const UNKNOWN: &str = "?";

fn log(peer: Option<IpAddr>, user: &str, result: &str) {
    let peer = peer.map_or_else(|| "unknown".to_string(), |peer| peer.to_string());
    eprintln!("recweb sign-in: address={peer} account={user} result={result}");
}

/// Sign one person in: the helper runs as them, and the session starts only
/// when it says hello as them and not as root. Every refusal takes the same
/// time, so that it says nothing more than its words do, and nobody fills the
/// log faster than that.
pub fn attempt(
    app: &Arc<App>,
    user: &str,
    password: &str,
    peer: Option<IpAddr>,
) -> Result<Arc<Session>, Failure> {
    let started = Instant::now();
    // Held until the refusal is told, not until `su` has ended.
    let trying = app
        .limits
        .enter(peer, if valid_name(user) { user } else { UNKNOWN });
    let link = match trying {
        Some(_) => become_person(user, password),
        None => Err(Refused {
            failure: Failure::new(
                FailureKind::NotAllowed,
                "A sign-in for that account is already being tried from your address, or too many \
                 are being tried at once. Try again in a moment.",
            ),
            result: "already being tried",
            known: false,
        }),
    };
    let link = match link {
        Ok(link) => link,
        Err(refused) => {
            thread::sleep(SLOW.saturating_sub(started.elapsed()));
            log(
                peer,
                if refused.known { user } else { UNKNOWN },
                refused.result,
            );
            return Err(refused.failure);
        }
    };
    let session = start_session(app, user.to_string(), link).map_err(|error| {
        Failure::new(
            FailureKind::Failed,
            format!("A session could not be made: {error}"),
        )
    })?;
    log(peer, user, "ok");
    Ok(session)
}

/// A refusal: what the page is told, what is logged, and whether `su` knew the
/// account.
struct Refused {
    failure: Failure,
    result: &'static str,
    known: bool,
}

/// Start a helper as this person, through `su`.
fn become_person(user: &str, password: &str) -> Result<Link, Refused> {
    if user == "root" {
        return Err(Refused {
            failure: Failure::new(
                FailureKind::NotAllowed,
                "Sign in as yourself, then turn on administrator access.",
            ),
            result: "root refused",
            known: true,
        });
    }
    if !valid_name(user) {
        return Err(Refused {
            failure: no_match(),
            result: "unreadable account name",
            known: false,
        });
    }
    if !session::one_password(password) {
        return Err(Refused {
            failure: no_match(),
            result: "unreadable password",
            known: false,
        });
    }
    let link = Link::start(Spawn {
        program: su_program(),
        args: vec![
            "-s".to_string(),
            "/bin/sh".to_string(),
            "-c".to_string(),
            format!("exec {} session", quote(crate::program())),
            "--".to_string(),
            user.to_string(),
        ],
        env: vec![("LC_ALL".to_string(), "C".to_string())],
        prompt: Some("Password: ".to_string()),
        secret: Some(password.to_string()),
        hello_before_prompt: false,
    })
    .map_err(refusal)?;

    let hello = link.hello();
    if hello.uid == 0 || hello.root || hello.user != user {
        link.close();
        return Err(Refused {
            failure: Failure::new(
                FailureKind::NotAllowed,
                "The sign-in did not become that account, so it was ended.",
            ),
            result: "the helper did not run as that account",
            known: true,
        });
    }
    Ok(link)
}

/// List a session for a helper that said who it is.
fn start_session(app: &App, user: String, link: Link) -> std::io::Result<Arc<Session>> {
    let token = session::random_hex(32).inspect_err(|_| link.close())?;
    let session = Arc::new(Session {
        token,
        user,
        link: Arc::new(link),
        started: Instant::now(),
        admin: Mutex::new(None),
        asking: Mutex::new(()),
        ui: Mutex::default(),
    });
    app.insert(session.clone());
    Ok(session)
}

/// Start the one session `--dev` serves, as whoever started recweb, with no
/// sign-in. Nobody can do this without the address recweb prints.
pub fn dev_session(app: &Arc<App>) -> anyhow::Result<Arc<Session>> {
    let uid = session::euid();
    let user = session::user_info(uid)
        .map(|info| info.name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| uid.to_string());
    let link = Link::start(Spawn {
        program: crate::program().to_path_buf(),
        args: vec!["session".to_string(), "--dev".to_string()],
        env: vec![],
        prompt: None,
        secret: None,
        hello_before_prompt: true,
    })
    .map_err(|error| match error {
        StartError::Io(text) => anyhow::anyhow!("{text}"),
        StartError::Refused { said, .. } | StartError::NoAnswer { said } => {
            anyhow::anyhow!("recweb session --dev did not start: {}", said.join(" "))
        }
        StartError::NoPassword => anyhow::anyhow!("recweb session --dev did not start"),
    })?;
    if link.hello().user != user || link.hello().uid != uid {
        link.close();
        anyhow::bail!("recweb session --dev did not run as {user}");
    }
    Ok(start_session(app, user, link)?)
}

/// `su`, wherever this system keeps it, for the command line in [`become_person`].
fn su_program() -> PathBuf {
    for candidate in ["/usr/bin/su", "/bin/su", "/usr/sbin/su"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from("su")
}

/// One word for `/bin/sh -c`.
fn quote(word: &std::path::Path) -> String {
    let text = word.to_string_lossy();
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// A line without the prompt `su` wrote on the same line as its own words.
fn words(line: &str) -> String {
    let line = line.trim();
    line.strip_prefix("Password:")
        .unwrap_or(line)
        .trim_start()
        .to_string()
}

fn no_match() -> Failure {
    Failure::new(
        FailureKind::BadPassword,
        "The account name and password do not match.",
    )
}

/// What `su`'s refusal means, in the few cases of docs/how-it-works.md 1.
fn refusal(error: StartError) -> Refused {
    let not_allowed = |text: &str| Failure::new(FailureKind::NotAllowed, text);
    let (failure, result, known) = match error {
        StartError::Io(text) => (
            Failure::new(FailureKind::Failed, text),
            "could not start su",
            false,
        ),
        // Anybody can ask this, with any password: that an account is open is
        // for the log, not for them.
        StartError::NoPassword => (no_match(), "no password set", true),
        StartError::NoAnswer { said } => (
            if said.is_empty() {
                not_allowed("The sign-in gave no answer. Try again, or use SSH.")
            } else {
                not_allowed(&said.join(" "))
            },
            "no answer",
            false,
        ),
        StartError::Refused { said, code, .. } => {
            let all = said.join("\n");
            let last = said
                .iter()
                .rev()
                .map(|line| words(line))
                .find(|line| !line.is_empty())
                .unwrap_or_default();
            // As util-linux, shadow, BusyBox and PAM say it.
            let unknown = [
                "does not exist",
                "No passwd entry",
                "Unknown id",
                "unknown user",
                "User not known",
            ];
            if unknown.iter().any(|words| all.contains(words)) {
                (no_match(), "unknown account", false)
            } else if all.contains("required to change") || all.contains("password expired") {
                (
                    not_allowed(
                        "This account must change its password before it can sign in here. \
                         Change it over SSH, then try again.",
                    ),
                    "password expired",
                    true,
                )
            } else if all.contains("Authentication failure")
                || all.contains("incorrect password")
                || all.contains("Login incorrect")
            {
                (no_match(), "wrong password", true)
            } else if all.contains("restricted shell") {
                (
                    not_allowed("This account's shell does not let it sign in here."),
                    "shell refuses",
                    true,
                )
            } else if !last.is_empty() {
                (not_allowed(&last), "refused", true)
            } else {
                let code = code.map(|code| format!(" (su ended with {code})"));
                let text = format!(
                    "The system did not let that account sign in{}.",
                    code.unwrap_or_default()
                );
                // Without a word from `su`, the name may be anything.
                (not_allowed(&text), "refused", false)
            }
        }
    };
    Refused {
        failure,
        result,
        known,
    }
}
