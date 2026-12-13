//! One change: its task on standard input, its folder, and its detaching.
//! Everything it writes outlives this process and the helper that started it
//! (PLAN.md 3.3).

use crate::session::{
    create_file, person_runs_dir, random_hex, root_runs_dir, unix_secs, user_info, euid,
};
use crate::wire::{EventSink, OutputLine, RunEnd, RunRecord, RunTask};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// How much of a run's output the folder keeps.
const OUTPUT_LIMIT: u64 = 16 * 1024 * 1024;
/// How much of a command's standard output is kept as its answer.
const ANSWER_LIMIT: usize = 4 * 1024 * 1024;

/// Read the task, make the folder and detach.
pub fn main() -> anyhow::Result<()> {
    let mut line = String::new();
    {
        let stdin = io::stdin();
        let mut stdin = stdin.lock().take(1024 * 1024);
        stdin.read_line(&mut line)?;
    }
    let task: RunTask = serde_json::from_str(line.trim())
        .map_err(|error| anyhow::anyhow!("the task is not one JSON line: {error}"))?;

    let root = std::env::var("RECWEB_RUN_ROOT").as_deref() == Ok("1") || euid() == 0;
    let user = std::env::var("RECWEB_RUN_USER")
        .ok()
        .filter(|name| !name.is_empty())
        .or_else(|| user_info(euid()).map(|info| info.name))
        .unwrap_or_else(|| euid().to_string());
    let dir = run_folder(&task, root, &user)?;

    // The lock lives as long as the run: a reader that can take it knows the
    // run was cut off rather than ended.
    let lock = File::open(dir.join("run.json"))?;
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        anyhow::bail!("another run is writing {}", dir.display());
    }

    // The control socket, before anything is announced: a Stop may come at once.
    let control = dir.join("control");
    let listener = std::os::unix::net::UnixListener::bind(&control)?;
    let _ = fs::set_permissions(&control, fs::Permissions::from_mode(0o600));
    listener.set_nonblocking(false)?;

    // Standard input of the command is the one thing Stop closes. Both ends
    // are close-on-exec so that no copy the command did not need keeps it open.
    let mut stop_write: Option<File> = None;
    let stop_read: Option<File> = if task.stoppable {
        let mut fds = [0i32; 2];
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error()).map_err(Into::into);
        }
        let write = unsafe { File::from_raw_fd(fds[1]) };
        let read = unsafe { File::from_raw_fd(fds[0]) };
        stop_write = Some(write);
        Some(read)
    } else {
        None
    };

    let child = unsafe { libc::fork() };
    if child < 0 {
        return Err(io::Error::last_os_error()).map_err(Into::into);
    }
    if child > 0 {
        // The answer, before anything else can go wrong with the run.
        println!("{}", serde_json::json!({ "run": task_id(&dir) }));
        io::stdout().flush()?;
        return Ok(());
    }

    // The child: its own session, and none of the helper's pipes.
    unsafe {
        libc::setsid();
        let null = libc::open(b"/dev/null\0".as_ptr().cast(), libc::O_RDWR);
        if null >= 0 {
            libc::dup2(null, 0);
            libc::dup2(null, 1);
            libc::dup2(null, 2);
            if null > 2 {
                libc::close(null);
            }
        }
    }
    let code = run(task, &dir, stop_read, stop_write, &listener);
    std::process::exit(code);
}

fn task_id(dir: &Path) -> String {
    dir.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn run_folder(task: &RunTask, root: bool, user: &str) -> anyhow::Result<PathBuf> {
    let base = if root {
        match std::env::var("RECWEB_RUNS") {
            Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => root_runs_dir(false),
        }
    } else {
        person_runs_dir()
    };
    fs::create_dir_all(&base)
        .map_err(|error| anyhow::anyhow!("could not make {}: {error}", base.display()))?;
    let id = format!("r-{}-{}", unix_secs(), random_hex(4)?);
    let dir = base.join(&id);
    fs::create_dir(&dir).map_err(|error| anyhow::anyhow!("could not make {}: {error}", dir.display()))?;
    let mode = if root { 0o755 } else { 0o700 };
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(mode));

    let record = RunRecord {
        id: id.clone(),
        op: task.op.clone(),
        args: task.args.clone(),
        title: task.title.clone(),
        command: crate::session::shown(&task.command),
        user: user.to_string(),
        started: unix_secs(),
        stoppable: task.stoppable,
    };
    let file_mode = if root { 0o644 } else { 0o600 };
    write_json(&dir.join("run.json"), &record, file_mode)?;
    create_file(&dir.join("output.jsonl"), file_mode)?;
    prune(&base, 50);
    Ok(dir)
}

/// Keep the newest `keep` runs in one folder. Only a folder whose `run.json`
/// can be read and whose lock is not held is removed: a run that is going, or
/// whose record is not readable, is left alone (PLAN.md 3.3).
fn prune(base: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(base) else {
        return;
    };
    let mut runs: Vec<(u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Ok(bytes) = fs::read(path.join("run.json")) else {
            continue;
        };
        let Ok(record) = serde_json::from_slice::<RunRecord>(&bytes) else {
            continue;
        };
        runs.push((record.started, path));
    }
    runs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in runs.into_iter().skip(keep) {
        if locked(&path) {
            continue;
        }
        let _ = fs::remove_dir_all(&path);
    }
}

/// Whether a run still holds its `run.json` lock.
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

fn write_json(path: &Path, value: &impl serde::Serialize, mode: u32) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(path)?;
    file.write_all(&bytes)?;
    Ok(())
}

fn run(
    task: RunTask,
    dir: &Path,
    stdin: Option<File>,
    stop_write: Option<File>,
    listener: &std::os::unix::net::UnixListener,
) -> i32 {
    let _lock = File::open(dir.join("run.json")).ok();
    let stop_write = Arc::new(Mutex::new(stop_write));
    let pid = Arc::new(AtomicI32::new(0));
    let root = std::env::var("RECWEB_RUN_ROOT").as_deref() == Ok("1") || euid() == 0;

    if task.command.is_empty() {
        write_end(
            dir,
            RunEnd {
                code: None,
                signal: None,
                ended: unix_secs(),
                answer: None,
            },
        );
        return 1;
    }

    let mut command = Command::new(&task.command[0]);
    command.args(&task.command[1..]);
    command.stdin(match stdin {
        Some(file) => Stdio::from(file),
        None => Stdio::null(),
    });
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(home) = user_info(euid()).map(|info| info.home) {
        if home.is_dir() {
            command.current_dir(home);
        }
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let sink = Arc::new(Mutex::new(Sink::new(dir.join("output.jsonl"))));
            sink.lock().unwrap().text(&format!(
                "`{}` could not start: {error}",
                crate::session::shown(&task.command)
            ));
            write_end(
                dir,
                RunEnd {
                    code: None,
                    signal: None,
                    ended: unix_secs(),
                    answer: None,
                },
            );
            return 1;
        }
    };
    pid.store(child.id() as i32, Ordering::SeqCst);

    // Stop: close the command's input, and for a person's own run, ask it to
    // end, which reaches a command that is not a change through sudo.
    {
        let stop_write = stop_write.clone();
        let pid = pid.clone();
        let listener = listener.try_clone();
        thread::spawn(move || {
            let Ok(listener) = listener else {
                return;
            };
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let mut said = [0u8; 32];
                let n = stream.read(&mut said).unwrap_or(0);
                if n > 0 && said[..n].starts_with(b"stop") {
                    drop(stop_write.lock().unwrap().take());
                    let child = pid.load(Ordering::SeqCst);
                    if !root && child > 0 {
                        unsafe { libc::kill(child, libc::SIGTERM) };
                    }
                }
            }
        });
    }

    let sink = Arc::new(Mutex::new(Sink::new(dir.join("output.jsonl"))));
    let answer = Arc::new(Mutex::new(Vec::new()));
    let events_on_stdout = task.events == EventSink::Stdout;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_sink = sink.clone();
    let out_answer = answer.clone();
    let out_events = events_on_stdout;
    let out = stdout.map(|stdout| {
        thread::spawn(move || {
            pump(stdout, out_sink, out_events, if out_events { None } else { Some(out_answer) });
        })
    });
    let err_sink = sink.clone();
    let err = stderr.map(|stderr| {
        thread::spawn(move || {
            pump(stderr, err_sink, !events_on_stdout, None);
        })
    });

    let status = child.wait();
    if let Some(thread) = out {
        let _ = thread.join();
    }
    if let Some(thread) = err {
        let _ = thread.join();
    }
    // Closing the last write end makes a command waiting on its input stop.
    drop(stop_write.lock().unwrap().take());

    let answer = {
        let bytes = answer.lock().unwrap();
        if events_on_stdout {
            None
        } else {
            let text = String::from_utf8_lossy(&bytes);
            serde_json::from_str::<Value>(text.trim()).ok()
        }
    };
    let (code, signal) = match status {
        Ok(status) => (status.code(), status.signal()),
        Err(_) => (None, None),
    };
    write_end(
        dir,
        RunEnd {
            code,
            signal,
            ended: unix_secs(),
            answer,
        },
    );
    code.unwrap_or_else(|| signal.map(|signal| 128 + signal).unwrap_or(1))
}

fn write_end(dir: &Path, end: RunEnd) {
    let path = dir.join("end.json");
    let temporary = dir.join("end.json.new");
    let Ok(bytes) = serde_json::to_vec(&end) else {
        return;
    };
    if fs::write(&temporary, bytes).is_ok() {
        let _ = fs::rename(&temporary, &path);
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
/// else as text. On the other stream, the bytes are the command's answer.
fn pump(
    mut stream: impl Read,
    sink: Arc<Mutex<Sink>>,
    events: bool,
    answer: Option<Arc<Mutex<Vec<u8>>>>,
) {
    let mut reader = BufReader::new(&mut stream);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        match reader.read_until(b'\n', &mut buffer) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if let Some(answer) = &answer {
            let mut answer = answer.lock().unwrap();
            if answer.len() < ANSWER_LIMIT {
                answer.extend_from_slice(&buffer);
            }
            continue;
        }
        let text = String::from_utf8_lossy(&buffer);
        let text = text.trim_end_matches(['\r', '\n']);
        let mut sink = sink.lock().unwrap();
        if events {
            match serde_json::from_str::<Value>(text) {
                Ok(event) if event.is_object() => {
                    let n = sink.n;
                    sink.write(OutputLine::Event {
                        n,
                        at: unix_secs(),
                        event,
                    });
                }
                _ => sink.text(text),
            }
        } else {
            sink.text(text);
        }
    }
}
