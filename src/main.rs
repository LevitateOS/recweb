mod auth;
mod http;
mod jobs;
mod recab;
mod recipe;
mod system;
mod terminal;

use anyhow::{Context, Result};
use auth::{AuthStore, SESSION_COOKIE};
use clap::Parser;
use jobs::JobManager;
use std::net::{TcpListener, TcpStream};
use std::os::unix::io::FromRawFd;
use std::sync::Arc;
use std::thread;

const INDEX_HTML: &str = include_str!("../web/index.html");
const STYLE_CSS: &str = include_str!("../web/style.css");
const APP_JS: &str = include_str!("../web/app.js");

#[derive(Parser)]
#[command(
    name = "recweb",
    version,
    about = "Bespoke server web console built natively around Recipe, recab, and recupdate"
)]
struct Cli {
    /// Address to bind when not socket-activated by systemd.
    #[arg(long, default_value = "0.0.0.0:9090")]
    bind: String,

    /// Skip login authentication for local development (only permitted on 127.0.0.1/localhost).
    #[arg(long)]
    dev_no_auth: bool,

    /// Reserved for systemd socket-activated idle exit (0 disables).
    #[arg(long, default_value_t = 0)]
    idle_exit_secs: u64,
}

struct App {
    auth: AuthStore,
    jobs: JobManager,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if cli.dev_no_auth
        && !cli.bind.starts_with("127.0.0.1:")
        && !cli.bind.starts_with("localhost:")
        && !cli.bind.starts_with("[::1]:")
    {
        anyhow::bail!("--dev-no-auth is only allowed when binding loopback (127.0.0.1 / ::1)");
    }

    let listener = systemd_socket()
        .transpose()?
        .map_or_else(
            || {
                TcpListener::bind(&cli.bind)
                    .with_context(|| format!("binding recweb to {}", cli.bind))
            },
            Ok,
        )?;

    let local_addr = listener.local_addr().ok();
    eprintln!(
        "recweb listening on {} (auth: {})",
        local_addr
            .map(|a| a.to_string())
            .unwrap_or_else(|| cli.bind.clone()),
        if cli.dev_no_auth { "dev-no-auth" } else { "pam/su" }
    );

    let app = Arc::new(App {
        auth: AuthStore::new(cli.dev_no_auth),
        jobs: JobManager::new(),
    });

    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let app = app.clone();
                thread::spawn(move || {
                    if let Err(err) = handle_connection(&app, stream) {
                        eprintln!("recweb connection error: {err:#}");
                    }
                });
            }
            Err(err) => eprintln!("recweb accept error: {err}"),
        }
    }
    Ok(())
}

/// Checks systemd's `LISTEN_FDS` socket activation protocol (FD 3).
fn systemd_socket() -> Option<Result<TcpListener>> {
    let count: i32 = std::env::var("LISTEN_FDS").ok()?.parse().ok()?;
    if count < 1 {
        return None;
    }
    if let Ok(pid_str) = std::env::var("LISTEN_PID") {
        if let Ok(pid) = pid_str.parse::<u32>() {
            if pid != std::process::id() {
                return None;
            }
        }
    }
    // SAFETY: systemd passes FD 3 as an already-bound listening TCP socket when LISTEN_FDS >= 1.
    let listener = unsafe { TcpListener::from_raw_fd(3) };
    Some(Ok(listener))
}

fn handle_connection(app: &App, mut stream: TcpStream) -> Result<()> {
    let Some(req) = http::read_request(&stream)? else {
        return Ok(());
    };

    // Static assets & public endpoints.
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            return http::write_response(
                &mut stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                &[],
                INDEX_HTML.as_bytes(),
            );
        }
        ("GET", "/style.css") => {
            return http::write_response(
                &mut stream,
                200,
                "OK",
                "text/css; charset=utf-8",
                &[],
                STYLE_CSS.as_bytes(),
            );
        }
        ("GET", "/app.js") => {
            return http::write_response(
                &mut stream,
                200,
                "OK",
                "application/javascript; charset=utf-8",
                &[],
                APP_JS.as_bytes(),
            );
        }
        ("GET", "/logo.svg") => {
            let svg = system::logo_svg();
            return http::write_response(
                &mut stream,
                200,
                "OK",
                "image/svg+xml; charset=utf-8",
                &[],
                &svg,
            );
        }
        ("GET", "/api/auth/me") => {
            let cookie = req.cookie(SESSION_COOKIE);
            let user = app.auth.authenticate(cookie.as_deref());
            return http::write_json(
                &mut stream,
                200,
                "OK",
                &serde_json::json!({
                    "authenticated": user.is_some(),
                    "username": user,
                    "dev_no_auth": app.auth.dev_no_auth(),
                }),
            );
        }
        ("POST", "/api/auth/login") => {
            #[derive(serde::Deserialize)]
            struct LoginReq {
                username: String,
                password: String,
            }
            let body: LoginReq = match req.json() {
                Ok(b) => b,
                Err(err) => return http::write_error(&mut stream, 400, "Bad Request", &err.to_string()),
            };
            match app.auth.login(&body.username, &body.password) {
                Ok(token) => {
                    let cookie = format!(
                        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age=43200"
                    );
                    let payload = serde_json::to_vec(&serde_json::json!({
                        "authenticated": true,
                        "username": body.username,
                    }))?;
                    return http::write_response(
                        &mut stream,
                        200,
                        "OK",
                        "application/json; charset=utf-8",
                        &[("Set-Cookie", &cookie)],
                        &payload,
                    );
                }
                Err(err) => {
                    return http::write_error(&mut stream, 401, "Unauthorized", &err.to_string());
                }
            }
        }
        ("POST", "/api/auth/logout") => {
            app.auth.logout(req.cookie(SESSION_COOKIE).as_deref());
            let clear = format!("{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0");
            return http::write_response(
                &mut stream,
                200,
                "OK",
                "application/json; charset=utf-8",
                &[("Set-Cookie", &clear)],
                b"{\"ok\":true}",
            );
        }
        _ => {}
    }

    // Everything below requires an authenticated session.
    let cookie = req.cookie(SESSION_COOKIE);
    if app.auth.authenticate(cookie.as_deref()).is_none() {
        return http::write_error(&mut stream, 401, "Unauthorized", "sign in required");
    }

    // Mutating requests require the custom header to prevent cross-site form posts.
    if req.method == "POST" && req.header("x-recweb-request") != Some("1") {
        return http::write_error(
            &mut stream,
            403,
            "Forbidden",
            "missing X-Recweb-Request header",
        );
    }

    // WebSocket terminal.
    if req.method == "GET" && req.path == "/api/terminal" {
        return terminal::handle_websocket(&req, stream);
    }

    // Server-Sent Events live job stream: /api/jobs/<id>/stream
    if req.method == "GET" && req.path.starts_with("/api/jobs/") && req.path.ends_with("/stream") {
        let id_str = req
            .path
            .trim_start_matches("/api/jobs/")
            .trim_end_matches("/stream");
        let Ok(id) = id_str.parse::<u64>() else {
            return http::write_error(&mut stream, 400, "Bad Request", "invalid job id");
        };
        let Some(job) = app.jobs.get(id) else {
            return http::write_error(&mut stream, 404, "Not Found", "unknown job");
        };
        http::start_sse(&mut stream)?;
        let initial = job.snapshot();
        http::write_sse_event(&mut stream, "snapshot", &initial)?;
        let mut cursor = initial.lines.len();
        if initial.status != "running" {
            http::write_sse_event(&mut stream, "done", &initial)?;
            return Ok(());
        }
        loop {
            let (delta, status, exit_code) = job.wait_update(cursor);
            if !delta.is_empty() {
                cursor += delta.len();
                if http::write_sse_event(
                    &mut stream,
                    "lines",
                    &serde_json::json!({ "lines": delta }),
                )
                .is_err()
                {
                    break;
                }
            }
            if status != "running" {
                let _ = http::write_sse_event(
                    &mut stream,
                    "done",
                    &serde_json::json!({ "status": status, "exit_code": exit_code }),
                );
                break;
            }
        }
        return Ok(());
    }

    let system_scope = req
        .query
        .get("scope")
        .map(|s| s == "system")
        .unwrap_or(true);

    let result: Result<serde_json::Value> = match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/api/overview") => Ok(serde_json::to_value(system::overview())?),
        ("GET", "/api/jobs") => Ok(serde_json::json!({ "jobs": app.jobs.list() })),
        ("GET", "/api/recipe/catalog") => recipe::catalog(system_scope),
        ("GET", "/api/recipe/installed") => recipe::installed(system_scope),
        ("GET", "/api/recipe/updates") => recipe::updates(system_scope),
        ("GET", "/api/recipe/history") => recipe::history(system_scope),
        ("GET", "/api/recipe/storage") => recipe::storage(system_scope),
        ("GET", "/api/recipe/sources") => recipe::sources(system_scope),
        ("GET", "/api/recipe/source") => {
            let name = req.query.get("name").map(String::as_str).unwrap_or("");
            recipe::read_source(name, system_scope)
        }
        ("POST", "/api/recipe/action") => {
            #[derive(serde::Deserialize)]
            struct RecipeAction {
                action: String,
                name: Option<String>,
                scope: Option<String>,
                target: Option<String>,
                #[serde(default)]
                local_path: bool,
            }
            let body: RecipeAction = req.json()?;
            let sys = body.scope.as_deref() != Some("user");
            let id = recipe::start_action(
                &app.jobs,
                &body.action,
                body.name.as_deref(),
                sys,
                body.target.as_deref(),
                body.local_path,
            )?;
            Ok(serde_json::json!({ "job_id": id }))
        }
        ("GET", "/api/system/status") => recab::status(),
        ("POST", "/api/recab/copy") => {
            #[derive(serde::Deserialize, Default)]
            struct CopyReq {
                #[serde(default)]
                discard_changes: bool,
            }
            let body: CopyReq = if req.body.is_empty() {
                CopyReq::default()
            } else {
                req.json()?
            };
            let id = recab::start_copy_to_other(&app.jobs, body.discard_changes)?;
            Ok(serde_json::json!({ "job_id": id }))
        }
        ("POST", "/api/recab/update") => {
            #[derive(serde::Deserialize, Default)]
            struct UpdateReq {
                #[serde(default)]
                discard_changes: bool,
            }
            let body: UpdateReq = if req.body.is_empty() {
                UpdateReq::default()
            } else {
                req.json()?
            };
            let id = recab::start_ab_update(&app.jobs, body.discard_changes)?;
            Ok(serde_json::json!({ "job_id": id }))
        }
        ("POST", "/api/recab/boot-other") => {
            #[derive(serde::Deserialize, Default)]
            struct BootReq {
                #[serde(default)]
                cancel: bool,
            }
            let body: BootReq = if req.body.is_empty() {
                BootReq::default()
            } else {
                req.json()?
            };
            recab::boot_other(body.cancel)
        }
        ("POST", "/api/system/update-mutable") => {
            let id = recab::start_mutable_update(&app.jobs)?;
            Ok(serde_json::json!({ "job_id": id }))
        }
        ("POST", "/api/system/reboot") => recab::reboot_system(),
        ("GET", "/api/services") => system::list_services(),
        ("POST", "/api/services/action") => {
            #[derive(serde::Deserialize)]
            struct SvcReq {
                unit: String,
                action: String,
            }
            let body: SvcReq = req.json()?;
            let message = system::service_action(&body.unit, &body.action)?;
            Ok(serde_json::json!({ "ok": true, "message": message }))
        }
        ("GET", "/api/logs") => {
            let unit = req.query.get("unit").map(String::as_str);
            let priority = req.query.get("priority").map(String::as_str);
            let lines = req
                .query
                .get("lines")
                .and_then(|v| v.parse().ok())
                .unwrap_or(120);
            system::journal_logs(unit, priority, lines)
        }
        ("GET", "/api/storage") => system::storage_info(),
        ("GET", "/api/network") => system::network_info(),
        _ => {
            return http::write_error(&mut stream, 404, "Not Found", "unknown route");
        }
    };

    match result {
        Ok(value) => http::write_json(&mut stream, 200, "OK", &value),
        Err(err) => http::write_error(&mut stream, 500, "Internal Server Error", &format!("{err:#}")),
    }
}
