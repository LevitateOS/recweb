//! `/api/*`: the operations, the runs that are followed and the terminals.
//! Everything here needs the session cookie except `/`, the assets,
//! `/api/hello` and `/api/sign-in` (docs/how-it-works.md 2.4).

use super::{assets, http, signin, sockets, status_for, App, Session, Transport};
use crate::ops;
use crate::wire::{Failure, FailureKind, Pushed};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{self, Write};
use std::net::IpAddr;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// The cookie that names a session, without the port (`cookie_name`).
const COOKIE: &str = "recweb_session";
/// How long the browser may keep the cookie; the server keeps the session 12 hours.
const COOKIE_AGE: u64 = 12 * 60 * 60;

/// Handle one HTTP request. Returns `Ok(true)` when the connection may be
/// reused for another HTTP/1.1 keep-alive request, `Ok(false)` when it must close.
pub fn handle(
    app: &Arc<App>,
    req: &http::Request,
    conn: &mut Transport,
    allow_keep_alive: bool,
) -> io::Result<bool> {
    let no_store = req.path.starts_with("/api/");

    if !app.secure && !host_answers(req) {
        fail(
            conn,
            403,
            Failure::new(
                FailureKind::NotAllowed,
                "This page answers only as localhost, 127.0.0.1 or [::1].",
            ),
            no_store,
        )?;
        return Ok(false);
    }

    // Before anything else is looked at: a GET that changes something would
    // need no `Origin`.
    if let Some(method) = method_of(&req.path).filter(|method| *method != req.method) {
        let failure = Failure::new(
            FailureKind::BadRequest,
            format!("This is asked for with {method}."),
        );
        let reply = http::Reply::failure(405, &failure).header("Allow", method);
        http::write_reply(conn, &reply, no_store)?;
        return Ok(false);
    }

    if (req.method == "POST" || req.is_websocket()) && !same_origin(req, app.secure) {
        fail(
            conn,
            403,
            Failure::new(
                FailureKind::NotAllowed,
                "That request did not come from this page.",
            ),
            no_store,
        )?;
        return Ok(false);
    }

    // The session cookie, or in development the address recweb printed.
    let mut session = req.cookie(&cookie_name(req)).and_then(|token| app.session(&token));
    let mut set_cookie = false;
    if session.is_none() && app.dev {
        if let Some(token) = req.query_arg("token") {
            if let Some(found) = app.session(token) {
                session = Some(found);
                set_cookie = true;
            }
        }
    }

    let asset = assets::find(&req.path);
    if let Some(session) = &session {
        let by_person = req.header("x-recweb-auto") != Some("1")
            && !req.path.ends_with("/follow")
            && !req.path.ends_with("/events");
        session.touch(by_person);
    }

    // Serve static assets (CSS, fonts, vendor libs, minimal local JS).
    if let Some(asset) = asset {
        let tag = assets::etag(asset.bytes);
        let mut reply = if req
            .header("if-none-match")
            .is_some_and(|v| v.split(',').any(|t| t.trim() == tag))
        {
            http::Reply::new(304, asset.content_type, Vec::new()).header("ETag", tag)
        } else {
            http::Reply::new(200, asset.content_type, asset.bytes).header("ETag", tag)
        };
        if set_cookie {
            if let Some(session) = &session {
                reply = reply.header("Set-Cookie", make_cookie(app, req, &session.token));
            }
        }
        let keep_alive = allow_keep_alive && req.keep_alive;
        http::write_reply_keep_alive(conn, &reply, false, keep_alive)?;
        return Ok(keep_alive);
    }

    // Non-`/api/` routes are handled by the HTMX-native server-rendered UI.
    if !req.path.starts_with("/api/") {
        return crate::ui::handle(app, req, conn, session.as_ref(), set_cookie, allow_keep_alive);
    }

    let public = !app.dev && matches!(req.path.as_str(), "/api/hello" | "/api/sign-in");
    if !public && session.is_none() {
        let (status, failure) = if app.dev {
            (
                403,
                Failure::new(
                    FailureKind::NotAllowed,
                    "Open the address recweb printed when it started.",
                ),
            )
        } else {
            (401, Failure::new(FailureKind::NotAllowed, "Sign in first."))
        };
        fail(conn, status, failure, no_store)?;
        return Ok(false);
    }

    // A WebSocket is not answered through `Reply`.
    if req.path == "/api/terminal" {
        let Some(session) = session else {
            fail(conn, 401, signed_out(), no_store)?;
            return Ok(false);
        };
        if !req.is_websocket() {
            fail(
                conn,
                400,
                Failure::new(FailureKind::BadRequest, "The terminal is a WebSocket."),
                no_store,
            )?;
            return Ok(false);
        }
        sockets::terminal(req, conn, &session)?;
        return Ok(false);
    }

    // Following a run writes its lines as they come, so it does not go
    // through a `Reply` either.
    if let Some((id, "follow")) = run_path(&req.path) {
        let Some(session) = session else {
            fail(conn, 401, signed_out(), no_store)?;
            return Ok(false);
        };
        let from = req
            .query_arg("from")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        stream_follow(conn, &session, &id, from)?;
        return Ok(false);
    }

    let mut reply = match req.path.as_str() {
        "/api/hello" => http::Reply::json(200, &hello(app, session.as_ref())),
        "/api/sign-in" => sign_in(app, req, conn.peer(), session.as_ref()),
        _ => api(app, req, session.as_ref()),
    };
    if set_cookie {
        if let Some(session) = &session {
            reply = reply.header("Set-Cookie", make_cookie(app, req, &session.token));
        }
    }
    let keep_alive = allow_keep_alive && req.keep_alive;
    http::write_reply_keep_alive(conn, &reply, no_store, keep_alive)?;
    Ok(keep_alive)
}

fn signed_out() -> Failure {
    Failure::new(FailureKind::NotAllowed, "Sign in first.")
}

/// The one method each path answers to (docs/how-it-works.md 2.4). None for a path that is
/// not there.
fn method_of(path: &str) -> Option<&'static str> {
    match path {
        "/" | "/api/hello" | "/api/runs" | "/api/terminal" => Some("GET"),
        "/api/sign-in" | "/api/sign-out" | "/api/admin" | "/api/admin/off" => Some("POST"),
        _ => {
            if let Some(name) = path.strip_prefix("/api/op/") {
                // What changes something is POST, whether or not it answers a
                // run: `services.do` answers JSON.
                return ops::find(name).map(|op| if op.changes { "POST" } else { "GET" });
            }
            match run_path(path) {
                Some((_, "stop")) => Some("POST"),
                Some(_) => Some("GET"),
                None => assets::find(path).map(|_| "GET"),
            }
        }
    }
}

/// A browser keeps one cookie for a host, whatever the port. With the port in
/// the name, two servers reached through SSH tunnels each keep their own.
fn cookie_name(req: &http::Request) -> String {
    let port = req
        .host()
        .and_then(|host| host.rsplit_once(':'))
        .and_then(|(_, port)| port.parse::<u16>().ok());
    match port {
        Some(port) => format!("{COOKIE}_{port}"),
        None => COOKIE.to_string(),
    }
}

pub fn make_cookie(app: &App, req: &http::Request, token: &str) -> String {
    cookie(app, req, token)
}

pub fn make_clear_cookie(app: &App, req: &http::Request) -> String {
    clear_cookie(app, req)
}

fn cookie(app: &App, req: &http::Request, token: &str) -> String {
    format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={COOKIE_AGE}{}",
        cookie_name(req),
        if app.secure { "; Secure" } else { "" }
    )
}

fn clear_cookie(app: &App, req: &http::Request) -> String {
    format!(
        "{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{}",
        cookie_name(req),
        if app.secure { "; Secure" } else { "" }
    )
}

/// What `/api/hello` says, and the answer to signing in and out.
fn hello(app: &App, session: Option<&Arc<Session>>) -> Value {
    json!({
        "host": app.facts.host,
        "os": {
            "id": app.facts.os_id,
            "name": app.facts.os_name,
            "version": app.facts.os_version,
        },
        "look": app.facts.look,
        "roots": app.facts.roots,
        "firewall": app.facts.firewall,
        "signed_in": session.is_some(),
        "user": session.map(|session| session.user.clone()),
        "admin": session.map(|session| session.admin_on()).unwrap_or(false),
    })
}

fn sign_in(
    app: &Arc<App>,
    req: &http::Request,
    peer: Option<IpAddr>,
    before: Option<&Arc<Session>>,
) -> http::Reply {
    let body = match body_object(req) {
        Ok(body) => body,
        Err(failure) => return http::Reply::failure(400, &failure),
    };
    let user = body.get("user").and_then(Value::as_str).unwrap_or_default();
    let password = body
        .get("password")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match signin::attempt(app, user, password, peer) {
        Ok(session) => {
            // The new cookie takes the place of the one this browser had, and
            // nobody could sign that session out any more.
            if let Some(before) = before.and_then(|before| app.remove(&before.token)) {
                thread::spawn(move || before.link.close());
            }
            http::Reply::json(200, &hello(app, Some(&session)))
                .header("Set-Cookie", cookie(app, req, &session.token))
        }
        Err(failure) => {
            let status = if failure.kind == FailureKind::BadPassword {
                401
            } else {
                status_for(&failure)
            };
            http::Reply::failure(status, &failure)
        }
    }
}

/// The answer of the person's helper, as the page gets it.
fn answered(answer: Result<Value, Failure>) -> http::Reply {
    match answer {
        Ok(value) => http::Reply::json(200, &value),
        Err(failure) => http::Reply::failure(status_for(&failure), &failure),
    }
}

/// Everything but `/api/hello` and `/api/sign-in`, which need no session.
fn api(app: &Arc<App>, req: &http::Request, session: Option<&Arc<Session>>) -> http::Reply {
    let Some(session) = session else {
        return http::Reply::failure(401, &signed_out());
    };

    match req.path.as_str() {
        // There is nothing to sign in to again in development; the one session
        // stays.
        "/api/sign-out" if app.dev => http::Reply::json(200, &hello(app, Some(session))),
        "/api/sign-out" => {
            app.remove(&session.token);
            session.link.close();
            http::Reply::json(200, &hello(app, None)).header("Set-Cookie", clear_cookie(app, req))
        }
        "/api/admin" => {
            let body = match body_object(req) {
                Ok(body) => body,
                Err(failure) => return http::Reply::failure(400, &failure),
            };
            let password = body
                .get("password")
                .and_then(Value::as_str)
                .unwrap_or_default();
            // One password at a time, so that sudo's own waiting after a wrong
            // one slows down whoever tries many.
            let Ok(_one) = session.asking.try_lock() else {
                let failure = Failure::new(
                    FailureKind::NotAllowed,
                    "A password is already being tried. Try again in a moment.",
                );
                return http::Reply::failure(status_for(&failure), &failure);
            };
            if let Err(failure) = session.ask("admin.on", json!({ "password": password })) {
                return http::Reply::failure(status_for(&failure), &failure);
            }
            if let Ok(mut when) = session.admin.lock() {
                *when = Some(std::time::Instant::now());
            }
            http::Reply::json(200, &hello(app, Some(session)))
        }
        "/api/admin/off" => {
            let _ = session.ask("admin.off", json!({}));
            if let Ok(mut when) = session.admin.lock() {
                *when = None;
            }
            http::Reply::json(200, &hello(app, Some(session)))
        }
        "/api/runs" => answered(session.ask("runs.list", json!({}))),
        path => match run_path(path) {
            Some((id, _)) => answered(session.ask("run.stop", json!({ "id": id }))),
            None => operation(session, req),
        },
    }
}

/// `/api/op/NAME`: a read with GET, a change with POST.
fn operation(session: &Arc<Session>, req: &http::Request) -> http::Reply {
    let refused = |status: u16, text: String| {
        http::Reply::failure(status, &Failure::new(FailureKind::BadRequest, text))
    };
    let Some(name) = req.path.strip_prefix("/api/op/") else {
        return refused(404, "There is nothing here.".to_string());
    };
    if ops::find(name).is_none() {
        return refused(400, format!("There is no operation called `{name}`."));
    }

    let args = if req.method == "GET" {
        object(req.query_arg("args").unwrap_or_default().as_bytes())
    } else {
        body_object(req)
    };
    let mut args = match args {
        Ok(args) => args,
        Err(failure) => return http::Reply::failure(400, &failure),
    };

    // What carries this page is the port it was asked for on (docs/how-it-works.md 2.2).
    if name == "services.list" {
        if let Some(port) = port_asked(req) {
            args["port_used"] = json!(port);
        }
    }
    let answer = session.ask(name, args);
    // The person's helper has no root's helper any more (it names no command;
    // a command that root may not run does): access is off, whatever was known
    // here.
    if answer
        .as_ref()
        .is_err_and(|failure| failure.kind == FailureKind::NeedsAdmin && failure.command.is_none())
    {
        if let Ok(mut when) = session.admin.lock() {
            *when = None;
        }
    }
    answered(answer)
}

/// The port the browser asked for, from `Host`.
fn port_asked(req: &http::Request) -> Option<u16> {
    let host = req.host()?;
    let port = if host.starts_with('[') {
        host.rsplit_once("]:")?.1
    } else {
        host.rsplit_once(':')?.1
    };
    port.parse().ok()
}

fn body_object(req: &http::Request) -> Result<Value, Failure> {
    object(&req.body)
}

/// One JSON object; nothing at all is an empty one.
fn object(text: &[u8]) -> Result<Value, Failure> {
    if text.is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_slice::<Value>(text) {
        Ok(value @ Value::Object(_)) => Ok(value),
        _ => Err(Failure::new(
            FailureKind::BadRequest,
            "The request is not one JSON object.",
        )),
    }
}

/// Whether a path names one run, and which run request it is.
fn run_path(path: &str) -> Option<(String, &'static str)> {
    let rest = path.strip_prefix("/api/runs/")?;
    let (id, what) = rest.split_once('/')?;
    if id.is_empty()
        || id.len() > 64
        || !id.starts_with("r-")
        || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    match what {
        "follow" => Some((id.to_string(), "follow")),
        "stop" => Some((id.to_string(), "stop")),
        _ => None,
    }
}

/// Write a failure as the page reads it.
fn fail(conn: &mut Transport, status: u16, failure: Failure, no_store: bool) -> io::Result<()> {
    http::write_reply(conn, &http::Reply::failure(status, &failure), no_store)
}

// -------------------------------------------------------------- requests

/// On plain loopback, only these names are answered, so that another site's
/// name pointed at this machine is not.
fn host_answers(req: &http::Request) -> bool {
    let Some(host) = req.host() else {
        return false;
    };
    let name = if let Some(rest) = host.strip_prefix('[') {
        match rest.split_once(']') {
            Some((address, _)) => format!("[{address}]"),
            None => return false,
        }
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    matches!(name.as_str(), "localhost" | "127.0.0.1" | "[::1]")
}

/// Every POST and the WebSocket carries an `Origin` equal to the host asked for.
fn same_origin(req: &http::Request, secure: bool) -> bool {
    let Some(origin) = req.header("origin") else {
        return false;
    };
    let Some(host) = req.host() else {
        return false;
    };
    let scheme = if secure { "https://" } else { "http://" };
    let Some(authority) = origin.strip_prefix(scheme) else {
        return false;
    };
    !authority.is_empty() && authority.eq_ignore_ascii_case(host)
}

// ----------------------------------------------------------------- follow

/// Server-sent events: the lines of a run, then its end.
fn stream_follow(
    conn: &mut Transport,
    session: &Arc<Session>,
    id: &str,
    from: u64,
) -> io::Result<()> {
    let watcher = match session.link.follow(id, from) {
        Ok(watcher) => watcher,
        Err(failure) => return fail(conn, status_for(&failure), failure, true),
    };
    let result = send_events(conn, &watcher.receiver);
    session.link.unfollow(watcher);
    result
}

fn send_events(conn: &mut Transport, pushes: &Receiver<Pushed>) -> io::Result<()> {
    conn.expect_stream()?;
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\n\
         X-Accel-Buffering: no\r\n{}\r\n",
        http::common_headers(true)
    );
    conn.write_all(head.as_bytes())?;
    loop {
        match pushes.recv_timeout(Duration::from_secs(15)) {
            Ok(Pushed::Lines { lines, .. }) => {
                for line in &lines {
                    event(conn, "line", line)?;
                }
            }
            Ok(Pushed::WatchEnd { end, .. }) => return event(conn, "end", &end),
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => {
                conn.write_all(b": keep-alive\n\n")?;
                conn.flush()?;
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn event(conn: &mut Transport, name: &str, data: &impl Serialize) -> io::Result<()> {
    let data = serde_json::to_string(data)?;
    conn.write_all(format!("event: {name}\ndata: {data}\n\n").as_bytes())?;
    conn.flush()
}
