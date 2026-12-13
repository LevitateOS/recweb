//! Signing in through `su`, and the password question of administrator access.
//! `su` is asked by the unprivileged account: run by root it accepts anything.
//! A password is written only after `su` asked for one, and nothing follows it
//! but the helper's hello.

use super::{App, Session};
use crate::session::{self, Link, Spawn, StartError};
use crate::wire::{Failure, FailureKind};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The most sign-ins being tried at the same time.
const AT_ONCE: usize = 10;
/// How long a refusal takes to be told.
const SLOW: Duration = Duration::from_secs(2);

/// The attempt counters: one per account at a time, ten in all.
pub struct Limits {
    running: AtomicUsize,
    accounts: Mutex<HashSet<String>>,
}

impl Limits {
    pub fn new() -> Limits {
        Limits {
            running: AtomicUsize::new(0),
            accounts: Mutex::new(HashSet::new()),
        }
    }

    fn enter(&self, user: &str) -> Option<Trying<'_>> {
        if self.running.load(Ordering::SeqCst) >= AT_ONCE {
            return None;
        }
        let mut accounts = self.accounts.lock().ok()?;
        if !accounts.insert(user.to_string()) {
            return None;
        }
        self.running.fetch_add(1, Ordering::SeqCst);
        Some(Trying {
            limits: self,
            user: user.to_string(),
        })
    }
}

struct Trying<'a> {
    limits: &'a Limits,
    user: String,
}

impl Drop for Trying<'_> {
    fn drop(&mut self) {
        self.limits.running.fetch_sub(1, Ordering::SeqCst);
        if let Ok(mut accounts) = self.limits.accounts.lock() {
            accounts.remove(&self.user);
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

fn log(peer: &str, user: &str, result: &str) {
    eprintln!("recweb sign-in: address={peer} account={user} result={result}");
}

/// Sign one person in: the helper runs as them, and the session starts only
/// when it says hello as them and not as root.
pub fn attempt(
    app: &Arc<App>,
    user: &str,
    password: &str,
    peer: &str,
) -> Result<Arc<Session>, Failure> {
    if user == "root" {
        log(peer, user, "root refused");
        return Err(Failure::new(
            FailureKind::NotAllowed,
            "Sign in as yourself, then turn on administrator access.",
        ));
    }
    if !valid_name(user) {
        log(peer, "?", "unreadable account name");
        return Err(Failure::new(
            FailureKind::BadPassword,
            "The account name and password do not match.",
        ));
    }
    let Some(_trying) = app.limits.enter(user) else {
        log(peer, user, "already being tried");
        return Err(Failure::new(
            FailureKind::NotAllowed,
            "A sign-in for that account is already being tried, or too many are being tried at \
             once. Try again in a moment.",
        ));
    };

    let started = Instant::now();
    let spawn = Spawn {
        program: su_program(),
        args: vec![
            "-s".to_string(),
            "/bin/sh".to_string(),
            "-c".to_string(),
            format!("exec {} session", quote(&current_exe()?)),
            "--".to_string(),
            user.to_string(),
        ],
        env: vec![("LC_ALL".to_string(), "C".to_string())],
        prompt: Some("Password: ".to_string()),
        secret: Some(password.to_string()),
        hello_before_prompt: false,
    };
    let link = match Link::start(spawn) {
        Ok(link) => link,
        Err(error) => {
            let (failure, result) = refusal(error);
            let left = SLOW.saturating_sub(started.elapsed());
            if !left.is_zero() {
                thread::sleep(left);
            }
            log(peer, user, result);
            return Err(failure);
        }
    };

    let hello = link.hello().clone();
    if hello.uid == 0 || hello.root || hello.user != user {
        link.close();
        let left = SLOW.saturating_sub(started.elapsed());
        if !left.is_zero() {
            thread::sleep(left);
        }
        log(peer, user, "the helper did not run as that account");
        return Err(Failure::new(
            FailureKind::NotAllowed,
            "The sign-in did not become that account, so it was ended.",
        ));
    }

    let token = session::random_hex(32).map_err(|error| {
        link.close();
        Failure::new(
            FailureKind::Failed,
            format!("A session could not be made: {error}"),
        )
    })?;
    let session = Arc::new(Session {
        token,
        user: user.to_string(),
        link: Arc::new(link),
        started: Instant::now(),
        admin: Arc::new(Mutex::new(None)),
    });
    app.insert(session.clone());
    log(peer, user, "ok");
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
        program: current_exe().map_err(|failure| anyhow::anyhow!("{}", failure.text))?,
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
    let session = Arc::new(Session {
        token: session::random_hex(32)?,
        user,
        link: Arc::new(link),
        started: Instant::now(),
        admin: Arc::new(Mutex::new(None)),
    });
    app.insert(session.clone());
    Ok(session)
}

/// `su`, wherever this system keeps it, as the plan's line names it.
fn su_program() -> PathBuf {
    for candidate in ["/usr/bin/su", "/bin/su", "/usr/sbin/su"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    PathBuf::from("su")
}

fn current_exe() -> Result<PathBuf, Failure> {
    std::env::current_exe().map_err(|error| {
        Failure::new(
            FailureKind::Failed,
            format!("Could not find this program: {error}"),
        )
    })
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

/// What `su`'s refusal means, in the few cases the table in PLAN.md 2 names.
fn refusal(error: StartError) -> (Failure, &'static str) {
    let generic = || {
        Failure::new(
            FailureKind::BadPassword,
            "The account name and password do not match.",
        )
    };
    match error {
        StartError::Io(text) => (Failure::new(FailureKind::Failed, text), "could not start su"),
        StartError::NoPassword => (
            Failure::new(
                FailureKind::NotAllowed,
                "That account has no password set, so it cannot sign in here. Ask an \
                 administrator to set one, then try again.",
            ),
            "no password set",
        ),
        StartError::NoAnswer { said } => (
            Failure::new(
                FailureKind::NotAllowed,
                if said.is_empty() {
                    "The sign-in gave no answer. Try again, or use SSH.".to_string()
                } else {
                    said.join(" ")
                },
            ),
            "no answer",
        ),
        StartError::Refused { said, code } => {
            let all = said.join("\n");
            let last = said
                .iter()
                .rev()
                .map(String::as_str)
                .map(words)
                .find(|line| !line.is_empty())
                .unwrap_or_default();
            if all.contains("does not exist") {
                (generic(), "unknown account")
            } else if all.contains("Authentication failure")
                || all.contains("incorrect password")
                || all.contains("Login incorrect")
            {
                (generic(), "wrong password")
            } else if all.contains("required to change") || all.contains("password expired") {
                (
                    Failure::new(
                        FailureKind::NotAllowed,
                        "This account must change its password before it can sign in here. \
                         Change it over SSH, then try again.",
                    ),
                    "password expired",
                )
            } else if all.contains("not available") || all.contains("nologin") {
                (
                    Failure::new(
                        FailureKind::NotAllowed,
                        if last.is_empty() {
                            "This account's shell does not let it sign in here.".to_string()
                        } else {
                            last
                        },
                    ),
                    "shell refuses",
                )
            } else {
                (
                    Failure::new(
                        FailureKind::NotAllowed,
                        if last.is_empty() {
                            format!(
                                "The system did not let that account sign in{}.",
                                code.map(|code| format!(" (su ended with {code})"))
                                    .unwrap_or_default()
                            )
                        } else {
                            last
                        },
                    ),
                    "refused",
                )
            }
        }
    }
}
