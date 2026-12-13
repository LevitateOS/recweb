//! The web server: the listener, TLS, requests, assets, signing in, the API
//! and sockets. It faces the network and can do nothing by itself; every
//! question goes down to a [`session::Link`].

pub mod api;
pub mod assets;
pub mod http;
pub mod signin;
pub mod sockets;
pub mod tls;

use crate::session::{self, Link};
use crate::wire::{Failure, FailureKind};
use rustls::ServerConfig;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::io::FromRawFd;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How long a person stays signed in.
const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);
/// How long administrator access stays on without a request the person made.
const ADMIN_IDLE: Duration = Duration::from_secs(15 * 60);
/// How long a connection may take over its headers.
const HEADER_SECONDS: u64 = 15;

/// What `/api/hello` says about this computer, read once at start.
pub struct Facts {
    pub host: String,
    pub os_id: String,
    pub os_name: String,
    pub os_version: String,
    pub look: &'static str,
    /// One root or two.
    pub roots: u8,
}

impl Facts {
    fn read(dev: bool) -> Facts {
        let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let field = |name: &str| {
            release
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
                .map(|value| value.trim().trim_matches('"').to_string())
                .filter(|value| !value.is_empty())
        };
        let os_id = field("ID").unwrap_or_default();
        let look = if os_id.starts_with("levitate") {
            "levitateos"
        } else if os_id.starts_with("acorn") {
            "acornos"
        } else {
            "emberos"
        };
        // In development the stand-ins are told what to be; otherwise the two
        // things recab leaves on a two-root computer decide.
        let roots = if dev {
            match std::env::var("RECWEB_AB").ok().as_deref() {
                Some("1") => 2,
                Some("0") => 1,
                _ => installed_roots(),
            }
        } else {
            installed_roots()
        };
        Facts {
            host: tls::hostname(),
            os_name: field("NAME").unwrap_or_else(|| "Linux".to_string()),
            os_version: field("VERSION_ID")
                .or_else(|| field("VERSION"))
                .unwrap_or_default(),
            os_id,
            look,
            roots,
        }
    }
}

/// One root or two: two when `/usr/lib/recab/immutable` or
/// `/var/lib/recab/installation.json` exists, as `releaseInstaller()` in
/// `gui/kit/release.cpp` decides.
fn installed_roots() -> u8 {
    if Path::new("/usr/lib/recab/immutable").exists()
        || Path::new("/var/lib/recab/installation.json").exists()
    {
        2
    } else {
        1
    }
}

/// One signed-in person: the helper that runs as them, and whether
/// administrator access is on.
pub struct Session {
    pub token: String,
    pub user: String,
    pub link: Arc<Link>,
    pub started: Instant,
    /// When administrator access was last used, while it is on.
    pub admin: Arc<Mutex<Option<Instant>>>,
}

impl Session {
    /// Ask the person's helper one question.
    pub fn ask(&self, op: &str, args: serde_json::Value) -> Result<serde_json::Value, Failure> {
        self.link.ask(op, args)
    }

    pub fn admin_on(&self) -> bool {
        self.admin.lock().map(|when| when.is_some()).unwrap_or(false)
    }

    /// A request the person made keeps administrator access on; a page's own
    /// reading, and following a run, do not.
    pub fn touch(&self, auto: bool, follow: bool) {
        if auto || follow {
            return;
        }
        if let Ok(mut when) = self.admin.lock() {
            if when.is_some() {
                *when = Some(Instant::now());
            }
        }
    }

    fn expired(&self) -> bool {
        self.started.elapsed() > SESSION_TTL || !self.link.alive()
    }
}

/// Everything the connections share.
pub struct App {
    pub dev: bool,
    /// TLS on the listener the connections come in on.
    pub secure: bool,
    pub facts: Facts,
    pub sessions: Mutex<HashMap<String, Arc<Session>>>,
    /// Connections being served right now.
    pub open: AtomicUsize,
    last_seen: Mutex<Instant>,
    pub limits: signin::Limits,
}

impl App {
    pub fn session(&self, token: &str) -> Option<Arc<Session>> {
        let mut sessions = self.sessions.lock().ok()?;
        let session = sessions.get(token)?.clone();
        if session.expired() {
            sessions.remove(token);
            session.link.close();
            return None;
        }
        Some(session)
    }

    pub fn insert(&self, session: Arc<Session>) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.insert(session.token.clone(), session);
        }
    }

    pub fn remove(&self, token: &str) -> Option<Arc<Session>> {
        self.sessions.lock().ok()?.remove(token)
    }

    pub fn signed_in(&self) -> usize {
        self.sessions.lock().map(|sessions| sessions.len()).unwrap_or(0)
    }

    pub fn see(&self) -> Vec<Arc<Session>> {
        self.sessions
            .lock()
            .map(|sessions| sessions.values().cloned().collect())
            .unwrap_or_default()
    }

    fn saw_a_connection(&self) {
        if let Ok(mut seen) = self.last_seen.lock() {
            *seen = Instant::now();
        }
    }

    fn quiet_for(&self) -> Duration {
        self.last_seen
            .lock()
            .map(|seen| seen.elapsed())
            .unwrap_or_default()
    }
}

/// Serve until told to stop.
pub fn serve(bind: String, idle_exit_secs: u64, dev: bool) -> anyhow::Result<()> {
    if session::euid() == 0 {
        anyhow::bail!(
            "recweb must not run as root, with or without --dev: the service runs as the recweb \
             account, and the helpers it starts go up from there"
        );
    }
    let listener = listener(&bind)?;
    let local = listener.local_addr()?;
    if dev && !local.ip().is_loopback() {
        anyhow::bail!("--dev answers only on loopback, not on {}", local.ip());
    }
    let secure = !dev && !local.ip().is_loopback();
    let tls = if secure {
        Some(tls::server_config(Path::new(tls::STATE_DIR))?)
    } else {
        None
    };

    let now = Instant::now();
    let app = Arc::new(App {
        dev,
        secure,
        facts: Facts::read(dev),
        sessions: Mutex::new(HashMap::new()),
        open: AtomicUsize::new(0),
        last_seen: Mutex::new(now),
        limits: signin::Limits::new(),
    });

    if dev {
        let session = signin::dev_session(&app)?;
        println!(
            "recweb --dev: open http://{}/?token={}",
            authority(local),
            session.token
        );
    } else {
        eprintln!(
            "recweb listening on {local}{}",
            if secure { " (HTTPS)" } else { " (HTTP, loopback only)" }
        );
    }

    housekeeping(app.clone(), idle_exit_secs);

    for incoming in listener.incoming() {
        match incoming {
            Ok(socket) => {
                let app = app.clone();
                let tls = tls.clone();
                thread::spawn(move || {
                    if let Err(error) = connection(&app, socket, tls) {
                        if !quiet(&error) {
                            eprintln!("recweb: connection: {error}");
                        }
                    }
                });
            }
            Err(error) => {
                eprintln!("recweb: accept: {error}");
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
    Ok(())
}

fn quiet(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::WouldBlock
            | io::ErrorKind::TimedOut
    )
}

/// The address the page is reached by, for the line `--dev` prints.
fn authority(local: SocketAddr) -> String {
    local.to_string()
}

fn listener(bind: &str) -> anyhow::Result<TcpListener> {
    if let Some(listener) = systemd_listener() {
        return Ok(listener);
    }
    TcpListener::bind(bind).map_err(|error| anyhow::anyhow!("cannot listen on {bind}: {error}"))
}

/// The socket systemd passes on file descriptor 3, when it started this.
fn systemd_listener() -> Option<TcpListener> {
    let count: i32 = std::env::var("LISTEN_FDS").ok()?.parse().ok()?;
    if count < 1 {
        return None;
    }
    if let Ok(pid) = std::env::var("LISTEN_PID") {
        if let Ok(pid) = pid.parse::<u32>() {
            if pid != std::process::id() {
                return None;
            }
        }
    }
    Some(unsafe { TcpListener::from_raw_fd(3) })
}

// -------------------------------------------------------------- connections

/// The bytes of one connection, plain or over TLS.
pub enum Transport {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ServerConnection, TcpStream>>),
}

impl Transport {
    fn tcp(&self) -> &TcpStream {
        match self {
            Transport::Plain(socket) => socket,
            Transport::Tls(stream) => &stream.sock,
        }
    }

    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        self.tcp().set_read_timeout(timeout)
    }

    pub fn peer(&self) -> String {
        self.tcp()
            .peer_addr()
            .map(|address| address.ip().to_string())
            .unwrap_or_else(|_| "unknown".to_string())
    }
}

impl Read for Transport {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Transport::Plain(socket) => socket.read(buffer),
            Transport::Tls(stream) => stream.read(buffer),
        }
    }
}

impl Write for Transport {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            Transport::Plain(socket) => socket.write(buffer),
            Transport::Tls(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Transport::Plain(socket) => socket.flush(),
            Transport::Tls(stream) => stream.flush(),
        }
    }
}

struct Open<'a>(&'a AtomicUsize);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn connection(app: &Arc<App>, socket: TcpStream, tls: Option<Arc<ServerConfig>>) -> io::Result<()> {
    app.open.fetch_add(1, Ordering::SeqCst);
    let _open = Open(&app.open);
    app.saw_a_connection();
    let _ = socket.set_nodelay(true);
    socket.set_read_timeout(Some(Duration::from_secs(HEADER_SECONDS)))?;
    socket.set_write_timeout(Some(Duration::from_secs(60)))?;

    match tls {
        None => {
            let mut transport = Transport::Plain(socket);
            serve_one(app, &mut transport)
        }
        Some(config) => {
            let mut first = [0u8; 1];
            match socket.peek(&mut first) {
                Ok(0) => return Ok(()),
                Ok(_) => {}
                Err(error) if quiet(&error) => return Ok(()),
                Err(error) => return Err(error),
            }
            if first[0] != 0x16 {
                // Plain HTTP on the TLS port: say where to go.
                let mut reader = &socket;
                let request = http::read_request(&mut reader).ok().flatten();
                let reply = match &request {
                    Some(request) => http::Reply::redirect(
                        308,
                        format!("https://{}{}", host_of(request, socket.local_addr().ok()), request.target),
                    ),
                    None => http::Reply::text(400, "This port answers HTTPS only.\n"),
                };
                let mut transport = Transport::Plain(socket);
                return http::write_reply(&mut transport, &reply, false);
            }
            let stream = tls::stream(config, socket)
                .map_err(|error| io::Error::new(io::ErrorKind::Other, format!("{error:#}")))?;
            let mut transport = Transport::Tls(Box::new(stream));
            serve_one(app, &mut transport)
        }
    }
}

/// The `Host` the browser used, made safe for a `Location`.
fn host_of(request: &http::Request, local: Option<SocketAddr>) -> String {
    let fallback = local
        .map(|address| address.to_string())
        .unwrap_or_else(|| "localhost".to_string());
    let Some(host) = request.host() else {
        return fallback;
    };
    if host.is_empty()
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
    {
        return fallback;
    }
    if host.contains(':') {
        host.to_string()
    } else {
        match local {
            Some(address) => format!("{host}:{}", address.port()),
            None => host.to_string(),
        }
    }
}

fn serve_one(app: &Arc<App>, conn: &mut Transport) -> io::Result<()> {
    let request = match http::read_request(conn) {
        Ok(Some(request)) => request,
        Ok(None) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            let reply = http::Reply::text(400, &format!("Bad request: {error}\n"));
            return http::write_reply(conn, &reply, false);
        }
        Err(error) => return Err(error),
    };
    api::handle(app, &request, conn)
}

// ---------------------------------------------------------- housekeeping

fn housekeeping(app: Arc<App>, idle_exit_secs: u64) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(5));

        // Sessions that lived too long, and helpers that ended.
        let now = Instant::now();
        let mut ended = Vec::new();
        if let Ok(mut sessions) = app.sessions.lock() {
            sessions.retain(|token, session| {
                let keep = now.duration_since(session.started) <= SESSION_TTL && session.link.alive();
                if !keep {
                    ended.push((token.clone(), session.clone()));
                }
                keep
            });
        }
        for (token, session) in ended {
            eprintln!(
                "recweb session: account={} result={}",
                session.user,
                if session.link.alive() {
                    "ended after 12 hours"
                } else {
                    "its helper ended"
                }
            );
            let _ = token;
            session.link.close();
        }

        // Administrator access without a request the person made.
        for session in app.see() {
            let idle = session
                .admin
                .lock()
                .ok()
                .and_then(|when| *when)
                .map(|when| when.elapsed() > ADMIN_IDLE)
                .unwrap_or(false);
            if !idle {
                continue;
            }
            let link = session.link.clone();
            let admin = session.admin.clone();
            thread::spawn(move || {
                let _ = link.ask("admin.off", serde_json::json!({}));
                if let Ok(mut when) = admin.lock() {
                    *when = None;
                }
            });
        }

        // Idle exit: nobody signed in, nothing open, long enough quiet. Runs do
        // not keep it alive; they do not need it.
        if idle_exit_secs > 0
            && app.open.load(Ordering::SeqCst) == 0
            && app.signed_in() == 0
            && app.quiet_for() >= Duration::from_secs(idle_exit_secs)
        {
            eprintln!("recweb: nothing has asked for {idle_exit_secs} seconds; stopping");
            for session in app.see() {
                session.link.close();
            }
            std::process::exit(0);
        }
    });
}

/// A failure the page shows, from any layer.
pub fn status_for(failure: &Failure) -> u16 {
    match failure.kind {
        FailureKind::BadRequest => 400,
        FailureKind::BadPassword | FailureKind::NotAllowed | FailureKind::NeedsAdmin => 403,
        FailureKind::Refused => 409,
        FailureKind::Gone => 410,
        FailureKind::Failed => 500,
    }
}
