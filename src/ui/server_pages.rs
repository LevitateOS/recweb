//! Server pages: Overview, Services, Logs, Disks, Network, Firewall, Terminal.

use crate::html::{self, esc, url_encode, Html};
use crate::server::{http, Session};
use crate::ui::release;
use crate::wire::Failure;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

const NOT_FILLED: &[&str] = &[
    "tmpfs", "devtmpfs", "ramfs", "overlay", "squashfs", "erofs", "iso9660", "udf",
    "cramfs", "efivarfs", "proc", "sysfs", "cgroup2", "devpts", "securityfs", "debugfs",
    "tracefs", "configfs", "fusectl", "bpf", "pstore", "mqueue", "hugetlbfs", "autofs",
    "binfmt_misc", "nsfs",
];

fn used_part(mount: &Value) -> f64 {
    let used = mount.get("used").and_then(Value::as_f64).unwrap_or(0.0);
    let free = mount.get("free").and_then(Value::as_f64).unwrap_or(0.0);
    let whole = used + free;
    if whole <= 0.0 {
        0.0
    } else {
        (used / whole).clamp(0.0, 1.0)
    }
}

fn used_percent(mount: &Value) -> u32 {
    (used_part(mount) * 100.0).ceil() as u32
}

fn is_filled(mount: &Value) -> bool {
    let size = mount.get("size").and_then(Value::as_u64).unwrap_or(0);
    let ty = mount.get("type").and_then(Value::as_str).unwrap_or("");
    size > 0 && !NOT_FILLED.contains(&ty)
}

fn mount_name(mount: &Value, roots: Option<(&str, &str, &str)>) -> String {
    let target = mount.get("target").and_then(Value::as_str).unwrap_or("");
    match (target, roots) {
        ("/", Some((booted, _, _))) => format!("Root {booted}"),
        ("/", None) => "The running system".to_string(),
        (t, Some((_, other, other_mount))) if !other_mount.is_empty() && t == other_mount => {
            format!("Root {other}")
        }
        ("/boot", Some(_)) => "Boot files".to_string(),
        ("/boot/efi", Some(_)) => "Boot files (/boot/efi)".to_string(),
        (t, _) => t.to_string(),
    }
}

fn roots_of(recab: Option<&Value>) -> Option<(&str, &str, &str)> {
    let s = recab?;
    let booted = s.get("booted").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let other = s.get("other").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let om = s.get("other_mount").and_then(Value::as_str).unwrap_or("");
    Some((booted, other, om))
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

// ------------------------------------------------------------------ /overview

pub fn overview(session: &Session) -> Result<(Html, String, String), Failure> {
    let about = session.ask("system.about", json!({}))?;
    let who = session.ask("system.who", json!({})).ok();
    let disks = session.ask("disks.read", json!({})).ok();
    let network = session.ask("network.read", json!({})).ok();
    let release_known = session.ask("release.known", json!({})).ok();
    let roots_count = about.get("roots").and_then(Value::as_u64).unwrap_or(1) as u8;
    let recab = if roots_count == 2 {
        release::read_recab_status(session.ask("recab.status", json!({})).ok().as_ref()).ok()
    } else {
        None
    };
    let mine = session.ask("recipe.updates", json!({ "place": "me" })).ok();
    let everyone = session.ask("recipe.updates", json!({ "place": "everyone" })).ok();
    let listed = session.ask("runs.list", json!({})).ok();
    let roots = roots_of(recab.as_ref());

    let host = about.get("host").and_then(Value::as_str).unwrap_or("This server");
    let os_part = [
        about.pointer("/os/name").and_then(Value::as_str).unwrap_or(""),
        about.pointer("/os/version").and_then(Value::as_str).unwrap_or(""),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    let kernel = about.get("kernel").and_then(Value::as_str).unwrap_or("");
    let mut clauses = Vec::new();
    if !os_part.is_empty() { clauses.push(os_part); }
    if !kernel.is_empty() { clauses.push(format!("Linux {kernel}")); }
    let uptime = about.get("uptime_secs").and_then(Value::as_u64).unwrap_or(0);
    let detail = format!("{}. Running for {}.", clauses.join(" on "), html::duration(uptime));

    let restart_btn = Html::raw("<button class=\"b\" type=\"button\" hx-get=\"/overview/restart-ask\" hx-target=\"#slot\">Restart…</button>");
    let mut out = format!("<div class=\"stack\">{}", html::head_text(host, &detail, &[restart_btn]).0);

    // Needs panel
    let mut needs: Vec<(String, String, String, String)> = Vec::new();
    let (rstate, installed) = release::release_state(release_known.as_ref());
    let rtarget = if roots_count == 2 { "/roots" } else { "/updater" };
    if let Some(intr) = &rstate.interrupted {
        needs.push((
            "An earlier update did not finish".to_string(),
            format!("Release {} was being installed when it stopped. Until it is finished, some files of this system are new and some are old.", intr.version),
            "See the release".to_string(),
            rtarget.to_string(),
        ));
    }
    if rstate.kind == "failed" {
        needs.push(("The check for updates did not work".to_string(), rstate.error.clone(), "See the release".to_string(), rtarget.to_string()));
    }
    if rstate.kind == "available" && !rstate.version.is_empty() {
        let running = installed.as_ref().map(|i| i.version.as_str()).unwrap_or(&rstate.installed_version);
        let text = if roots_count == 2 {
            match roots {
                Some((b, o, _)) => format!("It goes into {o}. {b}, which you are using, is not changed."),
                None => "It goes into the other root. The one you are using is not changed.".to_string(),
            }
        } else if !running.is_empty() {
            format!("This system runs {running}.")
        } else {
            "It is installed into this system's one root.".to_string()
        };
        if !rstate.unfinished.is_empty() {
            needs.push((
                format!("Release {} is partly installed", rstate.version),
                format!("The system itself is updated. {}", release::unfinished_words(&rstate.unfinished)),
                "See the release".to_string(),
                rtarget.to_string(),
            ));
        } else {
            needs.push((format!("Release {} is available", rstate.version), text, "See the release".to_string(), rtarget.to_string()));
        }
    }
    if !rstate.stale.is_empty() && matches!(rstate.kind, "available" | "up-to-date") {
        needs.push(("The update channel may be out of date".to_string(), rstate.stale.clone(), "See the release".to_string(), rtarget.to_string()));
    }
    if let Some(s) = &recab {
        let b = s.get("booted").and_then(Value::as_str).unwrap_or("A");
        let o = s.get("other").and_then(Value::as_str).unwrap_or("B");
        let startup = s.get("startup").and_then(Value::as_str).unwrap_or("");
        let row = if startup == "held_back" {
            let failed: Vec<String> = s
                .get("new_failures")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(release::service_name)
                .collect();
            Some((
                format!("{b} is running, but not everything started"),
                format!(
                    "{}The next start goes back to {o}, unless you keep {b}.",
                    if failed.is_empty() { String::new() } else { format!("{} did not start. ", html::list_words(&failed)) }
                ),
            ))
        } else if release::not_default(s) && !matches!(startup, "starting" | "restarting") {
            let def = s.get("boot_default").and_then(Value::as_str).unwrap_or(o);
            Some((format!("The next start does not use {b}"), format!("It goes back to {def}, unless you keep {b}.")))
        } else if release::copy_unfinished(s) || s.get("other_bootable").and_then(Value::as_bool) == Some(false) {
            Some((format!("{o} is not finished"), format!("{o} cannot be started. Copy {b} to {o} to finish it.")))
        } else if s.pointer("/settings_set_aside/fstab").is_some_and(|v| !v.is_null() && v != false)
            && s.pointer("/settings_set_aside/this_boot").and_then(Value::as_bool) == Some(true)
        {
            let om = s.get("other_mount").and_then(Value::as_str).unwrap_or("/run/recab/other");
            Some(("Your change to /etc/fstab was set aside".to_string(), format!("Mounts belong to A and B each. Put the line into {om}/etc/fstab and restart into {o}.")))
        } else if matches!(s.get("settings").and_then(Value::as_str), Some("locked" | "temporary")) {
            let locked = s.get("settings").and_then(Value::as_str) == Some("locked");
            let reason = release::without_commands(s.get("settings_reason").and_then(Value::as_str).unwrap_or(""));
            Some((
                if locked { "The settings are locked at this start" } else { "Changes to settings are lost at the next start" }.to_string(),
                if reason.is_empty() { "This start uses the settings the system ships.".to_string() } else { reason },
            ))
        } else if s.get("other_healthy").and_then(Value::as_bool) == Some(false) {
            let p = release::each_without_commands(s.get("other_problems"))
                .into_iter()
                .next()
                .unwrap_or_else(|| "Its checks found a problem.".to_string());
            Some((format!("{o} should not be started"), p))
        } else if s.get("relation").and_then(Value::as_str) == Some("unknown") {
            Some(("recab cannot tell how A and B compare".to_string(), "See A and B for what it knows and what you can do.".to_string()))
        } else {
            let its = release::changes_of(s, o);
            let mine_c = release::changes_of(s, b);
            if !its.is_empty() && !mine_c.is_empty() {
                Some((
                    "A and B each have changes the other does not".to_string(),
                    if release::holds_release(&its) {
                        format!("{o} holds another release, waiting to be started. Copying {b} to {o} removes that release.")
                    } else {
                        format!("Copying {b} to {o} can keep what only {o} has.")
                    },
                ))
            } else if !its.is_empty() {
                Some((
                    format!("{o} has {} to try", release::changes_words(its.len())),
                    format!("Restart to use {o}. {}", release::goes_back_by_itself(o, b)),
                ))
            } else {
                None
            }
        };
        if let Some((t, d)) = row {
            needs.push((t, d, "See A and B".to_string(), "/roots".to_string()));
        }
    }
    let upd_count = [mine.as_ref(), everyone.as_ref()]
        .into_iter()
        .flatten()
        .filter_map(|v| v.get("updates").and_then(Value::as_array).map(Vec::len))
        .sum::<usize>();
    if upd_count > 0 {
        needs.push((
            format!("{} can be updated now", html::counted(upd_count, "program", "programs")),
            "The recipes name a newer version.".to_string(),
            "Show what is installed".to_string(),
            "/installed".to_string(),
        ));
    }
    for unit in about.get("failed").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        needs.push((
            format!("{unit} failed"),
            "The service is not running. Its log says what stopped it.".to_string(),
            "Open its log".to_string(),
            format!("/logs?unit={}", url_encode(unit)),
        ));
    }
    if let Some(mounts) = disks.as_ref().and_then(|d| d.get("mounts")).and_then(Value::as_array) {
        for m in mounts.iter().filter(|m| is_filled(m) && used_part(m) >= 0.9) {
            let free = m.get("free").and_then(Value::as_u64).unwrap_or(0);
            let size = m.get("size").and_then(Value::as_u64).unwrap_or(0);
            needs.push((
                format!("{} is {}% full", mount_name(m, roots), used_percent(m)),
                format!("{} left of {}.", html::bytes(free), html::bytes(size)),
                "See the disks".to_string(),
                "/disks".to_string(),
            ));
        }
    }
    if !needs.is_empty() {
        out.push_str(&render_needs_panel(None, &needs).0);
    }

    // In use now + This server facts
    let mut use_html = String::new();
    let mem_total = about.pointer("/memory/total").and_then(Value::as_u64).unwrap_or(0);
    if mem_total > 0 {
        let avail = about.pointer("/memory/available").and_then(Value::as_u64).unwrap_or(0);
        let used = mem_total.saturating_sub(avail);
        use_html.push_str(&bar_line("Memory", &format!("{} of {}", html::bytes(used), html::bytes(mem_total)), used as f64 / mem_total as f64, false));
    }
    if let Some(mounts) = disks.as_ref().and_then(|d| d.get("mounts")).and_then(Value::as_array) {
        if let Some(base) = mounts.iter().find(|m| m.get("target").and_then(Value::as_str) == Some("/") && m.get("used").is_some()) {
            let p = used_part(base);
            use_html.push_str(&bar_line(
                &mount_name(base, roots),
                &format!("{} of {}", html::bytes(base.get("used").and_then(Value::as_u64).unwrap_or(0)), html::bytes(base.get("size").and_then(Value::as_u64).unwrap_or(0))),
                p,
                p >= 0.9,
            ));
        }
        let mut filled: Vec<&Value> = mounts.iter().filter(|m| is_filled(m) && m.get("target").and_then(Value::as_str) != Some("/") && m.get("used").is_some()).collect();
        filled.sort_by(|a, b| used_part(b).total_cmp(&used_part(a)));
        if let Some(fullest) = filled.first() {
            let p = used_part(fullest);
            use_html.push_str(&bar_line(
                &mount_name(fullest, roots),
                &format!("{} of {}", html::bytes(fullest.get("used").and_then(Value::as_u64).unwrap_or(0)), html::bytes(fullest.get("size").and_then(Value::as_u64).unwrap_or(0))),
                p,
                p >= 0.9,
            ));
        }
    }
    let addr = network_address(network.as_ref());
    let load_str = about
        .get("load")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_f64)
                .map(|v| format!("{v:.2}"))
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_else(|| "—".to_string());
    let signed_in = match who.as_ref().and_then(|w| w.get("others")).and_then(Value::as_array) {
        None => "Could not be told".to_string(),
        Some(arr) if arr.is_empty() => "No one".to_string(),
        Some(arr) => {
            let items: Vec<String> = arr
                .iter()
                .map(|o| {
                    let u = o.get("user").and_then(Value::as_str).unwrap_or("");
                    let f = o.get("from").and_then(Value::as_str).unwrap_or("");
                    if f.is_empty() { u.to_string() } else { format!("{u}, from {f}") }
                })
                .collect();
            html::list_words(&items)
        }
    };
    let mut fact_rows = vec![
        ("Processor", Html::text(&about.get("cpus").and_then(Value::as_u64).map(|c| format!("{c} cores")).unwrap_or_else(|| "—".to_string()))),
        ("Memory", Html::text(&if mem_total > 0 { html::bytes(mem_total) } else { "—".to_string() })),
        ("Swap", Html::text(&about.pointer("/swap/total").and_then(Value::as_u64).filter(|&s| s > 0).map(html::bytes).unwrap_or_else(|| "None".to_string()))),
    ];
    if !addr.is_empty() {
        fact_rows.push(("Address", Html::text(&addr)));
    }
    fact_rows.push(("Load", Html::text(&load_str)));
    fact_rows.push(("Signed in", Html::text(&signed_in)));

    out.push_str(&format!(
        "<div class=\"two\">{}{}</div>",
        html::panel(Some("In use now"), "plain", &Html(use_html)).0,
        html::panel(Some("This server"), "plain", &html::facts(&fact_rows)).0
    ));

    // Past runs
    let past: Vec<&Value> = listed
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| r.get("running").and_then(Value::as_bool) != Some(true))
        .take(3)
        .collect();
    if !past.is_empty() {
        let rows: Vec<(String, String, String, String)> = past
            .iter()
            .map(|r| {
                let id = r.get("id").and_then(Value::as_str).unwrap_or("");
                let title = html::unqualified(
                    r.get("title")
                        .and_then(Value::as_str)
                        .or_else(|| r.get("op").and_then(Value::as_str))
                        .unwrap_or(id),
                );
                let end = r.get("end").filter(|v| v.is_object());
                let outcome = match end {
                    None => "Cut off",
                    Some(e) => {
                        let code = e.get("code").and_then(Value::as_i64);
                        let sig = e.get("signal").and_then(Value::as_i64);
                        if code.is_none() && sig.is_none() {
                            "Cut off"
                        } else if code == Some(0) {
                            "Finished"
                        } else if matches!(code, Some(143 | 23))
                            || sig == Some(15)
                            || e.pointer("/answer/stopped").and_then(Value::as_bool) == Some(true)
                        {
                            "Stopped"
                        } else {
                            "Did not work"
                        }
                    }
                };
                let ts = end
                    .and_then(|e| e.get("ended").and_then(Value::as_u64))
                    .or_else(|| r.get("started").and_then(Value::as_u64))
                    .unwrap_or(0);
                let when_label = if end.is_some() { "Ended" } else { "Started" };
                (
                    title,
                    format!("{outcome}. {when_label} {}.", html::when(ts)),
                    "Open".to_string(),
                    format!("/run/{id}"),
                )
            })
            .collect();
        out.push_str(&render_needs_panel(Some("Last changes"), &rows).0);
    }

    out.push_str("</div>");
    Ok((Html(out), host.to_string(), format!("Read at {}", html::clock_hm(crate::session::unix_secs()))))
}

pub fn overview_restart_ask(session: &Session) -> Html {
    let about = session.ask("system.about", json!({})).ok();
    let single = about.as_ref().and_then(|a| a.get("roots")).and_then(Value::as_u64) != Some(2);
    let recab = if single {
        None
    } else {
        release::read_recab_status(session.ask("recab.status", json!({})).ok().as_ref()).ok()
    };
    let go = html::form_button("/system/restart", "Restart now", true, false, &[], "#slot");
    let cancel = Html::raw("<a class=\"b\" href=\"/overview\" hx-get=\"/overview\" hx-target=\"#slot\">Cancel</a>");
    release::ask_restart_page(
        session,
        &release::RestartAskOpts {
            status: recab.as_ref(),
            single_root: single,
            note: &[],
            title: "Restart now?",
            command: "reboot",
            go_label: "Restart now",
            go_html: &go,
            cancel_html: &cancel,
        },
    )
}

fn render_needs_panel(title: Option<&str>, rows: &[(String, String, String, String)]) -> Html {
    let mut out = String::from("<section class=\"panel rows\">");
    if let Some(t) = title {
        out.push_str(&format!("<h2>{}</h2>", esc(t)));
    }
    for (t, d, btn, href) in rows {
        out.push_str(&format!(
            "<div class=\"r need\"><div><strong>{}</strong><small>{}</small></div><span class=\"end\"><a class=\"b\" href=\"{}\" hx-get=\"{}\" hx-target=\"#slot\" hx-push-url=\"true\">{}</a></span></div>",
            esc(t),
            esc(d),
            esc(href),
            esc(href),
            esc(btn)
        ));
    }
    out.push_str("</section>");
    Html(out)
}

fn bar_line(name: &str, amount: &str, value: f64, warn: bool) -> String {
    format!(
        "<div style=\"display:flex;flex-direction:column;gap:5px;width:100%\"><div class=\"row\"><span>{}</span><span class=\"sp\"></span><span class=\"dim\">{}</span></div>{}</div>",
        esc(name),
        esc(amount),
        html::bar(value, warn).0
    )
}

fn network_address(network: Option<&Value>) -> String {
    let Some(links) = network.and_then(|n| n.get("links")).and_then(Value::as_array) else {
        return String::new();
    };
    let real: Vec<&Value> = links
        .iter()
        .filter(|l| l.get("name").and_then(Value::as_str) != Some("lo"))
        .collect();
    for l in &real {
        for addr in l.get("addresses").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if addr.contains('.') {
                return addr.split('/').next().unwrap_or(addr).to_string();
            }
        }
    }
    for l in &real {
        if let Some(first) = l.get("addresses").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str) {
            return first.split('/').next().unwrap_or(first).to_string();
        }
    }
    String::new()
}

// ------------------------------------------------------------------ /services

fn port_asked(req: &http::Request) -> Option<u16> {
    let host = req.host()?;
    let port = if host.starts_with('[') {
        host.rsplit_once("]:")?.1
    } else {
        host.rsplit_once(':')?.1
    };
    port.parse().ok()
}

pub fn services(session: &Session, req: &http::Request, flash: Option<&str>) -> Result<(Html, String, String), Failure> {
    let mut args = json!({});
    if let Some(port) = port_asked(req) {
        args["port_used"] = json!(port);
    }
    let answer = session.ask("services.list", args)?;
    let q = req.query_arg("q").unwrap_or("").trim();
    let state = req.query_arg("state").unwrap_or("all");
    let content = render_services(&answer, q, state);
    let status = flash.map(str::to_string).unwrap_or_else(|| format!("Read at {}", html::clock_hm(crate::session::unix_secs())));
    Ok((content, "Services".to_string(), status))
}

pub fn services_rows(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let mut args = json!({});
    if let Some(port) = port_asked(req) {
        args["port_used"] = json!(port);
    }
    let answer = session.ask("services.list", args)?;
    let q = req.query_arg("q").unwrap_or("").trim();
    let state = req.query_arg("state").unwrap_or("all");
    Ok(render_services_rows(&answer, q, state))
}

fn render_services(answer: &Value, q: &str, state: &str) -> Html {
    if answer.get("available").and_then(Value::as_bool) == Some(false) {
        let why = answer.get("why").and_then(Value::as_str).unwrap_or("The services of this system could not be read.");
        return Html(format!(
            "<div class=\"stack\">{}{}</div>",
            html::head_text("Services", "", &[]).0,
            html::panel(Some("Services are not available"), "plain", &html::say(why, "")).0
        ));
    }
    let svcs = answer.get("services").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let running = svcs.iter().filter(|s| s.get("active").and_then(Value::as_str) == Some("active")).count();
    let failed = svcs.iter().filter(|s| s.get("active").and_then(Value::as_str) == Some("failed")).count();
    let summary = if failed > 0 {
        format!("{running} running, {failed} failed.")
    } else {
        format!("{running} running.")
    };
    let mut state_opts = String::new();
    for (val, label) in [("all", "All states"), ("running", "Running"), ("failed", "Failed"), ("stopped", "Stopped")] {
        let sel = if state == val { " selected" } else { "" };
        state_opts.push_str(&format!("<option value=\"{val}\"{sel}>{label}</option>"));
    }
    let mut out = format!(
        "<div class=\"stack\">\
           {}\
           <form class=\"row\" hx-get=\"/services/rows\" hx-target=\"#services-rows\" hx-swap=\"outerHTML\" hx-trigger=\"input changed delay:200ms, change, submit\">\
             <input class=\"f\" type=\"search\" name=\"q\" value=\"{}\" aria-label=\"Filter services\" placeholder=\"Filter by name or by what it does\" style=\"flex:1 1 300px\">\
             <select class=\"f grow\" name=\"state\" aria-label=\"State\">{state_opts}</select>\
           </form>",
        html::head_text("Services", &summary, &[]).0,
        esc(q)
    );
    for s in svcs.iter().filter(|s| s.get("active").and_then(Value::as_str) == Some("failed")) {
        let unit = s.get("unit").and_then(Value::as_str).unwrap_or("");
        let desc = s.get("description").and_then(Value::as_str).unwrap_or("The service is not running.");
        let active = s.get("active").and_then(Value::as_str).unwrap_or("");
        let sub = s.get("sub").and_then(Value::as_str).unwrap_or("");
        let enabled = s.get("enabled").and_then(Value::as_str).unwrap_or("");
        let copy = format!("{unit} failed\n{desc}\nstate: {active}/{sub}\nenabled: {enabled}\nNo end status was read: services.list names the state, not the exit code.");
        let log_url = format!("/logs?unit={}", url_encode(unit));
        let body = format!(
            "<div class=\"row\">\
               <div style=\"flex:1 1 320px\"><h2>{} failed</h2><p>{}</p><p class=\"dim\">State {}/{}.</p></div>\
               <a class=\"b\" href=\"{}\" hx-get=\"{}\" hx-target=\"#slot\" hx-push-url=\"true\">Open its log</a>\
               {}\
               {}\
             </div>",
            esc(unit),
            esc(desc),
            esc(active),
            esc(sub),
            esc(&log_url),
            esc(&log_url),
            html::form_button("/services/do", "Start", false, false, &[("action", "start"), ("unit", unit)], "#slot").0,
            html::copy_for_agent(&copy).0
        );
        out.push_str(&html::panel(None, "wrong", &Html(body)).0);
    }
    out.push_str(&render_services_rows(answer, q, state).0);
    out.push_str("</div>");
    Html(out)
}

fn render_services_rows(answer: &Value, q: &str, state: &str) -> Html {
    let svcs = answer.get("services").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let wanted = q.to_ascii_lowercase();
    let shown: Vec<&Value> = svcs
        .iter()
        .filter(|s| {
            let active = s.get("active").and_then(Value::as_str).unwrap_or("");
            if active == "failed" {
                return false;
            }
            let cat = if active == "active" { "running" } else { "stopped" };
            if state != "all" && cat != state {
                return false;
            }
            if wanted.is_empty() {
                return true;
            }
            let unit = s.get("unit").and_then(Value::as_str).unwrap_or("");
            let desc = s.get("description").and_then(Value::as_str).unwrap_or("");
            unit.to_ascii_lowercase().contains(&wanted) || desc.to_ascii_lowercase().contains(&wanted)
        })
        .collect();
    let mut out = String::from("<section id=\"services-rows\" class=\"panel rows\">");
    if shown.is_empty() {
        let msg = if state == "failed" {
            "The failed services are in the panels above."
        } else {
            "Nothing matches these filters."
        };
        out.push_str(&format!("<div class=\"r need\"><div><span class=\"dim\">{msg}</span></div></div>"));
    } else {
        for s in shown {
            let unit = s.get("unit").and_then(Value::as_str).unwrap_or("");
            let short = unit.strip_suffix(".service").unwrap_or(unit);
            let desc = s.get("description").and_then(Value::as_str).unwrap_or("");
            let active = s.get("active").and_then(Value::as_str).unwrap_or("");
            let sub = s.get("sub").and_then(Value::as_str).unwrap_or("");
            let enabled = s.get("enabled").and_then(Value::as_str).unwrap_or("");
            let carries = s.get("carries_page").and_then(Value::as_bool) == Some(true);
            let st_html = match (active, sub) {
                ("failed", _) => "<span class=\"bad\">Failed</span>".to_string(),
                ("active", "exited") => "<span>Finished</span>".to_string(),
                ("active", _) => "<span>Running</span>".to_string(),
                ("inactive", _) => "<span class=\"dim\">Stopped</span>".to_string(),
                ("", _) => "<span class=\"dim\">Unknown</span>".to_string(),
                (other, _) => format!("<span class=\"dim\">{}</span>", esc(other)),
            };
            let en_words = match enabled {
                "enabled" => "At start-up",
                "disabled" => "Not at start-up",
                "static" | "indirect" => "Static",
                _ => "",
            };
            let svc_btn = |action: &str, label: &str| {
                if carries && matches!(action, "stop" | "restart" | "disable") {
                    let ask = format!("/services/ask?action={action}&unit={}", url_encode(unit));
                    format!("<button class=\"b\" type=\"button\" hx-get=\"{}\" hx-target=\"#slot\">{label}</button>", esc(&ask))
                } else {
                    html::form_button("/services/do", label, false, false, &[("action", action), ("unit", unit)], "#slot").0
                }
            };
            let mut acts = String::new();
            if active == "active" {
                acts.push_str(&svc_btn("restart", "Restart"));
                acts.push_str(&svc_btn("stop", "Stop"));
            } else {
                acts.push_str(&svc_btn("start", "Start"));
            }
            if enabled == "enabled" {
                acts.push_str(&svc_btn("disable", "Disable"));
            } else if enabled == "disabled" {
                acts.push_str(&svc_btn("enable", "Enable"));
            }
            out.push_str(&format!(
                "<div class=\"r sv\"><div><strong>{}</strong><small>{}</small></div>{st_html}<span class=\"dim hp\">{en_words}</span><span class=\"end\" style=\"display:flex;gap:6px;flex-wrap:wrap;justify-content:flex-end\">{acts}</span></div>",
                esc(short),
                esc(desc)
            ));
        }
    }
    out.push_str("</section>");
    Html(out)
}

pub fn service_ask(req: &http::Request) -> Html {
    let action = req.query_arg("action").unwrap_or("stop");
    let unit = req.query_arg("unit").unwrap_or("");
    let verb = match action {
        "start" => "Start",
        "stop" => "Stop",
        "restart" => "Restart",
        "enable" => "Enable",
        "disable" => "Disable",
        _ => "Change",
    };
    let mut happens: Vec<String> = match action {
        "stop" => vec![
            "The service stops now. Anything that uses it loses its connection.".to_string(),
            "Changes that have already started are not stopped.".to_string(),
        ],
        "restart" => vec!["The service restarts at once. Anything that uses it loses its connection for a moment.".to_string()],
        "disable" => vec![
            "The service does not start at the next boot.".to_string(),
            "It keeps running now until it is stopped or the server restarts.".to_string(),
        ],
        _ => Vec::new(),
    };
    let carries_note = if unit.contains("recweb") {
        "This console stops answering, including the page you are on. Its socket stays open: opening this address again starts it."
    } else if unit.contains("sshd") || unit.contains("ssh.service") {
        "You may lose the way you reach this server from another computer, including this console opened through an SSH tunnel."
    } else {
        "The page you are using now depends on it."
    };
    happens.push(carries_note.to_string());
    let go = html::form_button("/services/do", &format!("{verb} it"), true, false, &[("action", action), ("unit", unit)], "#slot");
    let cancel = Html::raw("<a class=\"b\" href=\"/services\" hx-get=\"/services\" hx-target=\"#slot\">Cancel</a>");
    html::before_page(
        &format!("{verb} {unit}?"),
        &happens,
        &format!("systemctl {action} -- {unit}"),
        &format!("{verb} it"),
        &go,
        &cancel,
    )
}

// ------------------------------------------------------------------ /logs

const LOG_LEVELS: [&str; 8] = [
    "Emergency", "Alert", "Critical", "Error", "Warning", "Notice", "Info", "Debug",
];

fn logs_args(unit: &str, priority: &str, since: &str, text: &str, extra: &[(&str, &str)]) -> Value {
    let mut obj = json!({});
    if !unit.is_empty() { obj["unit"] = json!(unit); }
    if !text.is_empty() { obj["text"] = json!(text); }
    if priority != "any" {
        if let Ok(n) = priority.parse::<u64>() {
            obj["priority"] = json!(n);
        }
    }
    if since != "any" { obj["since"] = json!(since); }
    for (k, v) in extra {
        obj[*k] = json!(*v);
    }
    obj
}

fn format_log_lines_newest_first(lines: &[Value]) -> String {
    let mut out = String::new();
    let mut last_day = String::new();
    for line in lines.iter().rev() {
        let at = line.get("at").and_then(Value::as_u64).unwrap_or(0);
        let d = html::day(at, false);
        if !d.is_empty() && d != last_day {
            out.push_str(&format!("<span class=\"ln\"><b>{}</b></span>", esc(&d)));
            last_day = d;
        }
        let clock = html::clock_hms(at);
        let pri = line.get("priority").and_then(Value::as_u64).unwrap_or(6) as usize;
        let lvl_html = if pri <= 3 {
            format!("<s>{}</s>", LOG_LEVELS[pri])
        } else if pri == 4 {
            format!("<em>{}</em>", LOG_LEVELS[pri])
        } else {
            String::new()
        };
        let unit = line.get("unit").and_then(Value::as_str).unwrap_or("");
        let unit_html = if unit.is_empty() {
            String::new()
        } else {
            format!("<i>{}: </i>", esc(unit))
        };
        let text = line.get("text").and_then(Value::as_str).unwrap_or("");
        let cursor = line.get("cursor").and_then(Value::as_str).unwrap_or("");
        out.push_str(&format!(
            "<span class=\"ln\" data-cursor=\"{}\"><span class=\"dim\">{clock}</span>  <span style=\"display:inline-block;width:78px\">{lvl_html}</span>{unit_html}{}</span>",
            esc(cursor),
            esc(text)
        ));
    }
    out
}

fn logs_summary(count: usize, unit: &str, since: &str) -> String {
    let sw = match since {
        "-1h" => "an hour ago",
        "yesterday" => "yesterday",
        "boot" => "this start-up",
        "-7 days" => "a week ago",
        _ => "",
    };
    let mut s = format!("{} line{}", count, if count == 1 { "" } else { "s" });
    if !unit.is_empty() { s.push_str(&format!(" from {unit}")); }
    if !sw.is_empty() { s.push_str(&format!(" since {sw}")); }
    s.push_str(". New lines appear at the top.");
    s
}

pub fn logs(session: &Session, req: &http::Request) -> Result<(Html, String, String), Failure> {
    let unit = req.query_arg("unit").unwrap_or("").trim();
    let priority = req.query_arg("priority").unwrap_or("4");
    let since = req.query_arg("since").unwrap_or("yesterday");
    let text = req.query_arg("text").unwrap_or("").trim();
    let answer = session.ask("logs.read", logs_args(unit, priority, since, text, &[]))?;
    Ok((render_logs(&answer, unit, priority, since, text), "Logs".to_string(), format!("Read at {}", html::clock_hm(crate::session::unix_secs()))))
}

pub fn logs_area(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let unit = req.query_arg("unit").unwrap_or("").trim();
    let priority = req.query_arg("priority").unwrap_or("4");
    let since = req.query_arg("since").unwrap_or("yesterday");
    let text = req.query_arg("text").unwrap_or("").trim();
    let answer = session.ask("logs.read", logs_args(unit, priority, since, text, &[]))?;
    Ok(render_logs_area(&answer, unit, priority, since, text, false))
}

pub fn logs_older(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let unit = req.query_arg("unit").unwrap_or("").trim();
    let priority = req.query_arg("priority").unwrap_or("4");
    let since = req.query_arg("since").unwrap_or("yesterday");
    let text = req.query_arg("text").unwrap_or("").trim();
    let before = req.query_arg("before").unwrap_or("");
    let answer = session.ask("logs.read", logs_args(unit, priority, since, text, &[("before", before)]))?;
    let lines = answer.get("lines").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let next_before = lines.first().and_then(|l| l.get("cursor")).and_then(Value::as_str).unwrap_or("");
    let mut out = format_log_lines_newest_first(lines);
    let q_params = format!(
        "unit={}&amp;priority={}&amp;since={}&amp;text={}",
        url_encode(unit), url_encode(priority), url_encode(since), url_encode(text)
    );
    let btn = if next_before.is_empty() {
        "<span id=\"logs-older-slot\" hx-swap-oob=\"outerHTML\"><button class=\"b\" type=\"button\" disabled>Older lines</button></span>".to_string()
    } else {
        format!(
            "<span id=\"logs-older-slot\" hx-swap-oob=\"outerHTML\"><button class=\"b\" type=\"button\" hx-get=\"/logs/older?before={}&amp;{q_params}\" hx-target=\"#log-lines\" hx-swap=\"beforeend\">Older lines</button></span>",
            url_encode(next_before)
        )
    };
    out.push_str(&btn);
    Ok(Html(out))
}

pub fn logs_follow(session: &Session, req: &http::Request) -> Html {
    let unit = req.query_arg("unit").unwrap_or("").trim();
    let priority = req.query_arg("priority").unwrap_or("4");
    let since = req.query_arg("since").unwrap_or("yesterday");
    let text = req.query_arg("text").unwrap_or("").trim();
    let after = req.query_arg("after").unwrap_or("");
    let on = req.query_arg("on") != Some("0");
    let q_params = format!(
        "unit={}&amp;priority={}&amp;since={}&amp;text={}",
        url_encode(unit), url_encode(priority), url_encode(since), url_encode(text)
    );
    if !on {
        return Html(format!(
            "<span id=\"logs-follow-slot\"><button class=\"b\" type=\"button\" hx-get=\"/logs/follow?on=1&amp;after={}&amp;{q_params}\" hx-target=\"#logs-follow-slot\" hx-swap=\"outerHTML\">Follow new lines</button></span>",
            url_encode(after)
        ));
    }
    let _ = session;
    Html(format!(
        "<span id=\"logs-follow-slot\">\
           <button class=\"b\" type=\"button\" hx-get=\"/logs/follow?on=0&amp;after={}&amp;{q_params}\" hx-target=\"#logs-follow-slot\" hx-swap=\"outerHTML\">Stop following</button>\
           <div id=\"log-poll\" hidden data-poll-visible hx-get=\"/logs/poll?after={}&amp;{q_params}\" hx-trigger=\"every 4s\" hx-headers='{{\"X-Recweb-Auto\":\"1\"}}' hx-target=\"#log-lines\" hx-swap=\"afterbegin\"></div>\
         </span>",
        url_encode(after),
        url_encode(after)
    ))
}

pub fn logs_poll(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let unit = req.query_arg("unit").unwrap_or("").trim();
    let priority = req.query_arg("priority").unwrap_or("4");
    let since = req.query_arg("since").unwrap_or("yesterday");
    let text = req.query_arg("text").unwrap_or("").trim();
    let after = req.query_arg("after").unwrap_or("");
    let extra: Vec<(&str, &str)> = if after.is_empty() { vec![] } else { vec![("after", after)] };
    let answer = session.ask("logs.read", logs_args(unit, priority, since, text, &extra))?;
    let lines = answer.get("lines").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let next_after = answer
        .get("read_to")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| lines.last().and_then(|l| l.get("cursor")).and_then(Value::as_str))
        .unwrap_or(after);
    let q_params = format!(
        "unit={}&amp;priority={}&amp;since={}&amp;text={}",
        url_encode(unit), url_encode(priority), url_encode(since), url_encode(text)
    );
    let mut out = if lines.is_empty() {
        String::new()
    } else {
        format_log_lines_newest_first(lines)
    };
    out.push_str(&format!(
        "<div id=\"log-poll\" hidden data-poll-visible hx-swap-oob=\"outerHTML\" hx-get=\"/logs/poll?after={}&amp;{q_params}\" hx-trigger=\"every 4s\" hx-headers='{{\"X-Recweb-Auto\":\"1\"}}' hx-target=\"#log-lines\" hx-swap=\"afterbegin\"></div>",
        url_encode(next_after)
    ));
    Ok(Html(out))
}

fn render_logs(answer: &Value, unit: &str, priority: &str, since: &str, text: &str) -> Html {
    let available = answer.get("available").and_then(Value::as_bool) != Some(false);
    let lines = answer.get("lines").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let actions: Vec<Html> = if available {
        vec![
            Html::raw("<button class=\"b\" type=\"button\" data-download-from=\"#log-lines\" data-download-name=\"recweb-logs.txt\">Save as a file</button>"),
            Html::raw("<button class=\"b\" type=\"button\" data-copy-from=\"#log-lines\">Copy for agent</button>"),
        ]
    } else {
        Vec::new()
    };
    let summary_text = if available {
        logs_summary(lines.len(), unit, since)
    } else {
        "The journal could not be read.".to_string()
    };
    let summary_p = Html(format!("<p id=\"log-summary\">{}</p>", esc(&summary_text)));
    let mut out = format!("<div class=\"stack\">{}", html::head("Logs", Some(&summary_p), &actions).0);
    if !available {
        let why = answer.get("why").and_then(Value::as_str).unwrap_or("journalctl could not be read.");
        out.push_str(&html::panel(Some("The journal is not available"), "plain", &html::say(why, "")).0);
        out.push_str("</div>");
        return Html(out);
    }

    let mut pri_opts = String::new();
    for (v, l) in [("3", "Error"), ("4", "Warning"), ("any", "Everything")] {
        let sel = if priority == v { " selected" } else { "" };
        pri_opts.push_str(&format!("<option value=\"{v}\"{sel}>{l}</option>"));
    }
    let mut since_opts = String::new();
    for (v, l) in [("-1h", "An hour ago"), ("yesterday", "Yesterday"), ("boot", "This start-up"), ("-7 days", "A week ago"), ("any", "Everything")] {
        let sel = if since == v { " selected" } else { "" };
        since_opts.push_str(&format!("<option value=\"{v}\"{sel}>{l}</option>"));
    }
    out.push_str(&format!(
        "<form class=\"row\" style=\"align-items:flex-end\" hx-get=\"/logs/area\" hx-target=\"#logs-area\" hx-swap=\"outerHTML\" hx-trigger=\"input changed delay:400ms, change, submit\">\
           <label class=\"lab\" style=\"flex:1 1 220px\">Service<input class=\"f\" type=\"text\" name=\"unit\" value=\"{}\" aria-label=\"Service\"></label>\
           <label class=\"lab\" style=\"flex:0 1 140px\">At least<select class=\"f\" name=\"priority\" aria-label=\"At least\">{pri_opts}</select></label>\
           <label class=\"lab\" style=\"flex:0 1 150px\">Since<select class=\"f\" name=\"since\" aria-label=\"Since\">{since_opts}</select></label>\
           <label class=\"lab\" style=\"flex:1 1 220px\">Containing<input class=\"f\" type=\"search\" name=\"text\" value=\"{}\" aria-label=\"Containing\" placeholder=\"Any text\"></label>\
         </form>",
        esc(unit),
        esc(text)
    ));
    out.push_str(&render_logs_area(answer, unit, priority, since, text, false).0);
    out.push_str("</div>");
    Html(out)
}

fn render_logs_area(answer: &Value, unit: &str, priority: &str, since: &str, text: &str, _oob: bool) -> Html {
    let available = answer.get("available").and_then(Value::as_bool) != Some(false);
    let partial = answer.get("partial").and_then(Value::as_bool) == Some(true);
    let lines = answer.get("lines").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let oldest = lines.first().and_then(|l| l.get("cursor")).and_then(Value::as_str).unwrap_or("");
    let newest = answer
        .get("read_to")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| lines.last().and_then(|l| l.get("cursor")).and_then(Value::as_str))
        .unwrap_or("");
    let body = if !available {
        format!("<span class=\"ln\"><span class=\"dim\">{}</span></span>", esc(answer.get("why").and_then(Value::as_str).unwrap_or("The journal is not available.")))
    } else if lines.is_empty() {
        "<span class=\"ln\"><span class=\"dim\">Nothing in the journal matches these filters.</span></span>".to_string()
    } else {
        format_log_lines_newest_first(lines)
    };
    let q_params = format!(
        "unit={}&amp;priority={}&amp;since={}&amp;text={}",
        url_encode(unit), url_encode(priority), url_encode(since), url_encode(text)
    );
    let partial_html = if partial {
        "<p class=\"dim\">You see fewer lines than an administrator sees. Turn on administrator access to read them all.</p>"
    } else {
        ""
    };
    let older_btn = if oldest.is_empty() {
        "<span id=\"logs-older-slot\"><button class=\"b\" type=\"button\" disabled>Older lines</button></span>".to_string()
    } else {
        format!(
            "<span id=\"logs-older-slot\"><button class=\"b\" type=\"button\" hx-get=\"/logs/older?before={}&amp;{q_params}\" hx-target=\"#log-lines\" hx-swap=\"beforeend\">Older lines</button></span>",
            url_encode(oldest)
        )
    };
    Html(format!(
        "<div id=\"logs-area\" class=\"stack\">\
           {partial_html}\
           <pre id=\"log-lines\" class=\"code\" style=\"min-height:420px\" tabindex=\"0\" aria-label=\"Log lines\">{body}</pre>\
           <div class=\"row\">{older_btn}<span class=\"sp\"></span><span id=\"logs-follow-slot\"><button class=\"b\" type=\"button\" hx-get=\"/logs/follow?on=1&amp;after={}&amp;{q_params}\" hx-target=\"#logs-follow-slot\" hx-swap=\"outerHTML\">Follow new lines</button></span></div>\
           <p id=\"log-summary\" hx-swap-oob=\"outerHTML\">{}</p>\
         </div>",
        url_encode(newest),
        esc(&logs_summary(lines.len(), unit, since))
    ))
}

// ------------------------------------------------------------------ /disks

pub fn disks(session: &Session) -> Result<(Html, String, String), Failure> {
    let disks = session.ask("disks.read", json!({}))?;
    let about = session.ask("system.about", json!({})).ok();
    let recab = if about.as_ref().and_then(|a| a.get("roots")).and_then(Value::as_u64) == Some(2) {
        release::read_recab_status(session.ask("recab.status", json!({})).ok().as_ref()).ok()
    } else {
        None
    };
    let roots = roots_of(recab.as_ref());
    let mounts: Vec<&Value> = disks
        .get("mounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| !NOT_FILLED.contains(&m.get("type").and_then(Value::as_str).unwrap_or("")))
        .collect();

    let raw_devs = disks
        .get("disks")
        .and_then(|d| if d.is_array() { d.as_array() } else { d.get("blockdevices").and_then(Value::as_array) });
    let mut disk_list: Vec<(String, u64, HashSet<String>)> = Vec::new();
    for dev in raw_devs.into_iter().flatten() {
        if dev.get("type").and_then(Value::as_str) != Some("disk") {
            continue;
        }
        let dname = dev.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let dsize = dev.get("size").and_then(Value::as_u64).unwrap_or(0);
        let mut names = HashSet::new();
        fn walk(node: &Value, names: &mut HashSet<String>) {
            if let Some(n) = node.get("name").and_then(Value::as_str) {
                names.insert(n.to_string());
            }
            for child in node.get("children").and_then(Value::as_array).into_iter().flatten() {
                walk(child, names);
            }
        }
        walk(dev, &mut names);
        disk_list.push((dname, dsize, names));
    }

    let mut groups: BTreeMap<String, (u64, Vec<&Value>)> = BTreeMap::new();
    let mut other: Vec<&Value> = Vec::new();
    for m in &mounts {
        let src = basename(m.get("source").and_then(Value::as_str).unwrap_or(""));
        if let Some((dname, dsize, _)) = disk_list.iter().find(|(_, _, names)| names.contains(src)) {
            groups.entry(dname.clone()).or_insert((*dsize, Vec::new())).1.push(*m);
        } else {
            other.push(*m);
        }
    }

    let detail = format!(
        "{}, {}.",
        html::counted(groups.len(), "disk", "disks"),
        html::counted(mounts.len(), "mounted filesystem", "mounted filesystems")
    );
    let mut out = format!("<div class=\"stack\">{}", html::head_text("Disks", &detail, &[]).0);
    if let Some(why) = disks.get("why").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let sized = mounts.iter().any(|m| m.get("used").is_some());
        let what = if sized { "The disks could not be listed" } else { "How full the disks are could not be read" };
        out.push_str(&format!("<p class=\"dim\">{what}: {}</p>", esc(why)));
    } else if groups.is_empty() && other.is_empty() {
        out.push_str("<p class=\"dim\">No mounted filesystems were read.</p>");
    }

    let disk_row = |m: &Value| {
        let frac = used_part(m);
        let src = basename(m.get("source").and_then(Value::as_str).unwrap_or(""));
        let ty = m.get("type").and_then(Value::as_str).unwrap_or("");
        let small = [src, ty].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        let target = m.get("target").and_then(Value::as_str).unwrap_or("");
        let det = match roots {
            Some(_) if target == "/" => format!("{small}, running"),
            Some((_, _, om)) if !om.is_empty() && target == om => format!("{small}, the other root"),
            _ => small,
        };
        let known = m.get("used").is_some();
        let size = m.get("size").and_then(Value::as_u64).unwrap_or(0);
        let amount = if size > 0 {
            if known {
                format!("{} of {}", html::bytes(m.get("used").and_then(Value::as_u64).unwrap_or(0)), html::bytes(size))
            } else {
                html::bytes(size)
            }
        } else {
            "Size not known".to_string()
        };
        let bar_html = if known { html::bar(frac, frac >= 0.9).0 } else { "<span></span>".to_string() };
        let cls = if frac >= 0.9 { "end warn" } else { "end dim" };
        format!(
            "<div class=\"r disk\"><div><strong>{}</strong><small>{}</small></div>{bar_html}<span class=\"{cls}\">{}</span></div>",
            esc(&mount_name(m, roots)),
            esc(&det),
            esc(&amount)
        )
    };

    for (dname, (dsize, mut in_disk)) in groups {
        let h = if dsize > 0 { format!("{dname} · {}", html::bytes(dsize)) } else { dname };
        out.push_str(&format!("<h2>{}</h2><section class=\"panel rows\">", esc(&h)));
        in_disk.sort_by(|a, b| a.get("target").and_then(Value::as_str).cmp(&b.get("target").and_then(Value::as_str)));
        for m in in_disk {
            out.push_str(&disk_row(m));
        }
        out.push_str("</section>");
    }
    if !other.is_empty() {
        let h = if mounts.len() == other.len() { "Mounted filesystems" } else { "Not on a listed disk" };
        out.push_str(&format!("<h2>{h}</h2><section class=\"panel rows\">"));
        other.sort_by(|a, b| a.get("target").and_then(Value::as_str).cmp(&b.get("target").and_then(Value::as_str)));
        for m in other {
            out.push_str(&disk_row(m));
        }
        out.push_str("</section>");
    }
    out.push_str("<p class=\"dim\">What Recipe keeps on this server is under Recipe, <a class=\"l\" href=\"/storage\" hx-get=\"/storage\" hx-target=\"#slot\" hx-push-url=\"true\">Storage</a>.</p></div>");
    Ok((Html(out), "Disks".to_string(), format!("Read at {}", html::clock_hm(crate::session::unix_secs()))))
}

// ------------------------------------------------------------------ /network

pub fn network(session: &Session) -> Result<(Html, String, String), Failure> {
    let answer = session.ask("network.read", json!({}))?;
    let all = answer.get("links").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let mut links: Vec<&Value> = all.iter().filter(|l| l.get("name").and_then(Value::as_str) != Some("lo")).collect();
    links.extend(all.iter().filter(|l| l.get("name").and_then(Value::as_str) == Some("lo")));
    let mut out = format!("<div class=\"stack\">{}<h2>Connections</h2>", html::head_text("Network", "", &[]).0);
    if links.is_empty() {
        let why = answer.get("links_why").and_then(Value::as_str).unwrap_or("ip reported no links.");
        out.push_str(&html::panel(Some("No connections were read"), "plain", &html::say(why, "")).0);
    } else {
        out.push_str("<section class=\"panel rows\">");
        for link in links {
            let name = link.get("name").and_then(Value::as_str).unwrap_or("");
            let state = link.get("state").and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
            let addrs: Vec<&str> = link.get("addresses").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect();
            let routable: Vec<&str> = addrs.iter().copied().filter(|a| !a.starts_with("fe80:") && !a.starts_with("FE80:")).collect();
            let shown = if routable.is_empty() { &addrs } else { &routable };
            let detail = if shown.is_empty() {
                link.get("mac").and_then(Value::as_str).unwrap_or("No address").to_string()
            } else {
                html::list_words(shown)
            };
            let state_html = if name == "lo" {
                "<span class=\"dim\">Inside this computer</span>"
            } else if state == "UP" {
                "<span>Connected</span>"
            } else if state == "DOWN" {
                "<span class=\"dim\">Not connected</span>"
            } else if state == "UNKNOWN" && !addrs.is_empty() {
                "<span>On</span>"
            } else {
                "<span class=\"dim\">Unknown</span>"
            };
            out.push_str(&format!(
                "<div class=\"r need\"><div><strong>{}</strong><small>{}</small></div><span class=\"end\">{state_html}</span></div>",
                esc(name),
                esc(&detail)
            ));
        }
        out.push_str("</section>");
    }
    out.push_str("</div>");
    Ok((Html(out), "Network".to_string(), format!("Read at {}", html::clock_hm(crate::session::unix_secs()))))
}

// ------------------------------------------------------------------ /firewall

fn fw_from_words(from: Option<&Value>) -> String {
    match from {
        Some(Value::Array(arr)) => {
            let items: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
            format!("Only {}", items.join(", "))
        }
        Some(Value::String(s)) if s == "multicast" => "Discovery on the network".to_string(),
        Some(Value::String(s)) if s == "private" => "Private addresses".to_string(),
        Some(Value::String(s)) if s == "anywhere" => "Everyone".to_string(),
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn fw_next_list(next: Option<&Value>) -> String {
    let Some(arr) = next.and_then(Value::as_array).filter(|a| !a.is_empty()) else {
        return String::new();
    };
    let mut out = String::from("<ul class=\"say\">");
    for step in arr {
        let say = step.get("say").and_then(Value::as_str).unwrap_or("");
        let cmd = step.get("command").and_then(Value::as_str).unwrap_or("");
        out.push_str("<li>");
        out.push_str(&esc(say));
        if !cmd.is_empty() {
            out.push_str(&format!(" <span class=\"m\">{}</span>", esc(cmd)));
        }
        out.push_str("</li>");
    }
    out.push_str("</ul>");
    out
}

fn fw_failed_panel(err: &Failure, extra_btns: &str) -> Html {
    let copy = html::failure_agent_text(err);
    let body = format!(
        "<p>{}</p><div class=\"row\">{}{extra_btns}</div>",
        esc(&html::refusal_text(err)),
        html::copy_for_agent(&copy).0
    );
    html::panel(None, "wrong", &Html(body))
}

fn fw_quoted(word: &str) -> String {
    if !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./,:=-".contains(&b))
    {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

fn fw_command(action: &str, port: &str, from: Option<&Value>, why: Option<&str>) -> String {
    let mut words = vec!["recfirewall".to_string(), "change".to_string(), action.to_string(), fw_quoted(port)];
    if let Some(f) = from {
        let val = match f {
            Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(","),
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        words.push(format!("--from={}", fw_quoted(&val)));
    }
    if let Some(w) = why.filter(|s| !s.is_empty()) {
        words.push(format!("--why={}", fw_quoted(w)));
    }
    words.join(" ")
}

fn carries_page_port(req: &http::Request, secure: bool, port: &str) -> bool {
    let Some((range, proto)) = port.split_once('/') else {
        return false;
    };
    if proto != "tcp" {
        return false;
    }
    let here = port_asked(req).unwrap_or(if secure { 443 } else { 80 });
    match range.split_once('-') {
        Some((a, b)) => match (a.parse::<u16>(), b.parse::<u16>()) {
            (Ok(lo), Ok(hi)) => here >= lo && here <= hi,
            _ => false,
        },
        None => range.parse::<u16>().ok() == Some(here),
    }
}

pub fn firewall(session: &Session) -> Result<(Html, String, String), Failure> {
    let state = match session.ask("firewall.read", json!({})) {
        Ok(v) => v,
        Err(err) => {
            return Ok((
                Html(format!(
                    "<div class=\"stack\">{}{}</div>",
                    html::head_text("Firewall", "", &[]).0,
                    fw_failed_panel(&err, "<button class=\"b\" type=\"button\" hx-get=\"/firewall\" hx-target=\"#slot\">Try again</button>").0
                )),
                "Firewall".to_string(),
                format!("Read at {}", html::clock_hm(crate::session::unix_secs())),
            ));
        }
    };
    let active = state.get("active").and_then(Value::as_str) == Some("matches");
    let mut status_body = format!("<p>{}</p>", esc(state.get("message").and_then(Value::as_str).unwrap_or("")));
    if !active {
        if let Some(r) = state.get("reason").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            status_body.push_str(&format!("<p>{}</p>", esc(r)));
        }
    }
    if let Some(m) = state.pointer("/file_mistake/message").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        status_body.push_str(&format!("<p class=\"bad\">{}</p>", esc(m)));
    }
    for left in state.get("left_from_firewalld").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        status_body.push_str(&format!("<p>{}</p>", esc(left)));
    }
    status_body.push_str(&fw_next_list(state.get("next")));

    let mut out = format!(
        "<div class=\"stack\">{}{}<div id=\"fw-slot\"></div>",
        html::head_text("Firewall", "", &[]).0,
        html::panel(None, if active { "plain" } else { "wrong" }, &Html(status_body)).0
    );

    // Open
    let open = state.get("open").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    out.push_str("<div class=\"row\"><h2>Open</h2><span class=\"sp\"></span><button class=\"b\" type=\"button\" hx-get=\"/firewall/open-form\" hx-target=\"#fw-slot\" hx-swap=\"innerHTML\">Open…</button></div>");
    out.push_str("<section class=\"panel rows\">");
    if open.is_empty() {
        out.push_str("<div class=\"r need\"><div><span class=\"dim\">Nothing is open</span></div></div>");
    } else {
        for each in open {
            let port = each.get("port").and_then(Value::as_str).unwrap_or("");
            let why = each.get("why").and_then(Value::as_str).unwrap_or("");
            let listen = match each.get("listening") {
                Some(Value::Null) => "Nothing uses this now".to_string(),
                Some(Value::String(s)) if s == "unknown" => "A program listens here".to_string(),
                Some(Value::String(s)) => format!("{s} listens here"),
                _ => String::new(),
            };
            let det = [port.to_string(), fw_from_words(each.get("from")), listen]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let close_btn = html::form_button("/firewall/preview", "Close…", false, false, &[("action", "close"), ("port", port)], "#fw-slot");
            out.push_str(&format!(
                "<div class=\"r need\"><div><strong>{}</strong><small>{}</small></div><span class=\"end\">{}</span></div>",
                esc(why), esc(&det), close_btn.0
            ));
        }
    }
    out.push_str("</section>");

    let closed = state.get("listening_but_closed").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    if !closed.is_empty() {
        out.push_str("<h2>Wants to be reached</h2><section class=\"panel rows\">");
        for each in closed {
            let port = each.get("port").and_then(Value::as_str).unwrap_or("");
            let prog = match each.get("program").and_then(Value::as_str).unwrap_or("") {
                "unknown" | "" => "A program",
                other => other,
            };
            out.push_str(&format!(
                "<div class=\"r need\"><div><strong>{}</strong><small>{}</small></div><span class=\"end\"><button class=\"b\" type=\"button\" hx-get=\"/firewall/open-form?preset={}\" hx-target=\"#fw-slot\" hx-swap=\"innerHTML\">Open…</button></span></div>",
                esc(prog), esc(port), url_encode(port)
            ));
        }
        out.push_str("</section>");
    }

    let unseen = if session.admin_on() {
        "Not looked at"
    } else {
        "Not looked at: needs administrator access"
    };
    match state.get("refused_lately") {
        Some(Value::Null) => {
            out.push_str(&format!("<h2>Refused in the last hour</h2><section class=\"panel rows\"><div class=\"r need\"><div><span class=\"dim\">{unseen}</span></div></div></section>"));
        }
        Some(Value::Array(arr)) if !arr.is_empty() => {
            out.push_str("<h2>Refused in the last hour</h2><section class=\"panel rows\">");
            for each in arr {
                let addr = each.get("address").and_then(Value::as_str).unwrap_or("");
                let port = each.get("port").and_then(Value::as_str).unwrap_or("");
                let times = each.get("times").and_then(Value::as_u64).unwrap_or(0);
                let url = format!("/firewall/check?port={}&from={}", url_encode(port), url_encode(addr));
                out.push_str(&format!(
                    "<div class=\"r need\"><div><strong>{}</strong><small>{} · {times} {}</small></div><span class=\"end\"><button class=\"b\" type=\"button\" hx-get=\"{}\" hx-target=\"#fw-check-answer\" hx-swap=\"innerHTML\">Why?</button></span></div>",
                    esc(addr), esc(port), if times == 1 { "time" } else { "times" }, esc(&url)
                ));
            }
            out.push_str("</section>");
        }
        _ => {}
    }

    match state.get("other_rules") {
        Some(Value::Null) => {
            out.push_str(&format!("<h2>Opened by other programs</h2><section class=\"panel rows\"><div class=\"r need\"><div><span class=\"dim\">{unseen}</span></div></div></section>"));
        }
        Some(Value::Array(arr)) => {
            let nonempty: Vec<&Value> = arr.iter().filter(|e| e.get("ports").and_then(Value::as_array).is_some_and(|p| !p.is_empty())).collect();
            if !nonempty.is_empty() {
                out.push_str("<h2>Opened by other programs</h2><section class=\"panel rows\">");
                for each in nonempty {
                    let name = each.get("program").and_then(Value::as_str).or_else(|| each.get("table").and_then(Value::as_str)).unwrap_or("");
                    let ports = each.get("ports").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                    out.push_str(&format!("<div class=\"r need\"><div><strong>{}</strong><small>{}</small></div></div>", esc(name), esc(&ports)));
                }
                out.push_str("</section>");
            }
        }
        _ => {}
    }

    out.push_str(
        "<h2>A device cannot connect</h2>\
         <section class=\"panel\">\
           <form class=\"stack\" hx-get=\"/firewall/check\" hx-target=\"#fw-check-answer\" hx-swap=\"innerHTML\">\
             <label class=\"row\"><span>Port</span><input class=\"f\" type=\"text\" name=\"port\" placeholder=\"8096/tcp\" style=\"flex:1 1 200px\"></label>\
             <label class=\"row\"><span>Address of the device, if you know it</span><input class=\"f\" type=\"text\" name=\"from\" placeholder=\"192.168.1.20\" style=\"flex:1 1 200px\"></label>\
             <div class=\"row\"><button class=\"b p\" type=\"submit\">Check</button></div>\
           </form>\
           <div id=\"fw-check-answer\" role=\"status\"></div>\
         </section></div>",
    );
    Ok((Html(out), "Firewall".to_string(), format!("Read at {}", html::clock_hm(crate::session::unix_secs()))))
}

pub fn firewall_open_form(req: &http::Request) -> Html {
    let preset = req.query_arg("preset").unwrap_or("");
    Html(format!(
        "<section class=\"panel open\">\
           <form class=\"stack\" hx-post=\"/firewall/preview\" hx-target=\"#fw-slot\" hx-swap=\"innerHTML\">\
             <h2>Open a port</h2>\
             <input type=\"hidden\" name=\"action\" value=\"open\">\
             <label class=\"row\"><span>Port</span><input class=\"f\" type=\"text\" name=\"port\" value=\"{}\" placeholder=\"8096/tcp\" style=\"flex:1 1 200px\"></label>\
             <fieldset class=\"fw-from\">\
               <legend>From where</legend>\
               <label class=\"row\"><input type=\"radio\" name=\"from\" value=\"private\"><span>Private addresses: Devices on the network you are in, also in a café</span></label>\
               <label class=\"row\"><input type=\"radio\" name=\"from\" value=\"anywhere\"><span>Everyone: Every network this computer is in, also the internet if it reaches you</span></label>\
               <label class=\"row\"><input type=\"radio\" name=\"from\" value=\"list\"><span>Only these addresses</span></label>\
               <label class=\"row fw-addrs\"><span>Addresses</span><input class=\"f\" type=\"text\" name=\"addresses\" placeholder=\"192.168.1.20, 10.8.0.0/24\" style=\"flex:1 1 200px\"></label>\
             </fieldset>\
             <label class=\"row\"><span>Why</span><input class=\"f\" type=\"text\" name=\"why\" style=\"flex:1 1 200px\"></label>\
             <div class=\"row foot\">\
               <button class=\"b\" type=\"button\" hx-get=\"/ui/empty\" hx-target=\"#fw-slot\" hx-swap=\"innerHTML\">Cancel</button>\
               <button class=\"b p\" type=\"submit\">Continue</button>\
             </div>\
           </form>\
         </section>",
        esc(preset)
    ))
}

pub fn firewall_check(session: &Session, req: &http::Request) -> Html {
    let mut args = json!({});
    if let Some(p) = req.query_arg("port").map(str::trim).filter(|s| !s.is_empty()) {
        args["port"] = json!(p);
    }
    if let Some(f) = req.query_arg("from").map(str::trim).filter(|s| !s.is_empty()) {
        args["from"] = json!(f);
    }
    match session.ask("firewall.check", args) {
        Ok(found) => {
            let msg = found.get("message").and_then(Value::as_str).unwrap_or("");
            let open_btn = if found.get("cause").and_then(Value::as_str) == Some("no_opening") {
                let port = found.get("port").and_then(Value::as_str).unwrap_or("");
                format!(
                    "<div class=\"row\"><button class=\"b\" type=\"button\" hx-get=\"/firewall/open-form?preset={}\" hx-target=\"#fw-slot\" hx-swap=\"innerHTML\">Open…</button></div>",
                    url_encode(port)
                )
            } else {
                String::new()
            };
            Html(format!("<p>{}</p>{open_btn}", esc(msg)))
        }
        Err(err) => fw_failed_panel(&err, ""),
    }
}

pub fn firewall_preview(session: &Session, req: &http::Request, secure: bool) -> (bool, Html) {
    let form = http::parse_form(&req.body);
    let action = form.get("action").map(String::as_str).unwrap_or("open");
    let port = form.get("port").map(|s| s.trim()).unwrap_or("");
    let from_val = match form.get("from").map(String::as_str) {
        Some("list") => {
            let addrs: Vec<String> = form
                .get("addresses")
                .map(String::as_str)
                .unwrap_or("")
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            Some(json!(addrs))
        }
        Some(other) if !other.is_empty() => Some(json!(other)),
        _ => None,
    };
    let why = form.get("why").map(|s| s.trim()).filter(|s| !s.is_empty());

    let mut args = json!({ "action": action, "port": port });
    if let Some(f) = &from_val { args["from"] = f.clone(); }
    if let Some(w) = why { args["why"] = json!(w); }

    let preview = match session.ask("firewall.preview", args) {
        Ok(v) => v,
        Err(err) => {
            return (false, fw_failed_panel(&err, "<button class=\"b\" type=\"button\" hx-get=\"/ui/empty\" hx-target=\"#fw-slot\" hx-swap=\"innerHTML\">Close</button>"));
        }
    };
    let mut happens = vec![preview.get("message").and_then(Value::as_str).unwrap_or("").to_string()];
    if carries_page_port(req, secure, port) {
        happens.push("This page came in on this port.".to_string());
    }
    let close = action == "close";
    let from_json = from_val.as_ref().map(|v| serde_json::to_string(v).unwrap_or_default()).unwrap_or_default();
    let go = html::form_button(
        "/firewall/change",
        if close { "Close it" } else { "Open it" },
        true,
        false,
        &[
            ("action", action),
            ("port", port),
            ("from_json", &from_json),
            ("why", why.unwrap_or("")),
        ],
        "#slot",
    );
    let cancel = Html::raw("<a class=\"b\" href=\"/firewall\" hx-get=\"/firewall\" hx-target=\"#slot\">Cancel</a>");
    let page = html::before_page(
        &format!("{} {port}?", if close { "Close" } else { "Open" }),
        &happens,
        &fw_command(action, port, from_val.as_ref(), why),
        if close { "Close it" } else { "Open it" },
        &go,
        &cancel,
    );
    (true, page)
}

// ------------------------------------------------------------------ /terminal

pub fn terminal(session: &Session) -> (Html, String, String) {
    let html = Html(format!(
        "<div class=\"stack\">\
           {}\
           <div id=\"term-ask\" style=\"display:contents\"></div>\
           <p id=\"term-note\" class=\"dim\" hidden></p>\
           <div id=\"term-box\" class=\"termbox\" data-terminal-box></div>\
         </div>",
        html::head_text(
            "Terminal",
            &format!("A shell as {}. Administrator access does not reach it: use sudo here. Leaving this page ends the shell.", session.user),
            &[
                Html::raw("<button class=\"b\" type=\"button\" data-term-new>New shell</button>"),
                Html::raw("<button class=\"b\" type=\"button\" data-term-close>Close</button>"),
            ]
        )
        .0
    ));
    (html, "Terminal".to_string(), "A shell is open".to_string())
}
