//! One signed-in person's helper: what the web server talks to, down to the
//! commands. `recweb session` is also root's helper, started by the person's
//! helper through sudo, and it passes on nothing: it runs what needs root.
//!
//! The wire is one JSON object per line on standard input and output
//! (docs/how-it-works.md 2.1). The same [`Link`] carries the server's end of it.

use crate::admin;
use crate::ops::{self, Who};
use crate::run::{at_control, read_record, state};
use crate::wire::{
    Answer, Ask, Failure, FailureKind, Hello, ListedRun, NewRun, NewTerm, OutputLine, Pushed,
    RunEnd, RunTask,
};
use base64::Engine;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child as StdChild, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The longest a read waits for an answer the helper never sends.
const ASK_SECONDS: u64 = 330;
/// How much of a run's output a follower reads at most.
const OUTPUT_LINES_PER_PUSH: usize = 500;
/// A sign-in connection waits this long for `su` to ask, and this long for the
/// helper to say hello.
const PROMPT_SECONDS: u64 = 30;
const HELLO_SECONDS: u64 = 30;
/// A helper whose input has ended gets this long to end by itself.
const END_PATIENCE: Duration = Duration::from_secs(2);
/// How long the system's account sources may take over one account.
const ACCOUNT_PATIENCE: Duration = Duration::from_secs(10);
/// A shell is not read further while the page is this many bytes behind.
const UNACKED_BYTES: usize = 256 * 1024;
/// A terminal that has this many bytes waiting to be written takes no more
/// until its program has read some.
const QUEUED_BYTES: usize = 4 * 1024 * 1024;
/// The longest password PAM and `sudo` take whole.
const PASSWORD_BYTES: usize = 511;

/// Unix seconds now.
pub fn unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Random bytes as lowercase hex, from `/dev/urandom`.
pub fn random_hex(bytes: usize) -> io::Result<String> {
    let mut buffer = vec![0u8; bytes];
    File::open("/dev/urandom")?.read_exact(&mut buffer)?;
    let mut text = String::with_capacity(bytes * 2);
    for byte in buffer {
        text.push_str(&format!("{byte:02x}"));
    }
    Ok(text)
}

/// Whether this goes through `su` and `sudo` as one password. Of any other, the
/// rest would be taken for a second password or for a line to the helper.
pub fn one_password(password: &str) -> bool {
    password.len() <= PASSWORD_BYTES && !password.contains(['\n', '\r', '\0'])
}

fn failure(kind: FailureKind, text: impl Into<String>) -> Failure {
    Failure::new(kind, text)
}

fn gone(text: impl Into<String>) -> Failure {
    failure(FailureKind::Gone, text)
}

fn bad_request(text: impl Into<String>) -> Failure {
    failure(FailureKind::BadRequest, text)
}

fn needs_admin() -> Failure {
    failure(
        FailureKind::NeedsAdmin,
        "This needs administrator access. Turn it on first.",
    )
}

// ------------------------------------------------------------- the user

#[derive(Debug, Clone)]
pub struct UserInfo {
    pub name: String,
    pub home: PathBuf,
    pub shell: PathBuf,
}

/// The account behind a uid.
pub fn user_info(uid: u32) -> Option<UserInfo> {
    local_account(uid).or_else(|| system_account(uid))
}

/// An account of LDAP or SSSD. A static program reads `/etc/passwd` and no
/// more, so the system's own `getent` is asked.
fn system_account(uid: u32) -> Option<UserInfo> {
    let getent = ["/usr/bin/getent", "/bin/getent"]
        .into_iter()
        .find(|path| Path::new(path).is_file())?;
    let mut child = Command::new(getent)
        .args(["passwd", &uid.to_string()])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;
    if end(child, ACCOUNT_PATIENCE) != Some(0) {
        return None;
    }
    let mut line = String::new();
    BufReader::new(stdout.take(64 * 1024))
        .read_line(&mut line)
        .ok()?;
    let fields: Vec<&str> = line.trim_end_matches('\n').split(':').collect();
    let &[name, _, found, _, _, home, shell] = fields.as_slice() else {
        return None;
    };
    (found == uid.to_string()).then(|| UserInfo {
        name: name.to_string(),
        home: PathBuf::from(home),
        shell: PathBuf::from(shell),
    })
}

fn local_account(uid: u32) -> Option<UserInfo> {
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    let mut buffer = vec![0u8; 4096];
    loop {
        let error = unsafe {
            libc::getpwuid_r(
                uid,
                &mut entry,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut found,
            )
        };
        if error != libc::ERANGE || buffer.len() > 1024 * 1024 {
            break;
        }
        buffer.resize(buffer.len() * 4, 0);
    }
    if found.is_null() {
        return None;
    }
    let text = |pointer: *const libc::c_char| -> String {
        if pointer.is_null() {
            String::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr(pointer) }
                .to_string_lossy()
                .into_owned()
        }
    };
    Some(UserInfo {
        name: text(entry.pw_name),
        home: PathBuf::from(text(entry.pw_dir)),
        shell: PathBuf::from(text(entry.pw_shell)),
    })
}

/// The uid of the process, which is the person a session helper runs as.
pub fn euid() -> u32 {
    unsafe { libc::geteuid() }
}

/// `$XDG_STATE_HOME`, else `$HOME/.local/state`.
pub fn state_home() -> PathBuf {
    if let Ok(dir) = std::env::var("XDG_STATE_HOME") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".local/state");
        }
    }
    PathBuf::from(".")
}

/// Where a person's own runs live.
pub fn person_runs_dir() -> PathBuf {
    recmcp::run::person_runs_dir()
}

/// Where root's runs live. In development, `$RECWEB_RUNS`, so that a run as a
/// made-up root needs no `/var/lib`.
pub fn root_runs_dir(dev: bool) -> PathBuf {
    if dev {
        if let Ok(dir) = std::env::var("RECWEB_RUNS") {
            if !dir.is_empty() {
                return PathBuf::from(dir);
            }
        }
        return state_home().join("recweb/root-runs");
    }
    PathBuf::from(recmcp::run::ROOT_RUNS)
}

/// The folders a helper reads runs from, with whether root owns them.
fn runs_dirs(root: bool, dev: bool) -> Vec<(PathBuf, bool)> {
    let person = person_runs_dir();
    let root_dir = root_runs_dir(dev);
    if root {
        vec![(root_dir, true)]
    } else if root_dir == person {
        vec![(person, false)]
    } else {
        vec![(person, false), (root_dir, true)]
    }
}

// ------------------------------------------------------- the server's end

/// The number of one line of a run.
fn line_number(line: &OutputLine) -> u64 {
    match line {
        OutputLine::Event { n, .. } | OutputLine::Text { n, .. } => *n,
    }
}

/// Whether `su`, C sudo or sudo-rs (which asks for the "Current password") says
/// that the password has to be changed first.
pub fn password_expired(said: &str) -> bool {
    [
        "required to change your password",
        "password is expired",
        "] Current password:",
    ]
    .iter()
    .any(|words| said.contains(words))
}

/// What a child said while it was starting.
enum StartEvent {
    Hello(Hello),
    Prompt,
    /// The password was refused (`asked_again`), or must be changed: stop at
    /// once.
    Refuse {
        asked_again: bool,
    },
    Eof,
}

/// Why a helper did not start.
pub enum StartError {
    /// It could not be started at all.
    Io(String),
    /// It ended before saying hello, or was ended. `asked_again`: it asked for
    /// the password a second time, so the first was wrong.
    Refused {
        said: Vec<String>,
        code: Option<i32>,
        asked_again: bool,
    },
    /// It never said hello.
    NoAnswer { said: Vec<String> },
    /// The account needs no password: the hello came before the question.
    NoPassword,
}

/// How to start a helper.
pub struct Spawn {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The words the child writes when it wants the password.
    pub prompt: Option<String>,
    pub secret: Option<String>,
    /// True for `sudo` and development: its rules may ask for no password.
    pub hello_before_prompt: bool,
}

/// The reader of a helper's stdout, shared by everything it answers.
#[derive(Default)]
struct Router {
    start: Mutex<Option<mpsc::Sender<StartEvent>>>,
    pending: Mutex<HashMap<u64, Pending>>,
    watches: Mutex<HashMap<u64, mpsc::Sender<Pushed>>>,
    terms: Mutex<HashMap<u64, mpsc::Sender<Pushed>>>,
    closed: AtomicBool,
}

/// An ask that waits for its answer.
struct Pending {
    answer: mpsc::Sender<Answer>,
    /// For `term.open`: who hears what the terminal says. The answer names the
    /// terminal and comes before its first bytes.
    term: Option<mpsc::Sender<Pushed>>,
}

impl Router {
    fn route(&self, line: &str) {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if value.get("hello").is_some() {
            if let Ok(hello) = serde_json::from_value::<Hello>(value) {
                if let Some(sender) = self.start.lock().unwrap().take() {
                    let _ = sender.send(StartEvent::Hello(hello));
                }
            }
            return;
        }
        if let Some(id) = value.get("id").and_then(Value::as_u64) {
            if let Ok(answer) = serde_json::from_value::<Answer>(value) {
                let pending = self.pending.lock().unwrap().remove(&id);
                if let Some(pending) = pending {
                    if let (Some(sender), Answer::Ok { ok, .. }) = (pending.term, &answer) {
                        if let Some(term) = ok.get("term").and_then(Value::as_u64) {
                            self.terms.lock().unwrap().insert(term, sender);
                        }
                    }
                    let _ = pending.answer.send(answer);
                }
            }
            return;
        }
        let Ok(pushed) = serde_json::from_value::<Pushed>(value) else {
            return;
        };
        // What nobody listens to any more is dropped.
        let sender = match &pushed {
            Pushed::Lines { watch, .. } | Pushed::WatchEnd { watch, .. } => {
                self.watches.lock().unwrap().get(watch).cloned()
            }
            Pushed::TermData { term, .. }
            | Pushed::TermBusy { term, .. }
            | Pushed::TermEnd { term, .. } => self.terms.lock().unwrap().get(term).cloned(),
        };
        if let Some(sender) = sender {
            let _ = sender.send(pushed);
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.pending.lock().unwrap().clear();
        self.watches.lock().unwrap().clear();
        self.terms.lock().unwrap().clear();
        if let Some(sender) = self.start.lock().unwrap().take() {
            let _ = sender.send(StartEvent::Eof);
        }
    }
}

/// A started helper: its process, the line it reads asks on, and everything it
/// has said or will say.
pub struct Link {
    /// Taken by whoever ends it.
    child: Mutex<Option<StdChild>>,
    stdin: Mutex<Option<std::process::ChildStdin>>,
    router: Arc<Router>,
    hello: Hello,
}

/// One stream that follows a run, by the number its pushed lines carry.
pub struct Watcher {
    pub watch: u64,
    pub receiver: mpsc::Receiver<Pushed>,
}

/// A terminal that was opened, and everything it says.
pub struct OpenTerm {
    pub term: u64,
    pub receiver: mpsc::Receiver<Pushed>,
}

impl Link {
    /// Start a helper and wait for its hello. The password goes only after the
    /// child asked for it, and nothing goes after the password but the hello.
    pub fn start(spawn: Spawn) -> Result<Link, StartError> {
        let mut command = Command::new(&spawn.program);
        command.args(&spawn.args);
        for (name, value) in &spawn.env {
            command.env(name, value);
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| {
            StartError::Io(format!(
                "Could not start {}: {error}",
                spawn.program.display()
            ))
        })?;
        let stdin = child.stdin.take().expect("stdin was piped");
        let stdout = child.stdout.take().expect("stdout was piped");
        let stderr = child.stderr.take().expect("stderr was piped");

        let router = Arc::new(Router::default());
        let (events, reader) = mpsc::channel();
        *router.start.lock().unwrap() = Some(events.clone());

        let stdout_router = router.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines() {
                match line {
                    Ok(line) => stdout_router.route(&line),
                    Err(_) => break,
                }
            }
            stdout_router.close();
        });

        let said: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let stderr_said = said.clone();
        let prompt = spawn.prompt.clone();
        // Closed once the child's last words are in `said`.
        let (still_reading, all_read) = mpsc::channel::<()>();
        thread::spawn(move || {
            let _still_reading = still_reading;
            let mut reader = BufReader::new(stderr);
            let mut scan = String::new();
            let mut pending = String::new();
            let mut asked = false;
            let mut refused = false;
            loop {
                let mut chunk = [0u8; 512];
                let n = match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let text = String::from_utf8_lossy(&chunk[..n]).into_owned();
                pending.push_str(&text);
                // An expired password cannot be changed here, so say so at
                // once.
                if !refused && password_expired(&pending) {
                    refused = true;
                    let _ = events.send(StartEvent::Refuse { asked_again: false });
                }
                while let Some(end) = pending.find('\n') {
                    let line: String = pending.drain(..=end).collect();
                    let line = line.trim_end();
                    if !line.is_empty() {
                        let mut said = stderr_said.lock().unwrap();
                        said.push(line.to_string());
                        if said.len() > 50 {
                            said.remove(0);
                        }
                    }
                }
                if let Some(prompt) = &prompt {
                    scan.push_str(&text);
                    while let Some(at) = scan.find(prompt.as_str()) {
                        scan.drain(..at + prompt.len());
                        if !asked {
                            asked = true;
                            let _ = events.send(StartEvent::Prompt);
                        } else if !refused {
                            // `sudo` asks again after a wrong password rather
                            // than ending. Never write a second one.
                            refused = true;
                            let _ = events.send(StartEvent::Refuse { asked_again: true });
                        }
                    }
                    // Keep what may be the start of a prompt.
                    let mut gone = scan.len().saturating_sub(prompt.len());
                    while !scan.is_char_boundary(gone) {
                        gone -= 1;
                    }
                    scan.drain(..gone);
                }
            }
            if !pending.trim().is_empty() {
                let mut said = stderr_said.lock().unwrap();
                said.push(pending.trim().to_string());
                if said.len() > 50 {
                    said.remove(0);
                }
            }
            let _ = events.send(StartEvent::Eof);
        });

        let mut stdin = Some(stdin);
        let mut asked = spawn.prompt.is_none();
        let mut deadline = Instant::now() + Duration::from_secs(PROMPT_SECONDS);
        let mut error = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match reader.recv_timeout(left) {
                Ok(StartEvent::Hello(_)) if !asked && !spawn.hello_before_prompt => {
                    break StartError::NoPassword;
                }
                Ok(StartEvent::Hello(hello)) if hello.hello != crate::wire::HELLO_VERSION => {
                    break StartError::Refused {
                        said: vec![format!(
                            "The helper speaks version {} of this protocol, not {}.",
                            hello.hello,
                            crate::wire::HELLO_VERSION
                        )],
                        code: None,
                        asked_again: false,
                    };
                }
                Ok(StartEvent::Hello(hello)) => {
                    return Ok(Link {
                        child: Mutex::new(Some(child)),
                        stdin: Mutex::new(stdin),
                        router,
                        hello,
                    });
                }
                Ok(StartEvent::Prompt) => {
                    asked = true;
                    deadline = Instant::now() + Duration::from_secs(HELLO_SECONDS);
                    let line = format!("{}\n", spawn.secret.as_deref().unwrap_or_default());
                    // When it cannot be written the child has ended, and its
                    // last words say why.
                    let _ = stdin.as_mut().map(|pipe| pipe.write_all(line.as_bytes()));
                }
                Ok(StartEvent::Refuse { asked_again }) => {
                    break StartError::Refused {
                        said: Vec::new(),
                        code: None,
                        asked_again,
                    };
                }
                Ok(StartEvent::Eof) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break StartError::Refused {
                        said: Vec::new(),
                        code: None,
                        asked_again: false,
                    };
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    break StartError::NoAnswer { said: Vec::new() };
                }
            }
        };
        // Its input first, so that nothing more can be taken for a password.
        drop(stdin.take());
        let ended = end(child, END_PATIENCE);
        // Its output may end before its words have been read, and they say what
        // went wrong. Something it left running may keep them open for ever.
        let _ = all_read.recv_timeout(END_PATIENCE);
        if let StartError::Refused { code, .. } = &mut error {
            *code = ended;
        }
        if let StartError::Refused { said: words, .. } | StartError::NoAnswer { said: words } =
            &mut error
        {
            words.append(&mut said.lock().unwrap());
        }
        Err(error)
    }

    pub fn hello(&self) -> &Hello {
        &self.hello
    }

    pub fn alive(&self) -> bool {
        !self.router.closed.load(Ordering::SeqCst)
    }

    /// Ask the helper one question and wait for its answer.
    pub fn ask(&self, op: &str, args: Value) -> Result<Value, Failure> {
        self.put(op, args, None)
    }

    /// Say something to the helper and go on; its answer is dropped.
    pub fn tell(&self, op: &str, args: Value) {
        let ask = Ask {
            id: NUMBER.fetch_add(1, Ordering::SeqCst),
            op: op.to_string(),
            args,
        };
        self.write(&ask);
    }

    /// Whether the helper could still be written to.
    fn write(&self, ask: &Ask) -> bool {
        let Ok(line) = serde_json::to_string(ask) else {
            return false;
        };
        self.stdin
            .lock()
            .unwrap()
            .as_mut()
            .is_some_and(|pipe| pipe.write_all(format!("{line}\n").as_bytes()).is_ok())
    }

    fn put(
        &self,
        op: &str,
        args: Value,
        term: Option<mpsc::Sender<Pushed>>,
    ) -> Result<Value, Failure> {
        let id = NUMBER.fetch_add(1, Ordering::SeqCst);
        let ask = Ask {
            id,
            op: op.to_string(),
            args,
        };
        let (sender, answer) = mpsc::channel();
        let pending = Pending {
            answer: sender,
            term,
        };
        self.router.pending.lock().unwrap().insert(id, pending);
        let written = self.write(&ask);
        // A helper that ended while this was being asked has nobody left to
        // answer it.
        if !written || !self.alive() {
            self.router.pending.lock().unwrap().remove(&id);
            return Err(gone("That session has ended. Sign in again."));
        }
        match answer.recv_timeout(Duration::from_secs(ASK_SECONDS)) {
            Ok(Answer::Ok { ok, .. }) => Ok(ok),
            Ok(Answer::Error { error, .. }) => Err(error),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(gone("That session has ended. Sign in again."))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.router.pending.lock().unwrap().remove(&id);
                Err(failure(FailureKind::Failed, "The helper gave no answer."))
            }
        }
    }

    /// Follow a run from one of its lines. Every stream gets a number of its
    /// own, and its lines by that number.
    pub fn follow(&self, id: &str, from: u64) -> Result<Watcher, Failure> {
        let watch = NUMBER.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = mpsc::channel();
        self.router.watches.lock().unwrap().insert(watch, sender);
        match self.ask(
            "run.follow",
            json!({ "id": id, "from": from, "watch": watch }),
        ) {
            Ok(_) => Ok(Watcher { watch, receiver }),
            Err(failure) => {
                self.router.watches.lock().unwrap().remove(&watch);
                Err(failure)
            }
        }
    }

    pub fn unfollow(&self, watcher: Watcher) {
        self.router.watches.lock().unwrap().remove(&watcher.watch);
        let _ = self.ask("run.unfollow", json!({ "watch": watcher.watch }));
    }

    /// Open a terminal of this size.
    pub fn open_term(&self, cols: u16, rows: u16) -> Result<OpenTerm, Failure> {
        let (sender, receiver) = mpsc::channel();
        let answer = self.put(
            "term.open",
            json!({ "cols": cols, "rows": rows }),
            Some(sender),
        )?;
        let NewTerm { term } = serde_json::from_value(answer)
            .map_err(|_| failure(FailureKind::Failed, "The helper named no terminal."))?;
        Ok(OpenTerm { term, receiver })
    }

    pub fn close_term(&self, term: u64) {
        let _ = self.ask("term.close", json!({ "term": term }));
        self.router.terms.lock().unwrap().remove(&term);
    }

    /// End the helper: its standard input ends, and it ends. Whoever asks
    /// second does not wait.
    pub fn close(&self) {
        drop(self.stdin.lock().unwrap().take());
        let child = self.child.lock().unwrap().take();
        if let Some(child) = child {
            end(child, END_PATIENCE);
        }
    }
}

/// End a child whose standard input has ended already: after its patience,
/// kill it. `sudo` runs as root and cannot be killed by the person who started
/// it, so nobody waits for it for ever; a thread stays to collect it. The exit
/// code, when it ended by itself.
fn end(mut child: StdChild, patience: Duration) -> Option<i32> {
    let mut ended = |within: Duration| {
        let until = Instant::now() + within;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Some(status);
            }
            if Instant::now() >= until {
                return None;
            }
            thread::sleep(Duration::from_millis(10));
        }
    };
    if let Some(status) = ended(patience) {
        return status.code();
    }
    let _ = child.kill();
    thread::spawn(move || child.wait());
    None
}

/// Numbers for asks and streams.
static NUMBER: AtomicU64 = AtomicU64::new(1);

// ------------------------------------------------------- the helper itself

/// One line to the server, from any thread.
pub struct Out {
    stdout: Mutex<io::Stdout>,
}

impl Out {
    fn new() -> Self {
        Out {
            stdout: Mutex::new(io::stdout()),
        }
    }

    fn object<T: Serialize>(&self, value: &T) {
        let Ok(text) = serde_json::to_string(value) else {
            return;
        };
        let mut stdout = self.stdout.lock().unwrap();
        let _ = stdout.write_all(text.as_bytes());
        let _ = stdout.write_all(b"\n");
        let _ = stdout.flush();
    }

    fn push(&self, pushed: &Pushed) {
        self.object(pushed);
    }

    fn answer(&self, answer: &Answer) {
        self.object(answer);
    }
}

/// A terminal the person opened.
#[derive(Clone)]
struct Term {
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    /// What the page sent, in order, for the thread that writes the terminal,
    /// and how many of those bytes it has not written yet.
    input: mpsc::Sender<Vec<u8>>,
    queued: Arc<AtomicUsize>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    closed: Arc<AtomicBool>,
    /// The shell's bytes that the server has not written to the page yet, and
    /// what is woken when they become fewer or the terminal closes.
    unacked: Arc<(Mutex<usize>, Condvar)>,
}

impl Term {
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.ack(usize::MAX);
        let _ = self.child.lock().unwrap().kill();
    }

    fn ack(&self, bytes: usize) {
        let (unacked, fewer) = &*self.unacked;
        let mut unacked = unacked.lock().unwrap();
        *unacked = unacked.saturating_sub(bytes);
        fewer.notify_all();
    }

    /// Wait until the page has caught up. False when there is nothing to wait
    /// for: the terminal is closed, or its shell has ended and what that left
    /// behind has been read.
    fn may_read(&self) -> bool {
        let (unacked, fewer) = &*self.unacked;
        loop {
            let behind = unacked.lock().unwrap();
            let (behind, _) = fewer
                .wait_timeout_while(behind, Duration::from_millis(200), |behind| {
                    *behind > UNACKED_BYTES && !self.closed.load(Ordering::SeqCst)
                })
                .unwrap();
            let behind = *behind;
            if self.closed.load(Ordering::SeqCst) {
                return false;
            }
            if behind <= UNACKED_BYTES {
                return true;
            }
            // More than a terminal holds, so a shell's last words are whole;
            // a program it left running does not go on from there.
            let ended = !matches!(self.child.lock().unwrap().try_wait(), Ok(None));
            if ended {
                return behind <= 2 * UNACKED_BYTES;
            }
        }
    }
}

struct Ctx {
    root: bool,
    dev: bool,
    uid: u32,
    /// The person whose changes a root run carries out.
    run_user: String,
    out: Arc<Out>,
    admin: Mutex<Option<Arc<Link>>>,
    terms: Mutex<HashMap<u64, Term>>,
    /// The runs being followed: what ends each, by the stream's number.
    watches: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    next_term: AtomicU64,
}

impl Ctx {
    /// Root's helper, while administrator access is on. The lock is let go
    /// before it is asked anything.
    fn admin(&self) -> Option<Arc<Link>> {
        let admin = self.admin.lock().unwrap().clone();
        admin.filter(|link| link.alive())
    }

    /// Put another root's helper, or none, in place of the one there is.
    fn set_admin(&self, link: Option<Arc<Link>>) {
        let previous = std::mem::replace(&mut *self.admin.lock().unwrap(), link);
        if let Some(previous) = previous {
            previous.close();
        }
    }

    fn shutdown(&self) {
        self.set_admin(None);
        let terms = std::mem::take(&mut *self.terms.lock().unwrap());
        for term in terms.values() {
            term.close();
        }
    }
}

/// Be the helper on standard input and output.
pub fn enter(root: bool, dev: bool) -> anyhow::Result<()> {
    let uid = euid();
    if !root && !dev && uid == 0 {
        anyhow::bail!("recweb session must not run as root");
    }
    if root && !dev && uid != 0 {
        anyhow::bail!("root's helper must run as root");
    }
    let info = user_info(uid);
    let user = info
        .as_ref()
        .map(|info| info.name.clone())
        .unwrap_or_else(|| uid.to_string());
    // Whose changes these are. Root's helper knows it from sudo, which lets
    // nothing else through.
    let person = match (dev, root) {
        (true, _) => std::env::var("RECWEB_SESSION_USER").ok(),
        (false, true) => std::env::var("SUDO_USER").ok(),
        (false, false) => None,
    };
    let run_user = person
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| user.clone());

    let out = Arc::new(Out::new());
    out.object(&Hello {
        hello: crate::wire::HELLO_VERSION,
        user: user.clone(),
        uid,
        root,
    });

    let ctx = Arc::new(Ctx {
        root,
        dev,
        uid,
        run_user,
        out,
        admin: Mutex::new(None),
        terms: Mutex::new(HashMap::new()),
        watches: Mutex::new(HashMap::new()),
        next_term: AtomicU64::new(1),
    });

    let stdin = io::stdin();
    let mut stdin = stdin.lock();
    let mut line = String::new();
    loop {
        line.clear();
        match stdin.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        match serde_json::from_str::<Ask>(text) {
            Ok(ask) => {
                // What is typed is queued here, so that it keeps its order.
                if ask.op == "term.write" {
                    answer(&ctx, ask);
                    continue;
                }
                let ctx = ctx.clone();
                thread::spawn(move || answer(&ctx, ask));
            }
            Err(_) => {
                // Nothing names this line: with no id there is no one to
                // tell, so it is dropped.
            }
        }
    }

    ctx.shutdown();
    Ok(())
}

fn answer(ctx: &Arc<Ctx>, ask: Ask) {
    let result = match ask.op.as_str() {
        "admin.on" => admin_on(ctx, &ask.args),
        "admin.off" => {
            ctx.set_admin(None);
            Ok(json!({}))
        }
        "runs.list" => runs_list(ctx),
        "run.follow" => run_follow(ctx, &ask.args),
        "run.unfollow" => run_unfollow(ctx, &ask.args),
        "run.stop" => run_stop(ctx, &ask.args),
        // The answer names the terminal, so it goes before anything the
        // terminal says.
        "term.open" => match term_open(ctx, &ask.args) {
            Ok((term, shell)) => {
                ctx.out.answer(&Answer::ok(ask.id, json!(NewTerm { term })));
                return term_serve(ctx, term, shell);
            }
            Err(failure) => Err(failure),
        },
        "term.write" => term_write(ctx, &ask.args),
        "term.ack" => term_ack(ctx, &ask.args),
        "term.size" => term_size(ctx, &ask.args),
        "term.close" => term_close(ctx, &ask.args),
        name => op_exec(ctx, name, ask.args.clone()),
    };
    match result {
        Ok(value) => ctx.out.answer(&Answer::ok(ask.id, value)),
        Err(error) => ctx.out.answer(&Answer::error(ask.id, error)),
    }
}

// ------------------------------------------------ administrator access

fn admin_on(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let password = args
        .get("password")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let link = admin::start(ctx.dev, &ctx.run_user, password)?;
    ctx.set_admin(Some(Arc::new(link)));
    Ok(json!({}))
}

// ---------------------------------------------------- operations

/// Run an operation where it belongs. The table of docs/how-it-works.md 2.2 says who runs it.
fn op_exec(ctx: &Arc<Ctx>, name: &str, args: Value) -> Result<Value, Failure> {
    let op = ops::find(name)
        .ok_or_else(|| bad_request(format!("There is no operation called {name}.")))?;
    // Root's helper runs everything it is asked: the person's helper is the one
    // that decides what needs root.
    if ctx.root {
        return execute(ctx, name, args);
    }
    let everyone = args.get("place").and_then(Value::as_str) == Some("everyone");
    match op.who {
        Who::Person => execute(ctx, name, args),
        Who::Root => forward(ctx, name, args),
        Who::Best => match ctx.admin() {
            Some(admin) => admin.ask(name, args),
            None => execute(ctx, name, args),
        },
        // Where software goes decides the helper: the person's own store is
        // theirs, and for everyone is root's.
        Who::MeOrRoot => {
            if everyone {
                forward(ctx, name, args)
            } else {
                execute(ctx, name, args)
            }
        }
        Who::MeOrBest => match ctx.admin() {
            Some(admin) if everyone => admin.ask(name, args),
            _ => execute(ctx, name, args),
        },
    }
}

fn forward(ctx: &Arc<Ctx>, name: &str, args: Value) -> Result<Value, Failure> {
    match ctx.admin() {
        Some(admin) => admin.ask(name, args),
        None => Err(needs_admin()),
    }
}

/// Run an operation in this helper: a read, or a change that gets its own
/// process. The command line and the reading of the answer are `src/ops.rs`'s.
fn execute(ctx: &Arc<Ctx>, name: &str, args: Value) -> Result<Value, Failure> {
    match ops::prepare(name, args, ctx.dev)? {
        ops::Prepared::Run(task) => Ok(json!(start_run(ctx, &task)?)),
        // A change that is not a run is carried out here, after the question
        // page; a read stays a read.
        ops::Prepared::Read(read) if read.changes() => read.carry_out_unasked(),
        ops::Prepared::Read(read) => read.read(),
    }
}

/// Start a change that outlives this helper, and learn its number.
fn start_run(ctx: &Arc<Ctx>, task: &RunTask) -> Result<NewRun, Failure> {
    let not_started = |why: &dyn std::fmt::Display| {
        failure(
            FailureKind::Failed,
            format!("The change could not start: {why}"),
        )
    };
    let mut command = Command::new(crate::program());
    command
        .arg("run")
        .env("RECWEB_RUN_ROOT", if ctx.root { "1" } else { "0" })
        .env("RECWEB_RUN_USER", &ctx.run_user)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if ctx.root {
        command.env("RECWEB_RUNS", root_runs_dir(ctx.dev));
    }
    let line =
        serde_json::to_string(task).map_err(|_| bad_request("The change cannot be sent."))?;
    let mut child = command.spawn().map_err(|error| not_started(&error))?;
    let mut stdin = child.stdin.take().expect("stdin was piped");
    let sent = stdin.write_all(format!("{line}\n").as_bytes());
    drop(stdin);
    let mut answer = String::new();
    let heard = child
        .stdout
        .take()
        .expect("stdout was piped")
        .read_to_string(&mut answer);
    let _ = child.wait();
    sent.map_err(|error| not_started(&error))?;
    heard.map_err(|error| not_started(&error))?;
    let answer: Value = serde_json::from_str(answer.trim()).unwrap_or_default();
    if let Some(why) = answer.get("error").and_then(Value::as_str) {
        return Err(not_started(&why));
    }
    serde_json::from_value(answer).map_err(|_| not_started(&"it did not say what it is called."))
}

// ------------------------------------------------------------ runs

fn check_run_id(value: &Value) -> Result<String, Failure> {
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| bad_request("No run was named."))?;
    if !valid_run_id(id) {
        return Err(bad_request("That is not a run."));
    }
    Ok(id.to_string())
}

fn valid_run_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.starts_with("r-")
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn locate(id: &str, root: bool, dev: bool) -> Option<(PathBuf, bool)> {
    for (dir, is_root) in runs_dirs(root, dev) {
        let run = dir.join(id);
        if run.join("run.json").is_file() {
            return Some((run, is_root));
        }
    }
    None
}

fn runs_list(ctx: &Arc<Ctx>) -> Result<Value, Failure> {
    let mut runs = Vec::new();
    for (dir, _) in runs_dirs(ctx.root, ctx.dev) {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(record) = read_record(&path) else {
                continue;
            };
            let Some((running, mut end)) = state(&path) else {
                continue;
            };
            // The list is asked for every few seconds. Of what a command
            // answered it needs only whether the run was stopped; the whole
            // answer comes with following the run.
            if let Some(end) = &mut end {
                end.answer = end
                    .answer
                    .take()
                    .filter(|answer| answer["stopped"] == true)
                    .map(|_| json!({ "stopped": true }));
            }
            runs.push(ListedRun {
                record,
                end,
                running,
            });
        }
    }
    runs.sort_by(|a, b| (b.record.started, &b.record.id).cmp(&(a.record.started, &a.record.id)));
    Ok(json!(runs))
}

/// How a run that has no `end.json` and no lock ended: it was cut off, and its
/// end is not guessed at.
fn cutoff_end(dir: &Path) -> RunEnd {
    let ended = fs::metadata(dir.join("output.jsonl"))
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|since| since.as_secs())
        .unwrap_or_else(unix_secs);
    RunEnd {
        code: None,
        signal: None,
        ended,
        answer: None,
    }
}

/// Read a run for one stream, from its line `from` to its end.
fn run_follow(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let id = check_run_id(args)?;
    let watch = check_watch(args)?;
    let from = args.get("from").and_then(Value::as_u64).unwrap_or(0);
    let (dir, _) = locate(&id, ctx.root, ctx.dev)
        .ok_or_else(|| gone("That run is not here. It may have been removed."))?;

    let cancel = Arc::new(AtomicBool::new(false));
    ctx.watches.lock().unwrap().insert(watch, cancel.clone());
    let ctx = ctx.clone();
    thread::spawn(move || {
        let mut offset = 0u64;
        while !cancel.load(Ordering::SeqCst) {
            let (running, end) = state(&dir).unwrap_or_default();
            push_lines(
                &ctx.out,
                &dir.join("output.jsonl"),
                &mut offset,
                watch,
                from,
            );
            if !running {
                let end = end.unwrap_or_else(|| cutoff_end(&dir));
                ctx.out.push(&Pushed::WatchEnd { watch, end });
                break;
            }
            thread::sleep(Duration::from_millis(150));
        }
        ctx.watches.lock().unwrap().remove(&watch);
    });
    Ok(json!({}))
}

/// Push the whole lines after `offset`, and move it past them.
fn push_lines(out: &Out, output: &Path, offset: &mut u64, watch: u64, from: u64) {
    let Ok(mut file) = File::open(output) else {
        return;
    };
    if file.seek(SeekFrom::Start(*offset)).is_err() {
        return;
    }
    let mut reader = BufReader::new(file);
    let mut buffer = Vec::new();
    let mut lines = Vec::new();
    loop {
        buffer.clear();
        let read = reader.read_until(b'\n', &mut buffer).unwrap_or(0);
        // Nothing more, or half a line that the run is still writing.
        let more = buffer.ends_with(b"\n");
        if more {
            *offset += read as u64;
            if let Ok(line) = serde_json::from_slice::<OutputLine>(&buffer) {
                if line_number(&line) >= from {
                    lines.push(line);
                }
            }
        }
        if lines.len() >= OUTPUT_LINES_PER_PUSH || (!more && !lines.is_empty()) {
            let lines = std::mem::take(&mut lines);
            out.push(&Pushed::Lines { watch, lines });
        }
        if !more {
            return;
        }
    }
}

fn check_watch(args: &Value) -> Result<u64, Failure> {
    args.get("watch")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad_request("No stream was named."))
}

fn run_unfollow(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let cancel = ctx.watches.lock().unwrap().remove(&check_watch(args)?);
    if let Some(cancel) = cancel {
        cancel.store(true, Ordering::SeqCst);
    }
    Ok(json!({}))
}

fn run_stop(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let id = check_run_id(args)?;
    let (dir, root_run) = locate(&id, ctx.root, ctx.dev)
        .ok_or_else(|| gone("That run is not here. It may have been removed."))?;
    let record = read_record(&dir).ok_or_else(|| gone("That run's record cannot be read."))?;
    if !record.stoppable {
        return Err(failure(
            FailureKind::Refused,
            "This run cannot be stopped once it has started.",
        ));
    }
    if root_run && !ctx.root {
        return forward(ctx, "run.stop", args.clone());
    }
    at_control(&dir, UnixStream::connect)
        .and_then(|mut stream| stream.write_all(b"stop"))
        .map_err(|_| gone("That run has already ended."))?;
    Ok(json!({}))
}

// ---------------------------------------------------------- terminals

fn size_of(args: &Value) -> PtySize {
    let number = |name: &str| args.get(name).and_then(Value::as_u64);
    PtySize {
        rows: number("rows").unwrap_or(24).clamp(5, 300) as u16,
        cols: number("cols").unwrap_or(80).clamp(20, 500) as u16,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Start the person's shell in a new terminal. Nothing reads it yet.
fn term_open(ctx: &Arc<Ctx>, args: &Value) -> Result<(u64, Box<dyn Read + Send>), Failure> {
    let info = user_info(ctx.uid).ok_or_else(|| {
        failure(
            FailureKind::Failed,
            "This account is not in the system's own tables.",
        )
    })?;
    let shell = if info.shell.as_os_str().is_empty() || !info.shell.exists() {
        PathBuf::from("/bin/sh")
    } else {
        info.shell.clone()
    };
    let pair = native_pty_system()
        .openpty(size_of(args))
        .map_err(|error| {
            failure(
                FailureKind::Failed,
                format!("The terminal could not open: {error}"),
            )
        })?;
    let mut builder = CommandBuilder::new(&shell);
    builder.arg("-l");
    builder.cwd(&info.home);
    builder.env("TERM", "xterm-256color");
    builder.env_remove("LC_ALL");
    let cannot = |what: &str, error: anyhow::Error| {
        failure(
            FailureKind::Failed,
            format!("The terminal could not be {what}: {error}"),
        )
    };
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| cannot("read", error))?;
    let mut writer = pair
        .master
        .take_writer()
        .map_err(|error| cannot("written", error))?;
    let child = pair.slave.spawn_command(builder).map_err(|error| {
        failure(
            FailureKind::Failed,
            format!("The shell could not start: {error}"),
        )
    })?;

    let id = ctx.next_term.fetch_add(1, Ordering::SeqCst);
    let (input, waiting) = mpsc::channel::<Vec<u8>>();
    let queued = Arc::new(AtomicUsize::new(0));
    let closed = Arc::new(AtomicBool::new(false));
    // Writing waits for the program to read, so it has a thread of its own.
    let (written, stop) = (queued.clone(), closed.clone());
    thread::spawn(move || {
        for bytes in waiting {
            if stop.load(Ordering::SeqCst)
                || writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
            {
                break;
            }
            written.fetch_sub(bytes.len(), Ordering::SeqCst);
        }
    });
    ctx.terms.lock().unwrap().insert(
        id,
        Term {
            master: Arc::new(Mutex::new(pair.master)),
            input,
            queued,
            child: Arc::new(Mutex::new(child)),
            closed,
            unacked: Arc::default(),
        },
    );
    Ok((id, reader))
}

/// Push what a terminal says, and whether another program than the shell has
/// it, until it ends.
fn term_serve(ctx: &Arc<Ctx>, id: u64, mut reader: Box<dyn Read + Send>) {
    let Some(term) = ctx.terms.lock().unwrap().get(&id).cloned() else {
        return;
    };
    let busy_out = ctx.out.clone();
    let busy_term = term.clone();
    thread::spawn(move || {
        let shell = busy_term.child.lock().unwrap().process_id();
        let mut was = false;
        while !busy_term.closed.load(Ordering::SeqCst) {
            let foreground = busy_term.master.lock().unwrap().process_group_leader();
            let busy = foreground.is_some_and(|leader| Some(leader as u32) != shell);
            if busy != was {
                was = busy;
                busy_out.push(&Pushed::TermBusy { term: id, busy });
            }
            thread::sleep(Duration::from_millis(400));
        }
    });

    let mut buffer = [0u8; 8192];
    while term.may_read() {
        let Ok(n @ 1..) = reader.read(&mut buffer) else {
            break;
        };
        *term.unacked.0.lock().unwrap() += n;
        ctx.out.push(&Pushed::TermData {
            term: id,
            data: base64::engine::general_purpose::STANDARD.encode(&buffer[..n]),
        });
    }
    // A shell may close its terminal and live on, so the lock is not held while
    // waiting for it: closing the terminal needs it.
    let status = loop {
        let status = term.child.lock().unwrap().try_wait();
        match status {
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Ok(Some(status)) => break Some(status),
            Err(_) => break None,
        }
    };
    if !term.closed.swap(true, Ordering::SeqCst) {
        let end = status.map_or(-1, |status| status.exit_code() as i32);
        ctx.out.push(&Pushed::TermEnd { term: id, end });
    }
}

fn term_of(ctx: &Arc<Ctx>, args: &Value) -> Result<Term, Failure> {
    let term = args
        .get("term")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad_request("No terminal was named."))?;
    ctx.terms
        .lock()
        .unwrap()
        .get(&term)
        .cloned()
        .ok_or_else(|| gone("That terminal has ended."))
}

fn term_write(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let term = term_of(ctx, args)?;
    let data = args
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| bad_request("The terminal was sent nothing."))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| bad_request("The terminal was sent unreadable bytes."))?;
    if term.queued.load(Ordering::SeqCst) >= QUEUED_BYTES {
        return Err(failure(
            FailureKind::Failed,
            "The program in that terminal is not reading what it is sent.",
        ));
    }
    term.queued.fetch_add(bytes.len(), Ordering::SeqCst);
    term.input
        .send(bytes)
        .map_err(|_| gone("That terminal has ended."))?;
    Ok(json!({}))
}

/// The server has written this many of the shell's bytes to the page.
fn term_ack(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let bytes = args
        .get("bytes")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad_request("No number of bytes was named."))?;
    term_of(ctx, args)?.ack(bytes as usize);
    Ok(json!({}))
}

fn term_size(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let term = term_of(ctx, args)?;
    let resized = term.master.lock().unwrap().resize(size_of(args));
    resized.map_err(|_| gone("That terminal has ended."))?;
    Ok(json!({}))
}

fn term_close(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    if let Some(id) = args.get("term").and_then(Value::as_u64) {
        let term = ctx.terms.lock().unwrap().remove(&id);
        if let Some(term) = term {
            term.close();
        }
    }
    Ok(json!({}))
}
