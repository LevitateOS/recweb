//! A and B (`recab`) server-rendered pages (`/roots` and all its HTMX flows).

use crate::html::{self, esc, url_encode, Html};
use crate::server::{http, App, Session};
use crate::ui::release::{self, CardOpts};
use crate::ui::words;
use crate::wire::{Failure, FailureKind};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct CopyPlanState {
    pub release_version: Option<String>,
    pub release_reinstall: bool,
    pub clashes: Vec<String>,
    pub items: Vec<Value>,
    pub picks: HashMap<String, String>,
    pub open: HashSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CopyNoted {
    pub release: bool,
    pub programs: Vec<(String, String)>,
}

struct RootsData {
    status: Option<Value>,
    problem: Option<Failure>,
    permission: bool,
    known: Option<Value>,
    known_problem: Option<Failure>,
    going: Option<Value>,
    hidden: Option<Value>,
    updated: bool,
    menu: Option<(String, String)>,
}

fn read_roots_data(session: &Session) -> RootsData {
    let mut into = RootsData {
        status: None,
        problem: None,
        permission: false,
        known: None,
        known_problem: None,
        going: None,
        hidden: None,
        updated: false,
        menu: None,
    };
    let about = session.ask("system.about", json!({})).ok();
    let booted_at = about
        .as_ref()
        .and_then(|a| a.get("uptime_secs"))
        .and_then(Value::as_u64)
        .filter(|&u| u > 0)
        .map(|u| crate::session::unix_secs().saturating_sub(u))
        .unwrap_or(0);

    match session.ask("release.known", json!({})) {
        Ok(v) => into.known = Some(v),
        Err(e) => into.known_problem = Some(e),
    }
    match session.ask("recab.status", json!({})) {
        Ok(v) => match release::read_recab_status(Some(&v)) {
            Ok(s) => into.status = Some(s),
            Err(e) => into.problem = Some(e),
        },
        Err(e) => {
            into.permission = !session.admin_on()
                && (matches!(e.kind, FailureKind::NeedsAdmin | FailureKind::NotAllowed)
                    || e.text.contains("Permission denied"));
            into.problem = Some(e);
        }
    }

    if let Ok(Value::Array(arr)) = session.ask("runs.list", json!({})) {
        let relevant: Vec<Value> = arr
            .into_iter()
            .filter(|r| matches!(r.get("op").and_then(Value::as_str), Some("recab.copy" | "recab.update")))
            .collect();
        into.going = relevant
            .iter()
            .find(|r| {
                r.get("running").and_then(Value::as_bool) == Some(true)
                    && r.get("end").is_none_or(Value::is_null)
            })
            .cloned();
        if let Some(update) = relevant
            .iter()
            .find(|r| r.get("op").and_then(Value::as_str) == Some("recab.update") && r.pointer("/end/code").and_then(Value::as_i64) == Some(0))
        {
            let ended = update.pointer("/end/ended").and_then(Value::as_u64).unwrap_or(0);
            if booted_at == 0 || ended >= booted_at {
                if let Some(id) = update.get("id").and_then(Value::as_str) {
                    let events = release::what_run_said(session, id);
                    into.hidden = events
                        .iter()
                        .rev()
                        .find(|e| e.get("event").and_then(Value::as_str) == Some("hidden_settings"))
                        .cloned();
                    if let Some(done) = events
                        .iter()
                        .rev()
                        .find(|e| e.get("event").and_then(Value::as_str) == Some("done"))
                    {
                        into.updated = done.get("up_to_date").and_then(Value::as_bool) != Some(true);
                        if done.get("next_boot").and_then(Value::as_str) == Some("choose-in-menu") {
                            let ver = done.get("version").and_then(Value::as_str).unwrap_or("").to_string();
                            let words = release::without_commands(done.get("menu").and_then(Value::as_str).unwrap_or(""));
                            let words = if words.is_empty() {
                                "It was not picked for the next start. Restart, and choose it in the boot menu.".to_string()
                            } else {
                                words
                            };
                            into.menu = Some((ver, words));
                        }
                    }
                }
            }
        }
    }
    into
}

pub fn page(app: &App, session: &Session, req: &http::Request) -> Result<(Html, String, String), Failure> {
    if app.facts.roots == 1 {
        return Err(Failure::new(
            FailureKind::Refused,
            "This system has one root. Open System release instead.",
        ));
    }
    let data = read_roots_data(session);
    if data.going.is_some() {
        if let Ok(mut ui) = session.ui.lock() {
            ui.recab_compared = None;
        }
    }
    let Some(s) = data.status.as_ref() else {
        if data.permission {
            let body = format!(
                "<div class=\"stack\">{}{}</div>",
                html::head_text("A and B", "", &[]).0,
                "<p>This page shows the two root partitions of this computer, A and B: the one you are using and the other one. It asks for the administrator password to read them.</p>\
                 <div class=\"row\"><button class=\"b p\" type=\"button\" hx-post=\"/roots/look\" hx-target=\"#slot\">Read both roots</button></div>"
            );
            return Ok((Html(body), "A and B".to_string(), String::new()));
        }
        let err = data.problem.unwrap_or_else(|| Failure::new(FailureKind::Failed, "recab gave no answer."));
        return Ok((
            Html(format!(
                "<div class=\"stack\">{}{}</div>",
                html::head_text("A and B could not be read", "", &[]).0,
                html::problem_panel(&err, Some("/roots")).0
            )),
            "A and B".to_string(),
            String::new(),
        ));
    };

    if req.query_arg("ask") == Some("release") {
        let ver = req.query_arg("version").unwrap_or("").to_string();
        let reinstall = req.query_arg("reinstall") == Some("1");
        let h = ask_release_view(session, s, data.known.as_ref(), &ver, reinstall)?;
        return Ok((h, "A and B".to_string(), String::new()));
    }

    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let status_line = format!("You are using {booted}. It is locked, and {other} is open.");
    let html = render_list(session, &data, s);
    Ok((html, "A and B".to_string(), status_line))
}

fn hidden_settings(session: &Session, data: &RootsData) -> Vec<Value> {
    let compared = session.ui.lock().ok().and_then(|ui| ui.recab_compared.clone());
    let src = compared.as_ref().or_else(|| {
        data.hidden
            .as_ref()
            .and_then(|h| h.get("entries"))
            .and_then(Value::as_array)
    });
    src.into_iter()
        .flatten()
        .filter(|e| e.get("path").and_then(Value::as_str).is_some_and(|p| !p.is_empty()))
        .cloned()
        .collect()
}

fn render_list(session: &Session, data: &RootsData, s: &Value) -> Html {
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let mine = release::changes_of(s, booted);
    let its = release::changes_of(s, other);
    let by_hand_checked = s.get("by_hand_checked").and_then(Value::as_bool) == Some(true);
    let unfinished = s.get("unfinished").and_then(Value::as_str).unwrap_or("");
    let other_bootable = s.get("other_bootable").and_then(Value::as_bool) != Some(false);
    let relation = s.get("relation").and_then(Value::as_str).unwrap_or("");
    let startup = s.get("startup").and_then(Value::as_str).unwrap_or("");

    let (full_map, open_set, has_compared) = session
        .ui
        .lock()
        .map(|ui| (ui.recab_full.clone(), ui.recab_open.clone(), ui.recab_compared.is_some()))
        .unwrap_or_default();

    let copy_btn = |main: bool| {
        html::form_button("/roots/copy-start", &format!("Copy {booted} to {other}"), main, false, &[], "#slot").0
    };
    let start_older_btn = |main: bool| {
        let cls = if main { "b p" } else { "b" };
        format!("<button class=\"{cls}\" type=\"button\" hx-get=\"/roots/warn\" hx-target=\"#slot\">Start {other}…</button>")
    };

    let (title, body, notices, quiet, empty, actions): (String, String, Vec<Html>, bool, String, Vec<String>) =
        if let Some(going) = &data.going {
            let gid = going.get("id").and_then(Value::as_str).unwrap_or("");
            let (t, _) = release::roots_run_words(going, booted, other);
            (
                t,
                format!("You can keep using {booted}. {other} cannot be started until this is finished."),
                Vec::new(),
                true,
                String::new(),
                vec![format!(
                    "<a class=\"b p\" href=\"/run/{}\" hx-get=\"/run/{}\" hx-target=\"#slot\" hx-push-url=\"true\">Show how far it is</a>",
                    esc(gid), esc(gid)
                )],
            )
        } else if startup == "held_back" {
            let units: Vec<String> = s
                .get("new_failures")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let nt = if units.is_empty() {
                "A service did not start".to_string()
            } else {
                let pretty: Vec<String> = units.iter().map(|u| release::service_name(u)).collect();
                format!("{} did not start", html::list_words(&pretty))
            };
            let words_line = format!("It did start on {other}. All other services are running.");
            let log_href = format!("/logs?unit={}", url_encode(units.first().map(String::as_str).unwrap_or("")));
            let copy = format!("{nt} on root {booted}.\n{words_line} It did not happen on root {other}. Failed units: {}.", units.join(", "));
            let nbody = format!(
                "<p>{}</p><div class=\"row\"><a class=\"b\" href=\"{}\" hx-get=\"{}\" hx-target=\"#slot\" hx-push-url=\"true\">Open its log</a>{}</div>",
                esc(&words_line),
                esc(&log_href),
                esc(&log_href),
                html::copy_for_agent(&copy).0
            );
            (
                format!("{booted} is running, but not everything started"),
                format!("The next start goes back to {other}, unless you keep {booted}."),
                vec![html::panel(Some(&nt), "open", &Html(nbody))],
                false,
                String::new(),
                vec![
                    copy_btn(false),
                    format!("<button class=\"b\" type=\"button\" hx-get=\"/roots/keep-ask\" hx-target=\"#slot\">Keep {booted}</button>"),
                    format!("<button class=\"b p\" type=\"button\" hx-get=\"/roots/restart-ask?pick=1\" hx-target=\"#slot\">Restart into {other}</button>"),
                ],
            )
        } else {
            let notices = build_notices(session, data, s, &its, has_compared);
            if release::copy_unfinished(s) || !other_bootable {
                let what = if unfinished == "recipe" { "A change" } else { "A copy or update" };
                let mut ns = vec![html::panel(
                    Some(&format!("{what} into {other} did not finish")),
                    "open",
                    &html::say(&format!("{other} cannot be started until this is finished. {booted}, which you are using, is untouched."), ""),
                )];
                ns.extend(notices);
                (
                    format!("{other} is not finished"),
                    format!("Copy {booted} to {other} to finish it."),
                    ns,
                    false,
                    String::new(),
                    vec![copy_btn(true)],
                )
            } else if relation == "unknown" {
                let why = unknown_why(s);
                (
                    "recab cannot tell how A and B compare".to_string(),
                    if why.is_empty() {
                        format!("There is no record yet of when they were last the same. Copy {booted} to {other} once, and recab can tell from then on.")
                    } else {
                        why
                    },
                    notices,
                    false,
                    String::new(),
                    vec![start_older_btn(false), copy_btn(true)],
                )
            } else if mine.is_empty() && its.is_empty() {
                (
                    if by_hand_checked { "A and B are the same" } else { "A and B have the same programs" }.to_string(),
                    format!("You are using {booted}. Changes go into {other}, so there is always one that works."),
                    notices,
                    false,
                    if by_hand_checked {
                        format!("Ask your AI for a change, or change files in {other} yourself. Whatever is different shows up here.")
                    } else {
                        String::new()
                    },
                    vec![
                        copy_btn(false),
                        format!("<button class=\"b p\" type=\"button\" hx-get=\"/roots/release-ask\" hx-target=\"#slot\">Put the newest release in {other}</button>"),
                    ],
                )
            } else if !mine.is_empty() && !its.is_empty() {
                (
                    "A and B each have changes the other does not".to_string(),
                    if release::holds_release(&its) {
                        format!("{other} holds another release, waiting to be started. Copying {booted} to {other} removes that release.")
                    } else {
                        format!("Copying {booted} to {other} can keep what only {other} has.")
                    },
                    notices,
                    false,
                    String::new(),
                    vec![start_older_btn(false), copy_btn(true)],
                )
            } else if !its.is_empty() {
                (
                    format!("{other} has {} to try", release::changes_words(its.len())),
                    format!("Restart to use {other}. {}", release::goes_back_by_itself(other, booted)),
                    notices,
                    false,
                    String::new(),
                    vec![
                        copy_btn(false),
                        format!("<button class=\"b p\" type=\"button\" hx-get=\"/roots/restart-ask?pick=1\" hx-target=\"#slot\">Restart into {other}</button>"),
                    ],
                )
            } else {
                (
                    format!("{other} is older than {booted}"),
                    format!("It is your way back, until you copy {booted} to it."),
                    notices,
                    false,
                    String::new(),
                    vec![start_older_btn(false), copy_btn(true)],
                )
            }
        };

    let mut out = format!(
        "<div class=\"stack\">{}{}",
        html::head_text(&title, &body, &[]).0,
        release::bands(s, None).0
    );
    for n in notices {
        out.push_str(&n.0);
    }

    // Changes panel
    let mut changes: Vec<Value> = if quiet { Vec::new() } else { mine.clone() };
    if !quiet {
        changes.extend(its.iter().cloned());
    }
    let files_place = match s.get("other_mount").and_then(Value::as_str).filter(|p| !p.is_empty()) {
        Some(m) => format!("<p class=\"dim\">The files of {} are in <span class=\"m\">{}</span>.</p>", esc(other), esc(m)),
        None => format!("<p class=\"dim\">{} is not mounted.</p>", esc(other)),
    };
    if changes.is_empty() {
        if !empty.is_empty() {
            out.push_str(&html::panel(Some("Nothing is different"), "plain", &Html(format!("<p>{}</p>{files_place}", esc(&empty)))).0);
        }
    } else {
        out.push_str("<section class=\"panel rows\" aria-label=\"What differs\">");
        for one in &changes {
            let root_letter = one.get("root").and_then(Value::as_str).unwrap_or("");
            let where_text = format!("Only in {root_letter}");
            if one.get("kind").and_then(Value::as_str) != Some("files") {
                out.push_str(&release::change_row(one, None, &where_text, None, None, None).0);
                continue;
            }
            let key = release::change_key(one);
            let known = full_map.get(&key).unwrap_or(one);
            let lines = release::file_lines(known);
            let is_open = open_set.contains(&key) && !lines.is_empty();
            let toggle_label = if is_open { "Hide" } else { "Show files" };
            let toggle = Html(format!(
                "<button class=\"b\" type=\"button\" hx-post=\"/roots/toggle-files\" hx-target=\"#slot\" hx-vals='{{\"key\":{}}}'>{toggle_label}</button>",
                esc(&serde_json::to_string(&key).unwrap_or_else(|_| "\"\"".to_string()))
            ));
            out.push_str(
                &release::change_row(
                    one,
                    None,
                    &where_text,
                    Some(&toggle),
                    if is_open { Some(&lines) } else { None },
                    None,
                )
                .0,
            );
        }
        out.push_str("</section>");
        out.push_str(&files_place);
    }

    if !actions.is_empty() {
        out.push_str(&format!("<div class=\"row foot\">{}</div>", actions.join("")));
    }

    // Updates section
    let (rstate, installed) = release::release_state(data.known.as_ref());
    let inst_here = if rstate.kind == "available"
        && its.iter().any(|c| c.get("kind").and_then(Value::as_str) == Some("release") && c.get("to").and_then(Value::as_str) == Some(rstate.version.as_str()))
    {
        format!("Release {} is already in {other}.", rstate.version)
    } else {
        String::new()
    };
    out.push_str("<h2>Updates</h2>");
    out.push_str(
        &release::release_card(
            &rstate,
            installed.as_ref(),
            &CardOpts {
                check_url: "/roots/check",
                go_label_tpl: &format!("Put release %1 into {other}"),
                go_url: "/roots/release-ask",
                reinstall_url: Some("/roots/release-ask"),
                off: data.going.is_some(),
                installed_here: &inst_here,
                cached: None,
                target_id: "slot",
                card_id: "roots-release-card",
            },
        )
        .0,
    );
    if data.known.is_none() {
        if let Some(kp) = &data.known_problem {
            out.push_str(&html::say(&format!("What the automatic check found could not be read: {}", kp.text), "dim").0);
        }
    }

    // Settings of both
    out.push_str("<h2 id=\"settings\">Settings of both</h2>");
    out.push_str(&render_settings(session, data, s, has_compared).0);
    out.push_str("</div>");
    Html(out)
}

fn unknown_why(s: &Value) -> String {
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    if s.get("unfinished").and_then(Value::as_str) == Some("recipe") {
        format!("A change into {other} did not finish.")
    } else {
        release::without_commands(s.get("relation_note").and_then(Value::as_str).unwrap_or(""))
    }
}

fn build_notices(session: &Session, data: &RootsData, s: &Value, its: &[Value], has_compared: bool) -> Vec<Html> {
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let mut all = Vec::new();
    if let Some(fstab) = s.pointer("/settings_set_aside/fstab").and_then(Value::as_str).filter(|v| !v.is_empty()) {
        let this_boot = s.pointer("/settings_set_aside/this_boot").and_then(Value::as_bool) == Some(true);
        let om = s.get("other_mount").and_then(Value::as_str).unwrap_or("/run/recab/other");
        let body = format!(
            "<p>It was set aside {}: {}.</p><p>Mounts belong to A and B each. Put the line into {}/etc/fstab and restart into {}.</p>",
            if this_boot { "at this start" } else { "at an earlier start" },
            esc(fstab),
            esc(om),
            esc(other)
        );
        all.push(html::panel(Some("Your change to /etc/fstab was set aside"), "open", &Html(body)));
    }
    let unfinished = s.get("unfinished").and_then(Value::as_str).unwrap_or("");
    let other_bootable = s.get("other_bootable").and_then(Value::as_bool) != Some(false);
    let other_writing = s.get("other_writing").and_then(Value::as_bool) == Some(true);
    if (unfinished == "recipe" && other_bootable) || (unfinished.is_empty() && other_writing) {
        all.push(html::panel(
            Some(&format!("A change into {other} is not finished")),
            "open",
            &html::say(&format!("Recipe is still writing into {other}, or was interrupted. Wait for it, or ask for the change again."), ""),
        ));
    }
    if s.get("other_healthy").and_then(Value::as_bool) == Some(false) {
        let mut lines = release::each_without_commands(s.get("other_problems"));
        if lines.is_empty() {
            lines.push("The checks at this start found a problem.".to_string());
        }
        lines.push(format!("Copying {booted} to {other} may fix this."));
        let body = lines.iter().map(|l| html::say(l, "").0).collect::<String>();
        all.push(html::panel(Some(&format!("{other} should not be started")), "open", &Html(body)));
    }
    let notes = release::each_without_commands(s.get("other_notes"));
    if !notes.is_empty() {
        let body = notes.iter().map(|l| html::say(l, "").0).collect::<String>();
        all.push(html::panel(Some(&format!("About {other}")), "plain", &Html(body)));
    }
    if release::not_default(s) {
        let starting = s.get("startup").and_then(Value::as_str) == Some("starting");
        let title = if starting {
            format!("{booted} is still starting")
        } else {
            format!("The next start does not use {booted}")
        };
        let msg = if starting {
            "When it has started well it stays. You can also keep it now.".to_string()
        } else {
            format!("It goes back to {}, unless you keep {booted}.", s.get("boot_default").and_then(Value::as_str).unwrap_or(other))
        };
        let body = format!(
            "<p>{}</p><div class=\"row\"><button class=\"b\" type=\"button\" hx-get=\"/roots/keep-ask\" hx-target=\"#slot\">Keep {}</button></div>",
            esc(&msg), esc(booted)
        );
        all.push(html::panel(Some(&title), "open", &Html(body)));
    }
    if s.get("next_boot_once").and_then(Value::as_str) == Some(other) {
        let btn = html::form_button("/roots/boot-other", &format!("Do not start {other}"), false, false, &[("cancel", "1")], "#slot");
        all.push(html::panel(
            Some(&format!("{other} is used at the next start, once")),
            "plain",
            &Html(format!("<div class=\"row\">{}</div>", btn.0)),
        ));
    }
    if let Some((ver, words)) = &data.menu {
        if release::holds_release(its) {
            all.push(html::panel(Some(&format!("Release {ver} is in {other}")), "open", &html::say(words, "")));
        }
    }
    let hidden = hidden_settings(session, data);
    if !hidden.is_empty() {
        let ships = if has_compared {
            "the system".to_string()
        } else {
            let v = data.hidden.as_ref().and_then(|h| h.get("version")).and_then(Value::as_str).unwrap_or("");
            format!("release {v}")
        };
        let t = if hidden.len() == 1 {
            format!("1 of your settings hides a file {ships} ships")
        } else {
            format!("{} of your settings hide files {ships} ships", hidden.len())
        };
        let body = "<p>You can use the original under Settings of both.</p><div class=\"row\"><a class=\"b\" href=\"#settings\">Settings of both</a></div>";
        all.push(html::panel(Some(&t), "open", &Html(body.to_string())));
    }
    let by_hand_checked = s.get("by_hand_checked").and_then(Value::as_bool) == Some(true);
    if !by_hand_checked && unfinished.is_empty() && other_bootable {
        let body = format!(
            "{}<div class=\"row\"><button class=\"b\" type=\"button\" hx-post=\"/roots/look\" hx-target=\"#slot\">Look</button></div>",
            if session.admin_on() { "" } else { "<p>It asks for the administrator password.</p>" }
        );
        all.push(html::panel(Some("Changes made by hand were not looked for yet"), "plain", &Html(body)));
    }
    all
}

fn etc_relative(path: &str) -> &str {
    path.strip_prefix("/etc/").unwrap_or(path).trim_start_matches('/')
}

fn setting_name(rel: &str) -> &str {
    const KNOWN: [(&str, &str); 7] = [
        ("ssh/", "Remote login"),
        ("NetworkManager/conf.d/wifi", "Wi-Fi"),
        ("NetworkManager/", "Network"),
        ("locale.conf", "Language"),
        ("vconsole.conf", "Keyboard"),
        ("localtime", "Time zone"),
        ("hostname", "Computer name"),
    ];
    KNOWN
        .iter()
        .find(|(prefix, _)| rel.starts_with(prefix))
        .map(|(_, name)| *name)
        .unwrap_or_else(|| rel.rsplit('/').next().unwrap_or(rel))
}

fn render_settings(session: &Session, data: &RootsData, s: &Value, has_compared: bool) -> Html {
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let (rstate, installed) = release::release_state(data.known.as_ref());
    let run_ver = if !rstate.installed_version.is_empty() {
        rstate.installed_version.as_str()
    } else {
        installed.as_ref().map_or("", |i| i.version.as_str())
    };
    let run_serial = if rstate.installed_serial > 0 {
        rstate.installed_serial
    } else {
        installed.as_ref().map_or(0, |i| i.serial)
    };
    let requests: Vec<String> = s
        .get("settings_requests")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let mut shown: HashSet<String> = HashSet::new();
    let going = data.going.is_some();

    let mut saved_rows = String::new();
    for point in s.get("settings_save_points").and_then(Value::as_array).into_iter().flatten() {
        let name = point.get("name").and_then(Value::as_str).unwrap_or("");
        let date = html::when_iso(point.get("saved_at").and_then(Value::as_str).unwrap_or(""));
        let req_key = format!("restore {name}");
        let btn = if requests.contains(&req_key) {
            shown.insert(req_key);
            String::new()
        } else {
            let dis = if going { " disabled" } else { "" };
            let url = format!("/roots/restore-ask?name={}&since={}", url_encode(name), url_encode(&date));
            format!("<button class=\"b\" type=\"button\"{dis} hx-get=\"{}\" hx-target=\"#slot\" aria-label=\"Bring back: Saved by you, {}\">Bring back</button>", esc(&url), esc(&date))
        };
        let words = if btn.is_empty() { "Happens at the next start" } else { &date };
        saved_rows.push_str(&format!(
            "<div class=\"r need\"><div><strong>Saved by you</strong><small>{}</small></div><span class=\"end\">{btn}</span></div>",
            esc(words)
        ));
    }
    for (idx, one) in s.get("settings_saved").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let name = one.get("name").and_then(Value::as_str).unwrap_or("");
        let serial = one.get("serial").and_then(Value::as_u64).unwrap_or(0);
        let rel_lbl = if serial > 0 && serial == run_serial && !run_ver.is_empty() {
            format!("release {run_ver}")
        } else {
            format!("release serial {serial}")
        };
        let title = if idx == 0 {
            "Before the last release".to_string()
        } else {
            format!("Before {rel_lbl}")
        };
        let req_key = format!("restore {name}");
        let btn = if requests.contains(&req_key) {
            shown.insert(req_key);
            String::new()
        } else {
            let dis = if going { " disabled" } else { "" };
            let since = format!("{rel_lbl} was installed");
            let url = format!("/roots/restore-ask?name={}&since={}", url_encode(name), url_encode(&since));
            format!("<button class=\"b\" type=\"button\"{dis} hx-get=\"{}\" hx-target=\"#slot\" aria-label=\"Bring back: {}\">Bring back</button>", esc(&url), esc(&title))
        };
        let words = if btn.is_empty() {
            "Happens at the next start".to_string()
        } else {
            format!("Saved before {rel_lbl} was installed")
        };
        saved_rows.push_str(&format!(
            "<div class=\"r need\"><div><strong>{}</strong><small>{}</small></div><span class=\"end\">{btn}</span></div>",
            esc(&title), esc(&words)
        ));
    }
    if saved_rows.is_empty() {
        saved_rows.push_str("<div class=\"r\"><span>No settings are saved yet.</span></div>");
    }

    let hidden = hidden_settings(session, data);
    let mut changed_rows = String::new();
    for entry in &hidden {
        let path = entry.get("path").and_then(Value::as_str).unwrap_or("");
        let rel = etc_relative(path);
        let name = setting_name(rel);
        let req_key = format!("reset {rel}");
        let btn = if requests.contains(&req_key) {
            shown.insert(req_key);
            String::new()
        } else {
            let dis = if going { " disabled" } else { "" };
            let url = format!("/roots/reset-ask?path={}", url_encode(path));
            format!("<button class=\"b\" type=\"button\"{dis} hx-get=\"{}\" hx-target=\"#slot\" aria-label=\"Use the original: {}\">Use the original</button>", esc(&url), esc(name))
        };
        let how = match entry.get("kind").and_then(Value::as_str).unwrap_or("") {
            "whiteout" => " (you removed it)",
            "opaque" => " (your folder hides the files in it)",
            _ => "",
        };
        let words = if btn.is_empty() {
            "Happens at the next start".to_string()
        } else {
            format!("{rel}{how}")
        };
        changed_rows.push_str(&format!(
            "<div class=\"r need\"><div><strong>{}</strong><small>{}</small></div><span class=\"end\">{btn}</span></div>",
            esc(name), esc(&words)
        ));
    }
    if changed_rows.is_empty() {
        let empty = if has_compared {
            "Nothing you changed hides a file the system ships.".to_string()
        } else if data.updated {
            "Nothing you changed hid a file the last release shipped.".to_string()
        } else {
            format!("Not looked for yet. Putting a release into {other} looks for your settings that hide a file the system ships, and lists them here.")
        };
        changed_rows.push_str(&format!("<div class=\"r\"><span>{}</span></div>", esc(&empty)));
    }

    let mut notes_html = String::new();
    let reason = release::without_commands(s.get("settings_reason").and_then(Value::as_str).unwrap_or(""));
    match s.get("settings").and_then(Value::as_str).unwrap_or("") {
        "temporary" => {
            let msg = format!(
                "This start uses the settings the system ships. Changes made now are lost at the next start.{}",
                if reason.is_empty() { String::new() } else { format!(" {reason}") }
            );
            notes_html.push_str(&html::panel(None, "open", &html::say(&msg, "")).0);
        }
        "locked" => {
            let msg = format!(
                "The settings are locked at this start{}. The accounts you made are not here. Restart; if they stay locked, ask your agent.",
                if reason.is_empty() { String::new() } else { format!(": {reason}") }
            );
            notes_html.push_str(&html::panel(None, "open", &html::say(&msg, "")).0);
        }
        "" => {
            notes_html.push_str(&html::panel(None, "open", &html::say("This start did not say how the settings are kept.", "")).0);
        }
        _ => {}
    }
    if let Some(paths) = s.pointer("/settings_set_aside/paths").and_then(Value::as_array) {
        let others: Vec<String> = paths
            .iter()
            .filter_map(Value::as_str)
            .filter(|p| *p != "fstab")
            .map(|p| format!("/etc/{}", etc_relative(p)))
            .collect();
        if !others.is_empty() {
            let this_boot = s.pointer("/settings_set_aside/this_boot").and_then(Value::as_bool) == Some(true);
            let folder = s.pointer("/settings_set_aside/folder").and_then(Value::as_str).unwrap_or("");
            let msg = format!(
                "Set aside {}, because A and B each have their own: {}. They are in {folder}.",
                if this_boot { "at this start" } else { "at an earlier start" },
                others.join(", ")
            );
            notes_html.push_str(&html::panel(None, "open", &html::say(&msg, "")).0);
        }
    }
    for req_str in requests.iter().filter(|r| !shown.contains(*r)) {
        let msg = if let Some(rest) = req_str.strip_prefix("reset ") {
            format!("At the next start your change to /etc/{rest} is taken away.")
        } else {
            format!("At the next start: {req_str}")
        };
        notes_html.push_str(&html::panel(None, "open", &html::say(&msg, "")).0);
    }

    let look_dis = if going { " disabled" } else { "" };
    Html(format!(
        "<p>A and B use the same settings. Starting the other one does not undo a setting, and does not bring back a deleted document.</p>\
         {notes_html}\
         <h3>Saved settings</h3>\
         <section class=\"panel rows\" aria-label=\"Saved settings\">{saved_rows}</section>\
         <h3>Changed on this computer</h3>\
         <section class=\"panel rows\" aria-label=\"Changed on this computer\">{changed_rows}</section>\
         <div class=\"row\"><button class=\"b\" type=\"button\"{look_dis} hx-post=\"/roots/compare\" hx-target=\"#slot\">Look</button></div>"
    ))
}

// ------------------------------------------------------------------ interactive actions

pub fn check(session: &Session) -> Html {
    let known = session.ask("release.known", json!({})).ok();
    let (cached, installed) = release::release_state(known.as_ref());
    let status = session.ask("recab.status", json!({})).ok();
    let other = status
        .as_ref()
        .and_then(|s| s.get("other"))
        .and_then(Value::as_str)
        .unwrap_or("B");
    let state = match session.ask("release.check", json!({})) {
        Ok(answer) => release::parse_check(&answer),
        Err(err) => release::ReleaseState {
            kind: "failed",
            error: format!("`recupdate check --json` failed: {}", html::refusal_text(&err)),
            automatic: cached.automatic,
            ..Default::default()
        },
    };
    let inst_here = if state.kind == "available"
        && status
            .as_ref()
            .is_some_and(|s| release::changes_of(s, other).iter().any(|c| c.get("kind").and_then(Value::as_str) == Some("release") && c.get("to").and_then(Value::as_str) == Some(state.version.as_str())))
    {
        format!("Release {} is already in {other}.", state.version)
    } else {
        String::new()
    };
    release::release_card(
        &state,
        installed.as_ref(),
        &CardOpts {
            check_url: "/roots/check",
            go_label_tpl: &format!("Put release %1 into {other}"),
            go_url: "/roots/release-ask",
            reinstall_url: Some("/roots/release-ask"),
            off: false,
            installed_here: &inst_here,
            cached: if cached.kind == "not-checked" { None } else { Some(&cached) },
            target_id: "slot",
            card_id: "roots-release-card",
        },
    )
}

pub fn look_changes(session: &Session) -> Result<(), Failure> {
    let answer = session.ask("recab.changes", json!({}))?;
    let read = release::read_recab_status(answer.get("status"))?;
    if let Ok(mut ui) = session.ui.lock() {
        ui.recab_full.clear();
        if read.get("by_hand_checked").and_then(Value::as_bool) == Some(true) {
            if let Some(arr) = answer.get("changes").and_then(Value::as_array) {
                for one in arr {
                    ui.recab_full.insert(release::change_key(one), one.clone());
                }
            }
        }
    }
    Ok(())
}

pub fn toggle_files(session: &Session, key: &str) -> Result<(), Failure> {
    let already_open = session
        .ui
        .lock()
        .map(|ui| ui.recab_open.contains(key))
        .unwrap_or(false);
    if already_open {
        if let Ok(mut ui) = session.ui.lock() {
            ui.recab_open.remove(key);
        }
        return Ok(());
    }
    let has_paths = session
        .ui
        .lock()
        .ok()
        .and_then(|ui| ui.recab_full.get(key).cloned())
        .is_some_and(|one| !release::file_lines(&one).is_empty());
    if !has_paths {
        look_changes(session)?;
    }
    if let Ok(mut ui) = session.ui.lock() {
        ui.recab_open.insert(key.to_string());
    }
    Ok(())
}

pub fn compare(session: &Session) -> Result<(), Failure> {
    let answer = session.ask("recab.compare", json!({}))?;
    let entries = answer
        .get("hidden_settings")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Ok(mut ui) = session.ui.lock() {
        ui.recab_compared = Some(entries);
    }
    Ok(())
}

pub fn warn_older(session: &Session) -> Result<Html, Failure> {
    let s = release::read_recab_status(Some(&session.ask("recab.status", json!({}))?))?;
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let listed = release::changes_of(&s, booted);
    let relation = s.get("relation").and_then(Value::as_str).unwrap_or("");
    let title = if relation == "unknown" {
        format!("{other} may be older than {booted}")
    } else {
        format!("{other} is older than {booted}")
    };
    let body = if !listed.is_empty() {
        format!("These are in {booted}, but not in {other}. If you start {other} now, you will not have them until you go back to {booted}.")
    } else if relation == "unknown" {
        format!("recab cannot list what {other} lacks. {}", unknown_why(&s))
    } else {
        format!("If you start {other} now, you use it until you go back to {booted}.")
    };
    let mut rows = String::new();
    for one in &listed {
        rows.push_str(&release::change_row(one, None, "", None, None, None).0);
    }
    let panel_html = if rows.is_empty() {
        String::new()
    } else {
        format!("<section class=\"panel rows open\" aria-label=\"What you would not have\">{rows}</section>")
    };
    Ok(Html(format!(
        "<div class=\"stack\">\
           <div class=\"hd\"><div><h1 tabindex=\"-1\">{}</h1><p>{}</p></div></div>\
           {panel_html}\
           <div class=\"row foot\">\
             <a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>\
             <button class=\"b\" type=\"button\" hx-get=\"/roots/restart-ask?pick=1&amp;older=1\" hx-target=\"#slot\">Start the older {}</button>\
             {}\
           </div>\
         </div>",
        esc(&title),
        esc(&body),
        esc(other),
        html::form_button("/roots/copy-start", &format!("Copy {booted} to {other} first"), true, false, &[], "#slot").0
    )))
}

pub fn keep_ask(session: &Session) -> Result<Html, Failure> {
    let s = release::read_recab_status(Some(&session.ask("recab.status", json!({}))?))?;
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let startup = s.get("startup").and_then(Value::as_str).unwrap_or("");
    let units: Vec<String> = s
        .get("new_failures")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(release::service_name)
        .collect();
    let mut happens = vec![format!("Every start uses {booted} from now on.")];
    if startup == "held_back" && !units.is_empty() {
        happens.push(format!("Keeping {booted} does not repair what did not start: {}.", html::list_words(&units)));
    }
    if startup == "starting" {
        happens.push(format!("{booted} has not finished starting. It is kept whatever its start still shows."));
    }
    happens.push(words::admin_line(session).to_string());
    let go = html::form_button("/roots/keep", &format!("Keep {booted}"), true, false, &[], "#slot");
    let cancel = Html::raw("<a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>");
    Ok(html::before_page(&format!("Keep {booted}?"), &happens, "recab keep --json", &format!("Keep {booted}"), &go, &cancel))
}

pub fn restart_ask(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let mut s = release::read_recab_status(Some(&session.ask("recab.status", json!({}))?))?;
    let pick = req.query_arg("pick") == Some("1");
    let older = req.query_arg("older") == Some("1");
    let unchecked = req.query_arg("unchecked") == Some("1");
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A").to_string();
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B").to_string();
    if pick {
        s["next_boot_once"] = json!(other);
    }
    let flags = format!("{}{}", if unchecked { "--unchecked " } else { "" }, if older { "--older " } else { "" });
    let problems = release::each_without_commands(s.get("other_problems"));
    let mut note = Vec::new();
    if unchecked {
        note.push(format!(
            "{other} is started although its checks found a problem{}",
            if problems.is_empty() { ".".to_string() } else { format!(": {}", problems.join(" ")) }
        ));
    }
    if pick || release::starts_next(&s) == other {
        note.push(release::goes_back_by_itself(&other, &booted));
    }
    let cmd = if pick {
        format!("recab boot-other {flags}--json && sudo reboot")
    } else {
        "reboot".to_string()
    };
    let go_lbl = if older {
        format!("Start the older {other}")
    } else {
        format!("Restart into {other}")
    };
    let go = html::form_button(
        "/roots/restart",
        &go_lbl,
        true,
        false,
        &[
            ("pick", if pick { "1" } else { "0" }),
            ("older", if older { "1" } else { "0" }),
            ("unchecked", if unchecked { "1" } else { "0" }),
        ],
        "#slot",
    );
    let cancel = Html::raw("<a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>");
    Ok(release::ask_restart_page(
        session,
        &release::RestartAskOpts {
            status: Some(&s),
            single_root: false,
            note: &note,
            title: &format!("Restart into {other}?"),
            command: &cmd,
            go_label: &go_lbl,
            go_html: &go,
            cancel_html: &cancel,
        },
    ))
}

fn release_facts(s: &Value, known: Option<&Value>, version: &str, reinstall: bool) -> Vec<String> {
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let (rstate, _) = release::release_state(known);
    let is_known = !reinstall && !version.is_empty() && rstate.version == version;
    let shown = if !version.is_empty() {
        format!("Release {version}")
    } else if reinstall {
        "The release this computer runs".to_string()
    } else {
        "The newest release".to_string()
    };
    let first = if reinstall {
        format!("{shown} is downloaded, checked and installed again.")
    } else if is_known && !rstate.unfinished.is_empty() {
        format!("The system itself is release {version} already. {} What is missing is downloaded and checked.", release::unfinished_words(&rstate.unfinished))
    } else {
        let dl = if is_known && rstate.download_bytes > 0 {
            format!(" ({})", html::bytes(rstate.download_bytes))
        } else {
            String::new()
        };
        format!("{shown} is downloaded{dl} and checked.")
    };
    vec![
        first,
        "Your settings are saved first, so they can be brought back.".to_string(),
        format!("{other} is copied from {booted}, and the release goes into it. {booted} is not changed."),
        format!("You can keep using {booted}. {other} cannot be started until this is finished."),
        format!("{other} is used at the next start, once. {}", release::goes_back_by_itself(other, booted)),
    ]
}

fn ask_release_view(session: &Session, s: &Value, known: Option<&Value>, version: &str, reinstall: bool) -> Result<Html, Failure> {
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let its = release::changes_of(s, other);
    let by_hand = s.get("by_hand_checked").and_then(Value::as_bool) == Some(true);
    let relation = s.get("relation").and_then(Value::as_str).unwrap_or("");
    let nothing_of_its_own = by_hand && relation != "unknown" && its.is_empty();
    if release::copy_unfinished(s) || nothing_of_its_own {
        let mut happens = release_facts(s, known, version, reinstall);
        if !release::changes_of(s, booted).is_empty() {
            happens.push(format!("The system from before, which {other} is now, is gone."));
        }
        happens.push(words::admin_line(session).to_string());
        let shown = if !version.is_empty() {
            format!("release {version}")
        } else if reinstall {
            "the release".to_string()
        } else {
            "the newest release".to_string()
        };
        let title = if reinstall {
            format!("Reinstall {shown} in {other}?")
        } else {
            format!("Put {shown} in {other}?")
        };
        let cmd = format!("recab update {}--stop-on-stdin-close --json", if reinstall { "--reinstall " } else { "" });
        let go_lbl = if reinstall { "Reinstall it".to_string() } else { format!("Put the release in {other}") };
        let go = html::form_button(
            "/roots/update",
            &go_lbl,
            true,
            false,
            &[("reinstall", if reinstall { "1" } else { "0" })],
            "#slot",
        );
        let cancel = Html::raw("<a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>");
        Ok(html::before_page(&title, &happens, &cmd, &go_lbl, &go, &cancel))
    } else {
        plan_copy_view(session, s, known, Some((version.to_string(), reinstall)))
    }
}

pub fn release_ask_route(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let s = release::read_recab_status(Some(&session.ask("recab.status", json!({}))?))?;
    let known = session.ask("release.known", json!({})).ok();
    let ver = req.query_arg("version").unwrap_or("");
    let reinstall = req.query_arg("reinstall") == Some("1");
    ask_release_view(session, &s, known.as_ref(), ver, reinstall)
}

/// Start a copy or show the clash resolution screen. Returns `Ok(None)` if a run was
/// started (caller redirects to `/run/<id>`), or `Ok(Some(html))` to show the plan page.
pub fn copy_start(session: &Session) -> Result<Option<Html>, Failure> {
    let s = release::read_recab_status(Some(&session.ask("recab.status", json!({}))?))?;
    if release::copy_unfinished(&s) {
        return Ok(None);
    }
    let known = session.ask("release.known", json!({})).ok();
    let html = plan_copy_view(session, &s, known.as_ref(), None)?;
    if html.0.contains("data-plan-ready") {
        // Nothing to ask: proceed directly to run.
        return Ok(None);
    }
    Ok(Some(html))
}

fn plan_copy_view(
    session: &Session,
    s: &Value,
    known: Option<&Value>,
    release_opt: Option<(String, bool)>,
) -> Result<Html, Failure> {
    let answer = session.ask("recab.copy-plan", json!({}))?;
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let items_raw = answer
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let clashes_raw = answer
        .get("clashes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if answer.get("into").is_none() || answer.get("from").is_none() || answer.get("items").is_none() {
        return Err(Failure::new(
            FailureKind::Failed,
            "recab did not say what copying would do. Update the system, then open this page again.",
        ));
    }
    let clash_ids: Vec<String> = clashes_raw
        .iter()
        .filter_map(|c| c.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut clash_map: HashMap<String, Value> = HashMap::new();
    for c in clashes_raw {
        if let Some(id) = c.get("id").and_then(Value::as_str) {
            clash_map.insert(id.to_string(), c);
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut items: Vec<Value> = Vec::new();
    for mut item in items_raw {
        let fate = item.get("fate").and_then(Value::as_str).unwrap_or("");
        let id = item.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        if fate == "clash" && !seen.insert(id.clone()) {
            continue;
        }
        let clash = clash_map.get(&id).cloned().unwrap_or(json!({}));
        if let Some(obj) = item.as_object_mut() {
            obj.insert("clash".to_string(), clash);
        }
        items.push(item);
    }

    let programs: Vec<(String, String)> = items
        .iter()
        .filter(|i| {
            i.get("kind").and_then(Value::as_str) == Some("package")
                && !matches!(i.get("fate").and_then(Value::as_str), Some("copied" | "same"))
        })
        .filter_map(|i| {
            Some((
                i.get("id").and_then(Value::as_str)?.to_string(),
                i.get("name").and_then(Value::as_str)?.to_string(),
            ))
        })
        .collect();
    let its = release::changes_of(s, other);
    let plan = CopyPlanState {
        release_version: release_opt.as_ref().map(|(v, _)| v.clone()),
        release_reinstall: release_opt.as_ref().is_some_and(|(_, r)| *r),
        clashes: clash_ids.clone(),
        items,
        picks: HashMap::new(),
        open: HashSet::new(),
    };
    if let Ok(mut ui) = session.ui.lock() {
        ui.recab_copy_noted = Some(CopyNoted {
            release: release::holds_release(&its),
            programs,
        });
        ui.recab_plan = Some(plan.clone());
    }

    if clash_ids.is_empty() {
        if let Some((ver, reinstall)) = release_opt {
            let mut happens = release_facts(s, known, &ver, reinstall);
            if !release::changes_of(s, booted).is_empty() {
                happens.push(format!("The system from before, which {other} is now, is gone."));
            }
            happens.push(words::admin_line(session).to_string());
            let title = if reinstall {
                format!("Reinstall release {ver} in {other}?")
            } else if ver.is_empty() {
                format!("Put the newest release in {other}?")
            } else {
                format!("Put release {ver} in {other}?")
            };
            let cmd = format!("recab update {}--stop-on-stdin-close --json", if reinstall { "--reinstall " } else { "" });
            let go_lbl = if reinstall { "Reinstall it".to_string() } else { format!("Put the release in {other}") };
            let go = html::form_button("/roots/update", &go_lbl, true, false, &[("reinstall", if reinstall { "1" } else { "0" })], "#slot");
            let cancel = Html::raw("<a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>");
            return Ok(html::before_page(&title, &happens, &cmd, &go_lbl, &go, &cancel));
        }
        return Ok(Html::raw("<div data-plan-ready=\"1\"></div>"));
    }

    Ok(render_copy_choice(s, known, &plan))
}

pub fn copy_plan_update(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let form = http::parse_form(&req.body);
    let s = release::read_recab_status(Some(&session.ask("recab.status", json!({}))?))?;
    let known = session.ask("release.known", json!({})).ok();
    let plan = {
        let mut ui = session.ui.lock().map_err(|_| Failure::new(FailureKind::Failed, "State lock failed."))?;
        let Some(plan) = ui.recab_plan.as_mut() else {
            return Err(Failure::new(FailureKind::Gone, "That copy plan is no longer open. Try again."));
        };
        if let (Some(id), Some(letter)) = (form.get("pick_id"), form.get("pick_letter")) {
            plan.picks.insert(id.clone(), letter.clone());
        }
        if let Some(toggle_id) = form.get("toggle_id") {
            if !plan.open.remove(toggle_id) {
                plan.open.insert(toggle_id.clone());
            }
        }
        plan.clone()
    };
    Ok(render_copy_choice(&s, known.as_ref(), &plan))
}

fn render_copy_choice(s: &Value, known: Option<&Value>, plan: &CopyPlanState) -> Html {
    let booted = s.get("booted").and_then(Value::as_str).unwrap_or("A");
    let other = s.get("other").and_then(Value::as_str).unwrap_or("B");
    let is_release = plan.release_version.is_some();
    let facts = if let Some(ver) = &plan.release_version {
        release_facts(s, known, ver, plan.release_reinstall)
    } else {
        vec![format!("You can keep using {booted}. {other} cannot be started until this is finished.")]
    };
    let go_url = if is_release { "/roots/update" } else { "/roots/copy" };
    let words_btn = if is_release {
        format!("Put the release in {other}")
    } else {
        format!("Copy {booted} to {other}")
    };

    if plan.clashes.iter().any(|c| c == "root") {
        let take_key = format!("take_{}", booted.to_ascii_lowercase());
        let cmd = format!(
            "sudo recab {} --take {booted} root {}",
            if is_release { "update" } else { "copy" },
            if is_release {
                format!("{}--stop-on-stdin-close --json", if plan.release_reinstall { "--reinstall " } else { "" })
            } else {
                "--machine-events --stop-on-stdin-close".to_string()
            }
        );
        let mut hbody = facts.iter().map(|l| html::say(l, "").0).collect::<String>();
        hbody.push_str(&format!("<p>The command: <span class=\"m\">{}</span></p>", esc(&cmd)));
        let mut fields = vec![(take_key.as_str(), "root")];
        if plan.release_reinstall {
            fields.push(("reinstall", "1"));
        }
        return Html(format!(
            "<div class=\"stack\">\
               {}\
               {}\
               {}\
               <div class=\"row foot\">\
                 <a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>\
                 {}\
               </div>\
             </div>",
            html::head_text(
                &format!("Overwrite {other}?"),
                &format!("recab cannot tell what {other} has of its own. Copying {booted} to {other} overwrites what is in {other}."),
                &[]
            ).0,
            release::bands(s, None).0,
            html::panel(Some("What happens"), "plain", &Html(hbody)).0,
            html::form_button(go_url, &format!("Overwrite {other}"), true, false, &fields, "#slot").0
        ));
    }

    let pick_of = |id: &str| plan.picks.get(id).map(String::as_str).unwrap_or(booted);
    let mut full = 0usize;
    let mut ring = 0usize;
    for item in &plan.items {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let fate = item.get("fate").and_then(Value::as_str).unwrap_or("");
        let own = fate == "put_back" || (fate == "clash" && pick_of(id) != booted);
        if own { ring += 1; } else { full += 1; }
    }

    let mut clash_html = String::new();
    let mut take_a = Vec::new();
    let mut take_b = Vec::new();
    for id in &plan.clashes {
        if pick_of(id) == "A" { take_a.push(id.clone()); } else { take_b.push(id.clone()); }
    }
    for item in plan.items.iter().filter(|i| i.get("fate").and_then(Value::as_str) == Some("clash")) {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let name = release::change_name(item);
        let by_hand = item.get("by_hand").and_then(Value::as_bool) == Some(true);
        let clash = item.get("clash");
        let mut lines: Vec<(String, String)> = Vec::new();
        let mut choices = format!("<fieldset class=\"keep\"><legend>Keep one:<span class=\"vh\"> {}</span></legend>", esc(&name));
        for letter in [booted, other] {
            let side = clash.and_then(|c| c.get(letter));
            let side_words = match side {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Object(o)) => o
                    .get("version")
                    .or_else(|| o.get("description"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                _ => String::new(),
            };
            if let Some(arr) = side.and_then(|v| v.get("lines")).and_then(Value::as_array) {
                for l in arr.iter().filter_map(Value::as_str) {
                    lines.push((letter.to_string(), l.to_string()));
                }
            }
            let checked = if pick_of(id) == letter { " checked" } else { "" };
            let lbl = if by_hand || side_words.is_empty() {
                format!("from {letter}")
            } else {
                format!("{side_words} from {letter}")
            };
            choices.push_str(&format!(
                "<label class=\"pick\"><input type=\"radio\" name=\"keep {}\"{checked} hx-post=\"/roots/copy-plan\" hx-target=\"#slot\" hx-vals='{{\"pick_id\":{},\"pick_letter\":{}}}'><span>{}</span></label>",
                esc(id),
                esc(&serde_json::to_string(id).unwrap_or_else(|_| "\"\"".to_string())),
                esc(&serde_json::to_string(letter).unwrap_or_else(|_| "\"\"".to_string())),
                esc(&lbl)
            ));
        }
        choices.push_str("</fieldset>");
        let is_open = plan.open.contains(id);
        let toggle = if lines.is_empty() {
            None
        } else {
            Some(Html(format!(
                "<button class=\"b\" type=\"button\" hx-post=\"/roots/copy-plan\" hx-target=\"#slot\" hx-vals='{{\"toggle_id\":{}}}'>{}</button>",
                esc(&serde_json::to_string(id).unwrap_or_else(|_| "\"\"".to_string())),
                if is_open { "Hide" } else { "Compare" }
            )))
        };
        clash_html.push_str(
            &release::change_row(
                item,
                Some(if by_hand { "changed by hand in both" } else { "changed in both" }),
                "",
                toggle.as_ref(),
                if is_open { Some(&lines) } else { None },
                Some(&Html(choices)),
            )
            .0,
        );
    }

    let mut rest_html = String::new();
    for (fate, where_lbl) in [
        ("put_back", format!("Only in {other}")),
        ("copied", format!("Copied from {booted}")),
        ("same", "The same in both".to_string()),
    ] {
        for item in plan.items.iter().filter(|i| i.get("fate").and_then(Value::as_str) == Some(fate)) {
            rest_html.push_str(&release::change_row(item, None, &where_lbl, None, None, None).0);
        }
    }

    let mut cmd_parts = vec!["sudo".to_string(), "recab".to_string(), if is_release { "update" } else { "copy" }.to_string()];
    for id in &take_a { cmd_parts.push(format!("--take A {id}")); }
    for id in &take_b { cmd_parts.push(format!("--take B {id}")); }
    if is_release {
        if plan.release_reinstall { cmd_parts.push("--reinstall".to_string()); }
        cmd_parts.push("--stop-on-stdin-close --json".to_string());
    } else {
        cmd_parts.push("--machine-events --stop-on-stdin-close".to_string());
    }
    let mut hbody = facts.iter().map(|l| html::say(l, "").0).collect::<String>();
    hbody.push_str(&format!("<p>The command: <span class=\"m\">{}</span></p>", esc(&cmd_parts.join(" "))));

    let mut form = format!("<form class=\"inline-form\" hx-post=\"{go_url}\" hx-target=\"#slot\">");
    for id in &take_a { form.push_str(&html::hidden_input("take_a", id).0); }
    for id in &take_b { form.push_str(&html::hidden_input("take_b", id).0); }
    if plan.release_reinstall { form.push_str(&html::hidden_input("reinstall", "1").0); }
    form.push_str(&html::submit_btn(&words_btn, true, false).0);
    form.push_str("</form>");

    Html(format!(
        "<div class=\"stack\">\
           {}\
           {}\
           {}\
           {}\
           {}\
           <div class=\"row foot\"><a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>{form}</div>\
         </div>",
        html::head_text(
            &format!("{booted} and {other} changed the same thing"),
            &format!("Keep one of each. The rest of what {other} has of its own stays."),
            &[]
        ).0,
        release::bands(s, Some((full, ring))).0,
        if clash_html.is_empty() { String::new() } else { format!("<section class=\"panel rows\" aria-label=\"Changed in both\">{clash_html}</section>") },
        if rest_html.is_empty() { String::new() } else { format!("<section class=\"panel rows\" aria-label=\"What goes into the other one\">{rest_html}</section>") },
        html::panel(Some("What happens"), "plain", &Html(hbody)).0,
    ))
}

pub fn reset_ask(session: &Session, req: &http::Request) -> Html {
    let path = req.query_arg("path").unwrap_or("");
    let rel = etc_relative(path);
    let go = html::form_button("/roots/settings-reset", "Use the original", true, false, &[("path", path)], "#slot");
    let cancel = Html::raw("<a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>");
    html::before_page(
        &format!("Use the original of {rel}?"),
        &[
            format!("Your version of {rel} is set aside."),
            "At the next start the file the system ships is used again. Your version is kept in /var/lib/recab/etc/set-aside, not deleted.".to_string(),
            words::admin_line(session).to_string(),
        ],
        &format!("recab settings reset {path}"),
        "Use the original",
        &go,
        &cancel,
    )
}

pub fn restore_ask(session: &Session, req: &http::Request) -> Html {
    let name = req.query_arg("name").unwrap_or("");
    let since = req.query_arg("since").unwrap_or("");
    let go = html::form_button("/roots/settings-restore", "Bring back", true, false, &[("name", name)], "#slot");
    let cancel = Html::raw("<a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Cancel</a>");
    html::before_page(
        "Bring back the settings?",
        &[
            format!("Changes to settings since {since} are given up, a changed password too."),
            "This takes effect at the next start. The settings you have now are set aside, not deleted.".to_string(),
            words::admin_line(session).to_string(),
        ],
        &format!("recab settings restore {name} --yes"),
        "Bring back",
        &go,
        &cancel,
    )
}

pub fn recab_failure_page(title: &str, err: &Failure, offers: &str) -> Html {
    let said = html::refusal_text(err);
    let said = if said.is_empty() { "recab stopped without saying why.".to_string() } else { said };
    let cmd = err.command.as_deref().unwrap_or("");
    let hidden = release::names_command(&said);
    let words = release::without_commands(&said);
    let words = if words.is_empty() {
        "recab did not go on.".to_string()
    } else {
        html::cap(&words)
    };
    let copy = [title, &said, cmd].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n");
    let msg = if hidden { format!("{words} All of it is under Output.") } else { words };
    let body = format!(
        "<p>{}</p><div class=\"row\">{}{offers}<a class=\"b\" href=\"/roots\" hx-get=\"/roots\" hx-target=\"#slot\">Back</a></div>",
        esc(&msg),
        html::copy_for_agent(&copy).0
    );
    let mut out = format!(
        "<div class=\"stack\">{}{}",
        html::head_text(title, "", &[]).0,
        html::panel(Some("What recab said"), "wrong", &Html(body)).0
    );
    if hidden {
        out.push_str("<h2>Output</h2><pre class=\"code\" tabindex=\"0\" aria-label=\"Output\">");
        if !cmd.is_empty() {
            out.push_str(&format!("<span class=\"ln\">$ {}</span>", esc(cmd)));
        }
        for line in said.lines() {
            out.push_str(&format!("<span class=\"ln\">{}</span>", esc(line)));
        }
        out.push_str("</pre>");
    }
    out.push_str("</div>");
    Html(out)
}
