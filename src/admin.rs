//! Root's helper for a person's session: `sudo -k -S` and the checks around
//! it. The password is written only after `sudo` asks, and nothing follows it
//! but the hello.

use crate::session::{Link, Spawn, StartError};
use crate::wire::{Failure, FailureKind};
use std::path::PathBuf;

/// The words `sudo -p` is told to ask with, so that no locale can change them.
const PROMPT: &str = "recweb-asks:";

/// Start root's helper with the person's password and answer only when it says
/// it is root. In development it is `$RECWEB_ADMIN_HELPER recweb session
/// --root --dev`, which need not be root.
pub fn start(dev: bool, user: &str, password: &str) -> Result<Link, Failure> {
    let spawn = if dev {
        let (program, args) = match std::env::var("RECWEB_ADMIN_HELPER") {
            Ok(helper) if !helper.is_empty() => (
                PathBuf::from(helper),
                vec!["recweb", "session", "--root", "--dev"],
            ),
            _ => (
                current_exe()?,
                vec!["session", "--root", "--dev"],
            ),
        };
        Spawn {
            program,
            args: args.into_iter().map(str::to_string).collect(),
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
                current_exe()?.display().to_string(),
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

fn current_exe() -> Result<PathBuf, Failure> {
    std::env::current_exe().map_err(|error| {
        Failure::new(
            FailureKind::Failed,
            format!("Could not find this program: {error}"),
        )
    })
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
        StartError::Refused { said, .. } => {
            let all = said.join("\n");
            let text = said
                .iter()
                .rev()
                .map(String::as_str)
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(|line| line.strip_prefix(PROMPT).unwrap_or(line).trim())
                .unwrap_or("")
                .to_string();
            if all.contains("Sorry, try again") {
                Failure::new(FailureKind::BadPassword, "That password is not right.")
            } else if all.contains("not in the sudoers file") {
                Failure::new(
                    FailureKind::NotAllowed,
                    if text.is_empty() {
                        "sudo does not let this account have administrator access.".to_string()
                    } else {
                        text
                    },
                )
            } else if dev && text.is_empty() {
                Failure::new(
                    FailureKind::NotAllowed,
                    "The administrator helper could not be started.",
                )
            } else {
                Failure::new(
                    FailureKind::NotAllowed,
                    if text.is_empty() {
                        "sudo did not give administrator access.".to_string()
                    } else {
                        text
                    },
                )
            }
        }
    }
}
