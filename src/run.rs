//! One change: its task on standard input, its folder, and its detaching.
//! Everything it writes outlives this process and the helper that started it
//! (PLAN.md 3.3).

use crate::session::{euid, person_runs_dir, random_hex, root_runs_dir, unix_secs, user_info};
use crate::wire::{EventSink, NewRun, OutputLine, RunEnd, RunRecord, RunTask};
use anyhow::{bail, Context};
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::os::unix::net::UnixListener;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// How much of a run's output the folder keeps.
const OUTPUT_LIMIT: u64 = 16 * 1024 * 1024;
/// How much of a command's standard output is kept as its answer.
const ANSWER_LIMIT: u64 = 4 * 1024 * 1024;
/// How many runs a folder keeps.
const KEPT: usize = 50;
/// The exit code of a command that could not be started, as a shell gives it.
const NOT_STARTED: i32 = 127;

/// Read the task, make the folder, say what the run is called and detach. What
/// stands in the way goes to the helper as `{"error":"…"}`.
pub fn main() -> anyhow::Result<()> {
    let root = std::env::var("RECWEB_RUN_ROOT").as_deref() == Ok("1") || euid() == 0;
    let begun = read_task().and_then(|task| {
        let dir = make_folder(root)?;
        let begun = begin(&task, root, &dir);
        if begun.is_err() {
            let _ = fs::remove_dir_all(&dir);
        }
        Ok((task, dir, begun?))
    });
    let (task, dir, begun) = match begun {
        Ok(begun) => begun,
        Err(error) => {
            println!("{}", json!({ "error": format!("{error:#}") }));
            std::process::exit(1);
        }
    };
    if begun.parent {
        println!("{}", json!(NewRun { run: name_of(&dir) }));
        return Ok(());
    }

    // The child: its own session, and none of the helper's pipes.
    unsafe {
        libc::setsid();
        let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
        if null >= 0 {
            libc::dup2(null, 0);
            libc::dup2(null, 1);
            libc::dup2(null, 2);
            if null > 2 {
                libc::close(null);
            }
        }
    }
    run(&task, root, &dir, begun);
    Ok(())
}

fn read_task() -> anyhow::Result<RunTask> {
    let mut line = String::new();
    io::stdin().lock().take(1024 * 1024).read_line(&mut line)?;
    let task: RunTask =
        serde_json::from_str(line.trim()).context("the task is not one JSON line")?;
    if task.command.is_empty() {
        bail!("the task names no command");
    }
    Ok(task)
}

/// What a run holds from before it is announced.
struct Begun {
    /// This is the process the helper waits for, not the one that runs.
    parent: bool,
    /// The lock lives as long as the run: a reader that can take it knows the
    /// run was cut off rather than ended.
    _lock: File,
    listener: UnixListener,
    /// The command's standard input and the end that Stop closes.
    input: Option<(File, File)>,
}

/// Everything that can go wrong before the command starts.
fn begin(task: &RunTask, root: bool, dir: &Path) -> anyhow::Result<Begun> {
    let mode = if root { 0o644 } else { 0o600 };
    create_file(&dir.join("output.jsonl"), mode).context("could not make the run's output")?;

    // The control socket, before anything is announced: a Stop may come at once.
    let before = unsafe { libc::umask(0o177) };
    let listener = at_control(dir, |control| UnixListener::bind(control));
    unsafe { libc::umask(before) };
    let listener = listener
        .with_context(|| format!("could not make the run's socket in {}", dir.display()))?;

    // Standard input of the command is the one thing Stop closes. Both ends
    // are close-on-exec so that no copy the command did not need keeps it open.
    let input = if task.stoppable {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error()).context("could not make a pipe");
        }
        Some(unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) })
    } else {
        None
    };

    // `run.json` gets its name once it is whole and locked, so that nobody
    // ever sees this run without its lock.
    let user = std::env::var("RECWEB_RUN_USER")
        .ok()
        .filter(|name| !name.is_empty())
        .or_else(|| user_info(euid()).map(|info| info.name))
        .unwrap_or_else(|| euid().to_string());
    let record = RunRecord {
        id: name_of(dir),
        op: task.op.clone(),
        args: task.args.clone(),
        title: task.title.clone(),
        command: crate::session::shown(&task.command),
        user,
        started: unix_secs(),
        stoppable: task.stoppable,
    };
    let unnamed = dir.join("run.json.new");
    let mut lock = create_file(&unnamed, mode).context("could not make run.json")?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error()).context("could not lock run.json");
    }
    lock.write_all(&serde_json::to_vec(&record)?)
        .and_then(|()| fs::rename(&unnamed, dir.join("run.json")))
        .context("could not write run.json")?;

    let child = unsafe { libc::fork() };
    if child < 0 {
        return Err(io::Error::last_os_error()).context("could not detach");
    }
    Ok(Begun {
        parent: child > 0,
        _lock: lock,
        listener,
        input,
    })
}

fn name_of(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A new folder among the runs, which keep their newest 50. Its mode, and that
/// of every file in it, does not depend on the umask.
fn make_folder(root: bool) -> anyhow::Result<PathBuf> {
    let base = if root {
        match std::env::var("RECWEB_RUNS") {
            Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => root_runs_dir(false),
        }
    } else {
        person_runs_dir()
    };
    let mode = if root { 0o755 } else { 0o700 };
    fs::create_dir_all(&base)
        .and_then(|()| fs::set_permissions(&base, Permissions::from_mode(mode)))
        .with_context(|| format!("could not make {}", base.display()))?;
    prune(&base);
    let dir = base.join(format!("r-{}-{}", unix_secs(), random_hex(4)?));
    fs::create_dir(&dir)
        .and_then(|()| fs::set_permissions(&dir, Permissions::from_mode(mode)))
        .with_context(|| format!("could not make {}", dir.display()))?;
    Ok(dir)
}

/// Make room for one more. Only a folder whose `run.json` can be read and whose
/// lock is not held is removed: a run that is going, or whose record is not
/// readable, is left alone (PLAN.md 3.3).
fn prune(base: &Path) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    let mut runs: Vec<(u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| Some((read_record(&entry.path())?.started, entry.path())))
        .collect();
    runs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in runs.into_iter().skip(KEPT - 1) {
        // `run.json` first: without it a half-removed run is no run any more.
        if !locked(&path) && fs::remove_file(path.join("run.json")).is_ok() {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

pub fn read_record(dir: &Path) -> Option<RunRecord> {
    serde_json::from_slice(&fs::read(dir.join("run.json")).ok()?).ok()
}

/// Whether a run is going, and its end when it has one. Neither means that it
/// was cut off. None when there is no such run, or no longer.
///
/// In this order. A run writes its last line, then its end, then lets go of its
/// lock: so behind a free lock an end that was written is found, and with an
/// end in hand every line can be read.
pub fn state(dir: &Path) -> Option<(bool, Option<RunEnd>)> {
    let locked = locked(dir);
    let end: Option<RunEnd> = fs::read(dir.join("end.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    if !locked && end.is_none() && !dir.join("run.json").exists() {
        return None;
    }
    Some((locked && end.is_none(), end))
}

/// Whether a run still holds its `run.json` lock. The test shares its lock, so
/// that two who test at once do not see each other.
fn locked(dir: &Path) -> bool {
    File::open(dir.join("run.json")).is_ok_and(|file| unsafe {
        libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) != 0
    })
}

/// Use a run's `control` socket by a path that is short whatever the folder is
/// called: a socket's address holds 107 bytes, and a home may be longer.
pub fn at_control<T>(dir: &Path, then: impl FnOnce(String) -> io::Result<T>) -> io::Result<T> {
    let dir = File::open(dir)?;
    then(format!("/proc/self/fd/{}/control", dir.as_raw_fd()))
}

/// A new file with exactly this mode.
fn create_file(path: &Path, mode: u32) -> io::Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)?;
    file.set_permissions(Permissions::from_mode(mode))?;
    Ok(file)
}

fn run(task: &RunTask, root: bool, dir: &Path, begun: Begun) {
    let (stdin, stop) = match begun.input {
        Some((read, write)) => (Stdio::from(read), Some(write)),
        None => (Stdio::null(), None),
    };
    let sink = Arc::new(Mutex::new(Sink::new(dir.join("output.jsonl"))));

    // In `/`: Recipe takes a file called like a program in the current folder
    // for the recipe, and a person's home may hold one.
    let mut child = match Command::new(&task.command[0])
        .args(&task.command[1..])
        .current_dir("/")
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            sink.lock().unwrap().text(&format!(
                "`{}` could not start: {error}",
                crate::session::shown(&task.command)
            ));
            write_end(dir, root, Some(NOT_STARTED), None, None);
            return;
        }
    };

    // Stop: close the command's input, and for a person's own run, ask it to
    // end, which reaches a command that is not a change through sudo.
    let pid = Arc::new(AtomicI32::new(child.id() as i32));
    {
        let pid = pid.clone();
        let mut stop = stop;
        let listener = begun.listener;
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let mut said = [0u8; 4];
                if stream.read_exact(&mut said).is_ok() && &said == b"stop" {
                    drop(stop.take());
                    let pid = pid.load(Ordering::SeqCst);
                    if !root && pid > 0 {
                        unsafe { libc::kill(pid, libc::SIGTERM) };
                    }
                }
            }
        });
    }

    let events_on_stdout = task.events == EventSink::Stdout;
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let out_sink = sink.clone();
    let out = thread::spawn(move || {
        if events_on_stdout {
            pump(stdout, &out_sink, true);
            None
        } else {
            read_answer(stdout, &out_sink)
        }
    });
    let err = thread::spawn(move || pump(stderr, &sink, !events_on_stdout));

    let status = child.wait();
    pid.store(0, Ordering::SeqCst);
    let answer = out.join().unwrap_or_default();
    let _ = err.join();
    let (code, signal) = match status {
        Ok(status) => (status.code(), status.signal()),
        Err(_) => (None, None),
    };
    write_end(dir, root, code, signal, answer);
}

fn write_end(dir: &Path, root: bool, code: Option<i32>, signal: Option<i32>, answer: Option<Value>) {
    let end = RunEnd {
        code,
        signal,
        ended: unix_secs(),
        answer,
    };
    let temporary = dir.join("end.json.new");
    let written = create_file(&temporary, if root { 0o644 } else { 0o600 })
        .and_then(|mut file| file.write_all(&serde_json::to_vec(&end)?));
    if written.is_ok() {
        let _ = fs::rename(&temporary, dir.join("end.json"));
    }
}

/// One line of a command's output, as `output.jsonl` keeps it.
struct Sink {
    file: File,
    n: u64,
    bytes: u64,
    capped: bool,
}

impl Sink {
    fn new(path: PathBuf) -> Self {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .append(true)
            .open(path)
            .unwrap_or_else(|_| File::create("/dev/null").expect("/dev/null"));
        Sink {
            file,
            n: 1,
            bytes: 0,
            capped: false,
        }
    }

    fn write(&mut self, line: OutputLine) {
        if self.capped {
            return;
        }
        let Ok(bytes) = serde_json::to_vec(&line) else {
            return;
        };
        self.bytes += bytes.len() as u64 + 1;
        if self.bytes > OUTPUT_LIMIT {
            self.capped = true;
            let cut = OutputLine::Text {
                n: self.n,
                at: unix_secs(),
                text: "Output stopped here: this run reached 16 MiB.".to_string(),
            };
            if let Ok(bytes) = serde_json::to_vec(&cut) {
                let _ = self.file.write_all(&bytes);
                let _ = self.file.write_all(b"\n");
                let _ = self.file.flush();
            }
            self.n += 1;
            return;
        }
        let _ = self.file.write_all(&bytes);
        let _ = self.file.write_all(b"\n");
        let _ = self.file.flush();
        self.n += 1;
    }

    fn text(&mut self, text: &str) {
        self.write(OutputLine::Text {
            n: self.n,
            at: unix_secs(),
            text: text.to_string(),
        });
    }
}

/// Read one stream, line by line: JSON events when they come there, anything
/// else as text.
fn pump(stream: impl Read, sink: &Mutex<Sink>, events: bool) {
    let mut reader = BufReader::new(stream);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&buffer);
        let text = text.trim_end_matches(['\r', '\n']);
        let mut sink = sink.lock().unwrap();
        match serde_json::from_str::<Value>(text) {
            Ok(event) if events && event.is_object() => {
                let n = sink.n;
                sink.write(OutputLine::Event {
                    n,
                    at: unix_secs(),
                    event,
                });
            }
            _ => sink.text(text),
        }
    }
}

/// The result the command printed. What is no JSON is output like any other.
/// All of it is read, whatever its length, so that the command is never left
/// waiting for its output to be taken.
fn read_answer(mut stdout: impl Read, sink: &Mutex<Sink>) -> Option<Value> {
    let mut bytes = Vec::new();
    let _ = (&mut stdout).take(ANSWER_LIMIT).read_to_end(&mut bytes);
    let _ = io::copy(&mut stdout, &mut io::sink());
    let answer = serde_json::from_slice(&bytes).ok();
    if answer.is_none() {
        for line in String::from_utf8_lossy(&bytes).lines() {
            sink.lock().unwrap().text(line);
        }
    }
    answer
}
