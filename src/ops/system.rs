//! The release, system, services, logs, disks and network operations of
//! PLAN.md 3.2: the commands they run, and recweb's own answers built from
//! what those commands and the files say.

use super::{
    failed, About, Call, DisksRead, Firewall, Link, LogLine, LogsRead, Memory, Mount, NetworkRead,
    Open, OpenKind, Os, Own, Prepared, Programs, Read, Service, ServicesList, Single, Swap, WhoElse,
    WhoElseList, READ_LIMIT,
};
use crate::wire::{EventSink, Failure, RunTask};
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::Path;

pub(crate) fn build(call: &Call, programs: &Programs) -> Result<Prepared, Failure> {
    let port_used = call.number("port_used");
    let own = |own: Own| Prepared::Read(Read::own(own, port_used));
    let task = match call.name() {
        "release.check" => read(
            &programs.recupdate,
            words(&["check", "--json"]),
            Single::Json,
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
                Path::new("systemctl"),
                words(&[action, "--", unit]),
                Single::Nothing,
            )
        }
        "logs.read" => own(Own::Logs {
            command: log_command(call),
        }),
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
    Prepared::Read(Read::two(
        Single::Nothing,
        words(&["firewall-cmd", at_zone.as_str(), change.as_str()]),
        words(&["firewall-cmd", at_zone.as_str(), "--permanent", change.as_str()]),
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

/// The command of `logs.read`, in journalctl's own options.
fn log_command(call: &Call) -> Vec<String> {
    let mut arguments = vec![
        "journalctl".to_string(),
        "--output=json".to_string(),
        "--no-pager".to_string(),
        "-n".to_string(),
        "200".to_string(),
    ];
    if let Some(unit) = call.text("unit") {
        arguments.push(format!("--unit={unit}"));
    }
    if let Some(priority) = call.number("priority") {
        arguments.push(format!("--priority={priority}"));
    }
    if let Some(since) = call.text("since") {
        arguments.push(format!("--since={since}"));
    }
    if let Some(text) = call.text("text") {
        // journalctl reads `--grep` as a regular expression; the page's text
        // is what the line contains.
        arguments.push(format!("--grep={}", literal(text)));
    }
    if let Some(before) = call.text("before") {
        arguments.push(format!("--before-cursor={before}"));
    }
    if let Some(after) = call.text("after") {
        arguments.push(format!("--after-cursor={after}"));
    }
    arguments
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

pub(crate) fn compose(own: &Own, read: &Read) -> Result<Value, Failure> {
    match own {
        Own::About { ab } => about(read, *ab),
        Own::Who => who(read),
        Own::Services => services(read),
        Own::Logs { command } => logs(command),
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

fn about(read: &Read, ab: bool) -> Result<Value, Failure> {
    let failed_units = read
        .run(&[
            "systemctl",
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
            total: memory.get("MemTotal").copied().unwrap_or(0).saturating_mul(1024),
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
            total: memory.get("SwapTotal").copied().unwrap_or(0).saturating_mul(1024),
            free: memory.get("SwapFree").copied().unwrap_or(0).saturating_mul(1024),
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
        if let Some(kilobytes) = rest.split_whitespace().next().and_then(|word| word.parse().ok()) {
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

fn who(read: &Read) -> Result<Value, Failure> {
    // The helper runs as the person, and `su` set USER to them: their own
    // sessions are not "someone else".
    let person = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_default();
    let mut others = Vec::new();
    if let Ok(out) = read.run(&["who"]) {
        for line in out.stdout.lines() {
            let Some(entry) = one_who(line) else {
                continue;
            };
            if entry.user != person {
                others.push(entry);
            }
        }
    }
    value(WhoElseList { others })
}

fn one_who(line: &str) -> Option<WhoElse> {
    let mut fields = line.split_whitespace();
    let user = fields.next()?.to_string();
    let _terminal = fields.next()?;
    let day = fields.next()?;
    let clock = fields.next()?;
    let rest = fields.collect::<Vec<_>>().join(" ");
    Some(WhoElse {
        user,
        from: rest
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .to_string(),
        since: epoch(day, clock).unwrap_or(0),
    })
}

/// `2026-12-13 10:04` in this machine's own time, as Unix seconds.
fn epoch(day: &str, clock: &str) -> Option<u64> {
    let mut date = day.split('-');
    let year: i32 = date.next()?.parse().ok()?;
    let month: i32 = date.next()?.parse().ok()?;
    let mday: i32 = date.next()?.parse().ok()?;
    let mut time = clock.split(':');
    let hour: i32 = time.next()?.parse().ok()?;
    let minute: i32 = time.next()?.parse().ok()?;
    let second: i32 = time.next().and_then(|word| word.parse().ok()).unwrap_or(0);
    let mut broken: libc::tm = unsafe { std::mem::zeroed() };
    broken.tm_year = year - 1900;
    broken.tm_mon = month - 1;
    broken.tm_mday = mday;
    broken.tm_hour = hour;
    broken.tm_min = minute;
    broken.tm_sec = second;
    broken.tm_isdst = -1;
    let seconds = unsafe { libc::mktime(&mut broken) };
    (seconds >= 0).then_some(seconds as u64)
}

// -------------------------------------------------------------- services.list

fn services(read: &Read) -> Result<Value, Failure> {
    let units = match read.run(&[
        "systemctl",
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
        .run(&["systemctl", "list-unit-files", "--output=json", "--no-pager"])
        .ok()
        .and_then(|out| serde_json::from_str::<Value>(out.stdout.trim()).ok())
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut enabled = std::collections::HashMap::new();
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
        enabled.insert(unit.to_string(), state.to_string());
    }
    let mut services = Vec::new();
    for entry in listed {
        let Some(unit) = entry.get("unit").and_then(Value::as_str) else {
            continue;
        };
        let text = |name: &str| {
            entry
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        services.push(Service {
            description: text("description"),
            active: text("active"),
            sub: text("sub"),
            enabled: enabled
                .get(unit)
                .cloned()
                .unwrap_or_else(|| "unknown".to_string()),
            // Stopping or disabling these takes this page away.
            carries_page: matches!(unit, "sshd.service" | "ssh.service" | "recweb.service"),
            unit: unit.to_string(),
        });
    }
    value(ServicesList::Available {
        available: true,
        services,
    })
}

// ------------------------------------------------------------------- logs.read

fn logs(command: &[String]) -> Result<Value, Failure> {
    let out = match super::run(command, READ_LIMIT) {
        Ok(out) => out,
        Err(problem) => {
            return value(LogsRead::Missing {
                available: false,
                why: problem.text,
            })
        }
    };
    let mut lines = Vec::new();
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
        let message = entry.get("MESSAGE");
        let text_of = match message {
            Some(Value::String(message)) => message.clone(),
            Some(Value::Array(bytes)) => bytes
                .iter()
                .filter_map(Value::as_u64)
                .map(|byte| byte as u8)
                .collect::<Vec<u8>>()
                .iter()
                .map(|byte| *byte as char)
                .collect(),
            _ => String::new(),
        };
        lines.push(LogLine {
            cursor,
            at: micros / 1_000_000,
            priority,
            unit: text("_SYSTEMD_UNIT").or_else(|| text("SYSLOG_IDENTIFIER")),
            text: text_of,
        });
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

// ------------------------------------------------------------------ disks.read

fn disks(read: &Read) -> Result<Value, Failure> {
    let tree = read
        .run(&["lsblk", "--json", "--bytes"])
        .ok()
        .and_then(|out| serde_json::from_str::<Value>(out.stdout.trim()).ok());
    let disks = tree
        .as_ref()
        .and_then(|value| value.get("blockdevices").cloned())
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let mut mounts = read
        .run(&[
            "df",
            "-B1",
            "--output=source,fstype,size,used,avail,target",
        ])
        .map(|out| from_df(&out.stdout))
        .unwrap_or_default();
    if mounts.is_empty() {
        mounts = from_lsblk(&disks);
    }
    value(DisksRead { disks, mounts })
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

/// What lsblk alone knows, when `df` could not say: the mount points and the
/// sizes, without what is used and free.
fn from_lsblk(disks: &Value) -> Vec<Mount> {
    fn walk(node: &Value, mounts: &mut Vec<Mount>) {
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            for child in children {
                walk(child, mounts);
            }
        }
        let Some(target) = node.get("mountpoint").and_then(Value::as_str) else {
            return;
        };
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
            target: target.to_string(),
            size: node.get("size").and_then(Value::as_u64).unwrap_or(0),
            used: 0,
            free: 0,
        });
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

fn network(read: &Read) -> Result<Value, Failure> {
    let mut links = Vec::new();
    if let Ok(out) = read.run(&["ip", "-j", "addr"]) {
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
    let gateway = read
        .run(&["ip", "-j", "route"])
        .ok()
        .and_then(|out| serde_json::from_str::<Value>(out.stdout.trim()).ok())
        .and_then(|value| {
            value.as_array().and_then(|routes| {
                routes
                    .iter()
                    .find(|route| route.get("dst").and_then(Value::as_str) == Some("default"))
                    .and_then(|route| route.get("gateway").and_then(Value::as_str))
                    .map(str::to_string)
            })
        });
    let firewall = firewall(read);
    value(NetworkRead {
        links,
        gateway,
        firewall,
    })
}

fn firewall(read: &Read) -> Firewall {
    let zone = match read.run(&["firewall-cmd", "--get-default-zone"]) {
        Ok(out) => out.stdout.trim().to_string(),
        Err(problem) => {
            return Firewall {
                available: false,
                why: Some(problem.text),
                zone: None,
                open: None,
            }
        }
    };
    let at_zone = format!("--zone={zone}");
    // `firewall-cmd --list-…` is what needs administrator access on a system
    // that does not let everyone read the rules: say so rather than show an
    // empty firewall.
    let listed = |what: &str| -> Result<Vec<String>, String> {
        match read.run(&["firewall-cmd", at_zone.as_str(), what]) {
            Ok(out) => Ok(out
                .stdout
                .split_whitespace()
                .map(str::to_string)
                .collect()),
            Err(problem) => Err(problem.text),
        }
    };
    let names = match listed("--list-services") {
        Ok(names) => names,
        Err(why) => {
            return Firewall {
                available: false,
                why: Some(why),
                zone: Some(zone),
                open: None,
            }
        }
    };
    let ports = match listed("--list-ports") {
        Ok(ports) => ports,
        Err(why) => {
            return Firewall {
                available: false,
                why: Some(why),
                zone: Some(zone),
                open: None,
            }
        }
    };
    let mut open = Vec::new();
    for name in names {
        let info = format!("--info-service={name}");
        let ports_of = read
            .run(&["firewall-cmd", info.as_str()])
            .ok()
            .map(|out| service_ports(&out.stdout))
            .unwrap_or_default();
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
    Firewall {
        available: true,
        why: None,
        zone: Some(zone),
        open: Some(open),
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
/// page is served on, or it is the firewalld service this console ships.
fn carries(ports: &[String], name: &str, port_used: Option<u16>) -> bool {
    if name == "recweb" {
        return true;
    }
    let Some(port) = port_used else {
        return false;
    };
    ports.iter().any(|each| port_number(each) == Some(port))
}

fn port_number(text: &str) -> Option<u16> {
    text.split('/').next()?.trim().parse().ok()
}

// ---------------------------------------------------------------- release.known

/// `release.known`: the two files as they are, merged by nobody. `installed`
/// is the release this system was built from (`release.json`, an empty object
/// when it cannot be read), and `check` is what the daily check wrote
/// (`available.json`, as `recupdate check --json` writes it), left out when no
/// check has written one. The pages read the fields themselves, as
/// `ReleaseCheck::useFiles` does.
fn known_release(state: &Path, release_file: &Path) -> Result<Value, Failure> {
    let mut answer = Map::new();
    let installed = read_object(release_file).unwrap_or_default();
    answer.insert("installed".to_string(), Value::Object(installed));
    if let Some(check) = read_object(&state.join("available.json")) {
        answer.insert("check".to_string(), Value::Object(check));
    }
    Ok(Value::Object(answer))
}

/// A file's JSON object, or nothing when it is missing or not an object.
fn read_object(path: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Value>(text.trim()).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}
