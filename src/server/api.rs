//! `/api/*`: the operations, the runs that are followed and the terminals.
//! Everything here needs the session cookie except `/`, the assets,
//! `/api/hello` and `/api/sign-in` (PLAN.md 3.4).

use super::{assets, http, signin, sockets, status_for, App, Session, Transport};
use crate::ops;
use crate::wire::{Failure, FailureKind, Pushed};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::sync::Arc;
use std::time::Duration;

/// The cookie that names a session.
const COOKIE: &str = "recweb_session";
/// How long the browser may keep the cookie; the server keeps the session 12 hours.
const COOKIE_AGE: u64 = 12 * 60 * 60;

pub fn handle(app: &Arc<App>, req: &http::Request, conn: &mut Transport) -> io::Result<()> {
    let no_store = req.path.starts_with("/api/");

    if !app.secure && !host_answers(req) {
        return fail(
            conn,
            403,
            Failure::new(
                FailureKind::NotAllowed,
                "This page answers only as localhost, 127.0.0.1 or [::1].",
            ),
            no_store,
        );
    }

    if (req.method == "POST" || req.is_websocket()) && !same_origin(req, app.secure) {
        return fail(
            conn,
            403,
            Failure::new(
                FailureKind::NotAllowed,
                "That request did not come from this page.",
            ),
            no_store,
        );
    }

    // The session cookie, or in development the address recweb printed.
    let mut session = req
        .cookie(COOKIE)
        .and_then(|token| app.session(&token));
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
    let is_root = req.path == "/" || req.path == "/index.html";
    let public = !app.dev
        && (is_root
            || asset.is_some()
            || req.path == "/api/hello"
            || req.path == "/api/sign-in");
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
            (
                401,
                Failure::new(FailureKind::NotAllowed, "Sign in first."),
            )
        };
        return fail(conn, status, failure, no_store);
    }

    if let Some(session) = &session {
        session.touch(
            req.header("x-recweb-auto") == Some("1"),
            req.path.ends_with("/follow"),
        );
    }

    // A WebSocket is not answered through `Reply`.
    if req.path == "/api/terminal" {
        let Some(session) = session else {
            return fail(conn, 401, signed_out(), no_store);
        };
        if req.method != "GET" || !req.is_websocket() {
            return fail(
                conn,
                400,
                Failure::new(FailureKind::BadRequest, "The terminal is a WebSocket."),
                no_store,
            );
        }
        return sockets::terminal(req, conn, &session);
    }

    // Following a run writes its lines as they come, so it does not go
    // through a `Reply` either.
    if req.method == "GET" && req.path.ends_with("/follow") {
        if let Some((id, "follow")) = run_path(&req.path) {
            let Some(session) = session else {
                return fail(conn, 401, signed_out(), no_store);
            };
            let from = req
                .query_arg("from")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0);
            return stream_follow(conn, &session, &id, from);
        }
    }

    let mut reply = match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => asset_reply(assets::INDEX),
        ("GET", path) => match asset {
            Some(_) => asset_reply(path),
            None if path == "/api/hello" => hello_reply(app, session.as_ref()),
            None => api(app, req, session.as_ref())?,
        },
        ("POST", "/api/sign-in") => sign_in(app, req, conn.peer())?,
        ("POST", _) => api(app, req, session.as_ref())?,
        _ => http::Reply::failure(
            405,
            &Failure::new(FailureKind::BadRequest, "That method is not used here."),
        ),
    };
    if set_cookie {
        if let Some(session) = &session {
            reply = reply.header("Set-Cookie", cookie(app, &session.token));
        }
    }
    http::write_reply(conn, &reply, no_store)
}

fn signed_out() -> Failure {
    Failure::new(FailureKind::NotAllowed, "Sign in first.")
}

fn asset_reply(path: &str) -> http::Reply {
    match assets::find(path) {
        Some(asset) => http::Reply::new(200, asset.content_type, asset.bytes.to_vec()),
        None => http::Reply::text(404, "Not found.\n"),
    }
}

fn cookie(app: &App, token: &str) -> String {
    format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={COOKIE_AGE}{}",
        if app.secure { "; Secure" } else { "" }
    )
}

fn clear_cookie(app: &App) -> String {
    format!(
        "{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{}",
        if app.secure { "; Secure" } else { "" }
    )
}

/// `/api/hello`, and the answer to signing in and out.
fn hello_reply(app: &App, session: Option<&Arc<Session>>) -> http::Reply {
    http::Reply::json(200, &hello(app, session))
}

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
        "signed_in": session.is_some(),
        "user": session.map(|session| session.user.clone()),
        "admin": session.map(|session| session.admin_on()).unwrap_or(false),
    })
}

fn sign_in(app: &Arc<App>, req: &http::Request, peer: String) -> io::Result<http::Reply> {
    let body = match body_object(req) {
        Ok(body) => body,
        Err(failure) => return Ok(http::Reply::failure(400, &failure)),
    };
    let user = body.get("user").and_then(Value::as_str).unwrap_or_default();
    let password = body
        .get("password")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match signin::attempt(app, user, password, &peer) {
        Ok(session) => {
            let mut reply = http::Reply::json(200, &hello(app, Some(&session)));
            reply = reply.header("Set-Cookie", cookie(app, &session.token));
            Ok(reply)
        }
        Err(failure) => {
            let status = if failure.kind == FailureKind::BadPassword {
                401
            } else {
                status_for(&failure)
            };
            Ok(http::Reply::failure(status, &failure))
        }
    }
}

/// Everything but `/api/hello` and `/api/sign-in`, which need no session.
fn api(
    app: &Arc<App>,
    req: &http::Request,
    session: Option<&Arc<Session>>,
) -> io::Result<http::Reply> {
    let Some(session) = session else {
        return Ok(http::Reply::failure(401, &signed_out()));
    };

    match req.path.as_str() {
        "/api/sign-out" => {
            if app.dev {
                // There is nothing to sign in to again in development; the one
                // session stays.
                return Ok(http::Reply::json(200, &hello(app, Some(session))));
            }
            app.remove(&session.token);
            session.link.close();
            let mut reply = http::Reply::json(200, &hello(app, None));
            reply = reply.header("Set-Cookie", clear_cookie(app));
            Ok(reply)
        }
        "/api/admin" => {
            let body = match body_object(req) {
                Ok(body) => body,
                Err(failure) => return Ok(http::Reply::failure(400, &failure)),
            };
            let password = body
                .get("password")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = json!({ "password": password });
            match session.ask("admin.on", args) {
                Ok(_) => {
                    if let Ok(mut when) = session.admin.lock() {
                        *when = Some(std::time::Instant::now());
                    }
                    Ok(http::Reply::json(200, &hello(app, Some(session))))
                }
                Err(failure) => Ok(http::Reply::failure(status_for(&failure), &failure)),
            }
        }
        "/api/admin/off" => {
            let _ = session.ask("admin.off", json!({}));
            if let Ok(mut when) = session.admin.lock() {
                *when = None;
            }
            Ok(http::Reply::json(200, &hello(app, Some(session))))
        }
        "/api/runs" => match session.ask("runs.list", json!({})) {
            Ok(value) => Ok(http::Reply::json(200, &value)),
            Err(failure) => Ok(http::Reply::failure(status_for(&failure), &failure)),
        },
        path => {
            if let Some((id, what)) = run_path(path) {
                return match (req.method.as_str(), what) {
                    ("POST", "stop") => match session.ask("run.stop", json!({ "id": id })) {
                        Ok(value) => Ok(http::Reply::json(200, &value)),
                        Err(failure) => {
                            Ok(http::Reply::failure(status_for(&failure), &failure))
                        }
                    },
                    _ => Ok(http::Reply::failure(
                        405,
                        &Failure::new(FailureKind::BadRequest, "That is not a run request."),
                    )),
                };
            }
            operation(session, req)
        }
    }
}

/// `/api/op/NAME`: a read with GET, a run with POST.
fn operation(session: &Arc<Session>, req: &http::Request) -> io::Result<http::Reply> {
    let Some(name) = req.path.strip_prefix("/api/op/") else {
        return Ok(http::Reply::failure(
            404,
            &Failure::new(FailureKind::BadRequest, "There is nothing here."),
        ));
    };
    let Some(op) = ops::find(name) else {
        return Ok(http::Reply::failure(
            400,
            &Failure::new(
                FailureKind::BadRequest,
                format!("There is no operation called `{name}`."),
            ),
        ));
    };
    // PLAN.md 3.4: the operations that change something are POST, and the
    // others are GET. Which of them answer a run is not this question:
    // `services.do` changes something and answers JSON.
    let changes = op.changes;
    match req.method.as_str() {
        "GET" if changes => {
            return Ok(http::Reply::failure(
                400,
                &Failure::new(
                    FailureKind::BadRequest,
                    format!("`{name}` changes something; it is asked for with POST."),
                ),
            ))
        }
        "POST" if !changes => {
            return Ok(http::Reply::failure(
                400,
                &Failure::new(
                    FailureKind::BadRequest,
                    format!("`{name}` changes nothing; it is read with GET."),
                ),
            ))
        }
        "GET" => {}
        "POST" => {}
        _ => {
            return Ok(http::Reply::failure(
                405,
                &Failure::new(FailureKind::BadRequest, "That method is not used here."),
            ))
        }
    }

    let mut args = if req.method == "GET" {
        match req.query_arg("args") {
            Some(text) if !text.is_empty() => match serde_json::from_str::<Value>(text) {
                Ok(value @ Value::Object(_)) => value,
                _ => {
                    return Ok(http::Reply::failure(
                        400,
                        &Failure::new(
                            FailureKind::BadRequest,
                            "The arguments are not one JSON object.",
                        ),
                    ))
                }
            },
            _ => json!({}),
        }
    } else {
        match body_object(req) {
            Ok(body) => body,
            Err(failure) => return Ok(http::Reply::failure(400, &failure)),
        }
    };

    // What carries this page is the port it was asked for on (PLAN.md 3.2).
    if matches!(name, "services.list" | "network.read") {
        if let Some(port) = port_asked(req) {
            if let Value::Object(map) = &mut args {
                map.insert("port_used".to_string(), json!(port));
            }
        }
    }

    match session.ask(name, args) {
        Ok(value) => Ok(http::Reply::json(200, &value)),
        Err(failure) => Ok(http::Reply::failure(status_for(&failure), &failure)),
    }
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
    if req.body.is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_slice::<Value>(&req.body) {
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
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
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
fn fail(
    conn: &mut Transport,
    status: u16,
    failure: Failure,
    no_store: bool,
) -> io::Result<()> {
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
pub(super) fn stream_follow(
    conn: &mut Transport,
    session: &Arc<Session>,
    id: &str,
    from: u64,
) -> io::Result<()> {
    let watcher = session.link.watch(id);
    if let Err(failure) = session.ask("run.follow", json!({ "id": id, "from": from })) {
        session.link.unwatch(&watcher);
        return fail(conn, status_for(&failure), failure, true);
    }
    let head = "HTTP/1.1 200 OK\r\n\
                Content-Type: text/event-stream; charset=utf-8\r\n\
                Cache-Control: no-store\r\n\
                X-Accel-Buffering: no\r\n\
                Connection: close\r\n\r\n";
    if let Err(error) = conn.write_all(head.as_bytes()).and_then(|()| conn.flush()) {
        session.link.unwatch(&watcher);
        let _ = session.ask("run.unfollow", json!({ "id": id }));
        return Err(error);
    }
    let result = 'outer: loop {
        match watcher.receiver.recv_timeout(Duration::from_secs(15)) {
            Ok(Pushed::Lines { lines, .. }) => {
                for line in lines {
                    let text = match serde_json::to_string(&line) {
                        Ok(text) => text,
                        Err(_) => continue,
                    };
                    if let Err(error) = event(conn, "line", &text) {
                        break 'outer Err(error);
                    }
                }
            }
            Ok(Pushed::WatchEnd { end, .. }) => {
                let text = serde_json::to_string(&end).unwrap_or_else(|_| "{}".to_string());
                let _ = event(conn, "end", &text);
                break Ok(());
            }
            Ok(_) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Err(error) = conn.write_all(b": keep-alive\n\n").and_then(|()| conn.flush()) {
                    break Err(error);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
        }
    };
    session.link.unwatch(&watcher);
    // The last stream to leave stops the helper reading the run; the helper
    // counts the streams following it, so this is safe beside another one.
    let _ = session.ask("run.unfollow", json!({ "id": id }));
    result
}

fn event(conn: &mut Transport, name: &str, data: &str) -> io::Result<()> {
    conn.write_all(format!("event: {name}\ndata: {data}\n\n").as_bytes())?;
    conn.flush()
}
