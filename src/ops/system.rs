//! The release, system, services, logs, disks and network operations of
//! PLAN.md 3.2: the commands they run, and recweb's own answers built from
//! what those commands and the files say.

use super::{
    failed, tool, About, Call, Ctx, DisksRead, Firewall, Link, LogLine, LogsRead, Memory, Mount,
    NetworkRead, Open, OpenKind, Os, Own, Prepared, Programs, Read, Schema, Service, ServicesList,
    Single, Swap, Trouble, WhoElse, WhoElseList, Zone, READ_LIMIT,
};
use crate::wire::{EventSink, Failure, RunTask};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub(crate) fn build(call: &Call, programs: &Programs) -> Result<Prepared, Failure> {
    let port_used = call.number("port_used");
    let own = |own: Own| Prepared::Read(Read::own(own, port_used));
    let task = match call.name() {
        // recupdate prints `schema` 1 (recupdate/src/check.rs).
        "release.check" => read(
            &programs.recupdate,
            words(&["check", "--json"]),
            Single::Json(Schema::Plain(1)),
        ),
        // The two files as they are, side by side; the pages merge them the
        // way `ReleaseCheck::useFiles` does.
        "release.known" => own(Own::Release {
            state: programs.recupdate_state.clone(),
            release: programs.release_file.clone(),
        }),
        "release.apply" => run(
            call,
            &programs.recupdate,
            words(&["apply", "--json"]),
            "Installing the newest release".to_string(),
            EventSink::Stdout,
            false,
        ),
        "system.about" => own(Own::About { ab: programs.ab }),
        "system.who" => own(Own::Who),
        "system.restart" => read(&programs.reboot, Vec::new(), Single::Nothing),
        "services.list" => own(Own::Services),
        "services.do" => {
            let action = call.text("action").unwrap_or_default();
            let unit = call.text("unit").unwrap_or_default();
            // `--` keeps a unit from ever being read as an option.
            read(
                Path::new(&tool("systemctl")),
                words(&[action, "--", unit]),
                Single::Nothing,
            )
        }
        "logs.read" => own(Own::Logs(LogQuery {
            unit: call.text("unit").map(str::to_string),
            priority: call.number("priority"),
            since: call.text("since").map(str::to_string),
            text: call.text("text").map(str::to_string),
            before: call.text("before").map(str::to_string),
            after: call.text("after").map(str::to_string),
        })),
        "disks.read" => own(Own::Disks),
        "network.read" => own(Own::Network),
        "network.port" => firewall_change(call, Port::Port),
        "network.service" => firewall_change(call, Port::Service),
        other => {
            return Err(super::bad_request(format!(
                "`{other}` has no system command."
            )))
        }
    };
    Ok(task)
}

/// The things `firewall-cmd` may open or close.
enum Port {
    Port,
    Service,
}

/// A firewall change, both at once and permanently: the permanent one is what
/// the next start has too.
fn firewall_change(call: &Call, what: Port) -> Prepared {
    let open = call.open().unwrap_or(true);
    let zone = call.text("zone").unwrap_or_default();
    let at_zone = format!("--zone={zone}");
    let change = match what {
        Port::Port => {
            let flag = if open { "--add-port" } else { "--remove-port" };
            format!("{flag}={}", call.text("port").unwrap_or_default())
        }
        Port::Service => {
            let flag = if open {
                "--add-service"
            } else {
                "--remove-service"
            };
            format!("{flag}={}", call.text("name").unwrap_or_default())
        }
    };
    let firewall_cmd = tool("firewall-cmd");
    Prepared::Read(Read::two(
        Single::Nothing,
        words(&[firewall_cmd.as_str(), at_zone.as_str(), change.as_str()]),
        words(&[
            firewall_cmd.as_str(),
            at_zone.as_str(),
            "--permanent",
            change.as_str(),
        ]),
    ))
}

fn words(arguments: &[&str]) -> Vec<String> {
    arguments.iter().map(|word| (*word).to_string()).collect()
}

fn read(program: &Path, arguments: Vec<String>, reading: Single) -> Prepared {
    let mut command = vec![program.display().to_string()];
    command.extend(arguments);
    Prepared::Read(Read::one(reading, command, READ_LIMIT))
}

fn run(
    call: &Call,
    program: &Path,
    arguments: Vec<String>,
    title: String,
    events: EventSink,
    stoppable: bool,
) -> Prepared {
    let mut command = vec![program.display().to_string()];
    command.extend(arguments);
    Prepared::Run(RunTask {
        op: call.name().to_string(),
        args: call.args(),
        title,
        command,
        events,
        stoppable,
    })
}

/// What a `logs.read` asks for, checked.
#[derive(Debug)]
pub(crate) struct LogQuery {
    unit: Option<String>,
    priority: Option<u16>,
    since: Option<String>,
    text: Option<String>,
    before: Option<String>,
    after: Option<String>,
}

/// Lines in one page of the journal.
const PAGE: usize = 200;

/// How many more lines than a page are read when older lines are asked for by
/// time: room for the entries of the cursor's own moment that are newer than it.
const SLACK: usize = 200;

/// The command of `logs.read`, in journalctl's own options.
///
/// journalctl refuses `--since` together with `--cursor` or `--after-cursor`,
/// and has no option for older lines. So:
/// - First page: the filters and `-n 200`.
/// - Newer lines (`after`): `--after-cursor=C -n 200`. `--since` is left out:
///   what is newer than a line that passed it passes too. `--boot` stays,
///   journalctl takes it with a cursor.
/// - Older lines (`before`), with no time filter or with `boot`: the page is
///   read backwards from the cursor, `--cursor=C --reverse -n 201`, which starts
///   with the cursor's own entry.
/// - Older lines with a time filter: `--since=X --until=@SECONDS.MICROS
///   --reverse`, where the moment is the cursor entry's own (`until`, from
///   [`cursor_moment`]), with [`SLACK`] lines more; `logs` drops everything up
///   to and including the cursor's entry.
///   In both of the last two the page is turned round to oldest first.
fn log_command(query: &LogQuery, until: Option<&str>) -> Vec<String> {
    let mut arguments = vec![
        tool("journalctl"),
        "--output=json".to_string(),
        "--no-pager".to_string(),
        // Fields over 4096 bytes are `null` in JSON output without it.
        "--all".to_string(),
    ];
    if let Some(unit) = &query.unit {
        arguments.push(format!("--unit={unit}"));
    }
    if let Some(priority) = query.priority {
        arguments.push(format!("--priority={priority}"));
    }
    let with_cursor = query.after.is_some() || (query.before.is_some() && until.is_none());
    match query.since.as_deref() {
        // This start-up: what the Logs page calls "This start-up".
        Some("boot") => arguments.push("--boot".to_string()),
        // One word, `--since=-1h`, so that a leading `-` is a value.
        Some(since) if !with_cursor => arguments.push(format!("--since={since}")),
        _ => {}
    }
    if let Some(text) = &query.text {
        // journalctl reads `--grep` as a regular expression; the page's text
        // is what the line contains.
        arguments.push(format!("--grep={}", literal(text)));
    }
    if let Some(before) = &query.before {
        match until {
            Some(until) => {
                arguments.push(format!("--until={until}"));
                arguments.push("--reverse".to_string());
                arguments.push("-n".to_string());
                arguments.push((PAGE + 1 + SLACK).to_string());
            }
            None => {
                arguments.push(format!("--cursor={before}"));
                arguments.push("--reverse".to_string());
                arguments.push("-n".to_string());
                arguments.push((PAGE + 1).to_string());
            }
        }
    } else {
        if let Some(after) = &query.after {
            arguments.push(format!("--after-cursor={after}"));
        }
        arguments.push("-n".to_string());
        arguments.push(PAGE.to_string());
    }
    arguments
}

/// The time of the entry a cursor names, as microseconds since 1970: asked of
/// the journal itself, with no filter.
fn cursor_moment(ctx: &Ctx, cursor: &str) -> Result<u64, Failure> {
    let journalctl = tool("journalctl");
    let at = format!("--cursor={cursor}");
    let out = ctx.run(&[
        journalctl.as_str(),
        "--output=json",
        "--no-pager",
        "--reverse",
        at.as_str(),
        "-n",
        "1",
    ])?;
    out.stdout
        .lines()
        .find_map(|line| serde_json::from_str::<Value>(line).ok())
        .and_then(|entry| {
            entry
                .get("__REALTIME_TIMESTAMP")
                .and_then(Value::as_str)
                .and_then(|stamp| stamp.parse().ok())
        })
        .ok_or_else(|| failed("The journal has no entry at that cursor any more."))
}

/// The text as a regular expression that matches itself.
fn literal(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if "\\^$|?*+()[]{}.".contains(character) {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

// ------------------------------------------------------------- the answers

pub(crate) fn compose(own: &Own, read: &Ctx) -> Result<Value, Failure> {
    match own {
        Own::About { ab } => about(read, *ab),
        Own::Who => who(read),
        Own::Services => services(read),
        Own::Logs(query) => logs(read, query),
        Own::Disks => disks(read),
        Own::Network => network(read),
        Own::Release { state, release } => known_release(state, release),
    }
}

fn value<T: Serialize>(it: T) -> Result<Value, Failure> {
    serde_json::to_value(it)
        .map_err(|error| failed(format!("recweb could not write its answer: {error}")))
}

// --------------------------------------------------------------- system.about

fn about(read: &Ctx, ab: bool) -> Result<Value, Failure> {
    let failed_units = read
        .run(&[
            tool("systemctl").as_str(),
            "list-units",
            "--type=service",
            "--state=failed",
            "--output=json",
            "--no-pager",
        ])
        .ok()
        .and_then(|out| serde_json::from_str::<Value>(out.stdout.trim()).ok())
        .and_then(|value| {
            value.as_array().map(|units| {
                units
                    .iter()
                    .filter_map(|unit| unit.get("unit").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
        })
        .unwrap_or_default();
    let memory = meminfo();
    let about = About {
        host: file("/etc/hostname")
            .map(|text| text.trim().to_string())
            .filter(|name| !name.is_empty())
            .or_else(|| file("/proc/sys/kernel/hostname").map(|text| text.trim().to_string()))
            .unwrap_or_default(),
        os: operating_system(),
        // Two when recab's marker or its installation record is there, as
        // `releaseInstaller()` decides; `--dev` names it with RECWEB_AB.
        roots: if ab { 2 } else { 1 },
        kernel: file("/proc/sys/kernel/osrelease")
            .map(|text| text.trim().to_string())
            .unwrap_or_default(),
        uptime_secs: file("/proc/uptime")
            .and_then(|text| {
                text.split_whitespace()
                    .next()
                    .and_then(|first| first.parse::<f64>().ok())
            })
            .unwrap_or(0.0) as u64,
        load: load(),
        cpus: std::thread::available_parallelism()
            .map(|count| count.get() as u32)
            .unwrap_or(1),
        memory: Memory {
            total: memory
                .get("MemTotal")
                .copied()
                .unwrap_or(0)
                .saturating_mul(1024),
            available: memory
                .get("MemAvailable")
                .copied()
                .or_else(|| {
                    let free = memory.get("MemFree").copied().unwrap_or(0);
                    let spare = memory.get("Buffers").copied().unwrap_or(0)
                        + memory.get("Cached").copied().unwrap_or(0);
                    Some(free + spare)
                })
                .unwrap_or(0)
                .saturating_mul(1024),
        },
        swap: Swap {
            total: memory
                .get("SwapTotal")
                .copied()
                .unwrap_or(0)
                .saturating_mul(1024),
            free: memory
                .get("SwapFree")
                .copied()
                .unwrap_or(0)
                .saturating_mul(1024),
        },
        failed: failed_units,
    };
    value(about)
}

fn file(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// `/etc/os-release` as the pages name the system.
fn operating_system() -> Os {
    let mut os = Os {
        id: String::new(),
        name: String::new(),
        version: String::new(),
    };
    let Some(text) = file("/etc/os-release") else {
        return os;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"').trim_matches('\'');
        match key.trim() {
            "ID" => os.id = value.to_string(),
            "NAME" => os.name = value.to_string(),
            "VERSION" => os.version = value.to_string(),
            "VERSION_ID" if os.version.is_empty() => os.version = value.to_string(),
            _ => {}
        }
    }
    os
}

/// `/proc/meminfo`, in kilobytes.
fn meminfo() -> std::collections::HashMap<String, u64> {
    let mut values = std::collections::HashMap::new();
    let Some(text) = file("/proc/meminfo") else {
        return values;
    };
    for line in text.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        if let Some(kilobytes) = rest
            .split_whitespace()
            .next()
            .and_then(|word| word.parse().ok())
        {
            values.insert(name.trim().to_string(), kilobytes);
        }
    }
    values
}

fn load() -> [f64; 3] {
    let mut load = [0.0; 3];
    let Some(text) = file("/proc/loadavg") else {
        return load;
    };
    for (index, word) in text.split_whitespace().take(3).enumerate() {
        load[index] = word.parse().unwrap_or(0.0);
    }
    load
}

// ----------------------------------------------------------------- system.who

/// One record of `/run/utmp`, as the C library lays it out on x86_64.
const UTMP_RECORD: usize = 384;
const USER_PROCESS: i16 = 7;

/// Who is signed in, from the login records themselves: the file is read and
/// the records are decoded here (`who` prints dates in the user's locale, and
/// a static program has no `getutxent`). An entry counts while its process is
/// still there. The asking person's own sessions are listed like any other:
/// recweb's own sign-ins are not in these records, so there is no present
/// session of theirs to leave out, and a second terminal of theirs is worth
/// showing before a restart.
fn who(_read: &Ctx) -> Result<Value, Failure> {
    let mut bytes = None;
    for path in ["/run/utmp", "/var/run/utmp"] {
        match super::read_regular(Path::new(path)) {
            Ok(found) => {
                bytes = Some(found);
                break;
            }
            Err(_) => continue,
        }
    }
    let mut others = Vec::new();
    for record in bytes.unwrap_or_default().as_chunks::<UTMP_RECORD>().0 {
        let kind = i16::from_ne_bytes([record[0], record[1]]);
        if kind != USER_PROCESS {
            continue;
        }
        let pid = i32::from_ne_bytes([record[4], record[5], record[6], record[7]]);
        if pid > 0 && !process_exists(pid) {
            continue;
        }
        let line = c_text(&record[8..40]);
        let user = c_text(&record[44..76]);
        let host = c_text(&record[76..332]);
        let seconds = i32::from_ne_bytes([record[340], record[341], record[342], record[343]]);
        if user.is_empty() {
            continue;
        }
        others.push(WhoElse {
            user,
            from: if host.is_empty() { line.clone() } else { host },
            line,
            since: u64::try_from(seconds).unwrap_or(0),
        });
    }
    others.sort_by_key(|entry| entry.since);
    value(WhoElseList { others })
}

/// The text of a NUL-padded field.
fn c_text(field: &[u8]) -> String {
    let end = field
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).trim().to_string()
}

fn process_exists(pid: i32) -> bool {
    let result = unsafe { libc::kill(pid, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

// -------------------------------------------------------------- services.list

/// Units whose stopping or disabling takes this page away: the SSH daemon
/// (the page may be reached through a tunnel), recweb itself, service and
/// socket, and the firewall. The unit that listens on the page's port is
/// added where it can be told.
fn carries_by_name(unit: &str) -> bool {
    matches!(
        unit,
        "sshd.service"
            | "ssh.service"
            | "sshd.socket"
            | "ssh.socket"
            | "recweb.service"
            | "recweb.socket"
            | "firewalld.service"
    )
}

fn is_template(unit: &str) -> bool {
    unit.contains("@.")
}

/// The template an instance comes from: `getty@tty1.service` has
/// `getty@.service`.
fn template_of(unit: &str) -> Option<String> {
    let (name, rest) = unit.split_once('@')?;
    let (_, kind) = rest.rsplit_once('.')?;
    Some(format!("{name}@.{kind}"))
}

fn services(read: &Ctx) -> Result<Value, Failure> {
    let systemctl = tool("systemctl");
    let units = match read.run(&[
        systemctl.as_str(),
        "list-units",
        "--type=service",
        "--all",
        "--output=json",
        "--no-pager",
    ]) {
        Ok(out) => out,
        Err(problem) => {
            return value(ServicesList::Missing {
                available: false,
                why: problem.text,
            })
        }
    };
    let listed: Vec<Value> = serde_json::from_str(units.stdout.trim()).unwrap_or_default();
    let unit_files = read
        .run(&[
            systemctl.as_str(),
            "list-unit-files",
            "--type=service",
            "--output=json",
            "--no-pager",
        ])
        .ok()
        .and_then(|out| serde_json::from_str::<Value>(out.stdout.trim()).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    for entry in &unit_files {
        let Some(unit) = entry
            .get("unit_file")
            .or_else(|| entry.get("unit"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let state = entry
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        files.insert(unit.to_string(), state.to_string());
    }
    let enabled_of = |unit: &str| -> String {
        files
            .get(unit)
            .or_else(|| template_of(unit).and_then(|template| files.get(&template)))
            .cloned()
            .unwrap_or_else(|| "unknown".to_string())
    };
    let listener = read.port_used().and_then(|port| listener_unit(read, port));
    let carries = |unit: &str| carries_by_name(unit) || listener.as_deref() == Some(unit);

    let mut services: BTreeMap<String, Service> = BTreeMap::new();
    for entry in &listed {
        let Some(unit) = entry.get("unit").and_then(Value::as_str) else {
            continue;
        };
        if is_template(unit) {
            continue;
        }
        let text = |name: &str| {
            entry
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        // A name systemd only knows from a dependency, with no file: not a
        // service anyone can act on.
        if text("load") == "not-found" && !files.contains_key(unit) {
            continue;
        }
        services.insert(
            unit.to_string(),
            Service {
                description: text("description"),
                active: text("active"),
                sub: text("sub"),
                enabled: enabled_of(unit),
                carries_page: carries(unit),
                unit: unit.to_string(),
            },
        );
    }
    // Units that were never loaded are in the files only: inactive, and the
    // page can start them.
    let never: Vec<String> = files
        .keys()
        .filter(|unit| !is_template(unit) && !services.contains_key(*unit))
        .cloned()
        .collect();
    let descriptions = descriptions_of(read, &systemctl, &never);
    for unit in never {
        services.insert(
            unit.clone(),
            Service {
                description: descriptions.get(&unit).cloned().unwrap_or_default(),
                active: "inactive".to_string(),
                sub: "dead".to_string(),
                enabled: enabled_of(&unit),
                carries_page: carries(&unit),
                unit,
            },
        );
    }
    value(ServicesList::Available {
        available: true,
        services: services.into_values().collect(),
    })
}

/// The descriptions of units that are not loaded, from `systemctl show`, a
/// hundred at a time. What cannot be read is left out.
fn descriptions_of(read: &Ctx, systemctl: &str, units: &[String]) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for chunk in units.chunks(100) {
        let mut argv: Vec<&str> = vec![
            systemctl,
            "show",
            "--property=Id",
            "--property=Description",
            "--no-pager",
            "--",
        ];
        argv.extend(chunk.iter().map(String::as_str));
        let Ok(out) = read.run(&argv) else {
            continue;
        };
        let (mut id, mut description) = (None, None);
        for line in out.stdout.lines().chain(std::iter::once("")) {
            if line.is_empty() {
                if let (Some(id), Some(description)) = (id.take(), description.take()) {
                    found.insert(id, description);
                }
                continue;
            }
            if let Some(name) = line.strip_prefix("Id=") {
                id = Some(name.to_string());
            } else if let Some(text) = line.strip_prefix("Description=") {
                description = Some(text.to_string());
            }
        }
    }
    found
}

/// The service that listens on TCP `port`, where that can be told: a socket
/// unit that listens there names the service it starts, and failing that the
/// process `ss` shows (a person sees only their own) names its unit through its
/// control group.
fn listener_unit(read: &Ctx, port: u16) -> Option<String> {
    let suffix = format!(":{port}");
    let systemctl = tool("systemctl");
    if let Ok(out) = read.run(&[
        systemctl.as_str(),
        "list-sockets",
        "--all",
        "--output=json",
        "--no-pager",
    ]) {
        if let Ok(Value::Array(sockets)) = serde_json::from_str::<Value>(out.stdout.trim()) {
            for socket in sockets {
                let listens = socket.get("listen").and_then(Value::as_str).unwrap_or("");
                if listens.ends_with(&suffix) {
                    if let Some(unit) = socket.get("activates").and_then(Value::as_str) {
                        return Some(unit.to_string());
                    }
                }
            }
        }
    }
    let filter = format!("sport = :{port}");
    let ss = tool("ss");
    let out = read
        .run(&[ss.as_str(), "-H", "-l", "-t", "-n", "-p", filter.as_str()])
        .ok()?;
    let pid: u32 = out
        .stdout
        .split("pid=")
        .nth(1)?
        .split(|character: char| !character.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    let groups = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    groups
        .lines()
        .filter_map(|line| line.rsplit('/').next())
        .find(|last| last.ends_with(".service") && !last.contains("@."))
        .map(str::to_string)
}

// ------------------------------------------------------------------- logs.read

fn logs(read: &Ctx, query: &LogQuery) -> Result<Value, Failure> {
    // Older lines under a time filter other than `boot` are read by time.
    let moment = match (&query.before, query.since.as_deref()) {
        (Some(cursor), Some(since)) if since != "boot" => Some(cursor_moment(read, cursor)?),
        _ => None,
    };
    let until = moment.map(|micros| format!("@{}.{:06}", micros / 1_000_000, micros % 1_000_000));
    let argv = log_command(query, until.as_deref());
    let unavailable = |why: String| {
        value(LogsRead::Missing {
            available: false,
            why,
        })
    };
    let out = match read.try_words(&argv) {
        Ok(out) => out,
        // No journalctl on this system: that is an answer.
        Err(trouble @ Trouble::Missing(_)) => {
            return unavailable(trouble.into_failure().text);
        }
        Err(trouble) => return Err(trouble.into_failure()),
    };
    // journalctl ends with 1 and says nothing when `--grep` matched no line.
    let nothing_found = out.code == 1
        && out.signal.is_none()
        && out.stdout.trim().is_empty()
        && out.stderr.trim().is_empty();
    if !out.success() && !nothing_found {
        // No journal either is an answer; every other failure (a time that is
        // not one, a cursor that is not there, a timeout) is journalctl's.
        if out.stderr.contains("No journal files were found") {
            return unavailable(
                super::tail(&out.stderr).unwrap_or_else(|| "There is no journal.".to_string()),
            );
        }
        return Err(super::what_it_said(&out));
    }
    if out.stdout.trim().is_empty() && out.stderr.contains("No journal files were found") {
        return unavailable("There is no journal on this system.".to_string());
    }
    let mut lines = Vec::new();
    let mut moments: Vec<u64> = Vec::new();
    for line in out.stdout.lines() {
        let Ok(Value::Object(entry)) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let text = |name: &str| entry.get(name).and_then(Value::as_str).map(str::to_string);
        let Some(cursor) = text("__CURSOR") else {
            continue;
        };
        let micros: u64 = text("__REALTIME_TIMESTAMP")
            .and_then(|stamp| stamp.parse().ok())
            .unwrap_or(0);
        let priority: u8 = text("PRIORITY")
            .and_then(|level| level.parse().ok())
            .unwrap_or(6);
        let message = match entry.get("MESSAGE") {
            Some(Value::String(message)) => message.clone(),
            // Text with control characters or bad UTF-8 comes as bytes.
            Some(Value::Array(bytes)) => String::from_utf8_lossy(
                &bytes
                    .iter()
                    .filter_map(Value::as_u64)
                    .map(|byte| byte as u8)
                    .collect::<Vec<u8>>(),
            )
            .into_owned(),
            _ => String::new(),
        };
        moments.push(micros);
        lines.push(LogLine {
            cursor,
            at: micros / 1_000_000,
            priority,
            unit: text("_SYSTEMD_UNIT").or_else(|| text("SYSLOG_IDENTIFIER")),
            text: shortened(message),
        });
    }
    if let Some(before) = &query.before {
        // Newest first. Drop everything up to and including the entry the
        // cursor names (by time, newer entries of the same moment come before
        // it); if it is not there, drop what is not older than its moment.
        match lines.iter().position(|line| &line.cursor == before) {
            Some(at) => {
                lines.drain(..=at);
            }
            None => {
                if let Some(moment) = moment {
                    let mut keep = moments.iter().map(|each| *each < moment);
                    lines.retain(|_| keep.next().unwrap_or(false));
                }
            }
        }
        lines.truncate(PAGE);
        lines.reverse();
    }
    // What a person sees may be less than root sees; journalctl says so.
    let partial = out
        .stderr
        .to_ascii_lowercase()
        .contains("not seeing messages from other users");
    value(LogsRead::Available {
        available: true,
        partial,
        lines,
    })
}

/// A line of the journal can be megabytes long; a page of two hundred of them
/// is not an answer. Longer than this, it is cut, with a sign.
const LINE_BYTES: usize = 32 * 1024;

fn shortened(mut text: String) -> String {
    if text.len() <= LINE_BYTES {
        return text;
    }
    let mut end = LINE_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push('…');
    text
}

// ------------------------------------------------------------------ disks.read

fn disks(read: &Ctx) -> Result<Value, Failure> {
    let lsblk = tool("lsblk");
    let (tree, why) = match read.run(&[lsblk.as_str(), "--json", "--bytes"]) {
        Ok(out) => (serde_json::from_str::<Value>(out.stdout.trim()).ok(), None),
        Err(problem) => (None, Some(problem.text)),
    };
    let disks = tree
        .as_ref()
        .and_then(|value| value.get("blockdevices").cloned())
        .unwrap_or_else(|| Value::Array(Vec::new()));
    // `df` ends with 1 when one mount cannot be looked at; what it did list
    // still counts.
    let df = tool("df");
    let mut mounts = match read.try_run(&[
        df.as_str(),
        "-B1",
        "--output=source,fstype,size,used,avail,target",
    ]) {
        Ok(out) => from_df(&out.stdout),
        Err(_) => Vec::new(),
    };
    if mounts.is_empty() {
        mounts = from_lsblk(&disks);
    }
    value(DisksRead { disks, mounts, why })
}

fn from_df(text: &str) -> Vec<Mount> {
    let mut mounts = Vec::new();
    for line in text.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let (Some(source), Some(fs_type), Some(size), Some(used), Some(free)) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        ) else {
            continue;
        };
        let target = fields.collect::<Vec<_>>().join(" ");
        if target.is_empty() {
            continue;
        }
        mounts.push(Mount {
            source: source.to_string(),
            fs_type: fs_type.to_string(),
            target,
            size: size.parse().unwrap_or(0),
            used: used.parse().unwrap_or(0),
            free: free.parse().unwrap_or(0),
        });
    }
    mounts
}

/// What lsblk alone knows, when `df` could not say: the mount points (current
/// lsblk lists them as `mountpoints`, older as `mountpoint`) and the sizes,
/// without what is used and free.
fn from_lsblk(disks: &Value) -> Vec<Mount> {
    fn walk(node: &Value, mounts: &mut Vec<Mount>) {
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                walk(child, mounts);
            }
        }
        let mut targets: Vec<String> = node
            .get("mountpoints")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if let Some(single) = node.get("mountpoint").and_then(Value::as_str) {
            targets.push(single.to_string());
        }
        for target in targets {
            mounts.push(Mount {
                source: node
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                fs_type: node
                    .get("fstype")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                target,
                size: node.get("size").and_then(Value::as_u64).unwrap_or(0),
                used: 0,
                free: 0,
            });
        }
    }
    let mut mounts = Vec::new();
    if let Value::Array(devices) = disks {
        for device in devices {
            walk(device, &mut mounts);
        }
    }
    mounts
}

// ---------------------------------------------------------------- network.read

fn network(read: &Ctx) -> Result<Value, Failure> {
    let ip = tool("ip");
    let mut links = Vec::new();
    let mut why = None;
    match read.run(&[ip.as_str(), "-j", "addr"]) {
        Ok(out) => {
            if let Ok(Value::Array(list)) = serde_json::from_str::<Value>(out.stdout.trim()) {
                for link in list {
                    let Some(name) = link.get("ifname").and_then(Value::as_str) else {
                        continue;
                    };
                    let mut addresses = Vec::new();
                    if let Some(found) = link.get("addr_info").and_then(Value::as_array) {
                        for address in found {
                            let Some(local) = address.get("local").and_then(Value::as_str) else {
                                continue;
                            };
                            match address.get("prefixlen").and_then(Value::as_u64) {
                                Some(prefix) => addresses.push(format!("{local}/{prefix}")),
                                None => addresses.push(local.to_string()),
                            }
                        }
                    }
                    let mac = link
                        .get("address")
                        .and_then(Value::as_str)
                        .filter(|mac| !mac.is_empty())
                        .map(str::to_string);
                    links.push(Link {
                        name: name.to_string(),
                        state: link
                            .get("operstate")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        mac,
                        addresses,
                    });
                }
            }
        }
        Err(problem) => why = Some(problem.text),
    }
    // The first default route: its gateway, and the interface it leaves by.
    let default_route = read
        .run(&[ip.as_str(), "-j", "route"])
        .ok()
        .and_then(|out| serde_json::from_str::<Value>(out.stdout.trim()).ok())
        .and_then(|value| {
            value.as_array().and_then(|routes| {
                routes
                    .iter()
                    .find(|route| route.get("dst").and_then(Value::as_str) == Some("default"))
                    .cloned()
            })
        });
    let gateway = default_route
        .as_ref()
        .and_then(|route| route.get("gateway").and_then(Value::as_str))
        .map(str::to_string);
    let out_by = default_route
        .as_ref()
        .and_then(|route| route.get("dev").and_then(Value::as_str))
        .map(str::to_string);
    let firewall = firewall(read, out_by.as_deref());
    value(NetworkRead {
        links,
        gateway,
        links_why: why,
        firewall,
    })
}

/// An active zone, with the interfaces `--get-active-zones` gave it.
struct ActiveZone {
    name: String,
    interfaces: Vec<String>,
}

/// `firewall-cmd --get-active-zones`: a line with the zone's name (and
/// `(default)` for the default zone), then indented `interfaces:` and
/// `sources:` lines.
fn active_zones(text: &str) -> Vec<ActiveZone> {
    let mut zones: Vec<ActiveZone> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            if let (Some(zone), Some(list)) =
                (zones.last_mut(), line.trim().strip_prefix("interfaces:"))
            {
                zone.interfaces
                    .extend(list.split_whitespace().map(str::to_string));
            }
        } else if let Some(name) = line.split_whitespace().next() {
            zones.push(ActiveZone {
                name: name.to_string(),
                interfaces: Vec::new(),
            });
        }
    }
    zones
}

fn firewall(read: &Ctx, out_by: Option<&str>) -> Firewall {
    let firewall_cmd = tool("firewall-cmd");
    let unavailable = |why: String, zone: Option<String>| Firewall {
        available: false,
        why: Some(why),
        zone,
        open: None,
        zones: None,
    };
    let default_zone = match read.run(&[firewall_cmd.as_str(), "--get-default-zone"]) {
        Ok(out) => out.stdout.trim().to_string(),
        Err(problem) => return unavailable(problem.text, None),
    };
    let mut active = match read.run(&[firewall_cmd.as_str(), "--get-active-zones"]) {
        Ok(out) => active_zones(&out.stdout),
        Err(problem) => return unavailable(problem.text, Some(default_zone)),
    };
    if active.is_empty() {
        active.push(ActiveZone {
            name: default_zone.clone(),
            interfaces: Vec::new(),
        });
    }
    // The zone the default route's interface is in comes first, then the
    // default zone, then the rest as the firewall named them.
    let rank = |zone: &ActiveZone| -> u8 {
        if out_by.is_some_and(|dev| zone.interfaces.iter().any(|each| each == dev)) {
            0
        } else if zone.name == default_zone {
            1
        } else {
            2
        }
    };
    active.sort_by_key(rank);

    let mut known_ports: HashMap<String, Vec<String>> = HashMap::new();
    let mut zones = Vec::new();
    for zone in &active {
        let at_zone = format!("--zone={}", zone.name);
        let listed = |what: &str| -> Result<Vec<String>, String> {
            match read.run(&[firewall_cmd.as_str(), at_zone.as_str(), what]) {
                Ok(out) => Ok(out.stdout.split_whitespace().map(str::to_string).collect()),
                // `firewall-cmd --list-…` is what needs administrator access
                // on a system that does not let everyone read the rules: say
                // so rather than show an empty firewall.
                Err(problem) => Err(problem.text),
            }
        };
        let names = match listed("--list-services") {
            Ok(names) => names,
            Err(why) => return unavailable(why, Some(active[0].name.clone())),
        };
        let ports = match listed("--list-ports") {
            Ok(ports) => ports,
            Err(why) => return unavailable(why, Some(active[0].name.clone())),
        };
        let mut open = Vec::new();
        for name in names {
            let ports_of = known_ports
                .entry(name.clone())
                .or_insert_with(|| {
                    let info = format!("--info-service={name}");
                    read.run(&[firewall_cmd.as_str(), info.as_str()])
                        .ok()
                        .map(|out| service_ports(&out.stdout))
                        .unwrap_or_default()
                })
                .clone();
            let carries_page = carries(&ports_of, &name, read.port_used());
            open.push(Open {
                kind: OpenKind::Service,
                name,
                ports: ports_of,
                carries_page,
            });
        }
        for port in ports {
            let carries_page = carries(std::slice::from_ref(&port), &port, read.port_used());
            open.push(Open {
                kind: OpenKind::Port,
                name: port.clone(),
                ports: vec![port],
                carries_page,
            });
        }
        zones.push(Zone {
            zone: zone.name.clone(),
            default: zone.name == default_zone,
            interfaces: zone.interfaces.clone(),
            open,
        });
    }
    Firewall {
        available: true,
        why: None,
        zone: Some(zones[0].zone.clone()),
        open: Some(zones[0].open.clone()),
        zones: Some(zones),
    }
}

/// The ports a firewalld service opens, from `--info-service`: its `ports:`
/// line, as `22/tcp 80/tcp`.
fn service_ports(info: &str) -> Vec<String> {
    info.lines()
        .find_map(|line| line.trim().strip_prefix("ports:"))
        .map(|ports| ports.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

/// Whether closing this entry takes this page away: it opens the port the
/// page is served on (this page is TCP), or it is the firewalld service this
/// console ships.
fn carries(ports: &[String], name: &str, port_used: Option<u16>) -> bool {
    if name == "recweb" {
        return true;
    }
    let Some(port) = port_used else {
        return false;
    };
    ports.iter().any(|each| covers(each, port))
}

/// Whether `22/tcp`, or a range as in `8000-9000/tcp`, holds this TCP port.
fn covers(entry: &str, port: u16) -> bool {
    let Some((numbers, protocol)) = entry.trim().split_once('/') else {
        return false;
    };
    if protocol != "tcp" {
        return false;
    }
    match numbers.split_once('-') {
        Some((from, to)) => matches!(
            (from.parse::<u16>(), to.parse::<u16>()),
            (Ok(from), Ok(to)) if from <= port && port <= to
        ),
        None => numbers.parse::<u16>() == Ok(port),
    }
}

// ---------------------------------------------------------------- release.known

/// `release.known`: the two files as they are, merged by nobody. `installed`
/// is the release this system was built from (`release.json`, an empty object
/// when there is none), and `check` is what the daily check wrote
/// (`available.json`, as `recupdate check --json` writes it), left out when no
/// check has written one. A file that is there must be a JSON object that
/// says `schema` 1, as `ReleaseCheck::useFiles` reads it; the pages read the
/// fields themselves.
fn known_release(state: &Path, release_file: &Path) -> Result<Value, Failure> {
    let mut answer = Map::new();
    let installed = read_object(release_file)?.unwrap_or_default();
    answer.insert("installed".to_string(), Value::Object(installed));
    if let Some(check) = read_object(&state.join("available.json"))? {
        answer.insert("check".to_string(), Value::Object(check));
    }
    Ok(Value::Object(answer))
}

/// A release file's JSON object; `None` when the file is not there.
fn read_object(path: &Path) -> Result<Option<Map<String, Value>>, Failure> {
    let bytes = match super::read_regular(path) {
        Ok(bytes) => bytes,
        Err(problem) => {
            if matches!(path.try_exists(), Ok(false)) {
                return Ok(None);
            }
            return Err(failed(format!(
                "The file {} cannot be read: {problem}.",
                path.display()
            )));
        }
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|error| {
        failed(format!(
            "The file {} is not JSON this console can read: {error}.",
            path.display()
        ))
    })?;
    super::check_schema(&value, Schema::Plain(1), "says")
        .map_err(|problem| failed(format!("The file {} {problem}", path.display())))?;
    match value {
        Value::Object(map) => Ok(Some(map)),
        _ => unreachable!("check_schema accepts only objects"),
    }
}
