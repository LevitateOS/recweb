//! Shared release state, update card, restart confirmation, and recab status helpers.

use crate::html::{self, esc, Html};
use crate::server::Session;
use crate::ui::{states, words};
use crate::wire::{Failure, OutputLine};
use recmcp::release::{Computer, channel_for_person, computer_for_person};
use recmcp::release::Channel;
use serde_json::{json, Value};

pub const CHANNEL_HELP: &str = "https://levitateos.org/security/channel";
pub const RECAB_SCHEMA: i64 = 13;

// ------------------------------------------------------------------ recab helpers

pub fn read_recab_status(answer: Option<&Value>) -> Result<Value, Failure> {
    let Some(v) = answer else {
        return Err(Failure::new(
            crate::wire::FailureKind::Failed,
            "recab gave no answer.",
        ));
    };
    if v.get("available").and_then(Value::as_bool) == Some(false) {
        let why = v
            .get("why")
            .and_then(Value::as_str)
            .unwrap_or("recab, which reads A and B, is not on this system.");
        return Err(Failure::new(crate::wire::FailureKind::Failed, why));
    }
    let schema = v.get("schema_version").and_then(Value::as_i64);
    if schema != Some(RECAB_SCHEMA) {
        let came = schema.map_or_else(|| "missing".to_string(), |n| n.to_string());
        return Err(Failure::new(
            crate::wire::FailureKind::Refused,
            format!("recab answered in a form recweb does not know (schema {came}; it reads schema {RECAB_SCHEMA})."),
        ));
    }
    let booted = v.get("booted").and_then(Value::as_str).unwrap_or("");
    let other = v.get("other").and_then(Value::as_str).unwrap_or("");
    if booted.is_empty() || other.is_empty() {
        return Err(Failure::new(
            crate::wire::FailureKind::Failed,
            "recab did not say which root is used and which is the other one.",
        ));
    }
    if states::read(v).is_none() {
        return Err(Failure::new(
            crate::wire::FailureKind::Refused,
            "recab did not name the state of both roots in a way recweb knows (it needs recab 0.5.0).",
        ));
    }
    Ok(v.clone())
}

pub fn changes_of(status: &Value, root: &str) -> Vec<Value> {
    status
        .get("changes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|c| c.get("root").and_then(Value::as_str) == Some(root))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

pub fn changes_words(count: usize) -> String {
    html::counted(count, "change", "changes")
}

pub fn holds_release(changes: &[Value]) -> bool {
    changes
        .iter()
        .any(|c| c.get("kind").and_then(Value::as_str) == Some("release"))
}

pub fn change_key(change: &Value) -> String {
    format!(
        "{}|{}|{}",
        change.get("root").and_then(Value::as_str).unwrap_or(""),
        change.get("kind").and_then(Value::as_str).unwrap_or(""),
        change.get("name").and_then(Value::as_str).unwrap_or("")
    )
}

pub fn change_name(change: &Value) -> String {
    match change.get("kind").and_then(Value::as_str).unwrap_or("") {
        "files" => {
            let count = change.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
            let name = change.get("name").and_then(Value::as_str).unwrap_or("");
            format!("{} in {name}", html::counted(count, "file", "files"))
        }
        "release" => "System release".to_string(),
        _ => change.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
    }
}

pub fn change_words(change: &Value) -> String {
    let action = change.get("action").and_then(Value::as_str).unwrap_or("");
    let by_hand = change.get("by_hand").and_then(Value::as_bool).unwrap_or(false);
    if by_hand {
        return match action {
            "removed" => "removed by hand",
            "added" => "added by hand",
            _ => "changed by hand",
        }
        .to_string();
    }
    let to = change.get("to").and_then(Value::as_str).unwrap_or("");
    match action {
        "removed" => "removed".to_string(),
        "installed" => {
            if !to.is_empty() { format!("{to} installed") } else { "installed".to_string() }
        }
        "updated" => {
            if !to.is_empty() { format!("updated to {to}") } else { "updated".to_string() }
        }
        "added" => "added".to_string(),
        _ => "changed".to_string(),
    }
}

pub fn service_name(unit: &str) -> String {
    html::cap(unit.strip_suffix(".service").unwrap_or(unit))
}

pub fn copy_unfinished(status: &Value) -> bool {
    status
        .get("unfinished")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty() && s != "recipe")
}

pub fn starts_next(status: &Value) -> &str {
    status
        .get("next_boot_once")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| status.get("boot_default").and_then(Value::as_str))
        .unwrap_or("")
}

pub fn goes_back_by_itself(other: &str, booted: &str) -> String {
    format!("If {other} does not start, this computer starts {booted} again by itself.")
}

pub fn names_command(text: &str) -> bool {
    const MARKERS: [&str; 13] = [
        "'recab", "`recab", "'recipe", "`recipe", "'recupdate", "`recupdate",
        "recab status", "recab changes", "recab copy", "recab keep",
        "recab boot-other", "recab update", "recab settings",
    ];
    if MARKERS.iter().any(|m| text.contains(m)) {
        return true;
    }
    if text.contains("recab compare") {
        return true;
    }
    text.contains(" --") || text.starts_with("--") || text.contains("'--")
}

pub fn without_commands(text: &str) -> String {
    let words = text.trim();
    if !names_command(words) {
        return words.to_string();
    }
    let mut kept = Vec::new();
    for line in words.split('\n') {
        let mut start = 0;
        let bytes = line.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if matches!(bytes[i], b'.' | b'!' | b'?') && bytes.get(i + 1) == Some(&b' ') {
                let sentence = line[start..=i].trim();
                if !sentence.is_empty() && !names_command(sentence) && !sentence.ends_with(':') {
                    kept.push(sentence);
                }
                i += 2;
                start = i;
            } else {
                i += 1;
            }
        }
        let tail = line[start..].trim();
        if !tail.is_empty() && !names_command(tail) && !tail.ends_with(':') {
            kept.push(tail);
        }
    }
    kept.join(" ")
}

pub fn each_without_commands(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(without_commands)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

pub fn refused_for_health(code: Option<i32>, text: &str) -> bool {
    code == Some(21) && text.contains("--unchecked")
}

pub fn missing_words(status: &Value, starts: &str) -> String {
    let booted = status.get("booted").and_then(Value::as_str).unwrap_or("");
    let other = status.get("other").and_then(Value::as_str).unwrap_or("");
    if starts != other || other.is_empty() {
        return String::new();
    }
    if status.get("relation").and_then(Value::as_str) == Some("unknown") {
        return format!("recab cannot tell which changes of {booted} are missing in {other}.");
    }
    let missing = changes_of(status, booted);
    if missing.is_empty() {
        return String::new();
    }
    let mut names: Vec<String> = missing.iter().take(6).map(change_name).collect();
    if missing.len() > names.len() {
        names.push(format!("{} more", missing.len() - names.len()));
    }
    let unchecked = if status.get("by_hand_checked").and_then(Value::as_bool) == Some(true) {
        ""
    } else {
        " Changes made by hand were not looked for, so there may be more."
    };
    format!(
        "{other} is older than {booted}. You will not have these until you go back to {booted}: {}.{unchecked}",
        html::list_words(&names)
    )
}

pub fn bands(status: &Value, after: Option<(usize, usize)>) -> Html {
    let Some((booted_state, other_state)) = states::read(status) else {
        return Html(String::new());
    };
    let facts = states::Facts::of(status);
    let says = states::says(booted_state, other_state, &facts);
    let booted = facts.booted.as_str();
    let other = facts.other.as_str();
    let mine = changes_of(status, booted).len();
    let its = changes_of(status, other).len();
    let (unusable, unfinished) = match other_state {
        states::Other::BeingWritten | states::Other::CopyCutOff => (true, true),
        states::Other::ChangeCutOff
        | states::Other::CannotStart
        | states::Other::ShouldNotStart
        | states::Other::DidNotStart => (true, false),
        states::Other::NotComparable
        | states::Other::BothChanged
        | states::Other::Ahead
        | states::Other::Behind
        | states::Other::SameNotChecked
        | states::Other::Same => (false, false),
    };
    let apart = unusable || mine > 0 || its > 0;

    let lane = |letter: &str, is_booted: bool, lock: &str, words: &str, warn: bool, full: usize, ring: usize| {
        let cls = if is_booted { "lane on" } else { "lane" };
        let mut dots = String::new();
        if full + ring > 0 && full + ring <= 12 {
            for _ in 0..full {
                dots.push_str("<i class=\"full\"></i>");
            }
            for _ in 0..ring {
                dots.push_str("<i></i>");
            }
        }
        let words_cls = if warn { " class=\"warn\"" } else { "" };
        format!(
            "<div class=\"{cls}\"><b class=\"letter\">{}</b><div><strong class=\"state\">{}{}</strong><span{words_cls}>{}</span></div><span class=\"dots\" aria-hidden=\"true\">{dots}</span><strong class=\"differs\"></strong></div>",
            esc(letter),
            html::lock_svg_filled(lock == "Open"),
            esc(lock),
            esc(words)
        )
    };

    let here = if unfinished { 0 } else { mine };
    let here_html = lane(booted, true, "Locked", &says.under_booted, false, here, 0);
    let lock = if facts.mounted() { "Open" } else { "Not mounted" };
    let there_html = match after {
        Some((full, ring)) => lane(other, false, lock, "Will have all of this", false, full, ring),
        None => lane(other, false, lock, &says.under_other, unusable, 0, if unfinished { 0 } else { its }),
    };
    let (top, bot) = if booted == "A" {
        (here_html, there_html)
    } else {
        (there_html, here_html)
    };
    Html(format!(
        "<div class=\"{}\">{top}{bot}</div>",
        if apart { "ab apart" } else { "ab" }
    ))
}

pub fn file_lines(change: &Value) -> Vec<(String, String)> {
    let mut lines: Vec<(String, String)> = change
        .get("paths")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|p| (String::new(), p.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let more = change.get("more").and_then(Value::as_u64).unwrap_or(0);
    if more > 0 {
        lines.push((String::new(), format!("and {more} more")));
    }
    lines
}

pub fn change_row(
    change: &Value,
    what_override: Option<&str>,
    where_text: &str,
    toggle: Option<&Html>,
    lines: Option<&[(String, String)]>,
    below: Option<&Html>,
) -> Html {
    let name = change_name(change);
    let by_hand = change.get("by_hand").and_then(Value::as_bool).unwrap_or(false);
    let tile = if by_hand {
        "<svg viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" aria-hidden=\"true\"><path d=\"M3.5 1.5h6l3 3v10h-9z\"/><path d=\"M9.5 1.5v3h3M5.5 8.5h5M5.5 11h5\"/></svg>".to_string()
    } else {
        let first = name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
        esc(&first)
    };
    let what = what_override
        .map(str::to_string)
        .unwrap_or_else(|| change_words(change));
    let mut out = format!(
        "<div class=\"r ch\"><span class=\"tile\" aria-hidden=\"true\">{tile}</span><div><strong>{}</strong><small>{}</small></div><div class=\"end\">",
        esc(&name),
        esc(&what)
    );
    if let Some(t) = toggle {
        out.push_str(&t.0);
    }
    if !where_text.is_empty() {
        out.push_str(&esc(where_text));
    }
    out.push_str("</div>");
    if let Some(b) = below {
        out.push_str("<div class=\"under\">");
        out.push_str(&b.0);
        out.push_str("</div>");
    }
    if let Some(lines) = lines {
        if !lines.is_empty() {
            out.push_str("<ul class=\"under files\">");
            for (from, text) in lines {
                out.push_str("<li>");
                if !from.is_empty() {
                    out.push_str("<strong>");
                    out.push_str(&esc(from));
                    out.push_str(" </strong>");
                }
                out.push_str("<span class=\"m\">");
                out.push_str(&esc(text));
                out.push_str("</span></li>");
            }
            out.push_str("</ul>");
        }
    }
    out.push_str("</div>");
    Html(out)
}

// ------------------------------------------------------------------ release state

fn os_display_name(os: &str) -> &str {
    match os {
        "emberos" => "EmberOS",
        "levitateos" => "LevitateOS",
        "acornos" => "AcornOS",
        other => other,
    }
}

pub fn installed_words(os: &str, version: &str) -> String {
    if version.is_empty() {
        return "an unknown release".to_string();
    }
    let name = os_display_name(os);
    if name.is_empty() {
        format!("release {version}")
    } else {
        format!("{name} {version}")
    }
}

pub fn unfinished_words(names: &[String]) -> String {
    let shown = if names.len() > 6 { 5 } else { names.len() };
    let more = names.len().saturating_sub(shown);
    let head = names[..shown].join(", ");
    if more > 0 {
        format!("These programs still have to be updated: {head} and {more} more.")
    } else {
        format!("These programs still have to be updated: {head}.")
    }
}

#[derive(Clone, Debug)]
pub struct InstalledRelease {
    pub os: String,
    pub version: String,
    pub serial: u64,
}

/// Where this computer and the channel stand is recupdate's two words, which
/// recmcp reads and gives their sentences (`recmcp::release`).
#[derive(Clone, Debug)]
pub struct ReleaseState {
    // From `channel_state`: "not-checked", "up-to-date", "available", "not-reached",
    // "refused", "unknown"; "failed": there is no report to read.
    pub kind: &'static str,
    pub computer: Computer,
    pub computer_said: Option<(&'static str, String)>,
    pub channel_said: Option<(&'static str, String)>,
    pub words: String,
    pub os: String,
    pub installed_version: String,
    pub installed_serial: u64,
    pub version: String,
    pub date: String,
    pub notes: String,
    pub download_bytes: u64,
    pub unfinished: Vec<String>,
    pub checked_at: String,
    pub from_file: bool,
    pub automatic: bool,
    /// The release an unfinished update is of.
    pub interrupted: String,
    pub error: String,
    pub stale: String,
}

impl ReleaseState {
    /// A newer release is known.
    pub fn newer(&self) -> bool {
        matches!(self.kind, "available" | "not-reached") && !self.version.is_empty() && self.unfinished.is_empty()
    }

    /// Something of the installed release, or of an update, has to be finished.
    pub fn to_finish(&self) -> bool {
        self.computer.cut_off() || self.computer == Computer::PartlyInstalled
    }

    pub fn failed(error: String) -> Self {
        ReleaseState {
            kind: "failed",
            error,
            ..Default::default()
        }
    }
}

impl Default for ReleaseState {
    fn default() -> Self {
        ReleaseState {
            kind: "not-checked",
            computer: Computer::Unknown,
            computer_said: None,
            channel_said: None,
            words: String::new(),
            os: String::new(),
            installed_version: String::new(),
            installed_serial: 0,
            version: String::new(),
            date: String::new(),
            notes: String::new(),
            download_bytes: 0,
            unfinished: Vec::new(),
            checked_at: String::new(),
            from_file: false,
            automatic: true,
            interrupted: String::new(),
            error: String::new(),
            stale: String::new(),
        }
    }
}

pub fn parse_check(answer: &Value) -> ReleaseState {
    let Some(obj) = answer.as_object() else {
        return ReleaseState::failed("recupdate did not answer in a form recweb understands.".to_string());
    };
    let schema = obj.get("schema").and_then(Value::as_u64).unwrap_or(1);
    if schema > 1 {
        return ReleaseState::failed(format!("recupdate answers in a newer form than recweb understands (schema {schema})."));
    }
    let text = |pointer: &str| answer.pointer(pointer).and_then(Value::as_str).unwrap_or("").to_string();
    let number = |pointer: &str| answer.pointer(pointer).and_then(Value::as_u64).unwrap_or(0);
    let channel = Channel::of(answer);
    ReleaseState {
        kind: match channel {
            Channel::Refused => "refused",
            Channel::NotReached => "not-reached",
            Channel::NotChecked => "not-checked",
            Channel::Newer => "available",
            Channel::NothingNewer => "up-to-date",
            Channel::Unknown => "unknown",
        },
        computer: Computer::of(answer),
        computer_said: computer_for_person(answer),
        channel_said: channel_for_person(answer),
        words: format!("computer_state: {}\nchannel_state: {}", text("/computer_state"), text("/channel_state")),
        os: text("/os"),
        installed_version: text("/installed/version"),
        installed_serial: number("/installed/serial"),
        version: text("/available/version"),
        date: text("/available/date"),
        notes: text("/available/notes"),
        download_bytes: number("/available/download_bytes"),
        unfinished: answer
            .pointer("/available/unfinished")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        checked_at: text("/checked_at"),
        from_file: false,
        automatic: obj.get("automatic").and_then(Value::as_bool) != Some(false),
        interrupted: text("/interrupted/version"),
        error: text("/channel/error"),
        stale: text("/channel/stale/message"),
    }
}

pub fn release_state(known: Option<&Value>) -> (ReleaseState, Option<InstalledRelease>) {
    let manifest = known.and_then(|k| k.get("installed")).and_then(Value::as_object);
    let installed = manifest
        .and_then(|m| {
            let version = m.get("version").and_then(Value::as_str)?;
            if version.is_empty() {
                return None;
            }
            Some(InstalledRelease {
                os: m.get("os").and_then(Value::as_str).unwrap_or("").to_string(),
                version: version.to_string(),
                serial: m.get("serial").and_then(Value::as_u64).unwrap_or(0),
            })
        });
    let state = match known.and_then(|k| k.get("check")).filter(|v| v.is_object()) {
        Some(check) => ReleaseState {
            from_file: true,
            ..parse_check(check)
        },
        None => ReleaseState::failed(
            "`recupdate check --offline --json` gave no answer, so whether this system is up to date is not known.".to_string(),
        ),
    };
    (state, installed)
}

fn linked_channel_text(plain: &str) -> Html {
    if let Some((before, after)) = plain.split_once(CHANNEL_HELP) {
        Html(format!(
            "{}<a class=\"l\" href=\"{CHANNEL_HELP}\" target=\"_blank\" rel=\"noopener noreferrer\">{CHANNEL_HELP}</a>{}",
            esc(before),
            esc(after)
        ))
    } else {
        Html::text(plain)
    }
}

pub struct CardOpts<'a> {
    pub check_url: &'a str,
    pub go_label_tpl: &'a str,
    pub go_url: &'a str,
    pub reinstall_url: Option<&'a str>,
    pub off: bool,
    pub installed_here: &'a str,
    pub cached: Option<&'a ReleaseState>,
    /// Where "Restart now" goes while a restart is due.
    pub restart_url: Option<&'a str>,
    pub target_id: &'a str,
    pub card_id: &'a str,
}

pub fn release_card(state: &ReleaseState, installed: Option<&InstalledRelease>, opts: &CardOpts<'_>) -> Html {
    let run_os = if !state.os.is_empty() {
        state.os.as_str()
    } else {
        installed.map_or("", |i| i.os.as_str())
    };
    let run_ver = if !state.installed_version.is_empty() {
        state.installed_version.as_str()
    } else {
        installed.map_or("", |i| i.version.as_str())
    };

    let running = if state.installed_version.is_empty() { run_ver } else { &state.installed_version };
    let mut body = String::new();
    // This computer first; the panel's title is its own when it has one.
    let mut heading = String::new();
    if let Some((title, text)) = &state.computer_said {
        heading = if state.computer == Computer::PartlyInstalled && !state.version.is_empty() {
            format!("Release {} is partly installed", state.version)
        } else {
            title.to_string()
        };
        body.push_str(&format!("<p>{}</p>", esc(text)));
    }
    let channel_title = match state.kind {
        "available" => Some(format!("Release {} is available", state.version)),
        "failed" => Some("The check did not work".to_string()),
        _ => state.channel_said.as_ref().map(|(title, _)| title.to_string()),
    };
    if let Some(title) = channel_title {
        if heading.is_empty() {
            heading = title;
        } else {
            body.push_str(&format!("<strong>{}</strong>", esc(&title)));
        }
    }
    match state.kind {
        "up-to-date" => {
            if state.channel_said.is_some() {
                body.push_str(&format!(
                    "<p>This system runs {}, the newest release.</p>",
                    esc(&installed_words(run_os, running))
                ));
            }
        }
        "available" => {
            let mut said = format!("This system runs {}.", installed_words(run_os, running));
            if !state.date.is_empty() {
                said.push_str(&format!(" Released {}.", html::day_utc_date(&state.date)));
            }
            if state.download_bytes > 0 {
                said.push_str(&format!(" Download size: {}.", html::bytes(state.download_bytes)));
            }
            body.push_str(&format!("<p>{}</p>", esc(&said)));
            if let Some(url) = html::safe_external_url(&state.notes) {
                body.push_str(&format!(
                    "<a class=\"l\" href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">Read what is new in release {}</a>",
                    esc(url),
                    esc(&state.version)
                ));
            }
        }
        "failed" => {
            body.push_str(&format!("<p>{}</p>", linked_channel_text(&state.error).0));
            if let Some(cached) = opts.cached.filter(|cached| cached.newer()) {
                let at = if cached.checked_at.is_empty() {
                    String::new()
                } else {
                    format!(" on {}", html::when_iso(&cached.checked_at))
                };
                let msg = if cached.automatic {
                    format!("The automatic check{at} found release {}.", cached.version)
                } else {
                    format!(
                        "The automatic check{at} found release {}, before automatic checks were turned off.",
                        cached.version
                    )
                };
                body.push_str(&format!("<p class=\"dim\">{}</p>", esc(&msg)));
            }
        }
        _ => {
            if let Some((_, text)) = &state.channel_said {
                body.push_str(&format!("<p>{}</p>", esc(text)));
            }
            if state.kind == "refused" {
                let why = format!("{}. See {CHANNEL_HELP}", state.error);
                body.push_str(&format!("<p>{}</p>", linked_channel_text(&why).0));
            }
        }
    }
    if state.newer() && !opts.installed_here.is_empty() {
        body.push_str(&format!("<strong>{}</strong>", esc(opts.installed_here)));
    }
    let answered = matches!(state.kind, "up-to-date" | "available" | "not-reached");

    if !state.stale.is_empty() && answered {
        body.push_str(&format!(
            "<p><strong>The update channel may be out of date.</strong> {}</p>",
            linked_channel_text(&state.stale).0
        ));
    }
    if !state.automatic {
        body.push_str("<strong>Automatic checks are off</strong>");
        body.push_str(
            "<p class=\"dim\">This system no longer asks whether a newer release exists by itself. Remove the &quot;check = off&quot; line from /etc/recupdate.conf to turn the daily check back on.</p>",
        );
    }
    if !state.checked_at.is_empty() && answered {
        let at = html::when_iso(&state.checked_at);
        let msg = if state.from_file {
            if state.automatic {
                format!("Found by the automatic check on {at}.")
            } else {
                format!("Found by the automatic check on {at}, before automatic checks were turned off.")
            }
        } else if state.kind == "not-reached" {
            format!("The channel last answered on {at}.")
        } else {
            format!("Checked {at}.")
        };
        body.push_str(&format!("<p class=\"dim\">{}</p>", esc(&msg)));
    }

    body.push_str("<div class=\"row\">");
    let failed = matches!(state.kind, "failed" | "refused" | "not-reached" | "unknown")
        || state.computer == Computer::Unknown;
    let check_label = if failed { "Check again" } else { "Check for updates" };
    body.push_str(&format!(
        "<button class=\"b\" type=\"button\" hx-post=\"{}\" hx-target=\"#{}\" hx-swap=\"outerHTML\">{}</button>",
        esc(opts.check_url),
        esc(opts.card_id),
        esc(check_label)
    ));
    let finish = state.to_finish();
    let installable = state.computer != Computer::Installing && (finish || state.newer());
    if state.computer == Computer::FallbackKernel {
        body.push_str("<p class=\"dim\">Restart to try the updated kernel, or run <code>recupdate apply --reinstall</code> as root to repair it.</p>");
    }
    if installable && !opts.go_label_tpl.is_empty() && (finish || opts.installed_here.is_empty()) {
        let label = if finish {
            "Finish the update".to_string()
        } else {
            opts.go_label_tpl.replace("%1", &state.version)
        };
        let version = if state.computer.cut_off() && !state.interrupted.is_empty() {
            state.interrupted.as_str()
        } else if finish && state.version.is_empty() {
            running
        } else {
            state.version.as_str()
        };
        let finishing = if state.computer.cut_off() { "&amp;finishing=1" } else { "" };
        let dis = if opts.off { " disabled" } else { "" };
        body.push_str(&format!(
            "<button class=\"b p\" type=\"button\"{dis} hx-get=\"{}?version={}{finishing}\" hx-target=\"#{}\">{}</button>",
            esc(opts.go_url),
            html::url_encode(version),
            esc(opts.target_id),
            esc(&label)
        ));
    } else if state.computer == Computer::RestartDue {
        if let Some(restart) = opts.restart_url {
            body.push_str(&format!(
                "<button class=\"b p\" type=\"button\" hx-get=\"{}\" hx-target=\"#{}\">Restart now</button>",
                esc(restart),
                esc(opts.target_id)
            ));
        }
    }
    if state.kind == "up-to-date" && state.computer.whole() && !state.installed_version.is_empty() {
        if let Some(reinstall_url) = opts.reinstall_url {
            let dis = if opts.off { " disabled" } else { "" };
            body.push_str(&format!(
                "<button class=\"b\" type=\"button\"{dis} hx-get=\"{}?version={}&amp;reinstall=1\" hx-target=\"#{}\">Reinstall {}</button>",
                esc(reinstall_url),
                html::url_encode(&state.installed_version),
                esc(opts.target_id),
                esc(&state.installed_version)
            ));
        }
    }
    if failed {
        body.push_str(&html::copy_for_agent(&format!("recupdate check --json\n\n{}\n{}", state.words, state.error)).0);
    }
    body.push_str("</div>");

    let panel = html::panel(Some(&heading), "plain", &Html(body));
    Html(format!("<div id=\"{}\">{}</div>", esc(opts.card_id), panel.0))
}

pub fn roots_run_words(run: &Value, booted: &str, other: &str) -> (String, String) {
    let op = run.get("op").and_then(Value::as_str).unwrap_or("");
    let reinstall = run.pointer("/args/reinstall").and_then(Value::as_bool).unwrap_or(false);
    if op == "recab.copy" {
        (format!("Copying {booted} to {other}"), String::new())
    } else {
        let title = if reinstall {
            format!("Reinstalling the release in {other}")
        } else {
            format!("Putting the newest release in {other}")
        };
        (title, format!("Then the release goes into {other}."))
    }
}

/// Read the important end events (`done`, `failed`, `hidden_settings`) of a finished run,
/// cached in the session's UI state.
pub fn what_run_said(session: &Session, id: &str) -> Vec<Value> {
    if let Ok(ui) = session.ui.lock() {
        if let Some(cached) = ui.run_said.get(id) {
            return cached.clone();
        }
    }
    let Ok(watcher) = session.link.follow(id, 0) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    loop {
        match watcher.receiver.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(crate::wire::Pushed::Lines { lines, .. }) => {
                for line in lines {
                    if let OutputLine::Event { event, .. } = line {
                        if matches!(
                            event.get("event").and_then(Value::as_str),
                            Some("done" | "failed" | "hidden_settings")
                        ) {
                            events.push(event);
                        }
                    }
                }
            }
            Ok(crate::wire::Pushed::WatchEnd { .. }) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    session.link.unfollow(watcher);
    if let Ok(mut ui) = session.ui.lock() {
        ui.run_said.insert(id.to_string(), events.clone());
    }
    events
}

pub struct RestartAskOpts<'a> {
    pub status: Option<&'a Value>,
    pub single_root: bool,
    pub note: &'a [String],
    pub title: &'a str,
    pub command: &'a str,
    pub go_label: &'a str,
    pub go_html: &'a Html,
    pub cancel_html: &'a Html,
}

pub fn ask_restart_page(session: &Session, opts: &RestartAskOpts<'_>) -> Html {
    let status = opts.status;
    let single_root = opts.single_root;
    let note = opts.note;
    let title = opts.title;
    let command = opts.command;
    let go_label = opts.go_label;
    let go_html = opts.go_html;
    let cancel_html = opts.cancel_html;
    let who = session.ask("system.who", json!({})).ok();
    let listed = session.ask("runs.list", json!({})).ok();
    let starts = status.map(starts_next).unwrap_or("");
    let where_line = if single_root {
        "It starts with the new kernel; the previous kernel is the second boot entry.".to_string()
    } else if !starts.is_empty() {
        let once = status
            .and_then(|s| s.get("next_boot_once"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
        format!("{starts} is used at the next start{}.", if once { ", once" } else { "" })
    } else {
        "The boot loader's own choice starts.".to_string()
    };

    let signed_in = match who.as_ref().and_then(|w| w.get("others")).and_then(Value::as_array) {
        None => "Who is signed in on this server could not be told.".to_string(),
        Some(others) if others.is_empty() => "No one is signed in on this server's terminals.".to_string(),
        Some(others) => {
            let names: Vec<String> = others
                .iter()
                .map(|o| {
                    let user = o.get("user").and_then(Value::as_str).unwrap_or("");
                    let from = o.get("from").and_then(Value::as_str).unwrap_or("");
                    if from.is_empty() { user.to_string() } else { format!("{user} ({from})") }
                })
                .collect();
            format!("Signed in on this server: {}. Everything it serves stops until it is back.", names.join(", "))
        }
    };

    let mut happens = vec![
        "The server restarts at once. Anything unsaved is lost.".to_string(),
        where_line,
    ];
    if let Some(s) = status {
        if !starts.is_empty() {
            let m = missing_words(s, starts);
            if !m.is_empty() {
                happens.push(m);
            }
        }
    }
    for n in note {
        if !n.is_empty() {
            happens.push(n.clone());
        }
    }
    if let Some(arr) = listed.as_ref().and_then(Value::as_array) {
        for run in arr {
            if run.get("end").is_none_or(Value::is_null)
                && run.get("running").and_then(Value::as_bool) == Some(true)
            {
                let name = run
                    .get("title")
                    .and_then(Value::as_str)
                    .or_else(|| run.get("op").and_then(Value::as_str))
                    .unwrap_or("A change");
                happens.push(format!("{name} is still running. The restart cuts it off."));
            }
        }
    }
    happens.push(signed_in);
    happens.push("This page waits for the server and asks you to sign in again when it answers. If it stays away for 5 minutes, the page says what to look at.".to_string());
    happens.push(words::admin_line(session).to_string());

    html::before_page(title, &happens, command, go_label, go_html, cancel_html)
}

pub fn restarting_panel() -> Html {
    html::panel(
        Some("Restarting"),
        "plain",
        &Html("<p>The server restarts now.</p><p>This page waits for the server and asks you to sign in again when it answers.</p>".to_string()),
    )
}
