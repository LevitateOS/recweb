use anyhow::Result;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

#[derive(Clone, Debug, Serialize)]
pub struct JobSnapshot {
    pub id: u64,
    pub title: String,
    pub command: String,
    pub status: String, // "running" | "succeeded" | "failed"
    pub exit_code: Option<i32>,
    pub lines: Vec<String>,
}

struct JobState {
    id: u64,
    title: String,
    command: String,
    status: String,
    exit_code: Option<i32>,
    lines: Vec<String>,
}

pub struct JobHandle {
    state: Mutex<JobState>,
    notify: Condvar,
}

impl JobHandle {
    pub fn snapshot(&self) -> JobSnapshot {
        let g = self.state.lock().unwrap();
        JobSnapshot {
            id: g.id,
            title: g.title.clone(),
            command: g.command.clone(),
            status: g.status.clone(),
            exit_code: g.exit_code,
            lines: g.lines.clone(),
        }
    }

    /// Waits until either new lines arrive beyond `cursor` or the job finishes.
    pub fn wait_update(&self, cursor: usize) -> (Vec<String>, String, Option<i32>) {
        let mut g = self.state.lock().unwrap();
        while g.lines.len() == cursor && g.status == "running" {
            g = self.notify.wait(g).unwrap();
        }
        let delta = if cursor < g.lines.len() {
            g.lines[cursor..].to_vec()
        } else {
            Vec::new()
        };
        (delta, g.status.clone(), g.exit_code)
    }

    fn push_line(&self, line: String) {
        let mut g = self.state.lock().unwrap();
        g.lines.push(line);
        self.notify.notify_all();
    }

    fn finish(&self, exit_code: i32) {
        let mut g = self.state.lock().unwrap();
        g.exit_code = Some(exit_code);
        g.status = if exit_code == 0 {
            "succeeded".to_string()
        } else {
            "failed".to_string()
        };
        self.notify.notify_all();
    }
}

pub struct JobManager {
    next_id: AtomicU64,
    jobs: Mutex<HashMap<u64, Arc<JobHandle>>>,
}

impl JobManager {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            jobs: Mutex::new(HashMap::new()),
        }
    }

    pub fn get(&self, id: u64) -> Option<Arc<JobHandle>> {
        self.jobs.lock().ok()?.get(&id).cloned()
    }

    pub fn list(&self) -> Vec<JobSnapshot> {
        let mut out: Vec<JobSnapshot> = self
            .jobs
            .lock()
            .map(|m| m.values().map(|h| h.snapshot()).collect())
            .unwrap_or_default();
        out.sort_by(|a, b| b.id.cmp(&a.id));
        out
    }

    pub fn spawn(&self, title: String, program: String, args: Vec<String>) -> Result<u64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let command = std::iter::once(program.as_str())
            .chain(args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        let handle = Arc::new(JobHandle {
            state: Mutex::new(JobState {
                id,
                title,
                command: command.clone(),
                status: "running".to_string(),
                exit_code: None,
                lines: Vec::new(),
            }),
            notify: Condvar::new(),
        });
        self.jobs.lock().unwrap().insert(id, handle.clone());

        thread::spawn(move || {
            let spawned = Command::new(&program)
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            let mut child = match spawned {
                Ok(c) => c,
                Err(err) => {
                    handle.push_line(format!("failed to start {program}: {err}"));
                    handle.finish(127);
                    return;
                }
            };

            let stdout = child.stdout.take();
            let stderr = child.stderr.take();

            let h_out = handle.clone();
            let t_out = stdout.map(|out| {
                thread::spawn(move || {
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        h_out.push_line(line);
                    }
                })
            });

            let h_err = handle.clone();
            let t_err = stderr.map(|err| {
                thread::spawn(move || {
                    for line in BufReader::new(err).lines().map_while(Result::ok) {
                        h_err.push_line(line);
                    }
                })
            });

            if let Some(t) = t_out {
                let _ = t.join();
            }
            if let Some(t) = t_err {
                let _ = t.join();
            }

            let code = match child.wait() {
                Ok(status) => status.code().unwrap_or(1),
                Err(err) => {
                    handle.push_line(format!("failed waiting on {program}: {err}"));
                    1
                }
            };
            handle.finish(code);
        });

        Ok(id)
    }
}
