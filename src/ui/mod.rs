//! HTMX-native server-rendered UI router, session UI state, authentication,
//! administrator-access modal with action replay, and live polling.

pub mod layout;
pub mod recipe;
pub mod release;
pub mod roots;
pub mod runs;
pub mod states;
pub mod server_pages;
pub mod updater;
pub mod words;

use crate::html::{self, esc, Html};
use crate::server::{http, signin, status_for, App, Session, Transport};
use crate::wire::{Failure, FailureKind};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::Arc;
use std::thread;

/// Per-session server-side UI cache (dropped automatically when the session ends).
#[derive(Default)]
pub struct UiState {
    pub badge_loaded: bool,
    pub badge_count: usize,
    pub upstream_checked: bool,
    pub upstream_installed: HashMap<String, Value>,
    pub recipe_upstream: HashMap<String, Value>,
    pub recab_full: HashMap<String, Value>,
    pub recab_open: HashSet<String>,
    pub recab_compared: Option<Vec<Value>>,
    pub recab_copy_noted: Option<roots::CopyNoted>,
    pub recab_plan: Option<roots::CopyPlanState>,
    pub run_said: HashMap<String, Vec<Value>>,
    pub runs_seen_ended: HashSet<String>,
}

/// Handle a UI request. Assumes `host_answers` and `same_origin` (for POST)
/// have already been checked by `server::router::handle`.
pub fn handle(
    app: &Arc<App>,
    req: &http::Request,
    conn: &mut Transport,
    session: Option<&Arc<Session>>,
    set_cookie: bool,
    allow_keep_alive: bool,
) -> io::Result<bool> {
    let is_hx = req.is_htmx();
    let keep_alive = allow_keep_alive && req.keep_alive;

    // Sign-in page and submit work without a session.
    if req.path == "/sign-in" {
        let reply = match req.method.as_str() {
            "GET" => {
                if session.is_some() {
                    http::Reply::redirect(302, "/installed".to_string())
                } else {
                    http::Reply::html(200, layout::sign_in_document(app, None).into_string())
                }
            }
            "POST" => handle_sign_in(app, req, conn.peer(), session),
            _ => http::Reply::text(405, "Method not allowed.\n").header("Allow", "GET, POST"),
        };
        http::write_reply_keep_alive(conn, &reply, true, keep_alive)?;
        return Ok(keep_alive);
    }

    // Require session for every other UI route.
    let Some(session) = session else {
        if app.dev {
            let reply = http::Reply::html(
                403,
                "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>recweb</title></head><body><p>Open the address recweb printed when it started.</p></body></html>".to_string(),
            );
            http::write_reply_keep_alive(conn, &reply, true, false)?;
            return Ok(false);
        }
        let reply = if is_hx {
            http::Reply::html(401, String::new()).header("HX-Redirect", "/sign-in")
        } else {
            http::Reply::redirect(302, "/sign-in".to_string())
        };
        http::write_reply_keep_alive(conn, &reply, true, false)?;
        return Ok(false);
    };

    // SSE stream for live runs (writes directly to socket).
    if let Some(id) = run_events_id(&req.path) {
        if req.method != "GET" {
            let reply = http::Reply::text(405, "GET only.\n").header("Allow", "GET");
            http::write_reply(conn, &reply, true)?;
            return Ok(false);
        }
        let from = req.query_arg("from").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        runs::stream_events(conn, session, id, from)?;
        return Ok(false);
    }

    let mut reply = dispatch_signed_in(app, req, session, is_hx && !req.is_hx_history_restore());
    if set_cookie {
        reply = reply.header("Set-Cookie", crate::server::router::make_cookie(app, req, &session.token));
    }
    http::write_reply_keep_alive(conn, &reply, true, keep_alive)?;
    Ok(keep_alive)
}

fn handle_sign_in(
    app: &Arc<App>,
    req: &http::Request,
    peer: Option<std::net::IpAddr>,
    before: Option<&Arc<Session>>,
) -> http::Reply {
    let form = http::parse_form(&req.body);
    let user = form.get("user").map(|s| s.trim()).unwrap_or("");
    let password = form.get("password").map(String::as_str).unwrap_or("");
    match signin::attempt(app, user, password, peer) {
        Ok(session) => {
            if let Some(old) = before.and_then(|b| app.remove(&b.token)) {
                thread::spawn(move || old.link.close());
            }
            let cookie = crate::server::router::make_cookie(app, req, &session.token);
            if req.is_htmx() {
                http::Reply::html(200, String::new())
                    .header("Set-Cookie", cookie)
                    .header("HX-Redirect", "/installed")
            } else {
                http::Reply::redirect(303, "/installed".to_string()).header("Set-Cookie", cookie)
            }
        }
        Err(failure) => {
            let status = if failure.kind == FailureKind::BadPassword {
                401
            } else {
                status_for(&failure)
            };
            let msg = if failure.kind == FailureKind::BadPassword {
                let text = if failure.text.is_empty() {
                    "That password is not right."
                } else {
                    failure.text.as_str()
                };
                format!("{text} recweb cannot sign in an account that has no password, whose password has expired, or that uses a second factor: use SSH or the server's own console to change that, then try again.")
            } else if failure.text.is_empty() {
                "Signing in did not work.".to_string()
            } else {
                failure.text
            };
            if req.is_htmx() {
                http::Reply::html(
                    status,
                    format!("<p id=\"sign-in-error\" class=\"err\" role=\"alert\">{}</p>", esc(&msg)),
                )
            } else {
                http::Reply::html(status, layout::sign_in_document(app, Some(&msg)).into_string())
            }
        }
    }
}

fn render_page_reply(
    app: &App,
    session: &Session,
    partial: bool,
    active_path: &str,
    push_url: Option<&str>,
    res: Result<(Html, String, String), Failure>,
    retry_url: &str,
) -> http::Reply {
    let (content, title, status_text, status_code) = match res {
        Ok((c, t, st)) => (c, t, st, 200),
        Err(err) if err.kind == FailureKind::NeedsAdmin => {
            return needs_admin_reply(session, &err, "GET", retry_url, "", "", "#slot");
        }
        Err(err) => {
            let code = status_for(&err);
            (html::problem_panel(&err, Some(retry_url)), "Problem".to_string(), String::new(), code)
        }
    };
    let opts = layout::ChromeOpts {
        active_path,
        title: &title,
        status_text: &status_text,
        show_again: active_path != "/terminal",
        again_url: retry_url,
    };
    let html = if partial {
        layout::page_fragment(app, session, &opts, &content)
    } else {
        layout::page_document(app, session, &opts, &content)
    };
    let mut reply = http::Reply::html(status_code, html.into_string());
    if partial {
        if let Some(url) = push_url {
            reply = reply.header("HX-Push-Url", url);
        }
    }
    reply
}

fn needs_admin_reply(
    session: &Session,
    err: &Failure,
    method: &str,
    path: &str,
    query: &str,
    body: &str,
    target: &str,
) -> http::Reply {
    clear_admin_if_lost(session, err);
    let retry = layout::RetryAction {
        method,
        path,
        query,
        body,
        target,
    };
    let modal = layout::admin_ask_modal(session, None, Some(&retry));
    http::Reply::html(403, modal.into_string())
        .header("HX-Retarget", "#veil")
        .header("HX-Reswap", "innerHTML")
}

fn run_redirect(app: &Arc<App>, req: &http::Request, session: &Arc<Session>, run_id: &str) -> http::Reply {
    let path = format!("/run/{run_id}");
    if req.is_htmx() {
        match runs::page(session, run_id) {
            Ok((html, title, status_text, active_nav)) => {
                render_page_reply(app, session, true, &active_nav, Some(&path), Ok((html, title, status_text)), &path)
            }
            Err(err) => {
                render_page_reply(app, session, true, "/installed", Some(&path), Err(err), &path)
            }
        }
        .header("HX-Retarget", "#slot")
        .header("HX-Reswap", "innerHTML")
    } else {
        http::Reply::redirect(303, path)
    }
}

fn start_run_reply(
    app: &Arc<App>,
    req: &http::Request,
    session: &Arc<Session>,
    op: &str,
    args: Value,
) -> http::Reply {
    let raw_body = String::from_utf8_lossy(&req.body);
    match session.ask(op, args) {
        Ok(val) => {
            if let Some(id) = val.get("run").and_then(Value::as_str) {
                run_redirect(app, req, session, id)
            } else {
                http::Reply::html(200, html::say("Done.", "").into_string())
            }
        }
        Err(err) if err.kind == FailureKind::NeedsAdmin => {
            needs_admin_reply(session, &err, "POST", &req.path, "", &raw_body, "#slot")
        }
        Err(err) => {
            let panel = if op.starts_with("recab.") {
                roots::recab_failure_page("It did not start", &err, "")
            } else {
                html::problem_panel(&err, None)
            };
            http::Reply::html(status_for(&err), panel.into_string())
        }
    }
}

fn clear_admin_if_lost(session: &Session, err: &Failure) {
    if err.kind == FailureKind::NeedsAdmin && err.command.is_none() {
        if let Ok(mut when) = session.admin.lock() {
            *when = None;
        }
    }
}

fn dispatch_signed_in(
    app: &Arc<App>,
    req: &http::Request,
    session: &Arc<Session>,
    partial: bool,
) -> http::Reply {
    let path = req.path.as_str();
    let method = req.method.as_str();
    let raw_body = String::from_utf8_lossy(&req.body).into_owned();

    match (method, path) {
        // ---- session / chrome / modal routes
        ("POST", "/sign-out") => {
            if app.dev {
                return http::Reply::html(200, String::new()).header("HX-Redirect", "/installed");
            }
            app.remove(&session.token);
            let link = session.link.clone();
            thread::spawn(move || link.close());
            http::Reply::html(200, String::new())
                .header("Set-Cookie", crate::server::router::make_clear_cookie(app, req))
                .header("HX-Redirect", "/sign-in")
        }
        ("GET", "/ui/empty") => http::Reply::html(200, String::new()),
        ("GET", "/ui/admin-ask") => {
            http::Reply::html(200, layout::admin_ask_modal(session, None, None).into_string())
        }
        ("GET", "/ui/admin-off") => http::Reply::html(200, layout::admin_off_modal().into_string()),
        ("POST", "/admin") => handle_admin_on(app, req, session),
        ("POST", "/admin/off") => {
            let _ = session.ask("admin.off", json!({}));
            if let Ok(mut when) = session.admin.lock() {
                *when = None;
            }
            let out = format!(
                "{}{}",
                layout::render_access_btn(session, true).0,
                layout::render_limited_notice(session, true).0
            );
            http::Reply::html(200, out)
        }
        ("GET", "/ui/poll") => handle_poll(app, session),

        // ---- root & Recipe pages
        ("GET", "/") | ("GET", "/installed") => {
            let res = recipe::installed(session, req);
            render_page_reply(app, session, partial, "/installed", Some(&req.target), res, &req.target)
        }
        ("POST", "/installed/upstream") => {
            let res = recipe::installed_upstream(session);
            render_page_reply(app, session, true, "/installed", None, res, "/installed")
        }
        ("GET", "/browse") => {
            let res = recipe::browse(session, req);
            render_page_reply(app, session, partial, "/browse", Some(&req.target), res, &req.target)
        }
        ("GET", "/browse/list") => match recipe::browse_list(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/browse")).into_string()),
        },
        ("GET", p) if p.starts_with("/program/") => {
            let rest = &p["/program/".len()..];
            if let Some(name) = rest.strip_suffix("/source") {
                match recipe::program_source(session, name) {
                    Ok(html) => http::Reply::html(200, html.into_string()),
                    Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, None).into_string()),
                }
            } else {
                let res = recipe::program(session, rest, req);
                let active = format!("/program/{rest}");
                render_page_reply(app, session, partial, &active, Some(&req.target), res, &req.target)
            }
        }
        ("POST", p) if p.starts_with("/program/") && p.ends_with("/upstream") => {
            let name = &p["/program/".len()..p.len() - "/upstream".len()];
            let res = recipe::program_upstream(session, name, req);
            let active = format!("/program/{name}");
            render_page_reply(app, session, true, &active, None, res, &active)
        }
        ("GET", "/sources") => {
            let res = recipe::sources(session, req);
            render_page_reply(app, session, partial, "/sources", Some(&req.target), res, &req.target)
        }
        ("GET", "/sources/remove-ask") => match recipe::source_remove_ask(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/sources")).into_string()),
        },
        ("POST", "/sources/refresh") => {
            let form = http::parse_form(&req.body);
            let mut args = json!({});
            if let Some(src) = form.get("source").filter(|s| !s.is_empty()) {
                args["source"] = json!(src);
            }
            start_run_reply(app, req, session, "recipe.refresh", args)
        }
        ("POST", "/sources/add") => {
            let form = http::parse_form(&req.body);
            let args = if let Some(addr) = form.get("address").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                json!({ "address": addr })
            } else if let Some(folder) = form.get("folder").map(|s| s.trim()).filter(|s| !s.is_empty()) {
                json!({ "folder": folder })
            } else {
                return http::Reply::html(400, html::problem_panel(&Failure::new(FailureKind::BadRequest, "Enter a repository address or folder path."), None).into_string());
            };
            start_run_reply(app, req, session, "recipe.source-add", args)
        }
        ("POST", "/sources/remove") => {
            let form = http::parse_form(&req.body);
            let name = form.get("name").map(String::as_str).unwrap_or("");
            start_run_reply(app, req, session, "recipe.source-remove", json!({ "name": name }))
        }
        ("GET", "/storage") => {
            let res = recipe::storage(session);
            render_page_reply(app, session, partial, "/storage", Some("/storage"), res, "/storage")
        }

        // ---- Recipe actions & confirmations
        ("GET", "/recipe/remove-ask") => match recipe::remove_ask(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, None).into_string()),
        },
        ("GET", "/recipe/cleanup-ask") => match recipe::cleanup_ask(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, None).into_string()),
        },
        ("POST", "/recipe/install") => {
            let form = http::parse_form(&req.body);
            let place = form.get("place").map(String::as_str).unwrap_or("me");
            let name = form.get("name").map(String::as_str).unwrap_or("");
            let mut args = json!({ "place": place, "name": name });
            if place == "me" {
                if let Some(k) = form.get("keep") {
                    args["keep"] = json!(k == "1" || k == "true" || k == "on");
                }
            }
            start_run_reply(app, req, session, "recipe.install", args)
        }
        ("POST", "/recipe/update") => {
            let form = http::parse_form(&req.body);
            let place = form.get("place").map(String::as_str).unwrap_or("me");
            let name = form.get("name").map(String::as_str).unwrap_or("");
            let mut args = json!({ "place": place, "names": [name] });
            if place == "me" {
                if let Some(k) = form.get("keep") {
                    args["keep"] = json!(k == "1" || k == "true" || k == "on");
                }
            }
            start_run_reply(app, req, session, "recipe.update", args)
        }
        ("POST", "/recipe/update-all") => {
            let multi = http::parse_form_multi(&req.body);
            let mut ids = Vec::new();
            for place in ["everyone", "me"] {
                let Some(names) = multi.get(place).filter(|v| !v.is_empty()) else { continue; };
                match session.ask("recipe.update", json!({ "place": place, "names": names })) {
                    Ok(v) => {
                        if let Some(id) = v.get("run").and_then(Value::as_str) {
                            ids.push(id.to_string());
                        }
                    }
                    Err(err) if err.kind == FailureKind::NeedsAdmin => {
                        return needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot");
                    }
                    Err(err) => {
                        return http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/installed")).into_string());
                    }
                }
            }
            if ids.is_empty() {
                http::Reply::html(200, html::say("Nothing to update.", "").into_string())
            } else {
                run_redirect(app, req, session, &ids.join(","))
            }
        }
        ("POST", "/recipe/remove") => {
            let form = http::parse_form(&req.body);
            let place = form.get("place").map(String::as_str).unwrap_or("me");
            let name = form.get("name").map(String::as_str).unwrap_or("");
            let mut args = json!({ "place": place, "name": name });
            if form.get("only_program").map(String::as_str) == Some("1") {
                args["only_program"] = json!(true);
            }
            start_run_reply(app, req, session, "recipe.remove", args)
        }
        ("POST", "/recipe/step") => {
            let form = http::parse_form(&req.body);
            let step = form.get("step").map(String::as_str).unwrap_or("download");
            let name = form.get("name").map(String::as_str).unwrap_or("");
            let op = if step == "build" { "recipe.build" } else { "recipe.download" };
            let mut args = json!({ "name": name });
            if step == "build" {
                if let Some(k) = form.get("keep") {
                    args["keep"] = json!(k == "1" || k == "true" || k == "on");
                }
            }
            start_run_reply(app, req, session, op, args)
        }
        ("POST", "/recipe/cleanup") => {
            let form = http::parse_form(&req.body);
            let mut args = json!({});
            if let Some(n) = form.get("name").filter(|s| !s.is_empty()) { args["name"] = json!(n); }
            if let Some(w) = form.get("what").filter(|s| !s.is_empty()) { args["what"] = json!(w); }
            start_run_reply(app, req, session, "recipe.cleanup", args)
        }
        ("POST", "/recipe/cleanup-logs") => start_run_reply(app, req, session, "recipe.cleanup-logs", json!({})),
        ("POST", "/recipe/remove-image") => start_run_reply(app, req, session, "recipe.remove-image", json!({})),

        // ---- A and B (recab)
        ("GET", "/roots") => {
            if app.facts.roots == 1 {
                let res = updater::page(app, session);
                return render_page_reply(app, session, partial, "/updater", Some("/updater"), res, "/updater");
            }
            let res = roots::page(app, session, req);
            render_page_reply(app, session, partial, "/roots", Some(&req.target), res, &req.target)
        }
        ("POST", "/roots/check") => http::Reply::html(200, roots::check(session).into_string()),
        ("POST", "/roots/look") => match roots::look_changes(session) {
            Ok(()) => {
                let res = roots::page(app, session, req);
                render_page_reply(app, session, true, "/roots", None, res, "/roots")
            }
            Err(err) if err.kind == FailureKind::NeedsAdmin => {
                needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
            }
            Err(err) => {
                clear_admin_if_lost(session, &err);
                http::Reply::html(status_for(&err), roots::recab_failure_page("Could not look at A and B", &err, "").into_string())
            }
        },
        ("POST", "/roots/toggle-files") => {
            let form = http::parse_form(&req.body);
            let key = form.get("key").map(String::as_str).unwrap_or("");
            match roots::toggle_files(session, key) {
                Ok(()) => {
                    let res = roots::page(app, session, req);
                    render_page_reply(app, session, true, "/roots", None, res, "/roots")
                }
                Err(err) if err.kind == FailureKind::NeedsAdmin => {
                    needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
                }
                Err(err) => {
                    clear_admin_if_lost(session, &err);
                    http::Reply::html(status_for(&err), roots::recab_failure_page("Could not look at A and B", &err, "").into_string())
                }
            }
        }
        ("POST", "/roots/compare") => match roots::compare(session) {
            Ok(()) => {
                let res = roots::page(app, session, req);
                render_page_reply(app, session, true, "/roots", None, res, "/roots")
            }
            Err(err) if err.kind == FailureKind::NeedsAdmin => {
                needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
            }
            Err(err) => {
                clear_admin_if_lost(session, &err);
                http::Reply::html(status_for(&err), roots::recab_failure_page("A and B were not compared", &err, "").into_string())
            }
        },
        ("GET", "/roots/warn") => match roots::warn_older(session) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), roots::recab_failure_page("A and B could not be read", &err, "").into_string()),
        },
        ("GET", "/roots/keep-ask") => match roots::keep_ask(session) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), roots::recab_failure_page("A and B could not be read", &err, "").into_string()),
        },
        ("POST", "/roots/keep") => match session.ask("recab.keep", json!({})) {
            Ok(_) => {
                let res = roots::page(app, session, req);
                render_page_reply(app, session, true, "/roots", Some("/roots"), res, "/roots")
            }
            Err(err) if err.kind == FailureKind::NeedsAdmin => {
                needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
            }
            Err(err) => {
                clear_admin_if_lost(session, &err);
                http::Reply::html(status_for(&err), roots::recab_failure_page("The booted root was not kept", &err, "").into_string())
            }
        },
        ("POST", "/roots/boot-other") => {
            let form = http::parse_form(&req.body);
            let mut args = json!({});
            if form.get("cancel").map(String::as_str) == Some("1") { args["cancel"] = json!(true); }
            if form.get("older").map(String::as_str) == Some("1") { args["older"] = json!(true); }
            if form.get("unchecked").map(String::as_str) == Some("1") { args["unchecked"] = json!(true); }
            match session.ask("recab.boot-other", args) {
                Ok(_) => {
                    let res = roots::page(app, session, req);
                    render_page_reply(app, session, true, "/roots", Some("/roots"), res, "/roots")
                }
                Err(err) if err.kind == FailureKind::NeedsAdmin => {
                    needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
                }
                Err(err) => {
                    clear_admin_if_lost(session, &err);
                    http::Reply::html(status_for(&err), roots::recab_failure_page("It stopped", &err, "").into_string())
                }
            }
        }
        ("GET", "/roots/restart-ask") => match roots::restart_ask(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), roots::recab_failure_page("A and B could not be read", &err, "").into_string()),
        },
        ("POST", "/roots/restart") => {
            let form = http::parse_form(&req.body);
            let pick = form.get("pick").map(String::as_str) == Some("1");
            let older = form.get("older").map(String::as_str) == Some("1");
            let unchecked = form.get("unchecked").map(String::as_str) == Some("1");
            if pick {
                let mut args = json!({});
                if older { args["older"] = json!(true); }
                if unchecked { args["unchecked"] = json!(true); }
                match session.ask("recab.boot-other", args) {
                    Ok(_) => {}
                    Err(err) if err.kind == FailureKind::NeedsAdmin => {
                        return needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot");
                    }
                    Err(err) => {
                        clear_admin_if_lost(session, &err);
                        let offers = if release::refused_for_health(err.code, &err.text) {
                            format!(
                                "<button class=\"b\" type=\"button\" hx-get=\"/roots/restart-ask?pick=1&amp;unchecked=1{}\" hx-target=\"#slot\">Start it anyway…</button>{}",
                                if older { "&amp;older=1" } else { "" },
                                html::form_button("/roots/copy-start", "Copy booted to other", false, false, &[], "#slot").0
                            )
                        } else {
                            String::new()
                        };
                        return http::Reply::html(status_for(&err), roots::recab_failure_page("The other root was not started", &err, &offers).into_string());
                    }
                }
            }
            match session.ask("system.restart", json!({})) {
                Ok(_) => http::Reply::html(200, release::restarting_panel().into_string()),
                Err(err) if err.kind == FailureKind::NeedsAdmin => {
                    needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
                }
                Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/roots")).into_string()),
            }
        }
        ("GET", "/roots/release-ask") => match roots::release_ask_route(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) if err.kind == FailureKind::NeedsAdmin => {
                needs_admin_reply(session, &err, "GET", path, &req.target, "", "#slot")
            }
            Err(err) => http::Reply::html(status_for(&err), roots::recab_failure_page("The update is not possible", &err, "").into_string()),
        },
        ("POST", "/roots/copy-start") => match roots::copy_start(session) {
            Ok(roots::CopyPlanOutcome::Show(html)) => http::Reply::html(200, html.into_string()),
            Ok(roots::CopyPlanOutcome::Ready) => {
                if let Ok(mut ui) = session.ui.lock() { ui.recab_compared = None; }
                start_run_reply(app, req, session, "recab.copy", json!({}))
            }
            Err(err) if err.kind == FailureKind::NeedsAdmin => {
                needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
            }
            Err(err) => {
                clear_admin_if_lost(session, &err);
                http::Reply::html(status_for(&err), roots::recab_failure_page("The copy is not possible", &err, "").into_string())
            }
        },
        ("POST", "/roots/copy-plan") => match roots::copy_plan_update(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), roots::recab_failure_page("The update is not possible", &err, "").into_string()),
        },
        ("POST", "/roots/copy") => {
            let multi = http::parse_form_multi(&req.body);
            let mut args = json!({});
            if multi.get("yes").and_then(|v| v.first()).map(String::as_str) == Some("1") {
                args["yes"] = json!(true);
            }
            if let Ok(mut ui) = session.ui.lock() { ui.recab_compared = None; }
            start_run_reply(app, req, session, "recab.copy", args)
        }
        ("POST", "/roots/update") => {
            let multi = http::parse_form_multi(&req.body);
            let mut args = json!({});
            if multi.get("reinstall").and_then(|v| v.first()).map(String::as_str) == Some("1") {
                args["reinstall"] = json!(true);
            }
            if let Some(a) = multi.get("take_a").filter(|v| !v.is_empty()) { args["take_a"] = json!(a); }
            if let Some(b) = multi.get("take_b").filter(|v| !v.is_empty()) { args["take_b"] = json!(b); }
            if let Ok(mut ui) = session.ui.lock() { ui.recab_compared = None; }
            start_run_reply(app, req, session, "recab.update", args)
        }
        ("GET", "/roots/reset-ask") => http::Reply::html(200, roots::reset_ask(session, req).into_string()),
        ("POST", "/roots/settings-reset") => {
            let form = http::parse_form(&req.body);
            let sp = form.get("path").map(String::as_str).unwrap_or("");
            match session.ask("recab.settings-reset", json!({ "path": sp })) {
                Ok(_) => {
                    let res = roots::page(app, session, req);
                    render_page_reply(app, session, true, "/roots", Some("/roots"), res, "/roots")
                }
                Err(err) if err.kind == FailureKind::NeedsAdmin => {
                    needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
                }
                Err(err) => {
                    clear_admin_if_lost(session, &err);
                    http::Reply::html(status_for(&err), roots::recab_failure_page("The setting was not changed", &err, "").into_string())
                }
            }
        }
        ("GET", "/roots/restore-ask") => http::Reply::html(200, roots::restore_ask(session, req).into_string()),
        ("POST", "/roots/settings-restore") => {
            let form = http::parse_form(&req.body);
            let name = form.get("name").map(String::as_str).unwrap_or("");
            match session.ask("recab.settings-restore", json!({ "name": name })) {
                Ok(_) => {
                    let res = roots::page(app, session, req);
                    render_page_reply(app, session, true, "/roots", Some("/roots"), res, "/roots")
                }
                Err(err) if err.kind == FailureKind::NeedsAdmin => {
                    needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
                }
                Err(err) => {
                    clear_admin_if_lost(session, &err);
                    http::Reply::html(status_for(&err), roots::recab_failure_page("The settings were not brought back", &err, "").into_string())
                }
            }
        }

        // ---- Updater (single root)
        ("GET", "/updater") => {
            if app.facts.roots == 2 {
                let res = roots::page(app, session, req);
                return render_page_reply(app, session, partial, "/roots", Some("/roots"), res, "/roots");
            }
            let res = updater::page(app, session);
            render_page_reply(app, session, partial, "/updater", Some("/updater"), res, "/updater")
        }
        ("POST", "/updater/check") => http::Reply::html(200, updater::check(session).into_string()),
        ("GET", "/updater/apply-ask") => match updater::apply_ask(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/updater")).into_string()),
        },
        ("POST", "/updater/apply") => start_run_reply(app, req, session, "release.apply", json!({})),
        ("GET", "/updater/restart-ask") => http::Reply::html(200, updater::restart_ask(session).into_string()),

        // ---- Server pages
        ("GET", "/overview") => {
            let res = server_pages::overview(session);
            render_page_reply(app, session, partial, "/overview", Some("/overview"), res, "/overview")
        }
        ("GET", "/overview/restart-ask") => http::Reply::html(200, server_pages::overview_restart_ask(session).into_string()),
        ("POST", "/system/restart") => match session.ask("system.restart", json!({})) {
            Ok(_) => http::Reply::html(200, release::restarting_panel().into_string()),
            Err(err) if err.kind == FailureKind::NeedsAdmin => {
                needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
            }
            Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/overview")).into_string()),
        },
        ("GET", "/services") => {
            let res = server_pages::services(session, req, None);
            render_page_reply(app, session, partial, "/services", Some(&req.target), res, &req.target)
        }
        ("GET", "/services/rows") => match server_pages::services_rows(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/services")).into_string()),
        },
        ("GET", "/services/ask") => http::Reply::html(200, server_pages::service_ask(req).into_string()),
        ("POST", "/services/do") => {
            let form = http::parse_form(&req.body);
            let action = form.get("action").map(String::as_str).unwrap_or("");
            let unit = form.get("unit").map(String::as_str).unwrap_or("");
            let mut filtered_query = req.query.clone();
            for key in ["q", "state"] {
                if let Some(val) = form.get(key) {
                    filtered_query.insert(key.to_string(), val.clone());
                }
            }
            let filtered_req = http::Request {
                method: req.method.clone(),
                target: req.target.clone(),
                path: req.path.clone(),
                query: filtered_query,
                headers: req.headers.clone(),
                body: Vec::new(),
                keep_alive: req.keep_alive,
            };
            match session.ask("services.do", json!({ "action": action, "unit": unit })) {
                Ok(_) => {
                    let msg = format!("Action sent for {unit}.");
                    let res = server_pages::services(session, &filtered_req, Some(&msg));
                    render_page_reply(app, session, true, "/services", None, res, "/services")
                }
                Err(err) if err.kind == FailureKind::NeedsAdmin => {
                    needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
                }
                Err(err) => {
                    clear_admin_if_lost(session, &err);
                    let msg = html::refusal_text(&err);
                    let res = server_pages::services(session, &filtered_req, Some(&msg));
                    render_page_reply(app, session, true, "/services", None, res, "/services")
                }
            }
        }
        ("GET", "/logs") => {
            let res = server_pages::logs(session, req);
            render_page_reply(app, session, partial, "/logs", Some(&req.target), res, &req.target)
        }
        ("GET", "/logs/area") => match server_pages::logs_area(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/logs")).into_string()),
        },
        ("GET", "/logs/older") => match server_pages::logs_older(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), format!("<span class=\"ln dim\">{}</span>", esc(&html::refusal_text(&err)))),
        },
        ("GET", "/logs/follow") => http::Reply::html(200, server_pages::logs_follow(session, req).into_string()),
        ("GET", "/logs/poll") => match server_pages::logs_poll(session, req) {
            Ok(html) => http::Reply::html(200, html.into_string()),
            Err(err) => http::Reply::html(status_for(&err), format!("<span class=\"ln dim\">{}</span>", esc(&html::refusal_text(&err)))),
        },
        ("GET", "/disks") => {
            let res = server_pages::disks(session);
            render_page_reply(app, session, partial, "/disks", Some("/disks"), res, "/disks")
        }
        ("GET", "/network") => {
            let res = server_pages::network(session);
            render_page_reply(app, session, partial, "/network", Some("/network"), res, "/network")
        }
        ("GET", "/firewall") => {
            let res = server_pages::firewall(session);
            render_page_reply(app, session, partial, "/firewall", Some("/firewall"), res, "/firewall")
        }
        ("GET", "/firewall/open-form") => http::Reply::html(200, server_pages::firewall_open_form(req).into_string()),
        ("GET", "/firewall/check") => http::Reply::html(200, server_pages::firewall_check(session, req).into_string()),
        ("POST", "/firewall/preview") => {
            let (ok, html) = server_pages::firewall_preview(session, req, app.secure);
            let mut reply = http::Reply::html(200, html.into_string());
            if ok {
                reply = reply.header("HX-Retarget", "#slot").header("HX-Reswap", "innerHTML");
            }
            reply
        }
        ("POST", "/firewall/change") => {
            let form = http::parse_form(&req.body);
            let action = form.get("action").map(String::as_str).unwrap_or("open");
            let port = form.get("port").map(String::as_str).unwrap_or("");
            let mut args = json!({ "action": action, "port": port });
            if let Some(fj) = form.get("from_json").filter(|s| !s.is_empty()) {
                if let Ok(fv) = serde_json::from_str::<Value>(fj) {
                    args["from"] = fv;
                }
            }
            if let Some(w) = form.get("why").filter(|s| !s.is_empty()) {
                args["why"] = json!(w);
            }
            match session.ask("firewall.change", args) {
                Ok(ans) => {
                    let msg = ans.get("message").and_then(Value::as_str).unwrap_or("Done.");
                    let res = server_pages::firewall(session).map(|(h, t, _)| (h, t, msg.to_string()));
                    render_page_reply(app, session, true, "/firewall", Some("/firewall"), res, "/firewall")
                }
                Err(err) if err.kind == FailureKind::NeedsAdmin => {
                    needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot")
                }
                Err(err) => {
                    clear_admin_if_lost(session, &err);
                    http::Reply::html(status_for(&err), html::problem_panel(&err, Some("/firewall")).into_string())
                }
            }
        }
        ("GET", "/terminal") => {
            let (html, title, status_text) = server_pages::terminal(session);
            render_page_reply(app, session, partial, "/terminal", Some("/terminal"), Ok((html, title, status_text)), "/terminal")
        }

        // ---- Runs
        ("GET", p) if p.starts_with("/run/") => {
            let ids = &p["/run/".len()..];
            match runs::page(session, ids) {
                Ok((html, title, status_text, active_nav)) => {
                    render_page_reply(app, session, partial, &active_nav, Some(&req.target), Ok((html, title, status_text)), &req.target)
                }
                Err(err) => {
                    render_page_reply(app, session, partial, "/installed", Some(&req.target), Err(err), &req.target)
                }
            }
        }
        ("GET", p) if p.starts_with("/runs/") && p.ends_with("/block") => {
            let id = &p["/runs/".len()..p.len() - "/block".len()];
            match runs::single_block(session, id) {
                Ok(html) => http::Reply::html(200, html.into_string()),
                Err(err) => http::Reply::html(status_for(&err), html::problem_panel(&err, None).into_string()),
            }
        }
        ("POST", p) if p.starts_with("/runs/") && p.ends_with("/stop") => {
            let raw = &p["/runs/".len()..p.len() - "/stop".len()];
            for id in raw.split(',').filter(|s| !s.is_empty()) {
                match session.ask("run.stop", json!({ "id": id })) {
                    Ok(_) => {}
                    Err(err) if err.kind == FailureKind::NeedsAdmin => {
                        return needs_admin_reply(session, &err, "POST", path, "", &raw_body, "#slot");
                    }
                    Err(err) => {
                        return http::Reply::html(
                            status_for(&err),
                            format!("<button class=\"b\" type=\"button\">Stop</button><span class=\"dim\">{}</span>", esc(&html::refusal_text(&err))),
                        );
                    }
                }
            }
            http::Reply::html(200, "<button class=\"b\" type=\"button\" disabled>Stopping…</button>".to_string())
        }

        _ => {
            let err = Failure::new(FailureKind::Gone, format!("There is no page called {path}."));
            let mut reply = render_page_reply(app, session, partial, "/installed", None, Err(err), "/installed");
            reply.status = 404;
            reply
        }
    }
}

fn handle_admin_on(app: &Arc<App>, req: &http::Request, session: &Arc<Session>) -> http::Reply {
    let form = http::parse_form(&req.body);
    let password = form.get("password").map(String::as_str).unwrap_or("");
    let retry_method = form.get("retry_method").map(String::as_str).unwrap_or("");
    let retry_path = form.get("retry_path").map(String::as_str).unwrap_or("");
    let retry_query = form.get("retry_query").map(String::as_str).unwrap_or("");
    let retry_body = form.get("retry_body").map(String::as_str).unwrap_or("");
    let retry_target = form.get("retry_target").map(String::as_str).unwrap_or("#slot");
    let retry = if !retry_path.is_empty() && html::safe_relative_path(retry_path).is_some() {
        Some(layout::RetryAction {
            method: retry_method,
            path: retry_path,
            query: retry_query,
            body: retry_body,
            target: retry_target,
        })
    } else {
        None
    };

    let Ok(_one) = session.asking.try_lock() else {
        let modal = layout::admin_ask_modal(
            session,
            Some("A password is already being tried. Try again in a moment."),
            retry.as_ref(),
        );
        return http::Reply::html(403, modal.into_string());
    };
    if let Err(failure) = session.ask("admin.on", json!({ "password": password })) {
        let modal = layout::admin_ask_modal(session, Some(&failure.text), retry.as_ref());
        return http::Reply::html(status_for(&failure), modal.into_string());
    }
    if let Ok(mut when) = session.admin.lock() {
        *when = Some(std::time::Instant::now());
    }

    let oob_bar = format!(
        "{}{}",
        layout::render_access_btn(session, true).0,
        layout::render_limited_notice(session, true).0
    );

    if let Some(r) = retry {
        if r.path != "/admin" && r.path != "/sign-in" && r.path != "/sign-out" {
            let (clean_path, qs) = r.path.split_once('?').unwrap_or((r.path, r.query));
            let target = if qs.is_empty() {
                clean_path.to_string()
            } else {
                format!("{clean_path}?{qs}")
            };
            let mut syn_headers = req.headers.clone();
            syn_headers.insert("hx-request".to_string(), "true".to_string());
            let syn = http::Request {
                method: if r.method.eq_ignore_ascii_case("POST") { "POST" } else { "GET" }.to_string(),
                target,
                path: clean_path.to_string(),
                query: http::parse_query_map(qs),
                headers: syn_headers,
                body: r.body.as_bytes().to_vec(),
                keep_alive: req.keep_alive,
            };
            let mut replayed = dispatch_signed_in(app, &syn, session, true);
            let clear_veil = "<div id=\"veil\" class=\"veil\" hx-swap-oob=\"outerHTML\"></div>";
            let mut body = String::from_utf8_lossy(&replayed.body).into_owned();
            body.push_str(&oob_bar);
            body.push_str(clear_veil);
            replayed.body = body.into_bytes();
            return replayed
                .header("HX-Retarget", if r.target.is_empty() { "#slot" } else { r.target })
                .header("HX-Reswap", "innerHTML");
        }
    }

    // No pending action: re-render the current page if safe so admin-gated controls update immediately.
    if let Some(current_raw) = req.header("hx-current-url") {
        let rel = if let Some((_, after_scheme)) = current_raw.split_once("://") {
            after_scheme.find('/').map_or("/", |idx| &after_scheme[idx..])
        } else {
            current_raw
        };
        let rel_no_hash = rel.split('#').next().unwrap_or(rel);
        if let Some(safe) = html::safe_relative_path(rel_no_hash) {
            let (clean_path, qs) = safe.split_once('?').unwrap_or((safe, ""));
            if !matches!(clean_path, "/terminal" | "/sign-in" | "/sign-out" | "/admin")
                && !clean_path.starts_with("/run/")
            {
                let mut syn_headers = req.headers.clone();
                syn_headers.insert("hx-request".to_string(), "true".to_string());
                let syn = http::Request {
                    method: "GET".to_string(),
                    target: safe.to_string(),
                    path: clean_path.to_string(),
                    query: http::parse_query_map(qs),
                    headers: syn_headers,
                    body: Vec::new(),
                    keep_alive: req.keep_alive,
                };
                let mut refreshed = dispatch_signed_in(app, &syn, session, true);
                let clear_veil = "<div id=\"veil\" class=\"veil\" hx-swap-oob=\"outerHTML\"></div>";
                let mut body = String::from_utf8_lossy(&refreshed.body).into_owned();
                body.push_str(&oob_bar);
                body.push_str(clear_veil);
                refreshed.body = body.into_bytes();
                return refreshed
                    .header("HX-Retarget", "#slot")
                    .header("HX-Reswap", "innerHTML");
            }
        }
    }

    // Fallback: close veil and update chrome.
    http::Reply::html(200, oob_bar)
}

fn handle_poll(app: &Arc<App>, session: &Session) -> http::Reply {
    let _ = app;
    let list = session
        .ask("runs.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let active: Vec<Value> = list
        .iter()
        .filter(|r| r.get("end").is_none_or(Value::is_null) && r.get("running").and_then(Value::as_bool) != Some(false))
        .cloned()
        .collect();
    let ended_ids: Vec<String> = list
        .iter()
        .filter(|r| r.get("end").is_some_and(Value::is_object) || r.get("running").and_then(Value::as_bool) == Some(false))
        .filter_map(|r| r.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let mut newly_ended = false;
    if let Ok(mut ui) = session.ui.lock() {
        for id in ended_ids {
            if ui.runs_seen_ended.insert(id) {
                newly_ended = true;
            }
        }
    }
    let mut out = format!(
        "{}{}{}",
        layout::render_running_btn(&active, true).0,
        layout::render_access_btn(session, true).0,
        layout::render_limited_notice(session, true).0
    );
    if newly_ended {
        let count = words::count_updates(session);
        if let Ok(mut ui) = session.ui.lock() {
            ui.badge_loaded = true;
            ui.badge_count = count;
        }
        out.push_str(&layout::render_badge("rail-desktop", count, true).0);
        out.push_str(&layout::render_badge("rail-mobile", count, true).0);
    }
    http::Reply::html(200, out)
}

fn run_events_id(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/runs/")?;
    let id = rest.strip_suffix("/events")?;
    if !id.is_empty()
        && id.len() <= 64
        && id.starts_with("r-")
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        Some(id)
    } else {
        None
    }
}
