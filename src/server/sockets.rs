//! The WebSocket of the terminal. Binary both ways is the terminal itself; as
//! text, `{"cols","rows"}` comes from the page and `{"busy":…}` and
//! `{"end":…}` go to it (PLAN.md 3.4). The shell is the person's own, opened by
//! their helper, and administrator access does not reach it.

use super::{http, Session, Transport};
use crate::wire::Pushed;
use base64::Engine;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::io::{self, Read, Write};
use std::sync::mpsc::TryRecvError;
use std::sync::Arc;
use std::time::Duration;

/// The constant every WebSocket handshake hashes with its key.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// The largest message either side may send.
const MAX_MESSAGE: usize = 1024 * 1024;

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
    conn.write_all(handshake.as_bytes())?;
    conn.flush()?;

    // The shell, as the person's helper starts it.
    let opened = session.ask("term.open", json!({ "cols": 80, "rows": 24 }));
    let term = match opened {
        Ok(answer) => answer.get("term").and_then(Value::as_u64).unwrap_or(0),
        Err(failure) => {
            let text = json!({ "end": -1, "text": failure.text });
            let _ = send(conn, 0x1, text.to_string().as_bytes());
            let _ = send(conn, 0x8, &[]);
            return Ok(());
        }
    };
    if term == 0 {
        let _ = send(conn, 0x1, br#"{"end":-1}"#);
        let _ = send(conn, 0x8, &[]);
        return Ok(());
    }
    let (pushes, early) = session.link.watch_term(term);

    conn.set_read_timeout(Some(Duration::from_millis(50)))?;
    let mut parser = Parser::new();
    let mut ended = false;
    for pushed in early {
        if handle_pushed(conn, pushed)? {
            ended = true;
        }
    }

    let mut chunk = [0u8; 8192];
    'serve: loop {
        if ended {
            break;
        }
        loop {
            match pushes.try_recv() {
                Ok(pushed) => {
                    if handle_pushed(conn, pushed)? {
                        break 'serve;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = send(conn, 0x1, br#"{"end":-1}"#);
                    break 'serve;
                }
            }
        }
        match conn.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => parser.feed(&chunk[..n]),
            Err(error) if would_block(&error) => continue,
            Err(_) => break,
        }
        while let Some(frame) = parser.next() {
            match frame.opcode {
                0x1 => {
                    if let Ok(value) = serde_json::from_slice::<Value>(&frame.payload) {
                        if let (Some(cols), Some(rows)) = (
                            value.get("cols").and_then(Value::as_u64),
                            value.get("rows").and_then(Value::as_u64),
                        ) {
                            let _ = session.ask(
                                "term.size",
                                json!({ "term": term, "cols": cols, "rows": rows }),
                            );
                        }
                    }
                }
                0x2 => {
                    let data = base64::engine::general_purpose::STANDARD.encode(&frame.payload);
                    if session
                        .ask("term.write", json!({ "term": term, "data": data }))
                        .is_err()
                    {
                        break 'serve;
                    }
                }
                0x8 => break 'serve,
                0x9 => {
                    let _ = send(conn, 0xA, &frame.payload);
                }
                _ => {}
            }
        }
    }

    let _ = session.ask("term.close", json!({ "term": term }));
    session.link.unwatch_term(term);
    let _ = send(conn, 0x8, &[]);
    Ok(())
}

/// One push about the terminal: shell bytes, another program having it, or
/// its end. True when it was the end.
fn handle_pushed(conn: &mut Transport, pushed: Pushed) -> io::Result<bool> {
    match pushed {
        Pushed::TermData { data, .. } => {
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
                send(conn, 0x2, &bytes)?;
            }
            Ok(false)
        }
        Pushed::TermBusy { busy, .. } => {
            send(conn, 0x1, json!({ "busy": busy }).to_string().as_bytes())?;
            Ok(false)
        }
        Pushed::TermEnd { end, .. } => {
            send(conn, 0x1, json!({ "end": end }).to_string().as_bytes())?;
            Ok(true)
        }
        _ => Ok(false),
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

/// A message from the page, once all of it has arrived.
struct Frame {
    opcode: u8,
    payload: Vec<u8>,
}

/// What the page sent, kept across socket timeouts.
struct Parser {
    buffer: Vec<u8>,
}

impl Parser {
    fn new() -> Parser {
        Parser { buffer: Vec::new() }
    }

    fn feed(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
        if self.buffer.len() > 2 * MAX_MESSAGE {
            // A page that sends nonsense is not helped by keeping it.
            self.buffer.clear();
        }
    }

    fn next(&mut self) -> Option<Frame> {
        let bytes = &self.buffer;
        if bytes.len() < 2 {
            return None;
        }
        let opcode = bytes[0] & 0x0f;
        let masked = bytes[1] & 0x80 != 0;
        let short = (bytes[1] & 0x7f) as usize;
        let (length, mut head) = match short {
            126 => {
                if bytes.len() < 4 {
                    return None;
                }
                (u16::from_be_bytes([bytes[2], bytes[3]]) as usize, 4)
            }
            127 => {
                if bytes.len() < 10 {
                    return None;
                }
                let mut value = [0u8; 8];
                value.copy_from_slice(&bytes[2..10]);
                (u64::from_be_bytes(value) as usize, 10)
            }
            length => (length, 2),
        };
        if length > MAX_MESSAGE || !masked {
            // The page must mask; without it the stream cannot be read safely.
            self.buffer.clear();
            return None;
        }
        if bytes.len() < head + 4 + length {
            return None;
        }
        let mask = [bytes[head], bytes[head + 1], bytes[head + 2], bytes[head + 3]];
        head += 4;
        let mut payload = bytes[head..head + length].to_vec();
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
        self.buffer.drain(..head + length);
        Some(Frame { opcode, payload })
    }
}
