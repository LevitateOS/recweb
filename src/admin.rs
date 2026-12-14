//! Root's helper for a person's session: `sudo -k -S` and the checks around
//! it. The password is written only after `sudo` asks, and nothing follows it
//! but the hello.

use crate::session::{one_password, password_expired, Link, Spawn, StartError};
use crate::wire::{Failure, FailureKind};
use std::path::PathBuf;

/// The words `sudo -p` is told to ask with, so that no locale can change them.
/// C sudo writes them alone, sudo-rs as `[sudo: recweb-asks:] Password: `.
const PROMPT: &str = "recweb-asks:";

/// What C sudo and sudo-rs say, with `LC_ALL=C`, when a password was wrong and
/// the rules allow one try only. With more tries they ask again, which needs no
/// words.
const WRONG: [&str; 2] = [
    "incorrect password attempt",
    "incorrect authentication attempt",
];

/// What they say when the rules do not let the account run recweb as root. C
/// sudo asks for the password first, sudo-rs says it at once.
const NO_RIGHTS: [&str; 5] = [
    "is not in the sudoers file",
    "may not run sudo",
    "is not allowed to execute",
    "is not allowed to run sudo",
    "I'm afraid I can't do that",
];

/// Start root's helper with the person's password and answer only when it says
/// it is root. In development it is `$RECWEB_ADMIN_HELPER recweb session
/// --root --dev`, which need not be root.
pub fn start(dev: bool, user: &str, password: &str) -> Result<Link, Failure> {
    if !one_password(password) {
        return Err(wrong_password());
    }
    let spawn = if dev {
        // This program by its path: from a checkout it is not on PATH.
        let this = crate::program();
        let session = ["session", "--root", "--dev"].map(str::to_string);
        let (program, args) = match std::env::var("RECWEB_ADMIN_HELPER") {
            Ok(helper) if !helper.is_empty() => (
                PathBuf::from(helper),
                [vec![this.display().to_string()], session.to_vec()].concat(),
            ),
            _ => (this.to_path_buf(), session.to_vec()),
        };
        Spawn {
            program,
            args,
            env: vec![
                ("LC_ALL".to_string(), "C".to_string()),
                ("RECWEB_SESSION_USER".to_string(), user.to_string()),
            ],
            prompt: None,
            secret: None,
            hello_before_prompt: true,
        }
    } else {
        Spawn {
            program: PathBuf::from("sudo"),
            args: vec![
                "-k".to_string(),
                "-S".to_string(),
                "-p".to_string(),
                PROMPT.to_string(),
                "--".to_string(),
                crate::program().display().to_string(),
                "session".to_string(),
                "--root".to_string(),
            ],
            env: vec![("LC_ALL".to_string(), "C".to_string())],
            prompt: Some(PROMPT.to_string()),
            secret: Some(password.to_string()),
            hello_before_prompt: true,
        }
    };

    let link = Link::start(spawn).map_err(|error| refused(dev, error))?;
    let hello = link.hello();
    if !hello.root || (!dev && hello.uid != 0) {
        link.close();
        return Err(Failure::new(
            FailureKind::NotAllowed,
            "The administrator helper did not run as root, so no change was made.",
        ));
    }
    Ok(link)
}

fn wrong_password() -> Failure {
    Failure::new(FailureKind::BadPassword, "That password is not right.")
}

fn refused(dev: bool, error: StartError) -> Failure {
    match error {
        StartError::Io(text) => Failure::new(FailureKind::NotAllowed, text),
        StartError::NoPassword => Failure::new(
            FailureKind::BadPassword,
            "The password question did not come. No administrator access was turned on.",
        ),
        StartError::NoAnswer { said } => Failure::new(
            FailureKind::NotAllowed,
            if said.is_empty() {
                "The administrator helper gave no answer. Try again.".to_string()
            } else {
                said.join(" ")
            },
        ),
        StartError::Refused {
            said, asked_again, ..
        } => {
            let all = said.join("\n");
            let any = |words: &[&str]| words.iter().any(|words| all.contains(words));
            if password_expired(&all) {
                return Failure::new(
                    FailureKind::NotAllowed,
                    "This account must change its password before it can have administrator \
                     access. Change it in a terminal with passwd, then try again.",
                );
            }
            if asked_again || any(&WRONG) {
                return wrong_password();
            }
            let text = if any(&NO_RIGHTS) {
                "This account is not allowed administrator access. An administrator of this \
                 system decides that, in sudo's rules."
                    .to_string()
            } else if let Some(last) = said.iter().rev().find_map(|line| words(line)) {
                if dev {
                    last.to_string()
                } else {
                    format!("sudo did not give administrator access. It said: {last}")
                }
            } else if dev {
                "The administrator helper could not be started.".to_string()
            } else {
                "sudo did not give administrator access.".to_string()
            };
            Failure::new(FailureKind::NotAllowed, text)
        }
    }
}

/// A line without the password question that may be in front of it and without
/// sudo's name, or `None` when nothing is left.
fn words(line: &str) -> Option<&str> {
    let line = line
        .rsplit_once(PROMPT)
        .map_or(line, |(_, rest)| {
            rest.strip_prefix("] Password:").unwrap_or(rest)
        })
        .trim();
    let line = line.strip_prefix("sudo: ").unwrap_or(line);
    (!line.is_empty()).then_some(line)
}
