use anyhow::{bail, Context, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const SESSION_COOKIE: &str = "recweb_session";
const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Clone)]
pub struct Session {
    pub username: String,
    pub expires_at: Instant,
}

pub struct AuthStore {
    dev_no_auth: bool,
    sessions: Mutex<HashMap<String, Session>>,
}

impl AuthStore {
    pub fn new(dev_no_auth: bool) -> Self {
        Self {
            dev_no_auth,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn dev_no_auth(&self) -> bool {
        self.dev_no_auth
    }

    pub fn authenticate(&self, token: Option<&str>) -> Option<String> {
        if self.dev_no_auth {
            return Some(
                std::env::var("USER")
                    .ok()
                    .filter(|u| !u.is_empty())
                    .unwrap_or_else(|| "root".to_string()),
            );
        }
        let token = token?;
        let mut sessions = self.sessions.lock().ok()?;
        let now = Instant::now();
        sessions.retain(|_, s| s.expires_at > now);
        let session = sessions.get_mut(token)?;
        session.expires_at = now + SESSION_TTL;
        Some(session.username.clone())
    }

    pub fn login(&self, username: &str, password: &str) -> Result<String> {
        validate_username(username)?;
        if password.is_empty() {
            bail!("password must not be empty");
        }
        verify_linux_credentials(username, password)?;
        let token = random_hex_token(32)?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| anyhow::anyhow!("session store poisoned"))?;
        sessions.insert(
            token.clone(),
            Session {
                username: username.to_string(),
                expires_at: Instant::now() + SESSION_TTL,
            },
        );
        Ok(token)
    }

    pub fn logout(&self, token: Option<&str>) {
        if let Some(token) = token {
            if let Ok(mut sessions) = self.sessions.lock() {
                sessions.remove(token);
            }
        }
    }
}

fn validate_username(username: &str) -> Result<()> {
    if username.is_empty()
        || username.len() > 64
        || !username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        bail!("invalid username");
    }
    Ok(())
}

/// Verifies local Linux account credentials via PAM/su in a non-interactive
/// subprocess (no network, no custom shadow parsing). Works on both glibc
/// (EmberOS, LevitateOS) and musl (AcornOS).
fn verify_linux_credentials(username: &str, password: &str) -> Result<()> {
    let mut child = Command::new("/usr/bin/su")
        .args(["-s", "/bin/sh", username, "-c", "true"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .or_else(|_| {
            Command::new("su")
                .args(["-s", "/bin/sh", username, "-c", "true"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
        })
        .context("starting credential verifier (su)")?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(password.as_bytes());
        let _ = stdin.write_all(b"\n");
    }
    let status = child.wait().context("waiting for credential verifier")?;
    if !status.success() {
        bail!("invalid username or password");
    }
    Ok(())
}

fn random_hex_token(bytes_len: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes_len];
    let mut urandom = File::open("/dev/urandom").context("opening /dev/urandom")?;
    urandom.read_exact(&mut buf).context("reading /dev/urandom")?;
    let mut out = String::with_capacity(bytes_len * 2);
    for byte in buf {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}
