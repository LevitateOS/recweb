use crate::http::Request;
use anyhow::{bail, Context, Result};
use base64::Engine;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use sha1::{Digest, Sha1};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread;

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

pub fn handle_websocket(req: &Request, mut stream: TcpStream) -> Result<()> {
    let key = req
        .header("sec-websocket-key")
        .context("missing Sec-WebSocket-Key")?;
    let mut sha = Sha1::new();
    sha.update(key.as_bytes());
    sha.update(WS_GUID.as_bytes());
    let accept = base64::engine::general_purpose::STANDARD.encode(sha.finalize());

    let handshake = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(handshake.as_bytes())?;
    stream.flush()?;

    let pty_system = native_pty_system();
    let pair = pty_system.openpty(PtySize {
        rows: 24,
        cols: 80,
        pixel_width: 0,
        pixel_height: 0,
    })?;

    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/bash".to_string());
    let mut cmd = CommandBuilder::new(shell);
    cmd.env("TERM", "xterm-256color");
    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);

    let mut pty_reader = pair.master.try_clone_reader()?;
    let pty_writer = Arc::new(Mutex::new(pair.master.take_writer()?));
    let master = Arc::new(Mutex::new(pair.master));

    let ws_write = Arc::new(Mutex::new(stream.try_clone()?));
    let ws_write_out = ws_write.clone();
    let reader_thread = thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match pty_reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut sock = ws_write_out.lock().unwrap();
                    if write_ws_frame(&mut sock, 0x1, &buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let mut sock = ws_write_out.lock().unwrap();
        let _ = write_ws_frame(&mut sock, 0x8, &[]);
    });

    while let Ok(Some((opcode, payload))) = read_ws_frame(&mut stream) {
        match opcode {
            0x1 | 0x2 => {
                if payload.starts_with(b"{\"resize\":") {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&payload) {
                        if let (Some(cols), Some(rows)) = (
                            val["resize"]["cols"].as_u64(),
                            val["resize"]["rows"].as_u64(),
                        ) {
                            let _ = master.lock().unwrap().resize(PtySize {
                                rows: rows.clamp(5, 200) as u16,
                                cols: cols.clamp(20, 400) as u16,
                                pixel_width: 0,
                                pixel_height: 0,
                            });
                            continue;
                        }
                    }
                }
                let mut w = pty_writer.lock().unwrap();
                if w.write_all(&payload).is_err() {
                    break;
                }
                let _ = w.flush();
            }
            0x8 => break,
            0x9 => {
                let mut sock = ws_write.lock().unwrap();
                let _ = write_ws_frame(&mut sock, 0xA, &payload);
            }
            _ => {}
        }
    }

    let _ = child.kill();
    let _ = child.wait();
    let _ = reader_thread.join();
    Ok(())
}

fn read_ws_frame(stream: &mut TcpStream) -> Result<Option<(u8, Vec<u8>)>> {
    let mut header = [0u8; 2];
    if let Err(err) = stream.read_exact(&mut header) {
        if err.kind() == std::io::ErrorKind::UnexpectedEof {
            return Ok(None);
        }
        return Err(err.into());
    }
    let opcode = header[0] & 0x0F;
    let masked = (header[1] & 0x80) != 0;
    let mut len = (header[1] & 0x7F) as u64;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext)?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext)?;
        len = u64::from_be_bytes(ext);
    }
    if len > 1024 * 1024 {
        bail!("websocket frame too large");
    }
    let mask = if masked {
        let mut m = [0u8; 4];
        stream.read_exact(&mut m)?;
        Some(m)
    } else {
        None
    };
    let mut payload = vec![0u8; len as usize];
    if len > 0 {
        stream.read_exact(&mut payload)?;
    }
    if let Some(m) = mask {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= m[i % 4];
        }
    }
    Ok(Some((opcode, payload)))
}

fn write_ws_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> Result<()> {
    let mut header = Vec::with_capacity(10);
    header.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len < 126 {
        header.push(len as u8);
    } else if len <= u16::MAX as usize {
        header.push(126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    stream.write_all(&header)?;
    if !payload.is_empty() {
        stream.write_all(payload)?;
    }
    stream.flush()?;
    Ok(())
}
