//! Persistent runs page (`/run/<ids>`) and live SSE HTML streaming (`/runs/<id>/events`).

use crate::html::{self, esc, url_encode, Html};
use crate::server::{http, Session, Transport};
use crate::ui::release;
use crate::ui::words;
use crate::wire::{Failure, FailureKind, OutputLine, Pushed, RunEnd};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

const CANONICAL: [&str; 4] = ["download", "build", "install", "cleanup"];
const MAX_LINES: usize = 5000;

fn is_write_run(op: &str) -> bool {
    matches!(op, "recab.copy" | "recab.update" | "release.apply")
}

#[derive(Default)]
struct ProgramPlan {
    name: String,
    steps: Vec<(String, String, String)>, // (key, label, state)
}

#[derive(Default)]
struct RunViewState {
    programs: Vec<ProgramPlan>,
    sequence: Vec<(usize, usize, String, String)>, // (n, of, text, state)
    done_bytes: u64,
    total_bytes: u64,
    notes: Vec<String>,
    lines: Vec<String>,
    hidden: Option<Value>,
    done: Option<Value>,
    failed: Option<Value>,
    failure_reason: String,
    failure_step: String,
    failure_recipe: String,
    log_path: String,
    event_stoppable: bool,
    stop_part: String,
    stop_seconds: u64,
    version: String,
}

impl RunViewState {
    fn new() -> Self {
        RunViewState {
            event_stoppable: true,
            ..Default::default()
        }
    }

    fn program_mut(&mut self, name: &str) -> &mut ProgramPlan {
        if let Some(pos) = self.programs.iter().position(|p| p.name == name) {
            return &mut self.programs[pos];
        }
        self.programs.push(ProgramPlan {
            name: name.to_string(),
            steps: CANONICAL
                .iter()
                .map(|s| (s.to_string(), words::step_words(s), "wait".to_string()))
                .collect(),
        });
        self.programs.last_mut().unwrap()
    }

    fn apply_line(&mut self, op: &str, line: &OutputLine) -> Option<String> {
        match line {
            OutputLine::Text { text, .. } => {
                let clean = html::strip_ansi(text);
                if clean.trim().is_empty() {
                    return None;
                }
                if let Ok(obj) = serde_json::from_str::<Value>(&clean) {
                    if obj.is_object() && (obj.get("event").is_some() || obj.get("message").is_some()) {
                        self.apply_event(op, &obj);
                        return None;
                    }
                }
                if let Some(rest) = clean.strip_prefix("Error:") {
                    if self.failure_reason.is_empty() {
                        self.failure_reason = rest.trim().to_string();
                    }
                }
                if let Some(idx) = clean.find("diagnostics: ") {
                    let rest = clean[idx + 13..].trim();
                    if rest.starts_with('/') {
                        self.log_path = rest.split_whitespace().next().unwrap_or(rest).to_string();
                    }
                }
                self.push_line(clean.clone());
                Some(clean)
            }
            OutputLine::Event { event, .. } => self.apply_event(op, event),
        }
    }

    fn push_line(&mut self, line: String) {
        if self.lines.len() >= MAX_LINES {
            self.lines.remove(0);
        }
        self.lines.push(line);
    }

    fn apply_event(&mut self, op: &str, event: &Value) -> Option<String> {
        if event.get("event").is_none() && event.get("message").is_some() {
            if let Some(m) = event.get("message").and_then(Value::as_str) {
                self.failure_reason = html::strip_ansi(m);
            }
            self.failed = Some(event.clone());
            return None;
        }
        let kind = event.get("event").and_then(Value::as_str).unwrap_or("");
        match kind {
            "plan" => {
                if let Some(steps) = event.get("steps").and_then(Value::as_array) {
                    if is_write_run(op) {
                        self.sequence.clear();
                        for (i, item) in steps.iter().enumerate() {
                            if let Some(arr) = item.as_array() {
                                let text = arr.get(1).and_then(Value::as_str).unwrap_or("").to_string();
                                self.sequence.push((i + 1, 0, text, "wait".to_string()));
                            }
                        }
                    } else if let Some(recipe) = event.get("recipe").and_then(Value::as_str) {
                        if !words::is_internal(recipe) {
                            let step_names: Vec<&str> = steps.iter().filter_map(Value::as_str).collect();
                            let prog = self.program_mut(recipe);
                            for s in &mut prog.steps {
                                if !step_names.contains(&s.0.as_str()) {
                                    s.2 = "skip".to_string();
                                }
                            }
                        }
                    }
                }
                if let Some(recipes) = event.get("recipes").and_then(Value::as_array) {
                    for r in recipes {
                        let name = r.get("name").and_then(Value::as_str).unwrap_or("");
                        if name.is_empty() || words::is_internal(name) {
                            continue;
                        }
                        let step_names: Vec<&str> = r
                            .get("steps")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .collect();
                        let prog = self.program_mut(name);
                        for s in &mut prog.steps {
                            if !step_names.contains(&s.0.as_str()) {
                                s.2 = "skip".to_string();
                            }
                        }
                    }
                }
            }
            "step" => {
                if let Some(n) = event.get("n").and_then(Value::as_u64) {
                    for s in &mut self.sequence {
                        if s.3 == "run" {
                            s.3 = "done".to_string();
                        }
                    }
                    let of = event.get("of").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let text = event.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                    self.sequence.push((n as usize, of, text, "run".to_string()));
                    self.done_bytes = 0;
                    self.total_bytes = 0;
                } else if is_write_run(op) {
                    if let Some(step_text) = event.get("step").and_then(Value::as_str) {
                        let status = match event.get("status").and_then(Value::as_str).unwrap_or("") {
                            "done" => "done",
                            "failed" => "fail",
                            _ => "run",
                        };
                        let mut hit = None;
                        for (idx, s) in self.sequence.iter_mut().enumerate() {
                            if s.2 == step_text || (idx + 1).to_string() == step_text {
                                s.3 = status.to_string();
                                hit = Some(s.0);
                            }
                        }
                        if let Some(hn) = hit {
                            for s in &mut self.sequence {
                                if s.0 < hn {
                                    s.3 = "done".to_string();
                                }
                            }
                        }
                    }
                } else if let Some(recipe) = event.get("recipe").and_then(Value::as_str) {
                    if words::is_internal(recipe) {
                        if event.get("status").and_then(Value::as_str) == Some("running") {
                            self.notes = vec!["Rebuilding the root's caches".to_string()];
                        }
                    } else {
                        let step_key = event.get("step").and_then(Value::as_str).unwrap_or("");
                        let st = match event.get("status").and_then(Value::as_str).unwrap_or("") {
                            "running" => "run",
                            "done" | "already" => "done",
                            "none" | "skipped" => "skip",
                            "failed" => "fail",
                            _ => "wait",
                        };
                        let prog = self.program_mut(recipe);
                        if let Some(slot) = prog.steps.iter_mut().find(|s| s.0 == step_key) {
                            slot.2 = st.to_string();
                        } else {
                            prog.steps.push((step_key.to_string(), words::step_words(step_key), st.to_string()));
                        }
                        if st == "fail" {
                            self.failure_recipe = recipe.to_string();
                            self.failure_step = step_key.to_string();
                            if self.failure_reason.is_empty() {
                                if let Some(m) = event.get("msg").and_then(Value::as_str) {
                                    self.failure_reason = html::strip_ansi(m);
                                }
                            }
                        } else if st == "run" {
                            if let Some(m) = event.get("msg").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                                self.notes = vec![html::strip_ansi(m)];
                            }
                        }
                    }
                }
            }
            "progress" => {
                self.done_bytes = event.get("done").and_then(Value::as_u64).unwrap_or(0);
                self.total_bytes = event.get("total").and_then(Value::as_u64).unwrap_or(0);
                if let Some(w) = event.get("what").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    self.notes = vec![w.to_string()];
                }
            }
            "fetch" => {
                self.done_bytes = event.get("bytes").and_then(Value::as_u64).unwrap_or(0);
                self.total_bytes = event.get("total").and_then(Value::as_u64).unwrap_or(0);
                let src = event.get("source").and_then(Value::as_str).unwrap_or("a file");
                self.notes = vec![format!("Fetching {src}")];
            }
            "note" => {
                if let Some(t) = event.get("text").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    if is_write_run(op) {
                        self.notes.push(t.to_string());
                    } else {
                        self.notes = vec![t.to_string()];
                    }
                }
            }
            "output" => {
                if let Some(l) = event.get("line").and_then(Value::as_str) {
                    let clean = html::strip_ansi(l);
                    self.push_line(clean.clone());
                    return Some(clean);
                }
            }
            "not_connected" => {
                let pkg = event.get("package").and_then(Value::as_str).unwrap_or("");
                let path = event.get("path").and_then(Value::as_str).unwrap_or("");
                let why = event.get("why").and_then(Value::as_str).unwrap_or("");
                let line = format!("{pkg} brings {path}, which has no effect here: {why}.");
                self.push_line(line.clone());
                return Some(line);
            }
            "hidden_settings" => self.hidden = Some(event.clone()),
            "done" => {
                self.done = Some(event.clone());
                if let Some(v) = event.get("version").and_then(Value::as_str) {
                    self.version = v.to_string();
                }
            }
            "failed" => {
                self.failed = Some(event.clone());
                if let Some(r) = event
                    .get("reason")
                    .or_else(|| event.get("error"))
                    .or_else(|| event.get("message"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    self.failure_reason = html::strip_ansi(r);
                }
            }
            "stoppable" => {
                self.event_stoppable = event.get("value").and_then(Value::as_bool) != Some(false);
                self.stop_part = event.get("part").and_then(Value::as_str).unwrap_or("").to_string();
                self.stop_seconds = event.get("seconds").and_then(Value::as_u64).unwrap_or(0);
            }
            _ => {}
        }
        None
    }

    fn finish_steps(&mut self, ok: bool) {
        for p in &mut self.programs {
            for s in &mut p.steps {
                if s.2 == "run" {
                    s.2 = if ok { "done" } else { "fail" }.to_string();
                }
            }
            let last = p.steps.iter().rposition(|s| s.2 != "wait");
            if let Some(last) = last {
                for s in &mut p.steps[..last] {
                    if s.2 == "wait" {
                        s.2 = "skip".to_string();
                    }
                }
            }
        }
        for s in &mut self.sequence {
            if s.3 == "run" {
                s.3 = if ok { "done" } else { "fail" }.to_string();
            }
        }
    }

    fn progress_fraction(&self) -> f64 {
        if self.total_bytes > 0 {
            return (self.done_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0);
        }
        let total = if !self.programs.is_empty() {
            self.programs.iter().map(|p| p.steps.len()).sum::<usize>()
        } else {
            self.sequence.len()
        };
        if total == 0 {
            return 0.0;
        }
        let done = if !self.programs.is_empty() {
            self.programs
                .iter()
                .flat_map(|p| p.steps.iter())
                .filter(|s| matches!(s.2.as_str(), "done" | "skip"))
                .count()
        } else {
            self.sequence
                .iter()
                .filter(|s| matches!(s.3.as_str(), "done" | "skip"))
                .count()
        };
        done as f64 / total as f64
    }

    fn step_locked(&self, op: &str) -> bool {
        op == "recab.update" && self.sequence.iter().any(|s| s.3 == "run" && s.0 >= 4)
    }

    fn render_steps_and_progress(&self, op: &str, ended: bool, ok: bool) -> String {
        let mut out = String::new();
        if !self.programs.is_empty() {
            out.push_str("<div class=\"plan\">");
            for prog in &self.programs {
                let running = prog.steps.iter().any(|s| s.2 == "run");
                if running {
                    out.push_str(&format!("<span><strong>{}</strong></span>", esc(&prog.name)));
                } else {
                    out.push_str(&format!("<span>{}</span>", esc(&prog.name)));
                }
                for (idx, (_, label, st)) in prog.steps.iter().enumerate() {
                    out.push_str(&format!(
                        "<span class=\"s\">{}<span>{}</span></span>",
                        html::step_mark(st, idx + 1).0,
                        esc(label)
                    ));
                }
            }
            out.push_str("</div>");
        }
        if !self.sequence.is_empty() {
            out.push_str("<ol class=\"seq\">");
            for (n, of, text, st) in &self.sequence {
                let lbl = if *of > 0 {
                    format!("Step {n} of {of}: {text}")
                } else {
                    text.clone()
                };
                out.push_str(&format!(
                    "<li>{}<span>{}</span></li>",
                    html::step_mark(st, *n).0,
                    esc(&lbl)
                ));
            }
            out.push_str("</ol>");
        }
        let show_bar = (!self.programs.is_empty() || !self.sequence.is_empty() || self.total_bytes > 0)
            && !(ended && !ok);
        if show_bar && !ended {
            out.push_str(&html::bar(self.progress_fraction(), false).0);
            if self.total_bytes > 0 {
                out.push_str(&format!(
                    "<p class=\"dim\">{} of {}</p>",
                    esc(&html::bytes(self.done_bytes)),
                    esc(&html::bytes(self.total_bytes))
                ));
            }
        }
        for n in &self.notes {
            out.push_str(&format!("<p class=\"dim\">{}</p>", esc(n)));
        }
        if let Some(entries) = self.hidden.as_ref().and_then(|h| h.get("entries")).and_then(Value::as_array) {
            if !entries.is_empty() {
                let rel = self.hidden.as_ref().and_then(|h| h.get("version")).and_then(Value::as_str).unwrap_or(&self.version);
                let head = if entries.len() == 1 {
                    format!("1 of your settings hides a file release {rel} ships:")
                } else {
                    format!("{} of your settings hide files release {rel} ships:", entries.len())
                };
                out.push_str(&format!("<p class=\"dim\">{}</p>", esc(&head)));
                for e in entries {
                    let kind = match e.get("kind").and_then(Value::as_str).unwrap_or("") {
                        "whiteout" => "you removed it",
                        "opaque" => "your folder hides the files in it",
                        _ => "your version hides the shipped one",
                    };
                    let p = e.get("path").and_then(Value::as_str).unwrap_or("");
                    out.push_str(&format!("<p class=\"dim\">{} ({kind})</p>", esc(p)));
                }
                out.push_str("<p class=\"dim\">You can use the original under Settings of both, on the page A and B.</p>");
            }
        }
        if out.is_empty() {
            String::new()
        } else {
            let _ = op;
            format!("<section class=\"panel\">{out}</section>")
        }
    }

    fn render_stop_box(&self, id: &str, op: &str, record_stoppable: bool) -> String {
        if !record_stoppable {
            return "<div class=\"side\"><button class=\"b\" type=\"button\" disabled>Stop</button><span class=\"dim\">This update cannot be stopped.</span></div>".to_string();
        }
        let locked = !self.event_stoppable || self.step_locked(op);
        let note = if !self.event_stoppable {
            if !self.stop_part.is_empty() {
                format!("{} cannot be stopped once begun. It takes up to {} s.", self.stop_part, self.stop_seconds)
            } else {
                "This part cannot be stopped once begun.".to_string()
            }
        } else if self.step_locked(op) {
            "This step cannot be stopped once begun.".to_string()
        } else if is_write_run(op) {
            "It stops after the current step.".to_string()
        } else {
            "Stopping keeps what is already fetched and built.".to_string()
        };
        let dis = if locked { " disabled" } else { "" };
        format!(
            "<div class=\"side\">\
               <button class=\"b\" type=\"button\"{dis} hx-post=\"/runs/{}/stop\" hx-swap=\"outerHTML\">Stop</button>\
               <span class=\"dim\">{}</span>\
             </div>",
            esc(id),
            esc(&note)
        )
    }

    fn agent_text(&self, id: &str, record: &Value, end: Option<&RunEnd>) -> String {
        let mut parts = Vec::new();
        let title = html::unqualified(
            record.get("title").and_then(Value::as_str).or_else(|| record.get("op").and_then(Value::as_str)).unwrap_or(id),
        );
        parts.push(format!("{title} ({id})"));
        if let Some(cmd) = record.get("command").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            parts.push(format!("$ {cmd}"));
        }
        if !self.lines.is_empty() {
            let start = self.lines.len().saturating_sub(2000);
            parts.push(self.lines[start..].join("\n"));
        }
        if !self.failure_reason.is_empty() {
            parts.push(self.failure_reason.clone());
        }
        if let Some(end) = end {
            if let Some(sig) = end.signal {
                parts.push(format!("It was ended by signal {sig}."));
            } else if let Some(code) = end.code {
                parts.push(format!("It ended with exit code {code}."));
            } else {
                parts.push("It has no end.".to_string());
            }
        }
        parts.join("\n\n")
    }
}

fn read_all_lines_once(session: &Session, id: &str) -> (Vec<OutputLine>, Option<RunEnd>) {
    let Ok(watcher) = session.link.follow(id, 0) else {
        return (Vec::new(), None);
    };
    let mut lines = Vec::new();
    let mut end = None;
    loop {
        match watcher.receiver.recv_timeout(Duration::from_secs(5)) {
            Ok(Pushed::Lines { lines: batch, .. }) => lines.extend(batch),
            Ok(Pushed::WatchEnd { end: e, .. }) => {
                end = Some(e);
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    session.link.unfollow(watcher);
    (lines, end)
}

fn read_names(session: &Session, op: &str, record: &Value, state: &RunViewState) -> (String, String, Option<Value>) {
    if op == "release.apply" {
        return ("the running system".to_string(), "the running system".to_string(), None);
    }
    let status = session.ask("recab.status", json!({})).ok().and_then(|v| release::read_recab_status(Some(&v)).ok());
    let about = session.ask("system.about", json!({})).ok();
    let booted_at = about
        .as_ref()
        .and_then(|a| a.get("uptime_secs"))
        .and_then(Value::as_u64)
        .filter(|&u| u > 0)
        .map(|u| crate::session::unix_secs().saturating_sub(u))
        .unwrap_or(0);
    let started = record.get("started").and_then(Value::as_u64).unwrap_or(0);
    if let Some(s) = &status {
        if started >= booted_at {
            let b = s.get("booted").and_then(Value::as_str).unwrap_or("A").to_string();
            let o = s.get("other").and_then(Value::as_str).unwrap_or("B").to_string();
            return (b, o, Some(s.clone()));
        }
    }
    if let Some(done) = &state.done {
        if let (Some(r), Some(prev)) = (done.get("root").and_then(Value::as_str), done.get("previous").and_then(Value::as_str)) {
            return (prev.to_string(), r.to_string(), None);
        }
    }
    ("the root that ran".to_string(), "the other root".to_string(), None)
}

fn write_run_verdict(
    session: &Session,
    record: &Value,
    state: &RunViewState,
    end: &RunEnd,
    booted: &str,
    other: &str,
    status: Option<&Value>,
) -> Html {
    let op = record.get("op").and_then(Value::as_str).unwrap_or("");
    let apply = op == "release.apply";
    let back_href = words::back_of(op);
    let back_btn = format!(
        "<a class=\"b\" href=\"{back_href}\" hx-get=\"{back_href}\" hx-target=\"#slot\" hx-push-url=\"true\">Back</a>"
    );
    let code = end.code;
    let sig = end.signal;
    let failed_class = state.failed.as_ref().and_then(|f| f.get("class")).and_then(Value::as_str).unwrap_or("");
    let failed_code = state.failed.as_ref().and_then(|f| f.get("code")).and_then(Value::as_i64);
    let outcome = if code.is_none() && sig.is_none() {
        "cut"
    } else if failed_class == "stopped" || failed_code == Some(23) || code == Some(23) {
        "stopped"
    } else if code != Some(0) {
        "failed"
    } else if op == "recab.copy" {
        "done"
    } else if state.done.is_none() {
        "failed"
    } else if state.done.as_ref().and_then(|d| d.get("up_to_date")).and_then(Value::as_bool) == Some(true) {
        "up-to-date"
    } else {
        "done"
    };

    let cut_text = "recweb stopped while this run was going, or the computer stopped. Nothing here says how the command ended.";
    let reason = if !state.failure_reason.is_empty() {
        state.failure_reason.clone()
    } else {
        state
            .lines
            .iter()
            .rev()
            .find_map(|l| l.strip_prefix("recab: ").map(str::to_string))
            .unwrap_or_else(|| format!("{} stopped without saying why.", if apply { "The command" } else { "recab" }))
    };

    if apply {
        let ver = &state.version;
        let running = "The running system was not changed, and the next start still uses it.";
        let (title, tone, lines, actions) = match outcome {
            "done" => {
                let restart = if state.done.as_ref().and_then(|d| d.get("restart_needed")).and_then(Value::as_bool) != Some(false) {
                    "<a class=\"b p\" href=\"/updater/restart-ask\" hx-get=\"/updater/restart-ask\" hx-target=\"#slot\">Restart now…</a>"
                } else {
                    ""
                };
                (format!("Release {ver} is installed"), "ready", vec!["Restart the computer to use it. The previous kernel stays as a second boot entry.".to_string()], restart.to_string())
            }
            "up-to-date" => (format!("Release {ver} is up to date"), "plain", vec![format!("This system already runs release {ver}. Nothing was changed.")], String::new()),
            "stopped" => ("The update was stopped".to_string(), "plain", vec!["The update stopped at the end of a step. Running it again carries on from where it stopped.".to_string()], String::new()),
            "cut" => ("This run was cut off".to_string(), "wrong", vec![cut_text.to_string(), "Run the update again to see where it got to: it carries on from where it stopped.".to_string()], String::new()),
            _ => {
                let untouched = code == Some(21) || failed_class == "permission";
                let l2 = if untouched {
                    format!("Nothing was written. {running}")
                } else {
                    format!("{running} Some files of this system may be new and some old. Run the update again to finish it: it carries on from where it stopped. The first screen offers it.")
                };
                ("The update stopped".to_string(), "wrong", vec![reason, l2], String::new())
            }
        };
        let mut body = lines.iter().map(|l| html::say(l, "").0).collect::<String>();
        body.push_str(&format!("<div class=\"row\">{actions}{back_btn}</div>"));
        return html::panel(Some(&title), tone, &Html(body));
    }

    let b_cap = html::cap(booted);
    let o_cap = html::cap(other);
    let untouched = format!("{b_cap}, which you are using, was not changed.");
    let noted = session.ui.lock().ok().and_then(|ui| ui.recab_copy_noted.clone()).unwrap_or_default();
    let half = status.is_some_and(|s| s.get("unfinished").and_then(Value::as_str).is_some_and(|u| !u.is_empty() && u != "recipe"));
    let finish_copy = html::form_button("/roots/copy", "Finish copying", true, false, &[], "#slot").0;

    let (title, tone, lines, actions) = if outcome == "done" && op == "recab.copy" {
        let kept = status.map(|s| release::changes_of(s, other).len()).unwrap_or(0);
        let mut ls = Vec::new();
        if kept > 0 { ls.push(format!("{o_cap} kept its own changes.")); }
        if noted.release { ls.push(format!("The release that was waiting in {other} was removed. “Check for updates” puts it in again.")); }
        ls.push(format!("The next change goes into {other}."));
        (format!("{b_cap} is copied to {other}"), "ready", ls, String::new())
    } else if outcome == "done" {
        let menu = state.done.as_ref().and_then(|d| d.get("next_boot")).and_then(Value::as_str) == Some("choose-in-menu");
        let l = if menu {
            let m = release::without_commands(state.done.as_ref().and_then(|d| d.get("menu")).and_then(Value::as_str).unwrap_or(""));
            if m.is_empty() { "It was not picked for the next start. Restart, and choose it in the boot menu.".to_string() } else { m }
        } else {
            format!("{o_cap} is used at the next start, once. {}", release::goes_back_by_itself(other, booted))
        };
        let restart = if state.done.as_ref().and_then(|d| d.get("restart_needed")).and_then(Value::as_bool) != Some(false) {
            "<a class=\"b p\" href=\"/roots/restart-ask\" hx-get=\"/roots/restart-ask\" hx-target=\"#slot\">Restart now…</a>"
        } else {
            ""
        };
        (format!("Release {} is in {other}", state.version), "ready", vec![l], restart.to_string())
    } else if outcome == "up-to-date" {
        let url = format!("/roots?ask=release&reinstall=1&version={}", url_encode(&state.version));
        (
            format!("Release {} is up to date", state.version),
            "plain",
            vec![format!("This computer already runs it. Nothing was changed, and {other} was not touched.")],
            format!("<a class=\"b\" href=\"{}\" hx-get=\"{}\" hx-target=\"#slot\" hx-push-url=\"true\">Reinstall {}…</a>", esc(&url), esc(&url), esc(&state.version)),
        )
    } else if outcome == "stopped" || outcome == "cut" {
        let mut ls = Vec::new();
        if outcome == "cut" { ls.push(cut_text.to_string()); }
        if half {
            ls.push(format!("{o_cap} was not finished. {untouched}"));
        } else {
            ls.push(format!("{untouched} Go back to see how {other} is."));
        }
        (
            if outcome == "cut" { "This run was cut off" } else { "It was stopped" }.to_string(),
            if outcome == "cut" { "wrong" } else { "plain" },
            ls,
            if half { finish_copy } else { String::new() },
        )
    } else if op == "recab.copy" && code == Some(22) {
        let take_key = format!("take_{}", booted.to_ascii_lowercase());
        let left: Vec<&(String, String)> = noted
            .programs
            .iter()
            .filter(|(_, name)| reason.lines().any(|l| l.starts_with(&format!("{name} was not carried over: "))))
            .collect();
        let left_names: Vec<String> = left.iter().map(|(_, n)| n.clone()).collect();
        let l1 = format!(
            "{} could not be put back into {other}, so {other} cannot be started yet. Its changes are saved.",
            if left_names.is_empty() { "A program".to_string() } else { html::list_words(&left_names) }
        );
        let l3 = format!(
            "{}“Finish copying” tries again. What recab said is under Output.",
            if left.is_empty() { "" } else { "Leaving it out finishes without it. " }
        );
        let mut acts = String::new();
        for (id, name) in left {
            acts.push_str(&html::form_button("/roots/copy", &format!("Leave out {name}"), false, false, &[(take_key.as_str(), id.as_str())], "#slot").0);
        }
        acts.push_str(&finish_copy);
        ("The copy stopped".to_string(), "wrong", vec![l1, untouched, l3], acts)
    } else {
        let named = if op == "recab.copy" { "The copy" } else { "The update" };
        let words = if code == Some(21) && reason.contains("--take") {
            "A and B changed the same thing differently, so nothing was written. Try again to choose which to keep.".to_string()
        } else {
            let clean = release::without_commands(&reason);
            let tail = if release::names_command(&reason) { " What recab said is under Output." } else { "" };
            format!("{}{tail}", if clean.is_empty() { "recab did not go on.".to_string() } else { html::cap(&clean) })
        };
        (format!("{named} stopped"), "wrong", vec![words, format!("{untouched} Go back and try again, or copy this for your agent.")], String::new())
    };

    let mut body = lines.iter().map(|l| html::say(l, "").0).collect::<String>();
    body.push_str(&format!("<div class=\"row\">{actions}{back_btn}</div>"));
    html::panel(Some(&title), tone, &Html(body))
}

fn recipe_run_verdict(id: &str, record: &Value, state: &RunViewState, end: &RunEnd) -> Html {
    let op = record.get("op").and_then(Value::as_str).unwrap_or("");
    let back_href = words::back_of(op);
    let back_btn = format!(
        "<a class=\"b\" href=\"{back_href}\" hx-get=\"{back_href}\" hx-target=\"#slot\" hx-push-url=\"true\">Back</a>"
    );
    let code = end.code;
    let sig = end.signal;
    if code.is_none() && sig.is_none() {
        return html::panel(
            Some("This run was cut off"),
            "plain",
            &Html("<p>It has no end, for example because the machine lost power. How it ended is not known.</p>".to_string()),
        );
    }

    let answer = end.answer.as_ref().filter(|v| v.is_object());
    let outcomes: Vec<&Value> = answer
        .and_then(|a| a.get("outcomes"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter(|v| v.is_object()).collect())
        .unwrap_or_default();
    let op_word = answer
        .and_then(|a| a.get("operation"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| op.strip_prefix("recipe.").unwrap_or("update"));
    let (done_w, not_w, count_w, all_w, current_w) = match op_word {
        "install" => ("installed", "did not install", "Installed", "Everything is installed", "already installed"),
        "remove" => ("removed", "did not remove", "Removed", "Everything is removed", "already removed"),
        _ => ("updated", "did not update", "Updated", "Everything that could be updated is updated", "already up to date"),
    };

    let outcome_lines = || -> String {
        let mut s = String::new();
        for o in outcomes.iter().filter(|o| o.get("ok").and_then(Value::as_bool) == Some(false) && o.get("stopped").and_then(Value::as_bool) != Some(true)) {
            let n = o.get("name").or_else(|| o.get("recipe")).and_then(Value::as_str).unwrap_or("");
            let err = o.get("error").and_then(Value::as_str).unwrap_or("");
            let line = if err.is_empty() { format!("{n} {not_w}.") } else { format!("{n} {not_w}: {}.", err.trim().trim_end_matches('.')) };
            s.push_str(&format!("<p>{}</p>", esc(&line)));
        }
        for o in outcomes.iter().filter(|o| o.get("ok").and_then(Value::as_bool) == Some(false) && o.get("stopped").and_then(Value::as_bool) == Some(true)) {
            let n = o.get("name").or_else(|| o.get("recipe")).and_then(Value::as_str).unwrap_or("");
            s.push_str(&format!("<p>{} was not reached: the run was stopped.</p>", esc(n)));
        }
        for o in outcomes.iter().filter(|o| o.get("ok").and_then(Value::as_bool) == Some(true) && o.get("not_in_release").and_then(Value::as_bool) == Some(true)) {
            let n = o.get("name").or_else(|| o.get("recipe")).and_then(Value::as_str).unwrap_or("");
            let r = o.get("reason").and_then(Value::as_str).unwrap_or("");
            let line = if r.is_empty() { format!("{n} was not changed.") } else { format!("{n} was not changed: {}.", r.trim().trim_end_matches('.')) };
            s.push_str(&format!("<p>{}</p>", esc(&line)));
        }
        for o in outcomes.iter().filter(|o| o.get("ok").and_then(Value::as_bool) == Some(true) && o.get("changed").and_then(Value::as_bool) != Some(false) && o.get("not_in_release").and_then(Value::as_bool) != Some(true)) {
            let n = o.get("name").or_else(|| o.get("recipe")).and_then(Value::as_str).unwrap_or("");
            let v = o.get("version").and_then(Value::as_str).unwrap_or("");
            let line = if v.is_empty() { format!("{n} was {done_w}.") } else { format!("{n} {v} was {done_w}.") };
            s.push_str(&format!("<p>{}</p>", esc(&line)));
        }
        let curr: Vec<String> = outcomes
            .iter()
            .filter(|o| o.get("ok").and_then(Value::as_bool) == Some(true) && o.get("changed").and_then(Value::as_bool) == Some(false) && o.get("not_in_release").and_then(Value::as_bool) != Some(true))
            .filter_map(|o| o.get("name").or_else(|| o.get("recipe")).and_then(Value::as_str).map(str::to_string))
            .collect();
        if !curr.is_empty() {
            s.push_str(&format!(
                "<p class=\"dim\">{} {} {current_w}.</p>",
                esc(&html::cap(&html::list_words(&curr))),
                if curr.len() == 1 { "was" } else { "were" }
            ));
        }
        s
    };

    let went_where = || -> String {
        let Some(a) = answer else { return String::new(); };
        if a.get("operation").and_then(Value::as_str) == Some("remove") {
            if let Some(other) = a.get("other_root").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                return format!("<p class=\"dim\">Removed from the other root ({}). It is gone from this system when root {} is started.</p>", esc(other), esc(other));
            }
        }
        if a.get("in_other_root").and_then(Value::as_bool) == Some(true) {
            if let Some(other) = a.get("other_root").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                let msg = if a.get("active_now").and_then(Value::as_bool) == Some(false) {
                    format!("Written into the other root ({other}). It becomes active when root {other} is started.")
                } else {
                    format!("Written into the other root ({other}), and active now.")
                };
                return format!("<p class=\"dim\">{}</p>", esc(&msg));
            }
        }
        String::new()
    };

    if code == Some(0) {
        let mut body = String::new();
        let mut title = "Done".to_string();
        if outcomes.len() > 1 {
            let ok_n = outcomes.iter().filter(|o| o.get("ok").and_then(Value::as_bool) == Some(true)).count();
            title = if ok_n == outcomes.len() {
                all_w.to_string()
            } else {
                format!("{count_w} {ok_n} of {} programs", outcomes.len())
            };
            body.push_str(&outcome_lines());
        } else if let Some(one) = outcomes.first() {
            if one.get("ok").and_then(Value::as_bool) == Some(true) && one.get("not_in_release").and_then(Value::as_bool) == Some(true) {
                title = "Nothing to change".to_string();
                body.push_str(&outcome_lines());
            } else {
                if one.get("ok").and_then(Value::as_bool) == Some(true) && one.get("changed").and_then(Value::as_bool) == Some(false) {
                    title = "Already up to date".to_string();
                }
                let n = one.get("name").or_else(|| one.get("recipe")).and_then(Value::as_str).unwrap_or("");
                let v = one.get("version").and_then(Value::as_str).unwrap_or("");
                if !v.is_empty() {
                    body.push_str(&format!("<p>{}</p>", esc(format!("{n} {v}").trim())));
                }
            }
        } else if let Some(v) = answer.and_then(|a| a.get("version")).and_then(Value::as_str).filter(|s| !s.is_empty()) {
            let n = answer.and_then(|a| a.get("name")).and_then(Value::as_str).unwrap_or("");
            body.push_str(&format!("<p>{}</p>", esc(format!("{n} {v}").trim())));
        }
        body.push_str(&went_where());
        if body.is_empty() {
            body.push_str("<p>The command finished.</p>");
        }
        body.push_str(&format!("<div class=\"row\">{back_btn}</div>"));
        return html::panel(Some(&title), "ready", &Html(body));
    }

    let failed_class = state.failed.as_ref().and_then(|f| f.get("class")).and_then(Value::as_str).unwrap_or("");
    let failed_cat = state.failed.as_ref().and_then(|f| f.get("category")).and_then(Value::as_str).unwrap_or("");
    let stopped = code == Some(143)
        || sig == Some(15)
        || failed_cat == "cancelled"
        || failed_class == "stopped"
        || answer.and_then(|a| a.get("stopped")).and_then(Value::as_bool) == Some(true);
    if stopped {
        return html::panel(
            Some("Stopped"),
            "plain",
            &Html(format!(
                "<p>What was already fetched and built is kept. A stopped run is not a failed run.</p>{}<div class=\"row\">{back_btn}</div>",
                outcome_lines()
            )),
        );
    }

    let title = html::unqualified(record.get("title").and_then(Value::as_str).unwrap_or("The change"));
    let issue = if !state.failure_step.is_empty() {
        format!("{title} stopped in the {} step.", words::step_words(&state.failure_step).to_lowercase())
    } else {
        format!("{title} did not finish.")
    };
    let mut rows: Vec<(&str, Html)> = Vec::new();
    let speaker = words::own_speaker(op);
    if !state.failure_reason.is_empty() {
        rows.push((speaker, Html::text(&state.failure_reason)));
    } else if let Some(sig) = sig {
        rows.push(("It ended", Html::text(&format!("It was ended by signal {sig}."))));
    } else if let Some(code) = code {
        rows.push(("It ended", Html::text(&format!("It ended with exit code {code}."))));
    }
    if !state.failure_recipe.is_empty() {
        rows.push(("The program", Html::text(&state.failure_recipe)));
    }
    if !state.failure_step.is_empty() {
        rows.push(("The step", Html::text(&words::step_words(&state.failure_step))));
    }
    if let Some(cmd) = record.get("command").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        rows.push(("The command", Html(format!("<span class=\"m\">{}</span>", esc(cmd)))));
    }
    if !state.log_path.is_empty() {
        rows.push(("The log", Html(format!("<span class=\"m\">{}</span>", esc(&state.log_path)))));
    }
    let copy = state.agent_text(id, record, Some(end));
    let mut acts = format!("<div class=\"row\">{back_btn}{}</div>", html::copy_for_agent(&copy).0);
    if outcomes.len() > 1 {
        acts = format!("{}{acts}", outcome_lines());
    }
    Html(format!(
        "<div class=\"stack\">{}{}{acts}</div>",
        html::panel(Some("It did not finish"), "wrong", &html::say(&issue, "")).0,
        html::panel(None, "plain", &html::facts(&rows)).0
    ))
}

fn render_output_block(id: &str, cmd: &str, lines: &[String], collapsed: bool, live: bool) -> String {
    let mut pre_inner = String::new();
    if !cmd.is_empty() && !live {
        pre_inner.push_str(&format!("<span class=\"ln dim\">$ {}</span>", esc(cmd)));
    }
    for line in lines {
        pre_inner.push_str(&format!("<span class=\"ln\">{}</span>", esc(line)));
    }
    let sse_attr = if live { " sse-swap=\"line\" hx-swap=\"beforeend\"" } else { "" };
    let pre = format!(
        "<pre id=\"out-{}\" class=\"code out\" tabindex=\"0\" aria-label=\"Output\"{sse_attr}>{pre_inner}</pre>",
        esc(id)
    );
    let copy_btn = format!(
        "<button class=\"b\" type=\"button\" data-copy-from=\"#out-{}\">Copy for agent</button>",
        esc(id)
    );
    if collapsed && !lines.is_empty() {
        format!(
            "<details class=\"out-details\"><summary class=\"b\">Show the output</summary><div class=\"stack\" style=\"margin-top:8px\"><div class=\"row\"><h2>Output</h2><span class=\"sp\"></span>{copy_btn}</div>{pre}</div></details>"
        )
    } else {
        format!(
            "<div style=\"display:flex;flex-direction:column;gap:8px;min-width:0\"><div class=\"row\"><h2>Output</h2><span class=\"sp\"></span>{copy_btn}</div>{pre}</div>"
        )
    }
}

fn render_finished_run(session: &Session, id: &str, record: &Value, lines: &[OutputLine], end: &RunEnd, several: bool) -> Html {
    let op = record.get("op").and_then(Value::as_str).unwrap_or("");
    let mut state = RunViewState::new();
    for l in lines {
        state.apply_line(op, l);
    }
    let ok = end.code == Some(0);
    state.finish_steps(ok);
    let cmd = record.get("command").and_then(Value::as_str).unwrap_or("");
    let title = html::unqualified(record.get("title").and_then(Value::as_str).or_else(|| record.get("op").and_then(Value::as_str)).unwrap_or(id));
    let h_tag = if several { "h2" } else { "h1" };
    let first = title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".to_string());

    let verdict = if is_write_run(op) {
        let (booted, other, status) = read_names(session, op, record, &state);
        write_run_verdict(session, record, &state, end, &booted, &other, status.as_ref())
    } else {
        recipe_run_verdict(id, record, &state, end)
    };
    let steps_html = state.render_steps_and_progress(op, true, ok);
    let collapsed = !is_write_run(op) && !ok;
    let out_html = render_output_block(id, cmd, &state.lines, collapsed, false);

    Html(format!(
        "<section id=\"run-wrap-{}\" class=\"runblock\">\
           <div class=\"row\" style=\"gap:16px\">\
             <span class=\"tile\" aria-hidden=\"true\">{}</span>\
             <div style=\"flex:1 1 300px;min-width:0\"><{h_tag}>{}</{h_tag}>{}</div>\
           </div>\
           {verdict}{steps_html}{out_html}\
         </section>",
        esc(id),
        esc(&first),
        esc(&title),
        if cmd.is_empty() { String::new() } else { format!("<p class=\"m dim\">{}</p>", esc(cmd)) },
        verdict = verdict.0
    ))
}

fn render_live_run(id: &str, record: &Value, several: bool, use_sse: bool) -> Html {
    let op = record.get("op").and_then(Value::as_str).unwrap_or("");
    let cmd = record.get("command").and_then(Value::as_str).unwrap_or("");
    let title = html::unqualified(record.get("title").and_then(Value::as_str).or_else(|| record.get("op").and_then(Value::as_str)).unwrap_or(id));
    let h_tag = if several { "h2" } else { "h1" };
    let first = title.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".to_string());
    let stoppable = record.get("stoppable").and_then(Value::as_bool) != Some(false);
    let state = RunViewState::new();
    let stop_box = state.render_stop_box(id, op, stoppable);
    let out_html = render_output_block(id, cmd, &[], false, use_sse);

    if use_sse {
        let ev_url = format!("/runs/{}/events?from=0", url_encode(id));
        Html(format!(
            "<section id=\"run-wrap-{}\" class=\"runblock\" hx-ext=\"sse\" sse-connect=\"{}\" sse-close=\"done\" sse-swap=\"done\" hx-swap=\"outerHTML\">\
               <div class=\"row\" style=\"gap:16px\">\
                 <span class=\"tile\" aria-hidden=\"true\">{}</span>\
                 <div style=\"flex:1 1 300px;min-width:0\"><{h_tag}>{}</{h_tag}>{}</div>\
                 <div id=\"stop-{}\" sse-swap=\"stop\" hx-swap=\"innerHTML\">{stop_box}</div>\
               </div>\
               <div id=\"steps-{}\" sse-swap=\"steps\" hx-swap=\"innerHTML\"></div>\
               {out_html}\
             </section>",
            esc(id), esc(&ev_url), esc(&first), esc(&title),
            if cmd.is_empty() { String::new() } else { format!("<p class=\"m dim\">{}</p>", esc(cmd)) },
            esc(id), esc(id)
        ))
    } else {
        // Beyond 4 concurrent runs, poll lightly so HTTP/1.1 connection limit is respected.
        let poll_url = format!("/runs/{}/block", url_encode(id));
        Html(format!(
            "<section id=\"run-wrap-{}\" class=\"runblock\" data-poll-visible hx-get=\"{}\" hx-trigger=\"every 3s\" hx-headers='{{\"X-Recweb-Auto\":\"1\"}}' hx-swap=\"outerHTML\">\
               <div class=\"row\" style=\"gap:16px\">\
                 <span class=\"tile\" aria-hidden=\"true\">{}</span>\
                 <div style=\"flex:1 1 300px;min-width:0\"><{h_tag}>{}</{h_tag}>{}</div>\
                 {stop_box}\
               </div>\
               {out_html}\
             </section>",
            esc(id), esc(&poll_url), esc(&first), esc(&title),
            if cmd.is_empty() { String::new() } else { format!("<p class=\"m dim\">{}</p>", esc(cmd)) }
        ))
    }
}

pub fn page(session: &Session, ids_raw: &str) -> Result<(Html, String, String, String), Failure> {
    let ids: Vec<String> = ids_raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.starts_with("r-") && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        return Err(Failure::new(FailureKind::BadRequest, "No run was named."));
    }
    let listed = session.ask("runs.list", json!({}))?;
    let records = listed.as_array().cloned().unwrap_or_default();
    let several = ids.len() > 1;
    let first_rec = records.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(ids[0].as_str()));
    let active_nav = first_rec
        .and_then(|r| r.get("op").and_then(Value::as_str))
        .map(words::back_of)
        .unwrap_or("/installed")
        .to_string();

    let mut out = String::from("<div class=\"stack\">");
    if several {
        let any_going = ids.iter().any(|id| {
            records.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(id.as_str()))
                .is_some_and(|r| r.get("end").is_none_or(Value::is_null) && r.get("running").and_then(Value::as_bool) != Some(false))
        });
        let stop_all = if any_going {
            format!(
                "<div class=\"side\"><button class=\"b\" type=\"button\" hx-post=\"/runs/{}/stop\" hx-swap=\"outerHTML\">Stop</button><span class=\"dim\">Stopping keeps what is already fetched and built.</span></div>",
                esc(&ids.join(","))
            )
        } else {
            String::new()
        };
        out.push_str(&format!(
            "<div class=\"row\" style=\"gap:16px;justify-content:space-between\"><div><h1>{} changes at once</h1><p class=\"dim\">They run side by side. Stop ends all of them that still go.</p></div>{stop_all}</div>",
            ids.len()
        ));
    }

    let mut live_sse_count = 0usize;
    for id in &ids {
        let Some(rec) = records.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(id.as_str())) else {
            out.push_str(&html::panel(
                Some("This run is not on the server any more"),
                "plain",
                &html::say("The server keeps the newest 50 runs. How this one ended is not known.", ""),
            ).0);
            continue;
        };
        let is_done = rec.get("end").is_some_and(Value::is_object)
            || rec.get("running").and_then(Value::as_bool) == Some(false);
        if is_done {
            let (lines, end) = read_all_lines_once(session, id);
            let end = end.unwrap_or(RunEnd { code: None, signal: None, ended: crate::session::unix_secs(), answer: None });
            out.push_str(&render_finished_run(session, id, rec, &lines, &end, several).0);
        } else {
            let use_sse = live_sse_count < 4;
            if use_sse { live_sse_count += 1; }
            out.push_str(&render_live_run(id, rec, several, use_sse).0);
        }
    }
    out.push_str("</div>");
    let title = first_rec
        .and_then(|r| r.get("title").and_then(Value::as_str))
        .map(html::unqualified)
        .unwrap_or_else(|| "Run".to_string());
    Ok((Html(out), title, String::new(), active_nav))
}

pub fn single_block(session: &Session, id: &str) -> Result<Html, Failure> {
    let listed = session.ask("runs.list", json!({}))?;
    let records = listed.as_array().cloned().unwrap_or_default();
    let Some(rec) = records.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(id)) else {
        return Ok(html::panel(
            Some("This run is not on the server any more"),
            "plain",
            &html::say("The server keeps the newest 50 runs. How this one ended is not known.", ""),
        ));
    };
    let is_done = rec.get("end").is_some_and(Value::is_object)
        || rec.get("running").and_then(Value::as_bool) == Some(false);
    if is_done {
        let (lines, end) = read_all_lines_once(session, id);
        let end = end.unwrap_or(RunEnd { code: None, signal: None, ended: crate::session::unix_secs(), answer: None });
        Ok(render_finished_run(session, id, rec, &lines, &end, false))
    } else {
        Ok(render_live_run(id, rec, false, false))
    }
}

/// Stream server-rendered HTML fragments over SSE for a live run.
pub fn stream_events(conn: &mut Transport, session: &Session, id: &str, from: u64) -> io::Result<()> {
    let listed = session.ask("runs.list", json!({})).ok();
    let record = listed
        .as_ref()
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|r| r.get("id").and_then(Value::as_str) == Some(id)))
        .cloned()
        .unwrap_or_else(|| json!({ "id": id }));
    let op = record.get("op").and_then(Value::as_str).unwrap_or("").to_string();
    let stoppable = record.get("stoppable").and_then(Value::as_bool) != Some(false);

    let watcher = match session.link.follow(id, from) {
        Ok(w) => w,
        Err(failure) => {
            let panel = html::problem_panel(&failure, None);
            conn.expect_stream()?;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n\
                 X-Accel-Buffering: no\r\n{}\r\n",
                http::common_headers(true)
            );
            conn.write_all(head.as_bytes())?;
            return send_sse_html(conn, "done", &panel.0);
        }
    };

    let result = stream_loop(conn, session, id, &op, stoppable, &record, &watcher.receiver);
    session.link.unfollow(watcher);
    result
}

fn stream_loop(
    conn: &mut Transport,
    session: &Session,
    id: &str,
    op: &str,
    record_stoppable: bool,
    record: &Value,
    pushes: &std::sync::mpsc::Receiver<Pushed>,
) -> io::Result<()> {
    conn.expect_stream()?;
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n\
         X-Accel-Buffering: no\r\n{}\r\n",
        http::common_headers(true)
    );
    conn.write_all(head.as_bytes())?;
    let mut state = RunViewState::new();
    let mut all_raw: Vec<OutputLine> = Vec::new();
    let mut last_stop_html = state.render_stop_box(id, op, record_stoppable);
    loop {
        match pushes.recv_timeout(Duration::from_secs(15)) {
            Ok(Pushed::Lines { lines, .. }) => {
                let mut new_html_lines = String::new();
                for line in lines {
                    all_raw.push(line.clone());
                    if let Some(text) = state.apply_line(op, &line) {
                        new_html_lines.push_str(&format!("<span class=\"ln\">{}</span>", esc(&text)));
                    }
                }
                if !new_html_lines.is_empty() {
                    send_sse_html(conn, "line", &new_html_lines)?;
                }
                let steps = state.render_steps_and_progress(op, false, false);
                send_sse_html(conn, "steps", &steps)?;
                let stop_box = state.render_stop_box(id, op, record_stoppable);
                if stop_box != last_stop_html {
                    send_sse_html(conn, "stop", &stop_box)?;
                    last_stop_html = stop_box;
                }
            }
            Ok(Pushed::WatchEnd { end, .. }) => {
                let finished = render_finished_run(session, id, record, &all_raw, &end, false);
                return send_sse_html(conn, "done", &finished.0);
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {
                conn.write_all(b": keep-alive\n\n")?;
                conn.flush()?;
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn send_sse_html(conn: &mut Transport, event: &str, html: &str) -> io::Result<()> {
    let mut msg = format!("event: {event}\n");
    for line in html.split('\n') {
        msg.push_str("data: ");
        msg.push_str(line);
        msg.push('\n');
    }
    msg.push('\n');
    conn.write_all(msg.as_bytes())?;
    conn.flush()
}
