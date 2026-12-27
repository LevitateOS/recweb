//! The WebSocket of the terminal. Binary both ways is the terminal itself; as
//! text, `{"cols","rows"}` comes from the page and `{"busy":…}` and
//! `{"end":…}` go to it (docs/how-it-works.md 2.4). The shell is the person's own, opened by
//! their helper, and administrator access does not reach it.

use super::{http, Session, Transport};
use crate::session::OpenTerm;
use crate::wire::Pushed;
use base64::Engine;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::io::{self, Read, Write};
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The constant every WebSocket handshake hashes with its key.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// The largest message the page may send, whole or in fragments.
const MAX_MESSAGE: usize = 1024 * 1024;
/// How long the page is waited for before the shell is looked at again: next
/// to nothing while either of them says something, so that typing is felt at
/// once, and longer when both are quiet.
const BUSY_WAIT: Duration = Duration::from_millis(2);
const QUIET_WAIT: Duration = Duration::from_millis(50);
const QUIET_AFTER: Duration = Duration::from_millis(500);
/// How much of what the shell says is sent before the page is heard again: an
/// endless output must not keep Ctrl+C out.
const PUSHES_AT_ONCE: usize = 64;

/// The helper hears after this many written bytes, or once all are written, that
/// the shell may go on.
const ACK_BYTES: usize = 32 * 1024;

/// Why a WebSocket is closed (RFC 6455, 7.4.1).
const CLOSE_NORMAL: u16 = 1000;
const CLOSE_PROTOCOL: u16 = 1002;
const CLOSE_TOO_LARGE: u16 = 1009;

/// Serve `/api/terminal` once the request is known to be one.
pub fn terminal(
    req: &http::Request,
    conn: &mut Transport,
    session: &Arc<Session>,
) -> io::Result<()> {
    let key = req
        .header("sec-websocket-key")
        .map(str::trim)
        .filter(|key| !key.is_empty());
    let Some(key) = key else {
        return http::write_reply(
            conn,
            &http::Reply::text(400, "This is not a WebSocket handshake.\n"),
            true,
        );
    };
    if req.header("sec-websocket-version") != Some("13") {
        return http::write_reply(
            conn,
            &http::Reply::text(400, "This page speaks WebSocket version 13.\n"),
            true,
        );
    }
    let mut hash = Sha1::new();
    hash.update(key.as_bytes());
    hash.update(GUID.as_bytes());
    let accept = base64::engine::general_purpose::STANDARD.encode(hash.finalize());
    let handshake = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    conn.expect_stream()?;
    conn.write_all(handshake.as_bytes())?;
    conn.flush()?;

    // The shell, as the person's helper starts it.
    let opened = match session.link.open_term(80, 24) {
        Ok(opened) => opened,
        Err(failure) => {
            send_text(conn, json!({ "end": -1, "text": failure.text }))?;
            return send_close(conn, CLOSE_NORMAL);
        }
    };
    let code = converse(conn, session, &opened);
    session.link.close_term(opened.term);
    send_close(conn, code?)
}

/// Carry both ways until one side ends, and say with what code to close.
fn converse(conn: &mut Transport, session: &Session, opened: &OpenTerm) -> io::Result<u16> {
    let term = opened.term;
    let mut parser = Parser::default();
    let mut chunk = [0u8; 8192];
    let mut heard = Instant::now();
    let mut written = 0;
    loop {
        for _ in 0..PUSHES_AT_ONCE {
            match opened.receiver.try_recv() {
                Ok(pushed) => {
                    heard = Instant::now();
                    let Some(bytes) = handle_pushed(conn, pushed)? else {
                        return Ok(CLOSE_NORMAL);
                    };
                    written += bytes;
                    if written < ACK_BYTES {
                        continue;
                    }
                }
                Err(TryRecvError::Empty) if written == 0 => break,
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    send_text(conn, json!({ "end": -1 }))?;
                    return Ok(CLOSE_NORMAL);
                }
            }
            let ack = json!({ "term": term, "bytes": std::mem::take(&mut written) });
            session.link.tell("term.ack", ack);
        }
        conn.set_read_timeout(if heard.elapsed() < QUIET_AFTER {
            BUSY_WAIT
        } else {
            QUIET_WAIT
        })?;
        match conn.read(&mut chunk) {
            Ok(0) => return Ok(CLOSE_NORMAL),
            Ok(n) => parser.buffer.extend_from_slice(&chunk[..n]),
            Err(error) if would_block(&error) => continue,
            Err(error) => return Err(error),
        }
        heard = Instant::now();
        loop {
            let (opcode, payload) = match parser.next() {
                Ok(Some(message)) => message,
                Ok(None) => break,
                Err(code) => return Ok(code),
            };
            match opcode {
                TEXT => {
                    if let Ok(size) = serde_json::from_slice::<Value>(&payload) {
                        if size["cols"].is_u64() && size["rows"].is_u64() {
                            let _ = session.ask(
                                "term.size",
                                json!({ "term": term, "cols": size["cols"], "rows": size["rows"] }),
                            );
                        }
                    }
                }
                BINARY => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&payload);
                    // Not waited for: this loop also carries the shell's
                    // words to the page. A terminal that ended says so itself.
                    session
                        .link
                        .tell("term.write", json!({ "term": term, "data": data }));
                }
                CLOSE => return Ok(CLOSE_NORMAL),
                PING => send(conn, PONG, &payload)?,
                _ => {}
            }
        }
    }
}

/// One push about the terminal: shell bytes, another program having it, or its
/// end. How many of the shell's bytes were written; None at the end.
fn handle_pushed(conn: &mut Transport, pushed: Pushed) -> io::Result<Option<usize>> {
    match pushed {
        Pushed::TermData { data, .. } => {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .unwrap_or_default();
            send(conn, BINARY, &bytes)?;
            Ok(Some(bytes.len()))
        }
        Pushed::TermBusy { busy, .. } => {
            send_text(conn, json!({ "busy": busy }))?;
            Ok(Some(0))
        }
        Pushed::TermEnd { end, .. } => {
            send_text(conn, json!({ "end": end }))?;
            Ok(None)
        }
        _ => Ok(Some(0)),
    }
}

fn would_block(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

fn send(conn: &mut Transport, opcode: u8, payload: &[u8]) -> io::Result<()> {
    conn.write_all(&frame(opcode, payload))?;
    conn.flush()
}

fn send_text(conn: &mut Transport, value: Value) -> io::Result<()> {
    send(conn, TEXT, value.to_string().as_bytes())
}

fn send_close(conn: &mut Transport, code: u16) -> io::Result<()> {
    send(conn, CLOSE, &code.to_be_bytes())
}

/// One frame from the server: never masked.
fn frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x80 | (opcode & 0x0f));
    let length = payload.len();
    if length < 126 {
        frame.push(length as u8);
    } else if length <= u16::MAX as usize {
        frame.push(126);
        frame.extend_from_slice(&(length as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(length as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    frame
}

/// The kinds of frames.
const CONTINUATION: u8 = 0x0;
const TEXT: u8 = 0x1;
const BINARY: u8 = 0x2;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xA;

/// What the page sent, kept across socket timeouts.
#[derive(Default)]
struct Parser {
    buffer: Vec<u8>,
    /// The kind and the payload so far of a message that comes in fragments.
    partial: Option<(u8, Vec<u8>)>,
}

impl Parser {
    /// The next whole message: its kind and payload. None when more has to
    /// come first. After an error, which is the code to close with, nothing
    /// that follows can be read as frames.
    fn next(&mut self) -> Result<Option<(u8, Vec<u8>)>, u16> {
        while let Some((last, opcode, payload)) = self.frame()? {
            if opcode >= CLOSE {
                return Ok(Some((opcode, payload)));
            }
            let (kind, whole) = match (self.partial.take(), opcode) {
                (None, TEXT | BINARY) => (opcode, payload),
                (Some((kind, mut whole)), CONTINUATION) => {
                    whole.extend_from_slice(&payload);
                    (kind, whole)
                }
                _ => return Err(CLOSE_PROTOCOL),
            };
            if whole.len() > MAX_MESSAGE {
                return Err(CLOSE_TOO_LARGE);
            }
            if last {
                return Ok(Some((kind, whole)));
            }
            self.partial = Some((kind, whole));
        }
        Ok(None)
    }

    /// The next frame, once all of it has arrived: whether it is its message's
    /// last, its kind and its payload.
    fn frame(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>, u16> {
        let bytes = &self.buffer;
        if bytes.len() < 2 {
            return Ok(None);
        }
        let last = bytes[0] & 0x80 != 0;
        let reserved = bytes[0] & 0x70 != 0;
        let opcode = bytes[0] & 0x0f;
        let masked = bytes[1] & 0x80 != 0;
        let short = bytes[1] & 0x7f;
        let known = match opcode {
            CONTINUATION | TEXT | BINARY => true,
            // These come whole and short.
            CLOSE | PING | PONG => last && short < 126,
            _ => false,
        };
        if reserved || !masked || !known {
            return Err(CLOSE_PROTOCOL);
        }
        let extended = match short {
            126 => 2,
            127 => 8,
            _ => 0,
        };
        let head = 2 + extended;
        if bytes.len() < head {
            return Ok(None);
        }
        let length = match extended {
            0 => u64::from(short),
            _ => bytes[2..head]
                .iter()
                .fold(0, |length, byte| length << 8 | u64::from(*byte)),
        };
        if length > MAX_MESSAGE as u64 {
            return Err(CLOSE_TOO_LARGE);
        }
        let start = head + 4;
        let end = start + length as usize;
        if bytes.len() < end {
            return Ok(None);
        }
        let mask = &bytes[head..start];
        let payload = bytes[start..end]
            .iter()
            .zip(mask.iter().cycle())
            .map(|(byte, mask)| byte ^ mask)
            .collect();
        self.buffer.drain(..end);
        Ok(Some((last, opcode, payload)))
    }
}
