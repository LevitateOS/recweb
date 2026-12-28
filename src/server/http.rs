//! One HTTP request and one answer: just enough of HTTP/1.1 for one page and
//! its API. One request per connection, no pipelining, no chunked bodies.

use super::Transport;
use crate::wire::Failure;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};

/// The longest request line and block of headers accepted.
const MAX_LINE: usize = 8 * 1024;
const MAX_HEADER_BYTES: usize = 16 * 1024;
/// The largest request body accepted: an operation's arguments and no more.
const MAX_BODY: usize = 128 * 1024;

/// What the page asked for.
pub struct Request {
    pub method: String,
    /// The path and query, exactly as they came.
    pub target: String,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub keep_alive: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn cookie(&self, name: &str) -> Option<String> {
        let header = self.header("cookie")?;
        for part in header.split(';') {
            if let Some((key, value)) = part.trim().split_once('=') {
                if key.trim() == name {
                    return Some(value.trim().to_string());
                }
            }
        }
        None
    }

    pub fn query_arg(&self, name: &str) -> Option<&str> {
        self.query.get(name).map(String::as_str)
    }

    /// The address the browser used, as it said it in `Host`.
    pub fn host(&self) -> Option<&str> {
        self.header("host").map(str::trim).filter(|h| !h.is_empty())
    }

    /// Whether the request asks to be upgraded to a WebSocket.
    pub fn is_websocket(&self) -> bool {
        self.header("upgrade")
            .is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
    }

    /// Whether the request came from HTMX.
    pub fn is_htmx(&self) -> bool {
        self.header("hx-request") == Some("true")
    }

    /// Whether HTMX is restoring browser history (expects full page or non-fragment).
    pub fn is_hx_history_restore(&self) -> bool {
        self.header("hx-history-restore-request") == Some("true")
    }
}

fn bad(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

/// Read one line of at most `limit` bytes, without its end. What is longer is
/// refused after that many, not after all of it. None at the end of the input.
fn read_line(reader: &mut impl BufRead, limit: usize) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    reader.take(limit as u64).read_until(b'\n', &mut line)?;
    if line.is_empty() && limit > 0 {
        return Ok(None);
    }
    if line.pop() != Some(b'\n') {
        return Err(bad(if line.len() + 1 >= limit {
            "the request line or the headers are too long"
        } else {
            "the request ended inside its headers"
        }));
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line
        .iter()
        .any(|byte| byte.is_ascii_control() && *byte != b'\t')
    {
        return Err(bad("a control character in the request"));
    }
    Ok(Some(String::from_utf8_lossy(&line).into_owned()))
}

/// Read one request, within the time the connection has for it. `None` when
/// the other end closed before saying anything.
pub fn read_request(conn: &mut Transport) -> io::Result<Option<Request>> {
    let mut reader = BufReader::new(conn);

    let Some(request_line) = read_line(&mut reader, MAX_LINE)? else {
        return Ok(None);
    };
    if request_line.contains('\t') {
        return Err(bad("a control character in the request"));
    }
    let mut parts = request_line.split(' ');
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    let version = parts.next().unwrap_or_default();
    if method.is_empty() || target.is_empty() || version.is_empty() || parts.next().is_some() {
        return Err(bad("unreadable request line"));
    }
    if !version.starts_with("HTTP/1.") {
        return Err(bad("unsupported HTTP version"));
    }
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    if !raw_path.starts_with('/') {
        return Err(bad("the request target is not a path"));
    }
    let path = percent_decode(raw_path);
    let query = parse_query(raw_query);

    let mut headers = HashMap::new();
    let mut left = MAX_HEADER_BYTES;
    loop {
        let Some(line) = read_line(&mut reader, left)? else {
            return Err(bad("the request ended inside its headers"));
        };
        if line.is_empty() {
            break;
        }
        left = left.saturating_sub(line.len() + 1);
        let Some((name, value)) = line.split_once(':') else {
            return Err(bad("unreadable header"));
        };
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
        {
            return Err(bad("unreadable header"));
        }
        let name = name.to_ascii_lowercase();
        let single = matches!(name.as_str(), "host" | "origin" | "content-length");
        if headers.insert(name, value.trim().to_string()).is_some() && single {
            return Err(bad("a header that may come once came twice"));
        }
    }

    if headers.get("host").is_none_or(|host| host.is_empty()) {
        return Err(bad("the request names no Host"));
    }
    if headers.contains_key("transfer-encoding") {
        return Err(bad("chunked request bodies are not accepted"));
    }
    let length = match headers.get("content-length") {
        Some(value) if value.bytes().all(|byte| byte.is_ascii_digit()) => value
            .parse::<usize>()
            .map_err(|_| bad("unreadable Content-Length"))?,
        Some(_) => return Err(bad("unreadable Content-Length")),
        None => 0,
    };
    if length > MAX_BODY {
        return Err(bad("the request body is too large"));
    }
    reader.get_mut().expect_body();
    let mut body = Vec::new();
    reader.by_ref().take(length as u64).read_to_end(&mut body)?;
    if body.len() < length {
        return Err(bad("the request ended inside its body"));
    }

    let pipelined = !reader.buffer().is_empty();
    let keep_alive = !pipelined
        && match headers.get("connection") {
            Some(value) => {
                let lower = value.to_ascii_lowercase();
                if lower.split(',').any(|t| t.trim() == "close") {
                    false
                } else if version == "HTTP/1.1" {
                    true
                } else {
                    lower.split(',').any(|t| t.trim() == "keep-alive")
                }
            }
            None => version == "HTTP/1.1",
        };

    Ok(Some(Request {
        method: method.to_string(),
        target: target.to_string(),
        path,
        query,
        headers,
        body,
        keep_alive,
    }))
}

fn parse_query(raw: &str) -> HashMap<String, String> {
    parse_query_map(raw)
}

pub fn parse_query_map(raw: &str) -> HashMap<String, String> {
    let mut query = HashMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        query.insert(percent_decode(key), percent_decode(value));
    }
    query
}

/// Parse an `application/x-www-form-urlencoded` body into single-value map (last wins).
pub fn parse_form(body: &[u8]) -> HashMap<String, String> {
    parse_query_map(&String::from_utf8_lossy(body))
}

/// Parse an `application/x-www-form-urlencoded` body preserving repeated keys.
pub fn parse_form_multi(body: &[u8]) -> HashMap<String, Vec<String>> {
    let raw = String::from_utf8_lossy(body);
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for pair in raw.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        map.entry(percent_decode(key))
            .or_default()
            .push(percent_decode(value));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                match (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                    (Some(high), Some(low)) => {
                        out.push((high << 4) | low);
                        i += 3;
                    }
                    _ => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// The one policy for everything recweb sends. Inline styles are allowed
/// because xterm.js writes its own; scripts never are.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; \
     style-src 'self' 'unsafe-inline'; font-src 'self'; img-src 'self' data:; \
     connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// One answer, before its headers are written.
pub struct Reply {
    pub status: u16,
    pub content_type: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Reply {
            status,
            content_type: content_type.to_string(),
            headers: Vec::new(),
            body: body.into(),
        }
    }

    pub fn json<T: Serialize>(status: u16, value: &T) -> Self {
        let body = serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec());
        Reply::new(status, "application/json; charset=utf-8", body)
    }

    pub fn text(status: u16, text: &str) -> Self {
        Reply::new(
            status,
            "text/plain; charset=utf-8",
            text.as_bytes().to_vec(),
        )
    }

    pub fn html(status: u16, html: String) -> Self {
        Reply::new(status, "text/html; charset=utf-8", html.into_bytes())
    }

    /// The one shape every failure takes: `{"error":{…}}` as in docs/how-it-works.md 2.1.
    pub fn failure(status: u16, failure: &Failure) -> Self {
        Reply::json(status, &serde_json::json!({ "error": failure }))
    }

    pub fn redirect(status: u16, location: String) -> Self {
        let mut reply = Reply::new(status, "text/plain; charset=utf-8", Vec::new());
        reply.headers.push(("Location".to_string(), location));
        reply
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        410 => "Gone",
        413 => "Content Too Large",
        421 => "Misdirected Request",
        500 => "Internal Server Error",
        _ => "Unknown",
    }
}

/// The headers every answer carries. `no_store` is for `/api`, where nothing
/// may be kept.
pub fn common_headers(no_store: bool) -> String {
    common_headers_conn(no_store, false)
}

fn common_headers_conn(no_store: bool, keep_alive: bool) -> String {
    format!(
        "Content-Security-Policy: {CONTENT_SECURITY_POLICY}\r\n\
         X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n\
         Cache-Control: {}\r\nConnection: {}\r\n",
        if no_store { "no-store" } else { "no-cache" },
        if keep_alive {
            "keep-alive\r\nKeep-Alive: timeout=15"
        } else {
            "close"
        }
    )
}

/// Write one answer, closing the connection afterwards.
pub fn write_reply(conn: &mut Transport, reply: &Reply, no_store: bool) -> io::Result<()> {
    write_reply_keep_alive(conn, reply, no_store, false)
}

/// Write one answer, optionally keeping the HTTP/1.1 connection alive.
pub fn write_reply_keep_alive(
    conn: &mut Transport,
    reply: &Reply,
    no_store: bool,
    keep_alive: bool,
) -> io::Result<()> {
    conn.expect_reply();
    let no_body = matches!(reply.status, 204 | 304);
    let mut head = if no_body {
        format!(
            "HTTP/1.1 {} {}\r\n{}",
            reply.status,
            reason(reply.status),
            common_headers_conn(no_store, keep_alive),
        )
    } else {
        format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}",
            reply.status,
            reason(reply.status),
            reply.content_type,
            reply.body.len(),
            common_headers_conn(no_store, keep_alive),
        )
    };
    for (name, value) in &reply.headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    conn.write_all(head.as_bytes())?;
    if !no_body && !reply.body.is_empty() {
        conn.write_all(&reply.body)?;
    }
    conn.flush()
}
