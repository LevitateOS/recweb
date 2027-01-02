//! The web server: the listener, TLS, HTTP framing, static assets, signing in,
//! request routing, and the terminal WebSocket. It faces the network and can do
//! nothing by itself; every question goes down to a [`session::Link`].

pub mod assets;
pub mod http;
pub mod router;
pub mod signin;
pub mod sockets;
pub mod tls;

use crate::session::{self, Link};
use crate::wire::{Failure, FailureKind};
use rustls::ServerConfig;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::io::FromRawFd;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How long a person stays signed in.
const SESSION_TTL: Duration = Duration::from_secs(12 * 60 * 60);
/// How long administrator access stays on without a request the person made.
const ADMIN_IDLE: Duration = Duration::from_secs(15 * 60);
/// How long a connection may take, from its start, over TLS and its headers,
/// and over those and its body.
const HEADER_TIME: Duration = Duration::from_secs(15);
const REQUEST_TIME: Duration = Duration::from_secs(30);
/// How long it may take over an answer that has an end.
const REPLY_TIME: Duration = Duration::from_secs(120);
/// How long one write of a stream may wait for the browser.
const STREAM_WRITE: Duration = Duration::from_secs(60);
/// The most connections served at once, in all and for one address; the next
/// one is closed. One address alone cannot keep everybody else out.
const MOST_OPEN: usize = 256;
const MOST_OPEN_EACH: usize = 64;

/// Facts about this computer, read once at start.
pub struct Facts {
    pub host: String,
    pub os_name: String,
    pub os_version: String,
    pub look: &'static str,
    /// One root or two.
    pub roots: u8,
    /// recfirewall is installed: without it there is no Firewall page.
    pub firewall: bool,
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
            look,
            roots,
            firewall: installed_firewall(dev),
        }
    }
}

/// Whether recfirewall is installed; with `--dev`, the stand-in that is named.
fn installed_firewall(dev: bool) -> bool {
    std::env::var_os("RECWEB_RECFIREWALL")
        .filter(|named| dev && !named.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| recmcp::ops::tool("recfirewall").into())
        .is_file()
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
    pub admin: Mutex<Option<Instant>>,
    /// Held while a password for administrator access is tried.
    pub asking: Mutex<()>,
    /// Per-session cache for server-rendered UI views.
    pub ui: Mutex<crate::ui::UiState>,
}

impl Session {
    /// Ask the person's helper one question.
    pub fn ask(&self, op: &str, args: serde_json::Value) -> Result<serde_json::Value, Failure> {
        self.link.ask(op, args)
    }

    pub fn admin_on(&self) -> bool {
        self.admin
            .lock()
            .map(|when| when.is_some())
            .unwrap_or(false)
    }

    pub fn admin_idle(&self) -> bool {
        self.admin
            .lock()
            .ok()
            .and_then(|when| *when)
            .is_some_and(|when| when.elapsed() > ADMIN_IDLE)
    }

    /// A request came in. One the person made keeps administrator access on; a
    /// page's own reading, and following a run, do not. Access that has been
    /// idle for too long is not kept by either.
    pub fn touch(&self, made_by_person: bool) {
        self.end_idle_admin();
        if let Ok(mut when) = self.admin.lock() {
            if made_by_person && when.is_some() {
                *when = Some(Instant::now());
            }
        }
    }

    /// Turn administrator access off when nobody used it for too long.
    fn end_idle_admin(&self) {
        let idle = self
            .admin
            .lock()
            .ok()
            .and_then(|mut when| when.take_if(|when| when.elapsed() > ADMIN_IDLE))
            .is_some();
        if idle {
            let _ = self.ask("admin.off", serde_json::json!({}));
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
    /// Connections being served right now, by where they come from.
    open: Mutex<HashMap<Option<IpAddr>, usize>>,
    last_seen: Mutex<Instant>,
    pub limits: signin::Limits,
}

impl App {
    pub fn session(&self, token: &str) -> Option<Arc<Session>> {
        let mut sessions = self.sessions.lock().ok()?;
        let session = sessions.get(token)?.clone();
        if !session.expired() {
            return Some(session);
        }
        sessions.remove(token);
        drop(sessions);
        end_session(session);
        None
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
        self.sessions
            .lock()
            .map(|sessions| sessions.len())
            .unwrap_or(0)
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

/// End a session that is no longer listed. Its helper may take seconds to end,
/// and nothing waits for that.
fn end_session(session: Arc<Session>) {
    eprintln!(
        "recweb session: account={} result={}",
        session.user,
        if session.link.alive() {
            "ended after 12 hours"
        } else {
            "its helper ended"
        }
    );
    thread::spawn(move || session.link.close());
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
        open: Mutex::default(),
        last_seen: Mutex::new(now),
        limits: signin::Limits::default(),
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
            if secure {
                " (HTTPS)"
            } else {
                " (HTTP, loopback only)"
            }
        );
    }

    housekeeping(app.clone(), idle_exit_secs);

    for incoming in listener.incoming() {
        match incoming {
            Ok(socket) => {
                let Some(open) = Open::one(&app, &socket) else {
                    continue;
                };
                let tls = tls.clone();
                let served = thread::Builder::new().spawn(move || {
                    if let Err(error) = connection(&open.app, socket, tls) {
                        if !quiet(&error) {
                            eprintln!("recweb: connection: {error}");
                        }
                    }
                });
                if let Err(error) = served {
                    eprintln!("recweb: no thread for a connection: {error}");
                }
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

/// The socket systemd passes on file descriptor 3, when it started this. It
/// comes without close-on-exec: that is set at once, and the variables are
/// removed, so that no helper holds the port (docs/how-it-works.md 1).
fn systemd_listener() -> Option<TcpListener> {
    let number = |name: &str| std::env::var(name).ok()?.parse::<i32>().ok();
    let (count, pid) = (number("LISTEN_FDS"), number("LISTEN_PID"));
    for name in ["LISTEN_FDS", "LISTEN_PID", "LISTEN_FDNAMES"] {
        std::env::remove_var(name);
    }
    let count = count.filter(|count| *count >= 1)?;
    if pid.is_some_and(|pid| pid as u32 != std::process::id()) {
        return None;
    }
    for fd in 3..3 + count {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Some(unsafe { TcpListener::from_raw_fd(3) })
}

// -------------------------------------------------------------- connections

/// An accepted socket whose reads and writes all end by one moment, while one
/// is set: a client that sends or takes a byte now and then holds nothing for
/// longer than that.
pub struct Socket {
    tcp: TcpStream,
    opened: Instant,
    until: Option<Instant>,
}

impl Socket {
    /// What is left of the time, as the timeout of the next read or write.
    fn left(&self) -> io::Result<Option<Duration>> {
        match self
            .until
            .map(|until| until.saturating_duration_since(Instant::now()))
        {
            Some(Duration::ZERO) => Err(io::ErrorKind::TimedOut.into()),
            left => Ok(left),
        }
    }
}

impl Read for Socket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if let Some(left) = self.left()? {
            self.tcp.set_read_timeout(Some(left))?;
        }
        self.tcp.read(buffer)
    }
}

impl Write for Socket {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if let Some(left) = self.left()? {
            self.tcp.set_write_timeout(Some(left))?;
        }
        self.tcp.write(buffer)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The bytes of one connection, plain or over TLS.
pub enum Transport {
    Plain(Socket),
    Tls(Box<rustls::StreamOwned<rustls::ServerConnection, Socket>>),
}

impl Transport {
    pub fn is_tls(&self) -> bool {
        matches!(self, Transport::Tls(_))
    }
    fn socket(&mut self) -> &mut Socket {
        match self {
            Transport::Plain(socket) => socket,
            Transport::Tls(stream) => &mut stream.sock,
        }
    }

    /// Reset the per-request deadline before reading the next keep-alive request.
    pub fn expect_keep_alive(&mut self) {
        let now = Instant::now();
        let socket = self.socket();
        socket.opened = now;
        socket.until = Some(now + HEADER_TIME);
    }

    /// The headers are in; the body gets the rest of the request's time.
    pub fn expect_body(&mut self) {
        let socket = self.socket();
        socket.until = Some(socket.opened + REQUEST_TIME);
    }

    /// An answer that has an end comes next.
    pub fn expect_reply(&mut self) {
        self.socket().until = Some(Instant::now() + REPLY_TIME);
    }

    /// A stream for somebody signed in comes next, for as long as it takes.
    pub fn expect_stream(&mut self) -> io::Result<()> {
        let socket = self.socket();
        socket.until = None;
        socket.tcp.set_read_timeout(None)?;
        socket.tcp.set_write_timeout(Some(STREAM_WRITE))
    }

    pub fn set_read_timeout(&mut self, timeout: Duration) -> io::Result<()> {
        self.socket().tcp.set_read_timeout(Some(timeout))
    }

    pub fn peer(&mut self) -> Option<IpAddr> {
        let peer = self.socket().tcp.peer_addr().ok()?;
        Some(peer.ip().to_canonical())
    }

    /// Say over TLS that nothing follows, so that the other end can tell a
    /// whole answer from one that was cut.
    fn finish(&mut self) {
        self.socket().until = Some(Instant::now() + Duration::from_secs(2));
        if let Transport::Tls(stream) = self {
            stream.conn.send_close_notify();
            let _ = stream.flush();
        }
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

/// One of the connections being served.
struct Open {
    app: Arc<App>,
    from: Option<IpAddr>,
}

impl Open {
    /// Count this connection; None when there are too many already.
    fn one(app: &Arc<App>, tcp: &TcpStream) -> Option<Open> {
        let from = tcp.peer_addr().ok().map(|address| source(address.ip()));
        let mut open = app.open.lock().ok()?;
        if open.values().sum::<usize>() >= MOST_OPEN {
            return None;
        }
        let count = open.entry(from).or_default();
        if *count >= MOST_OPEN_EACH {
            return None;
        }
        *count += 1;
        Some(Open {
            app: app.clone(),
            from,
        })
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.app.saw_a_connection();
        if let Ok(mut open) = self.app.open.lock() {
            if let Some(count) = open.get_mut(&self.from) {
                *count -= 1;
                if *count == 0 {
                    open.remove(&self.from);
                }
            }
        }
    }
}

/// Who an address belongs to, for counting: itself, and for IPv6 its /64,
/// because one computer has all of those to choose from.
pub fn source(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => IpAddr::V6((u128::from(address) & !u128::from(u64::MAX)).into()),
        address => address,
    }
}

fn connection(app: &Arc<App>, tcp: TcpStream, tls: Option<Arc<ServerConfig>>) -> io::Result<()> {
    let opened = Instant::now();
    let _ = tcp.set_nodelay(true);
    tcp.set_read_timeout(Some(HEADER_TIME))?;
    let local = tcp.local_addr().ok();
    let mut first = [0u8; 1];
    let is_tls = tls.is_some() && tcp.peek(&mut first)? == 1 && first[0] == 0x16;
    let socket = Socket {
        tcp,
        opened,
        until: Some(opened + HEADER_TIME),
    };
    match tls {
        None => serve_one(app, &mut Transport::Plain(socket)),
        Some(config) if is_tls => {
            let mut conn = Transport::Tls(Box::new(tls::stream(config, socket)?));
            let served = serve_one(app, &mut conn);
            conn.finish();
            served
        }
        Some(_) => {
            // Plain HTTP on the TLS port: say where to go.
            let mut conn = Transport::Plain(socket);
            let reply = match http::read_request(&mut conn) {
                Ok(Some(request)) => http::Reply::redirect(
                    308,
                    format!("https://{}{}", host_of(&request, local), request.target),
                ),
                Ok(None) => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                    http::Reply::text(400, "This port answers HTTPS only.\n")
                }
                Err(error) => return Err(error),
            };
            http::write_reply(&mut conn, &reply, false)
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

/// Maximum requests served sequentially on one HTTP/1.1 keep-alive connection.
const MAX_KEEPALIVE_REQUESTS: usize = 128;

fn serve_one(app: &Arc<App>, conn: &mut Transport) -> io::Result<()> {
    for count in 0..MAX_KEEPALIVE_REQUESTS {
        if count > 0 {
            conn.expect_keep_alive();
        }
        let request = match http::read_request(conn) {
            Ok(Some(request)) => request,
            Ok(None) => return Ok(()),
            Err(error)
                if count > 0
                    && matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut
                            | io::ErrorKind::WouldBlock
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::UnexpectedEof
                    ) =>
            {
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                let reply = http::Reply::text(400, &format!("Bad request: {error}\n"));
                return http::write_reply(conn, &reply, false);
            }
            Err(error) => return Err(error),
        };
        if !router::handle(app, &request, conn, count + 1 < MAX_KEEPALIVE_REQUESTS)? {
            return Ok(());
        }
    }
    Ok(())
}

// ---------------------------------------------------------- housekeeping

fn housekeeping(app: Arc<App>, idle_exit_secs: u64) {
    thread::spawn(move || loop {
        thread::sleep(Duration::from_secs(5));

        // Sessions that lived too long, and helpers that ended.
        let ended: Vec<_> = app
            .sessions
            .lock()
            .map(|mut sessions| {
                sessions
                    .extract_if(|_, session| session.expired())
                    .map(|(_, session)| session)
                    .collect()
            })
            .unwrap_or_default();
        ended.into_iter().for_each(end_session);

        // Administrator access without a request the person made. Each in its
        // own time: a helper that does not answer holds up nobody else.
        for session in app.see() {
            if session.admin_idle() {
                thread::spawn(move || session.end_idle_admin());
            }
        }

        // Idle exit: nobody signed in, nothing open, long enough quiet. Runs do
        // not keep it alive; they do not need it.
        if idle_exit_secs > 0
            && app.open.lock().is_ok_and(|open| open.is_empty())
            && app.signed_in() == 0
            && app.quiet_for() >= Duration::from_secs(idle_exit_secs)
        {
            eprintln!("recweb: nothing has asked for {idle_exit_secs} seconds; stopping");
            std::process::exit(0);
        }
    });
}

/// A failure the page shows, from any layer.
pub fn status_for(failure: &Failure) -> u16 {
    match failure.kind {
        FailureKind::BadRequest => 400,
        FailureKind::BadPassword
        | FailureKind::NotAllowed
        | FailureKind::NeedsAdmin
        | FailureKind::AskAgent => 403,
        FailureKind::Refused => 409,
        FailureKind::Gone => 410,
        FailureKind::Failed => 500,
    }
}
