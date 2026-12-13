//! One signed-in person's helper: what the web server talks to, down to the
//! commands. `recweb session` is also root's helper, started by the person's
//! helper through sudo, and it passes on nothing: it runs what needs root.
//!
//! The wire is one JSON object per line on standard input and output
//! (PLAN.md 3.1). The same [`Link`] carries the server's end of it.

use crate::admin;
use crate::ops::{self, Who};
use crate::wire::{
    Answer, Ask, Failure, FailureKind, Hello, NewRun, OutputLine, Pushed, RunEnd, RunRecord,
    RunTask,
};
use base64::Engine;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child as StdChild, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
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

pub fn shown(command: &[String]) -> String {
    command
        .iter()
        .map(|argument| {
            if argument.is_empty()
                || argument
                    .chars()
                    .any(|c| c.is_whitespace() || "'\"\\$`".contains(c))
            {
                format!("'{}'", argument.replace('\'', "'\\''"))
            } else {
                argument.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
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

/// The account behind a uid, from the kernel's own tables.
pub fn user_info(uid: u32) -> Option<UserInfo> {
    let entry = unsafe { libc::getpwuid(uid) };
    if entry.is_null() {
        return None;
    }
    let entry = unsafe { &*entry };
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
    state_home().join("recweb/runs")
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
    PathBuf::from("/var/lib/recweb-runs")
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

/// One line of a run, for a follower.
fn line_number(line: &OutputLine) -> u64 {
    match line {
        OutputLine::Event { n, .. } | OutputLine::Text { n, .. } => *n,
    }
}

/// What a child said while it was starting.
enum StartEvent {
    Hello(Hello),
    Prompt,
    /// The password was refused, or must be changed: stop at once.
    Refuse,
    Eof,
}

/// Why a helper did not start.
pub enum StartError {
    /// It could not be started at all.
    Io(String),
    /// It ended before saying hello.
    Refused { said: Vec<String>, code: Option<i32> },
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
struct Router {
    start: Mutex<Option<mpsc::Sender<StartEvent>>>,
    hello: Mutex<Option<Hello>>,
    pending: Mutex<HashMap<u64, mpsc::Sender<Answer>>>,
    watches: Mutex<HashMap<String, Vec<(u64, mpsc::Sender<Pushed>)>>>,
    terms: Mutex<HashMap<u64, mpsc::Sender<Pushed>>>,
    orphans: Mutex<HashMap<u64, Vec<Pushed>>>,
    closed: AtomicBool,
}

impl Router {
    fn new() -> Self {
        Router {
            start: Mutex::new(None),
            hello: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            watches: Mutex::new(HashMap::new()),
            terms: Mutex::new(HashMap::new()),
            orphans: Mutex::new(HashMap::new()),
            closed: AtomicBool::new(false),
        }
    }

    fn route(&self, line: &str) {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if value.get("hello").is_some() {
            if let Ok(hello) = serde_json::from_value::<Hello>(value) {
                *self.hello.lock().unwrap() = Some(hello.clone());
                if let Some(sender) = self.start.lock().unwrap().take() {
                    let _ = sender.send(StartEvent::Hello(hello));
                }
            }
            return;
        }
        if let Some(id) = value.get("id").and_then(Value::as_u64) {
            if let Ok(answer) = serde_json::from_value::<Answer>(value) {
                let sender = self.pending.lock().unwrap().remove(&id);
                if let Some(sender) = sender {
                    let _ = sender.send(answer);
                }
            }
            return;
        }
        let Ok(pushed) = serde_json::from_value::<Pushed>(value) else {
            return;
        };
        let watch = match &pushed {
            Pushed::Lines { watch, .. } | Pushed::WatchEnd { watch, .. } => Some(watch.clone()),
            _ => None,
        };
        if let Some(watch) = watch {
            let senders: Vec<mpsc::Sender<Pushed>> = self
                .watches
                .lock()
                .unwrap()
                .get(&watch)
                .map(|list| list.iter().map(|(_, sender)| sender.clone()).collect())
                .unwrap_or_default();
            for sender in senders {
                let _ = sender.send(pushed.clone());
            }
            return;
        }
        let term = match &pushed {
            Pushed::TermData { term, .. }
            | Pushed::TermBusy { term, .. }
            | Pushed::TermEnd { term, .. } => Some(*term),
            _ => None,
        };
        if let Some(term) = term {
            let sender = self.terms.lock().unwrap().get(&term).cloned();
            if let Some(sender) = sender {
                let sent = pushed.clone();
                if sender.send(sent).is_ok() {
                    return;
                }
            }
            // Nothing reads this terminal yet: the server learns its number
            // from the answer, which may arrive after the first bytes.
            let mut orphans = self.orphans.lock().unwrap();
            let slot = orphans.entry(term).or_default();
            if slot.len() < 256 {
                slot.push(pushed);
            }
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.pending.lock().unwrap().clear();
        self.watches.lock().unwrap().clear();
        self.terms.lock().unwrap().clear();
        self.orphans.lock().unwrap().clear();
        if let Some(sender) = self.start.lock().unwrap().take() {
            let _ = sender.send(StartEvent::Eof);
        }
    }
}

/// A started helper: its process, the line it reads asks on, and everything it
/// has said or will say.
pub struct Link {
    child: Mutex<StdChild>,
    stdin: Mutex<Option<std::process::ChildStdin>>,
    router: Arc<Router>,
    hello: Hello,
}

/// One stream's place in a run's pushed lines. Several streams may follow the
/// same run; each has its own token and its own receiver.
pub struct Watcher {
    pub id: String,
    token: u64,
    pub receiver: mpsc::Receiver<Pushed>,
}

static WATCH_TOKEN: AtomicU64 = AtomicU64::new(1);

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

        let router = Arc::new(Router::new());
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
        thread::spawn(move || {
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
                // `sudo` asks again rather than ending, and `su` may offer to
                // change an expired password: neither is possible here, so say
                // so at once and never write a second password.
                if !refused
                    && (pending.contains("Sorry, try again.")
                        || pending.contains("You are required to change your password")
                        || pending.contains("required to change your password"))
                {
                    refused = true;
                    let line = pending.trim().to_string();
                    if !line.is_empty() {
                        let mut said = stderr_said.lock().unwrap();
                        if !said.iter().any(|each| each == &line) {
                            said.push(line);
                            if said.len() > 50 {
                                said.remove(0);
                            }
                        }
                    }
                    let _ = events.send(StartEvent::Refuse);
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
                    if !asked {
                        scan.push_str(&text);
                        if scan.contains(prompt.as_str()) {
                            asked = true;
                            let _ = events.send(StartEvent::Prompt);
                        }
                        if scan.len() > 4096 {
                            let keep = scan.len() - 4096;
                            scan.drain(..keep);
                        }
                    }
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

        let mut stage = if spawn.prompt.is_some() {
            Stage::Prompt
        } else {
            Stage::Hello
        };
        let mut deadline = Instant::now()
            + Duration::from_secs(if matches!(stage, Stage::Prompt) {
                PROMPT_SECONDS
            } else {
                HELLO_SECONDS
            });
        let mut stdin = Some(stdin);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                stop(&mut child);
                return Err(StartError::NoAnswer {
                    said: said.lock().unwrap().clone(),
                });
            }
            match reader.recv_timeout(left) {
                Ok(StartEvent::Hello(hello)) => {
                    if matches!(stage, Stage::Prompt) && !spawn.hello_before_prompt {
                        stop(&mut child);
                        return Err(StartError::NoPassword);
                    }
                    if hello.hello != crate::wire::HELLO_VERSION {
                        stop(&mut child);
                        return Err(StartError::Refused {
                            said: vec![format!(
                                "The helper speaks version {} of this protocol, not {}.",
                                hello.hello,
                                crate::wire::HELLO_VERSION
                            )],
                            code: None,
                        });
                    }
                    return Ok(Link {
                        child: Mutex::new(child),
                        stdin: Mutex::new(stdin),
                        router,
                        hello,
                    });
                }
                Ok(StartEvent::Prompt) => {
                    if matches!(stage, Stage::Prompt) {
                        if let Some(secret) = &spawn.secret {
                            let written = stdin
                                .as_mut()
                                .map(|pipe| {
                                    pipe.write_all(secret.as_bytes())
                                        .and_then(|()| pipe.write_all(b"\n"))
                                        .and_then(|()| pipe.flush())
                                        .is_ok()
                                })
                                .unwrap_or(false);
                            if !written {
                                stop(&mut child);
                                return Err(StartError::NoAnswer {
                                    said: said.lock().unwrap().clone(),
                                });
                            }
                        }
                        stage = Stage::Hello;
                        deadline = Instant::now() + Duration::from_secs(HELLO_SECONDS);
                    }
                }
                Ok(StartEvent::Refuse) => {
                    if matches!(stage, Stage::Hello) && spawn.secret.is_some() {
                        // Close its input and end it; the next line would be
                        // taken for another password.
                        drop(stdin.take());
                        stop(&mut child);
                        return Err(StartError::Refused {
                            said: said.lock().unwrap().clone(),
                            code: None,
                        });
                    }
                }
                Ok(StartEvent::Eof) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let code = child.try_wait().ok().flatten().and_then(|s| s.code());
                    stop(&mut child);
                    return Err(StartError::Refused {
                        said: said.lock().unwrap().clone(),
                        code,
                    });
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    stop(&mut child);
                    return Err(StartError::NoAnswer {
                        said: said.lock().unwrap().clone(),
                    });
                }
            }
        }
    }

    pub fn hello(&self) -> &Hello {
        &self.hello
    }

    pub fn alive(&self) -> bool {
        !self.router.closed.load(Ordering::SeqCst)
    }

    /// Ask the helper one question and wait for its answer.
    pub fn ask(&self, op: &str, args: Value) -> Result<Value, Failure> {
        let id = ASK_ID.fetch_add(1, Ordering::SeqCst);
        let (sender, answer) = mpsc::channel();
        self.router.pending.lock().unwrap().insert(id, sender);
        let ask = Ask {
            id,
            op: op.to_string(),
            args,
        };
        let line = match serde_json::to_string(&ask) {
            Ok(line) => line,
            Err(_) => return Err(bad_request("The question cannot be sent.")),
        };
        let written = {
            let mut stdin = self.stdin.lock().unwrap();
            match stdin.as_mut() {
                Some(pipe) => pipe
                    .write_all(line.as_bytes())
                    .and_then(|()| pipe.write_all(b"\n"))
                    .and_then(|()| pipe.flush())
                    .is_ok(),
                None => false,
            }
        };
        if !written {
            self.router.pending.lock().unwrap().remove(&id);
            return Err(gone("That session has ended. Sign in again."));
        }
        match answer.recv_timeout(Duration::from_secs(ASK_SECONDS)) {
            Ok(Answer::Ok { ok, .. }) => Ok(ok),
            Ok(Answer::Error { error, .. }) => Err(error),
            Err(_) => {
                self.router.pending.lock().unwrap().remove(&id);
                Err(gone("That session has ended. Sign in again."))
            }
        }
    }

    /// Start hearing about a run. More than one stream may follow the same run;
    /// each keeps its own receiver and its own token.
    pub fn watch(&self, id: &str) -> Watcher {
        let token = WATCH_TOKEN.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = mpsc::channel();
        self.router
            .watches
            .lock()
            .unwrap()
            .entry(id.to_string())
            .or_default()
            .push((token, sender));
        Watcher {
            id: id.to_string(),
            token,
            receiver,
        }
    }

    /// Stop hearing about a run, without taking the pushes another stream gets.
    pub fn unwatch(&self, watcher: &Watcher) {
        let mut watches = self.router.watches.lock().unwrap();
        if let Some(list) = watches.get_mut(&watcher.id) {
            list.retain(|(token, _)| *token != watcher.token);
            if list.is_empty() {
                watches.remove(&watcher.id);
            }
        }
    }

    /// Start hearing about a terminal, and anything it said before now.
    pub fn watch_term(&self, term: u64) -> (mpsc::Receiver<Pushed>, Vec<Pushed>) {
        let (sender, receiver) = mpsc::channel();
        self.router.terms.lock().unwrap().insert(term, sender);
        let early = self.router.orphans.lock().unwrap().remove(&term);
        (receiver, early.unwrap_or_default())
    }

    pub fn unwatch_term(&self, term: u64) {
        self.router.terms.lock().unwrap().remove(&term);
        self.router.orphans.lock().unwrap().remove(&term);
    }

    /// End the helper: its standard input ends, and it ends.
    pub fn close(&self) {
        drop(self.stdin.lock().unwrap().take());
        if let Ok(mut child) = self.child.lock() {
            for _ in 0..200 {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    _ => thread::sleep(Duration::from_millis(10)),
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

enum Stage {
    Prompt,
    Hello,
}

fn stop(child: &mut StdChild) {
    let _ = child.kill();
    let _ = child.wait();
}

static ASK_ID: AtomicU64 = AtomicU64::new(1);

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
struct Term {
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    closed: Arc<AtomicBool>,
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
    watches: Mutex<HashMap<String, Watch>>,
    next_term: AtomicU64,
}

impl Ctx {
    fn shutdown(&self) {
        if let Some(link) = self.admin.lock().unwrap().take() {
            link.close();
        }
        let terms: Vec<Term> = self.terms.lock().unwrap().drain().map(|(_, t)| t).collect();
        for term in terms {
            term.closed.store(true, Ordering::SeqCst);
            let _ = term.child.lock().unwrap().kill();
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
    let run_user = std::env::var("RECWEB_SESSION_USER")
        .ok()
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
        "admin.off" => admin_off(ctx),
        "runs.list" => runs_list(ctx),
        "run.follow" => run_follow(ctx, &ask.args),
        "run.unfollow" => run_unfollow(ctx, &ask.args),
        "run.stop" => run_stop(ctx, &ask.args),
        "term.open" => term_open(ctx, &ask.args),
        "term.write" => term_write(ctx, &ask.args),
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
    let previous = ctx.admin.lock().unwrap().replace(Arc::new(link));
    if let Some(previous) = previous {
        previous.close();
    }
    Ok(json!({}))
}

fn admin_off(ctx: &Arc<Ctx>) -> Result<Value, Failure> {
    let previous = ctx.admin.lock().unwrap().take();
    if let Some(previous) = previous {
        previous.close();
    }
    Ok(json!({}))
}

// ---------------------------------------------------- operations

/// Run an operation where it belongs. The table of PLAN.md 3.2 says who runs it.
fn op_exec(ctx: &Arc<Ctx>, name: &str, args: Value) -> Result<Value, Failure> {
    let op = ops::find(name).ok_or_else(|| {
        bad_request(format!("There is no operation called {name}."))
    })?;
    // Root's helper runs everything it is asked: the person's helper is the one
    // that decides what needs root.
    if ctx.root {
        return execute(ctx, name, args);
    }
    let everyone = args.get("place").and_then(Value::as_str) == Some("everyone");
    match op.who {
        Who::Person => execute(ctx, name, args),
        Who::Root => forward(ctx, name, args),
        Who::Best => match ctx.admin.lock().unwrap().clone() {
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
        Who::MeOrBest => match ctx.admin.lock().unwrap().clone() {
            Some(admin) if everyone => admin.ask(name, args),
            _ => execute(ctx, name, args),
        },
    }
}

fn forward(ctx: &Arc<Ctx>, name: &str, args: Value) -> Result<Value, Failure> {
    match ctx.admin.lock().unwrap().clone() {
        Some(admin) => admin.ask(name, args),
        None => Err(needs_admin()),
    }
}

/// Run an operation in this helper: a read, or a change that gets its own
/// process. The command line and the reading of the answer are `src/ops.rs`'s.
fn execute(ctx: &Arc<Ctx>, name: &str, args: Value) -> Result<Value, Failure> {
    match ops::prepare(name, args, ctx.dev)? {
        ops::Prepared::Run(task) => {
            let id = start_run(ctx, &task)?;
            Ok(json!({ "run": id }))
        }
        ops::Prepared::Read(read) => {
            let stdout = run_read(&read)?;
            read.read(&stdout)
        }
    }
}

/// Run one read and give its standard output to `ops`, which reads the answer.
fn run_read(read: &ops::Read) -> Result<Vec<u8>, Failure> {
    if read.command.is_empty() {
        return Err(bad_request("That operation names no command."));
    }
    let command = shown(&read.command);
    let mut child = Command::new(&read.command[0])
        .args(&read.command[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            let mut failure = failure(FailureKind::Failed, format!("`{command}` could not start: {error}"));
            failure.command = Some(command.clone());
            failure
        })?;
    let mut stdout = child.stdout.take().expect("stdout was piped");
    let mut stderr = child.stderr.take().expect("stderr was piped");
    let out = thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut limited = Read::take(&mut stdout, 16 * 1024 * 1024);
        let _ = limited.read_to_end(&mut buffer);
        buffer
    });
    let err = thread::spawn(move || {
        let mut buffer = Vec::new();
        let mut limited = Read::take(&mut stderr, 64 * 1024);
        let _ = limited.read_to_end(&mut buffer);
        buffer
    });

    let deadline = Instant::now() + Duration::from_secs(read.seconds.max(1));
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    timed_out = true;
                    break None;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let stdout = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    let Some(status) = status else {
        let text = if timed_out {
            format!(
                "`{command}` gave no answer in {} seconds. It may be waiting for another Recipe run \
                 to finish, or for a slow disk or network. Try again, or run the same command in a \
                 terminal to see where it waits.",
                read.seconds
            )
        } else {
            format!("`{command}` could not be waited for.")
        };
        return Err(Failure {
            kind: FailureKind::Failed,
            text,
            command: Some(command),
            code: None,
        });
    };
    if !status.success() {
        let words = String::from_utf8_lossy(&stderr);
        let said = words
            .lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("")
            .to_string();
        return Err(Failure {
            kind: FailureKind::Failed,
            text: if said.is_empty() {
                format!("`{command}` failed.")
            } else {
                said
            },
            command: Some(command),
            code: status.code(),
        });
    }
    Ok(stdout)
}

/// Start a change that outlives this helper, and learn its number.
fn start_run(ctx: &Arc<Ctx>, task: &RunTask) -> Result<String, Failure> {
    let exe = std::env::current_exe()
        .map_err(|error| failure(FailureKind::Failed, format!("Could not find this program: {error}")))?;
    let mut command = Command::new(exe);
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
    let mut child = command
        .spawn()
        .map_err(|error| failure(FailureKind::Failed, format!("The change could not start: {error}")))?;
    let line = serde_json::to_string(task).map_err(|_| bad_request("The change cannot be sent."))?;
    {
        let mut stdin = child.stdin.take().expect("stdin was piped");
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
            .map_err(|error| failure(FailureKind::Failed, format!("The change could not start: {error}")))?;
    }
    let mut stdout = child.stdout.take().expect("stdout was piped");
    let mut answer = String::new();
    stdout
        .read_to_string(&mut answer)
        .map_err(|error| failure(FailureKind::Failed, format!("The change could not start: {error}")))?;
    let _ = child.wait();
    let first = answer.lines().next().unwrap_or("");
    serde_json::from_str::<NewRun>(first)
        .map(|new| new.run)
        .map_err(|_| failure(FailureKind::Failed, "The change did not say what it is called."))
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
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn read_record(dir: &Path) -> Option<RunRecord> {
    let text = fs::read(dir.join("run.json")).ok()?;
    serde_json::from_slice(&text).ok()
}

fn read_end(dir: &Path) -> Option<RunEnd> {
    let text = fs::read(dir.join("end.json")).ok()?;
    serde_json::from_slice(&text).ok()
}

/// Whether a run still holds its `run.json` lock. A run cut off by a power
/// failure leaves the file and no lock, and must not be guessed at.
fn locked(dir: &Path) -> bool {
    let Ok(file) = File::open(dir.join("run.json")) else {
        return false;
    };
    let free = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    if free {
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
    }
    !free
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
            if !path.is_dir() {
                continue;
            }
            let Some(record) = read_record(&path) else {
                continue;
            };
            let end = read_end(&path);
            let listed = crate::wire::ListedRun {
                record,
                end,
            };
            let mut value = serde_json::to_value(&listed)
                .map_err(|_| failure(FailureKind::Failed, "The runs could not be read."))?;
            // `running` is recweb's own: a held lock means the run is going; no
            // end and no lock means a power cut left it behind, not that it
            // ended (PLAN.md 3.3).
            if let Some(object) = value.as_object_mut() {
                object.insert("running".to_string(), json!(locked(&path)));
            }
            runs.push(value);
        }
    }
    runs.sort_by(|a, b| {
        let started = |value: &Value| {
            value
                .get("started")
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        started(b).cmp(&started(a))
    });
    Ok(Value::Array(runs))
}

/// A run the helper is following. One thread reads it; every stream that
/// follows it counts, and the last to leave cancels it.
struct Watch {
    cancel: Arc<AtomicBool>,
    followers: usize,
    done: Arc<AtomicBool>,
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

/// Lines of a run that has ended, and its end, for a stream that started
/// following after the thread that reads it had finished.
fn replay(ctx: &Arc<Ctx>, dir: &Path, id: &str, from: u64) {
    let mut batch = Vec::new();
    if let Ok(mut file) = File::open(dir.join("output.jsonl")) {
        let mut reader = BufReader::new(&mut file);
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            match reader.read_until(b'\n', &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if !buffer.ends_with(b"\n") {
                        break;
                    }
                    let text = String::from_utf8_lossy(&buffer);
                    if let Ok(line) = serde_json::from_str::<OutputLine>(text.trim_end()) {
                        if line_number(&line) >= from {
                            batch.push(line);
                            if batch.len() >= OUTPUT_LINES_PER_PUSH {
                                ctx.out.push(&Pushed::Lines {
                                    watch: id.to_string(),
                                    lines: std::mem::take(&mut batch),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    if !batch.is_empty() {
        ctx.out.push(&Pushed::Lines {
            watch: id.to_string(),
            lines: batch,
        });
    }
    let end = read_end(dir).unwrap_or_else(|| cutoff_end(dir));
    ctx.out.push(&Pushed::WatchEnd {
        watch: id.to_string(),
        end,
    });
}

fn run_follow(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let id = check_run_id(args)?;
    let from = args.get("from").and_then(Value::as_u64).unwrap_or(0);
    let (dir, _) = locate(&id, ctx.root, ctx.dev)
        .ok_or_else(|| gone("That run is not here. It may have been removed."))?;

    let mut watches = ctx.watches.lock().unwrap();
    if let Some(watch) = watches.get_mut(&id) {
        // Another stream already reads it: that thread's pushes reach every
        // stream following the run. A run that has ended is replayed, since
        // nothing will push its lines again.
        watch.followers += 1;
        let done = watch.done.load(Ordering::SeqCst);
        drop(watches);
        if done {
            replay(ctx, &dir, &id, from);
        }
        return Ok(json!({}));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    watches.insert(
        id.clone(),
        Watch {
            cancel: cancel.clone(),
            followers: 1,
            done: done.clone(),
        },
    );
    drop(watches);

    let out = ctx.out.clone();
    let id2 = id.clone();
    thread::spawn(move || {
        let output = dir.join("output.jsonl");
        let mut offset = 0u64;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return;
            }
            let mut batch = Vec::new();
            if let Ok(mut file) = File::open(&output) {
                if file.seek(SeekFrom::Start(offset)).is_ok() {
                    let mut reader = BufReader::new(file);
                    let mut buffer = Vec::new();
                    loop {
                        buffer.clear();
                        match reader.read_until(b'\n', &mut buffer) {
                            Ok(0) => break,
                            Ok(n) => {
                                if !buffer.ends_with(b"\n") {
                                    // Half a line: the run is writing it.
                                    break;
                                }
                                offset += n as u64;
                                let text = String::from_utf8_lossy(&buffer);
                                if let Ok(line) = serde_json::from_str::<OutputLine>(text.trim_end()) {
                                    if line_number(&line) >= from {
                                        batch.push(line);
                                        if batch.len() >= OUTPUT_LINES_PER_PUSH {
                                            out.push(&Pushed::Lines {
                                                watch: id2.clone(),
                                                lines: std::mem::take(&mut batch),
                                            });
                                        }
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
            if !batch.is_empty() {
                out.push(&Pushed::Lines {
                    watch: id2.clone(),
                    lines: batch,
                });
            }
            if let Some(end) = read_end(&dir) {
                done.store(true, Ordering::SeqCst);
                out.push(&Pushed::WatchEnd {
                    watch: id2.clone(),
                    end,
                });
                return;
            }
            if !locked(&dir) {
                done.store(true, Ordering::SeqCst);
                out.push(&Pushed::WatchEnd {
                    watch: id2.clone(),
                    end: cutoff_end(&dir),
                });
                return;
            }
            thread::sleep(Duration::from_millis(150));
        }
    });
    Ok(json!({}))
}

fn run_unfollow(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let id = check_run_id(args)?;
    let mut watches = ctx.watches.lock().unwrap();
    let mut last = false;
    if let Some(watch) = watches.get_mut(&id) {
        if watch.followers > 1 {
            watch.followers -= 1;
        } else {
            last = true;
        }
    }
    if last {
        if let Some(watch) = watches.remove(&id) {
            watch.cancel.store(true, Ordering::SeqCst);
        }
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
    if root_run && !ctx.root && !ctx.dev {
        return forward(ctx, "run.stop", args.clone());
    }
    use std::os::unix::net::UnixStream;
    let socket = dir.join("control");
    let mut stream = UnixStream::connect(&socket)
        .map_err(|_| gone("That run has already ended."))?;
    let _ = stream.write_all(b"stop");
    Ok(json!({}))
}

// ---------------------------------------------------------- terminals

fn term_open(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let cols = args
        .get("cols")
        .and_then(Value::as_u64)
        .unwrap_or(80)
        .clamp(20, 500) as u16;
    let rows = args
        .get("rows")
        .and_then(Value::as_u64)
        .unwrap_or(24)
        .clamp(5, 300) as u16;
    let info = user_info(ctx.uid)
        .ok_or_else(|| failure(FailureKind::Failed, "This account is not in the system's own tables."))?;
    let shell = if info.shell.as_os_str().is_empty() || !info.shell.exists() {
        PathBuf::from("/bin/sh")
    } else {
        info.shell.clone()
    };
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| failure(FailureKind::Failed, format!("The terminal could not open: {error}")))?;
    let mut builder = CommandBuilder::new(&shell);
    builder.arg("-l");
    builder.cwd(&info.home);
    builder.env("TERM", "xterm-256color");
    builder.env_remove("LC_ALL");
    let child = pair
        .slave
        .spawn_command(builder)
        .map_err(|error| failure(FailureKind::Failed, format!("The shell could not start: {error}")))?;
    drop(pair.slave);

    let id = ctx.next_term.fetch_add(1, Ordering::SeqCst);
    let master = pair.master;
    let leader = master.process_group_leader().unwrap_or(0);
    let fd = master.as_raw_fd().unwrap_or(-1);
    let reader = master
        .try_clone_reader()
        .map_err(|error| failure(FailureKind::Failed, format!("The terminal could not be read: {error}")))?;
    let writer = master
        .take_writer()
        .map_err(|error| failure(FailureKind::Failed, format!("The terminal could not be written: {error}")))?;
    let master = Arc::new(Mutex::new(master));
    let writer = Arc::new(Mutex::new(writer));
    let child = Arc::new(Mutex::new(child));
    let closed = Arc::new(AtomicBool::new(false));
    ctx.terms.lock().unwrap().insert(
        id,
        Term {
            master: master.clone(),
            writer,
            child: child.clone(),
            closed: closed.clone(),
        },
    );

    let out = ctx.out.clone();
    let read_closed = closed.clone();
    let read_child = child.clone();
    thread::spawn(move || {
        let mut reader = reader;
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(n) => out.push(&Pushed::TermData {
                    term: id,
                    data: base64::engine::general_purpose::STANDARD.encode(&buffer[..n]),
                }),
            }
        }
        let code = read_child
            .lock()
            .unwrap()
            .wait()
            .map(|status| status.exit_code() as i32)
            .unwrap_or(-1);
        if !read_closed.load(Ordering::SeqCst) {
            out.push(&Pushed::TermEnd { term: id, end: code });
        }
    });

    if fd >= 0 && leader > 0 {
        let busy_out = ctx.out.clone();
        let busy_closed = closed.clone();
        thread::spawn(move || {
            let mut was = false;
            loop {
                if busy_closed.load(Ordering::SeqCst) {
                    return;
                }
                let foreground = unsafe { libc::tcgetpgrp(fd) };
                let busy = foreground > 0 && foreground != leader;
                if busy != was {
                    was = busy;
                    busy_out.push(&Pushed::TermBusy { term: id, busy });
                }
                thread::sleep(Duration::from_millis(400));
            }
        });
    }

    Ok(json!({ "term": id }))
}

fn term_of(ctx: &Arc<Ctx>, args: &Value) -> Result<(u64, Term), Failure> {
    let term = args
        .get("term")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad_request("No terminal was named."))?;
    let terms = ctx.terms.lock().unwrap();
    let found = terms
        .get(&term)
        .map(|held| Term {
            master: held.master.clone(),
            writer: held.writer.clone(),
            child: held.child.clone(),
            closed: held.closed.clone(),
        })
        .ok_or_else(|| gone("That terminal has ended."))?;
    Ok((term, found))
}

fn term_write(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let (_, term) = term_of(ctx, args)?;
    let data = args
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| bad_request("The terminal was sent nothing."))?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| bad_request("The terminal was sent unreadable bytes."))?;
    let mut writer = term.writer.lock().unwrap();
    writer
        .write_all(&bytes)
        .and_then(|()| writer.flush())
        .map_err(|_| gone("That terminal has ended."))?;
    Ok(json!({}))
}

fn term_size(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let (_, term) = term_of(ctx, args)?;
    let cols = args
        .get("cols")
        .and_then(Value::as_u64)
        .unwrap_or(80)
        .clamp(20, 500) as u16;
    let rows = args
        .get("rows")
        .and_then(Value::as_u64)
        .unwrap_or(24)
        .clamp(5, 300) as u16;
    term.master
        .lock()
        .unwrap()
        .resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|_| gone("That terminal has ended."))?;
    Ok(json!({}))
}

fn term_close(ctx: &Arc<Ctx>, args: &Value) -> Result<Value, Failure> {
    let term = args.get("term").and_then(Value::as_u64);
    if let Some(term) = term {
        if let Some(held) = ctx.terms.lock().unwrap().remove(&term) {
            held.closed.store(true, Ordering::SeqCst);
            let _ = held.child.lock().unwrap().kill();
        }
    }
    Ok(json!({}))
}

// ------------------------------------------------------ run folders, for `recweb run`

/// Open a file with the permissions of the folder that holds it.
pub fn create_file(path: &Path, mode: u32) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(path)
}

