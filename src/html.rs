//! Minimal, zero-dependency, XSS-safe HTML builder and formatters for recweb.
//!
//! Every dynamic string placed into text or an attribute passes through [`esc`],
//! and URLs pass through [`safe_url`] (allowing only `http://`, `https://`, or
//! single-slash relative paths).

use crate::wire::{Failure, FailureKind};
use std::fmt::Write;

/// Pre-escaped HTML fragment. Only construct via the helpers in this module.
#[derive(Clone, Debug, Default)]
pub struct Html(pub String);

impl Html {
    pub fn raw(s: impl Into<String>) -> Self {
        Html(s.into())
    }

    pub fn text(s: &str) -> Self {
        Html(esc(s))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

/// Escape `&`, `<`, `>`, `"`, and `'` for safe inclusion in HTML text and quoted attributes.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_esc(&mut out, s);
    out
}

pub fn push_esc(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// Percent-encode a string for a URL path segment or query parameter value.
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Allow only `http://` and `https://` URLs for external links.
pub fn safe_external_url(url: &str) -> Option<&str> {
    let trimmed = url.trim();
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        // Reject ASCII control characters or whitespace that could break attributes or confuse parsers.
        if trimmed.bytes().any(|b| b <= 0x20 || b == 0x7f) {
            return None;
        }
        Some(trimmed)
    } else {
        None
    }
}

/// Allow only safe relative paths starting with a single `/` (no `//`, no `\`, no control chars).
pub fn safe_relative_path(path: &str) -> Option<&str> {
    if !path.starts_with('/') || path.starts_with("//") {
        return None;
    }
    if path.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\') {
        return None;
    }
    Some(path)
}

/// Strip ANSI CSI escape sequences (`ESC [ ... letter`) from command output.
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Truncate text at `limit` Unicode scalar values, noting how many were omitted.
pub fn cut(s: &str, limit: usize) -> String {
    let mut count = 0usize;
    let mut end_byte = s.len();
    for (idx, _) in s.char_indices() {
        if count == limit {
            end_byte = idx;
        }
        count += 1;
    }
    if count <= limit {
        return s.to_string();
    }
    let rest = count - limit;
    let unit = if rest == 1 { "character" } else { "characters" };
    format!("{}… ({} more {unit} not shown)", &s[..end_byte], format_int(rest as u64))
}

/// Format an integer with comma thousands separators (`12345` -> `"12,345"`).
pub fn format_int(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// A size in bytes, matching the desktop apps: `"1.2 MiB"`, `"43 MiB"`, `"812 KiB"`, `"0 B"`.
pub fn bytes(value: u64) -> String {
    if value == 0 {
        return "0 B".to_string();
    }
    let mib = value as f64 / 1_048_576.0;
    if mib >= 1024.0 {
        let gib = mib / 1024.0;
        let whole = (gib - gib.round()).abs() < 0.05;
        if whole {
            format!("{:.0} GiB", gib.round())
        } else {
            format!("{gib:.1} GiB")
        }
    } else if mib < 0.5 {
        let kib = (value as f64 / 1024.0).round().max(1.0) as u64;
        format!("{} KiB", format_int(kib))
    } else if mib < 100.0 {
        format!("{mib:.1} MiB")
    } else {
        format!("{} MiB", format_int(mib.round() as u64))
    }
}

/// Civil date `(year, month 1..=12, day 1..=31)` from days since Unix epoch.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era as i32 + era as i32 * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

const MONTHS_LONG: [&str; 12] = [
    "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December",
];
const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun",
    "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn local_offset_secs() -> i64 {
    // Use the system local timezone offset when formatting wall-clock times.
    let mut t: libc::time_t = 0;
    unsafe {
        libc::time(&mut t);
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            0
        } else {
            tm.tm_gmtoff as i64
        }
    }
}

fn shifted_ymd_hms(seconds: u64) -> (i32, u32, u32, u32, u32, u32) {
    let shifted = seconds as i64 + local_offset_secs();
    let days = shifted.div_euclid(86_400);
    let sod = shifted.rem_euclid(86_400) as u32;
    let (y, m, d) = civil_from_days(days);
    (y, m, d, sod / 3600, (sod % 3600) / 60, sod % 60)
}

pub fn day_utc_date(iso: &str) -> String {
    let prefix = iso.get(..10).unwrap_or(iso);
    let mut parts = prefix.split('-');
    let (Some(y), Some(m), Some(d)) = (
        parts.next().and_then(|v| v.parse::<i32>().ok()),
        parts.next().and_then(|v| v.parse::<usize>().ok()),
        parts.next().and_then(|v| v.parse::<u32>().ok()),
    ) else {
        return iso.to_string();
    };
    if (1..=12).contains(&m) {
        format!("{d} {} {y}", MONTHS_LONG[m - 1])
    } else {
        iso.to_string()
    }
}

/// `"13 December 2026"` or `"13 Dec 2026"` when `short` is true.
pub fn day(seconds: u64, short: bool) -> String {
    if seconds == 0 {
        return String::new();
    }
    let (y, m, d, _, _, _) = shifted_ymd_hms(seconds);
    let names = if short { MONTHS_SHORT } else { MONTHS_LONG };
    let month = names.get((m.saturating_sub(1)) as usize).copied().unwrap_or("");
    format!("{d} {month} {y}")
}

/// `"13 December 2026 at 09:12"`.
pub fn when(seconds: u64) -> String {
    if seconds == 0 {
        return String::new();
    }
    let (y, m, d, hh, mm, _) = shifted_ymd_hms(seconds);
    let month = MONTHS_LONG.get((m.saturating_sub(1)) as usize).copied().unwrap_or("");
    format!("{d} {month} {y} at {hh:02}:{mm:02}")
}

/// `"today at 09:12"`, or `"13 Dec 2026 at 09:12"`.
pub fn when_recent(seconds: u64) -> String {
    if seconds == 0 {
        return String::new();
    }
    let now = crate::session::unix_secs();
    let (ny, nm, nd, _, _, _) = shifted_ymd_hms(now);
    let (y, m, d, hh, mm, _) = shifted_ymd_hms(seconds);
    if (ny, nm, nd) == (y, m, d) {
        format!("today at {hh:02}:{mm:02}")
    } else {
        let month = MONTHS_SHORT.get((m.saturating_sub(1)) as usize).copied().unwrap_or("");
        format!("{d} {month} {y} at {hh:02}:{mm:02}")
    }
}

/// `"09:12:34"`.
pub fn clock_hms(seconds: u64) -> String {
    let (_, _, _, hh, mm, ss) = shifted_ymd_hms(seconds);
    format!("{hh:02}:{mm:02}:{ss:02}")
}

/// `"09:12"`.
pub fn clock_hm(seconds: u64) -> String {
    let (_, _, _, hh, mm, _) = shifted_ymd_hms(seconds);
    format!("{hh:02}:{mm:02}")
}

/// Parse an RFC 3339 / ISO-8601 timestamp (`2026-12-28T14:22:00Z` or with offset) into Unix seconds.
pub fn parse_iso_secs(iso: &str) -> Option<u64> {
    let s = iso.trim();
    if s.len() < 10 {
        return None;
    }
    let y: i32 = s.get(0..4)?.parse().ok()?;
    if s.as_bytes().get(4) != Some(&b'-') {
        return None;
    }
    let m: u32 = s.get(5..7)?.parse().ok()?;
    if s.as_bytes().get(7) != Some(&b'-') {
        return None;
    }
    let d: u32 = s.get(8..10)?.parse().ok()?;
    let (hh, mm, ss, offset_secs) = if s.len() >= 19 {
        let hh: i64 = s.get(11..13)?.parse().ok()?;
        let mm: i64 = s.get(14..16)?.parse().ok()?;
        let ss: i64 = s.get(17..19)?.parse().ok()?;
        let rest = &s[19..];
        let rest = if let Some(after_dot) = rest.strip_prefix('.') {
            let digits = after_dot.find(|c: char| !c.is_ascii_digit()).unwrap_or(after_dot.len());
            &after_dot[digits..]
        } else {
            rest
        };
        let off = if rest.is_empty() || rest == "Z" || rest == "z" {
            0i64
        } else if (rest.starts_with('+') || rest.starts_with('-')) && rest.len() >= 6 {
            let sign = if rest.starts_with('-') { -1i64 } else { 1i64 };
            let oh: i64 = rest.get(1..3)?.parse().ok()?;
            let om: i64 = rest.get(4..6)?.parse().ok()?;
            sign * (oh * 3600 + om * 60)
        } else {
            0i64
        };
        (hh, mm, ss, off)
    } else {
        (0, 0, 0, 0)
    };
    let year = if m <= 2 { y - 1 } else { y };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = (m as i32 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = (era * 146_097 + doe - 719_468) as i64;
    let secs = days * 86_400 + hh * 3600 + mm * 60 + ss - offset_secs;
    u64::try_from(secs).ok()
}

pub fn when_iso(iso: &str) -> String {
    if iso.is_empty() {
        return String::new();
    }
    match parse_iso_secs(iso) {
        Some(secs) => when(secs),
        None => iso.to_string(),
    }
}

pub fn duration(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    if days > 0 {
        if hours > 0 {
            format!("{days} days and {hours} hours")
        } else {
            format!("{days} days")
        }
    } else if hours > 0 {
        if minutes > 0 {
            format!("{hours} hours and {minutes} minutes")
        } else {
            format!("{hours} hours")
        }
    } else if minutes > 0 {
        format!("{minutes} minutes")
    } else {
        format!("{seconds} seconds")
    }
}

pub fn counted(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

pub fn cap(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => {
            let mut out = String::with_capacity(s.len());
            for c in first.to_uppercase() {
                out.push(c);
            }
            out.push_str(chars.as_str());
            out
        }
    }
}

/// `"a, b and c"`.
pub fn list_words<S: AsRef<str>>(items: &[S]) -> String {
    let non_empty: Vec<&str> = items
        .iter()
        .map(|s| s.as_ref())
        .filter(|s| !s.is_empty())
        .collect();
    match non_empty.as_slice() {
        [] => String::new(),
        [one] => (*one).to_string(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// Strip source prefixes like `"levitate:btop"` -> `"btop"`.
pub fn unqualified(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        // Match word boundary + [a-z0-9_-]+ ':' followed by [a-z0-9] (case-insensitive)
        let at_boundary = i == 0 || !is_word_byte(bytes[i - 1]);
        if at_boundary && is_prefix_byte(bytes[i]) {
            let mut j = i;
            while j < bytes.len() && is_prefix_byte(bytes[j]) {
                j += 1;
            }
            if j < bytes.len()
                && bytes[j] == b':'
                && j + 1 < bytes.len()
                && bytes[j + 1].is_ascii_alphanumeric()
            {
                i = j + 1;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_prefix_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

pub fn refusal_text(failure: &Failure) -> String {
    let clean = strip_ansi(&failure.text);
    let trimmed = clean.trim();
    trimmed.strip_prefix("Error:").unwrap_or(trimmed).trim().to_string()
}

pub fn percent_of(part: f64) -> u32 {
    if !part.is_finite() || part <= 0.0 {
        return 0;
    }
    let pct = if part <= 1.0 { part * 100.0 } else { part };
    pct.round().clamp(0.0, 100.0) as u32
}

// ------------------------------------------------------------------ components

pub fn head(title: &str, detail: Option<&Html>, actions: &[Html]) -> Html {
    let mut out = String::from("<div class=\"hd\"><div><h1>");
    push_esc(&mut out, title);
    out.push_str("</h1>");
    if let Some(detail) = detail {
        if !detail.is_empty() {
            out.push_str(&detail.0);
        }
    }
    out.push_str("</div>");
    if !actions.is_empty() {
        out.push_str("<div class=\"row\">");
        for a in actions {
            out.push_str(&a.0);
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
    Html(out)
}

pub fn head_text(title: &str, detail: &str, actions: &[Html]) -> Html {
    let p = if detail.is_empty() {
        None
    } else {
        Some(Html(format!("<p>{}</p>", esc(detail))))
    };
    head(title, p.as_ref(), actions)
}

pub fn say(text: &str, tone: &str) -> Html {
    if tone.is_empty() {
        Html(format!("<p>{}</p>", esc(text)))
    } else {
        Html(format!("<p class=\"{}\">{}</p>", esc(tone), esc(text)))
    }
}

pub fn panel(title: Option<&str>, tone: &str, body: &Html) -> Html {
    let cls = if tone.is_empty() || tone == "plain" {
        "panel".to_string()
    } else {
        format!("panel {}", esc(tone))
    };
    let mut out = format!("<section class=\"{cls}\">");
    if let Some(title) = title {
        if !title.is_empty() {
            let _ = write!(out, "<h2>{}</h2>", esc(title));
        }
    }
    out.push_str(&body.0);
    out.push_str("</section>");
    Html(out)
}

pub fn facts(rows: &[(&str, Html)]) -> Html {
    let mut out = String::from("<dl class=\"facts\">");
    for (k, v) in rows {
        let _ = write!(out, "<dt>{}</dt><dd>{}</dd>", esc(k), v.0);
    }
    out.push_str("</dl>");
    Html(out)
}

pub fn bar(part: f64, warn: bool) -> Html {
    let pct = percent_of(part);
    let cls = if warn { "bar warn" } else { "bar" };
    Html(format!(
        "<div class=\"{cls}\" role=\"img\" aria-label=\"Progress: {pct}%\"><i style=\"width:{pct}%\"></i></div>"
    ))
}

pub fn step_mark(state: &str, number: usize) -> Html {
    let (cls, label, inner) = match state {
        "done" | "already" => (
            "done",
            "Done",
            "<svg viewBox=\"0 0 12 12\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" aria-hidden=\"true\"><path d=\"M2 6.5l2.6 2.6L10 3\"/></svg>".to_string(),
        ),
        "fail" | "failed" => (
            "fail",
            "Failed",
            "<svg viewBox=\"0 0 12 12\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" aria-hidden=\"true\"><path d=\"M2.5 2.5l7 7M9.5 2.5l-7 7\"/></svg>".to_string(),
        ),
        "skip" | "skipped" | "none" => ("skip", "Nothing to do", "–".to_string()),
        "run" | "running" => ("run", "Running", number.to_string()),
        _ => ("wait", "Not started", number.to_string()),
    };
    Html(format!(
        "<span class=\"sm {cls}\" role=\"img\" aria-label=\"{label}\">{inner}</span>"
    ))
}

pub fn copy_btn(text: &str, label: &str) -> Html {
    Html(format!(
        "<button class=\"b\" type=\"button\" data-copy=\"{}\">{}</button>",
        esc(text),
        esc(label)
    ))
}

pub fn copy_for_agent(text: &str) -> Html {
    copy_btn(text, "Copy for agent")
}

pub fn failure_title(kind: FailureKind) -> &'static str {
    match kind {
        FailureKind::BadPassword => "That password was not right",
        FailureKind::NotAllowed => "This account may not do that",
        FailureKind::NeedsAdmin => "Administrator access is needed",
        FailureKind::Refused => "It was refused",
        FailureKind::Gone => "The server did not answer",
        FailureKind::BadRequest => "The request was not understood",
        FailureKind::Failed | FailureKind::AskAgent => "That did not work",
    }
}

pub fn failure_agent_text(failure: &Failure) -> String {
    let mut lines = Vec::new();
    let kind_name = serde_json::to_value(failure.kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "failed".to_string());
    lines.push(format!("Kind: {kind_name}"));
    let text = strip_ansi(&failure.text);
    if !text.is_empty() {
        lines.push(format!("Text: {text}"));
    }
    if let Some(cmd) = &failure.command {
        if !cmd.is_empty() {
            lines.push(format!("Command: {cmd}"));
        }
    }
    if let Some(code) = failure.code {
        lines.push(format!("Exit code: {code}"));
    }
    lines.join("\n")
}

pub fn problem_panel(failure: &Failure, retry_url: Option<&str>) -> Html {
    let title = failure_title(failure.kind);
    let text = strip_ansi(&failure.text);
    let mut body = String::new();
    if !text.is_empty() && text != title {
        let _ = write!(body, "<p>{}</p>", esc(&text));
    }
    if failure.kind == FailureKind::Gone {
        body.push_str("<p class=\"dim\">It may be restarting. Wait a moment, then try again.</p>");
    }
    if failure.kind == FailureKind::BadPassword {
        body.push_str(
            "<p class=\"dim\">If your password has expired, or you use a second factor, it cannot be used here. Sign in over SSH to change it, then try here again.</p>",
        );
    }
    if let Some(cmd) = &failure.command {
        if !cmd.is_empty() {
            let _ = write!(body, "<p class=\"m\">{}</p>", esc(cmd));
        }
    }
    body.push_str("<div class=\"row\">");
    body.push_str(&copy_for_agent(&failure_agent_text(failure)).0);
    if let Some(url) = retry_url {
        let _ = write!(
            body,
            "<button class=\"b p\" type=\"button\" hx-get=\"{}\" hx-target=\"#slot\">Try again</button>",
            esc(url)
        );
    }
    body.push_str("</div>");
    panel(Some(title), "wrong", &Html(body))
}

/// The page before a change: title, what happens, the command, Cancel, and the Go button.
pub fn before_page(
    title: &str,
    happens: &[String],
    command: &str,
    go_label: &str,
    go_html: &Html,
    cancel_html: &Html,
) -> Html {
    let _ = go_label;
    let mut out = String::new();
    out.push_str("<div class=\"stack\">");
    let _ = write!(
        out,
        "<div class=\"hd\"><div><h1 tabindex=\"-1\">{}</h1><p>Nothing has started. This is what will happen if you go on.</p></div></div>",
        esc(title)
    );
    let sentences: Vec<&str> = happens.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    if !sentences.is_empty() {
        let mut ul = String::from("<ul class=\"say\">");
        for line in sentences {
            let _ = write!(ul, "<li>{}</li>", esc(line));
        }
        ul.push_str("</ul>");
        out.push_str(&panel(Some("What happens"), "plain", &Html(ul)).0);
    }
    if !command.is_empty() {
        let typed_cmd = crate::ui::words::typed(command);
        let f = facts(&[("Command", Html(format!("<span class=\"m\">{}</span>", esc(&typed_cmd))))]);
        out.push_str(&panel(Some("The command that runs"), "plain", &f).0);
    }
    out.push_str("<div class=\"row foot\">");
    out.push_str(&cancel_html.0);
    out.push_str(&go_html.0);
    out.push_str("</div></div>");
    Html(out)
}

pub fn logo_svg(look: &str) -> &'static str {
    match look {
        "levitateos" => concat!(
            "<svg viewBox=\"0 0 24 24\" aria-hidden=\"true\">",
            "<path d=\"M3.1 13.4C3.8 7.4 8.4 4.6 14.6 4.6c2.8 0 4.6-.7 6.8-2.2-.2 6.2-3.5 11.1-8.4 12.4-2.5.7-4.9.3-6.5-.8 1.9-2.5 4.2-4.2 7.4-5.7-4.1.9-7 2.7-9.3 5.4-.6.7-1.6.7-1.5-.3Z\" fill=\"currentColor\"/>",
            "<path d=\"M4.1 20.5c4.8-2.5 10.9-2.5 15.7-.2\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\"/>",
            "</svg>"
        ),
        "acornos" => concat!(
            "<svg viewBox=\"0 0 24 24\" aria-hidden=\"true\">",
            "<path d=\"M8.725 5.657 C7.308 3.983 7.814 1.757 9.984 1.343 L10.865 2.963 C9.712 3.294 9.644 4.145 10.551 5.133 C14.492 4.003 18.051 5.167 19.73 8.119 C20.17 8.929 19.223 9.617 18.221 10.112 C19.626 14.287 18.654 18.518 15.498 21.296 C15.127 21.818 14.523 21.888 13.96 21.737 C9.688 21.714 6.553 18.763 5.725 14.424 C4.461 14.37 3.362 14.165 3.196 12.86 C2.863 9.522 5.196 6.773 8.725 5.657 Z M5.846 11.58 C9.72 12.03 13.785 10.968 16.777 9.07 C15.256 12.107 10.367 13.925 5.846 11.58 Z M8.253 15.259 C8.64 18.061 10.593 19.79 12.928 19.952 C11.347 18.429 10.287 16.548 10.066 15.051 C9.517 15.313 8.913 15.382 8.253 15.259 Z\" fill=\"currentColor\" fill-rule=\"evenodd\"/>",
            "</svg>"
        ),
        _ => concat!(
            "<svg viewBox=\"0 0 24 24\" aria-hidden=\"true\">",
            "<path d=\"M12 2.4C15.2 5.9 18.2 8.9 18.2 12.9C18.2 16.4 15.5 18.6 12 18.6C8.5 18.6 5.8 16.4 5.8 12.9C5.8 10.2 7.3 8.1 9.1 6.4C9.1 8.1 9.9 9.2 10.9 9.7C10.4 7.3 10.8 4.7 12 2.4ZM12 10.8C13.5 12.3 14.3 13.5 14.3 14.8C14.3 16.1 13.3 17 12 17C10.7 17 9.7 16.1 9.7 14.8C9.7 13.5 10.5 12.3 12 10.8Z\" fill=\"currentColor\" fill-rule=\"evenodd\"/>",
            "<path d=\"M5.2 21.1H18.8\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\"/>",
            "</svg>"
        ),
    }
}

pub fn lock_svg(unlocked: bool) -> &'static str {
    if unlocked {
        "<svg viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" aria-hidden=\"true\"><rect x=\"3\" y=\"7\" width=\"10\" height=\"7\" rx=\"1.5\"/><path d=\"M5 7V5a3 3 0 0 1 5.6-1.5\"/></svg>"
    } else {
        "<svg viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" aria-hidden=\"true\"><rect x=\"3\" y=\"7\" width=\"10\" height=\"7\" rx=\"1.5\"/><path d=\"M5 7V5a3 3 0 0 1 6 0v2\"/></svg>"
    }
}

pub fn lock_svg_filled(open: bool) -> &'static str {
    if open {
        "<svg viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" aria-hidden=\"true\"><rect x=\"3\" y=\"7\" width=\"10\" height=\"7\" rx=\"1.5\" fill=\"none\"/><path d=\"M5 7V5a3 3 0 0 1 5.6-1.5\"/></svg>"
    } else {
        "<svg viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.6\" aria-hidden=\"true\"><rect x=\"3\" y=\"7\" width=\"10\" height=\"7\" rx=\"1.5\" fill=\"currentColor\"/><path d=\"M5 7V5a3 3 0 0 1 6 0v2\"/></svg>"
    }
}

/// Serialize a JSON object compactly into a string for `hx-vals` (HTML-escaped).
pub fn hidden_input(name: &str, value: &str) -> Html {
    Html(format!(
        "<input type=\"hidden\" name=\"{}\" value=\"{}\">",
        esc(name),
        esc(value)
    ))
}

/// A small button that submits a form with `hx-post`.
pub fn submit_btn(label: &str, main: bool, disabled: bool) -> Html {
    let cls = if main { "b p" } else { "b" };
    let dis = if disabled { " disabled" } else { "" };
    Html(format!(
        "<button class=\"{cls}\" type=\"submit\"{dis}>{}</button>",
        esc(label)
    ))
}

pub fn form_button(
    action: &str,
    label: &str,
    main: bool,
    disabled: bool,
    fields: &[(&str, &str)],
    target: &str,
) -> Html {
    form_button_inc(action, label, main, disabled, fields, target, None)
}

pub fn form_button_inc(
    action: &str,
    label: &str,
    main: bool,
    disabled: bool,
    fields: &[(&str, &str)],
    target: &str,
    include: Option<&str>,
) -> Html {
    let inc = include
        .map(|sel| format!(" hx-include=\"{}\"", esc(sel)))
        .unwrap_or_default();
    let mut out = format!(
        "<form class=\"inline-form\" hx-post=\"{}\" hx-target=\"{}\"{inc}>",
        esc(action),
        esc(target)
    );
    for (k, v) in fields {
        out.push_str(&hidden_input(k, v).0);
    }
    out.push_str(&submit_btn(label, main, disabled).0);
    out.push_str("</form>");
    Html(out)
}
