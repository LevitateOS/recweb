//! HTTP request router for recweb: enforces Host, Origin, and session cookie
//! invariants, serves static assets, upgrades `/terminal/ws`, answers `/ui/ping`,
//! and dispatches all HTML/HTMX/SSE routes to [`crate::ui`].

use super::{assets, http, App, Transport};
use std::io;
use std::sync::Arc;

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
    if !app.secure && !host_answers(req) {
        let reply = http::Reply::html(
            403,
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Forbidden</title></head>\
             <body><p>This page answers only as localhost, 127.0.0.1 or [::1].</p></body></html>"
                .to_string(),
        );
        http::write_reply(conn, &reply, true)?;
        return Ok(false);
    }

    if (req.method == "POST" || req.is_websocket()) && !same_origin(req, app.secure) {
        let reply = http::Reply::html(
            403,
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Forbidden</title></head>\
             <body><p>That request did not come from this page.</p></body></html>"
                .to_string(),
        );
        http::write_reply(conn, &reply, true)?;
        return Ok(false);
    }

    // The session cookie, or in development the address recweb printed.
    let mut session = req
        .cookie(&cookie_name(req))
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

    if let Some(session) = &session {
        let by_person = req.header("x-recweb-auto") != Some("1") && !req.path.ends_with("/events");
        session.touch(by_person);
    }

    // Serve static assets (CSS, fonts, vendored libraries, minimal local JS).
    if let Some(asset) = assets::find(&req.path) {
        if req.method != "GET" {
            let reply = http::Reply::text(405, "Method not allowed.\n").header("Allow", "GET");
            http::write_reply(conn, &reply, false)?;
            return Ok(false);
        }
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

    // Lightweight offline-recovery probe (used by recweb.js when the server restarts).
    if req.path == "/ui/ping" {
        if req.method != "GET" {
            let reply = http::Reply::text(405, "Method not allowed.\n").header("Allow", "GET");
            http::write_reply(conn, &reply, true)?;
            return Ok(false);
        }
        let status = if session.is_some() { 200 } else { 401 };
        let keep_alive = allow_keep_alive && req.keep_alive;
        http::write_reply_keep_alive(conn, &http::Reply::text(status, ""), true, keep_alive)?;
        return Ok(keep_alive);
    }

    // Terminal WebSocket upgrade.
    if req.path == "/terminal/ws" {
        if req.method != "GET" {
            let reply = http::Reply::text(405, "Method not allowed.\n").header("Allow", "GET");
            http::write_reply(conn, &reply, true)?;
            return Ok(false);
        }
        let Some(session) = session else {
            http::write_reply(conn, &http::Reply::text(401, "Sign in first.\n"), true)?;
            return Ok(false);
        };
        if !req.is_websocket() {
            http::write_reply(
                conn,
                &http::Reply::text(400, "The terminal is a WebSocket.\n"),
                true,
            )?;
            return Ok(false);
        }
        super::sockets::terminal(req, conn, &session)?;
        return Ok(false);
    }

    crate::ui::handle(app, req, conn, session.as_ref(), set_cookie, allow_keep_alive)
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
    format!(
        "{}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={COOKIE_AGE}{}",
        cookie_name(req),
        if app.secure { "; Secure" } else { "" }
    )
}

pub fn make_clear_cookie(app: &App, req: &http::Request) -> String {
    format!(
        "{}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0{}",
        cookie_name(req),
        if app.secure { "; Secure" } else { "" }
    )
}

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
