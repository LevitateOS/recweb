use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

const EMBER_LOGO_PAPER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" color="#F2EEE4"><title>Sculpted ember</title><path d="M12 2.4C15.2 5.9 18.2 8.9 18.2 12.9C18.2 16.4 15.5 18.6 12 18.6C8.5 18.6 5.8 16.4 5.8 12.9C5.8 10.2 7.3 8.1 9.1 6.4C9.1 8.1 9.9 9.2 10.9 9.7C10.4 7.3 10.8 4.7 12 2.4ZM12 10.8C13.5 12.3 14.3 13.5 14.3 14.8C14.3 16.1 13.3 17 12 17C10.7 17 9.7 16.1 9.7 14.8C9.7 13.5 10.5 12.3 12 10.8Z" fill="currentColor" fill-rule="evenodd" /><path d="M5.2 21.1H18.8" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" /></svg>"##;

#[derive(Serialize)]
pub struct Overview {
    pub os_name: String,
    pub os_id: String,
    pub os_version: String,
    pub desktop: String,
    pub kernel_line: String,
    pub appearance: String,
    pub hostname: String,
    pub kernel: String,
    pub uptime_secs: u64,
    pub load_avg: [f64; 3],
    pub cpu_count: usize,
    pub cpu_model: String,
    pub mem_total_bytes: u64,
    pub mem_available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_free_bytes: u64,
}

pub fn read_os_release() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let text = fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let v = v.trim().trim_matches(['"', '\'']).to_string();
            map.insert(k.trim().to_string(), v);
        }
    }
    map
}

pub fn logo_svg() -> Vec<u8> {
    let os = read_os_release();
    if let Some(id) = os.get("ID") {
        let path = format!("/usr/share/icons/hicolor/scalable/apps/distributor-logo-{id}.svg");
        if let Ok(bytes) = fs::read(&path) {
            return bytes;
        }
    }
    EMBER_LOGO_PAPER.as_bytes().to_vec()
}

pub fn overview() -> Overview {
    let os = read_os_release();
    let os_name = os
        .get("PRETTY_NAME")
        .or_else(|| os.get("NAME"))
        .cloned()
        .unwrap_or_else(|| "EmberOS".to_string());
    let os_id = os
        .get("ID")
        .cloned()
        .unwrap_or_else(|| "emberos".to_string());
    let os_version = os
        .get("VERSION_ID")
        .cloned()
        .unwrap_or_else(|| "1.0".to_string());
    let desktop = os
        .get("REC_DESKTOP")
        .cloned()
        .unwrap_or_else(|| "none".to_string());
    let kernel_line = os
        .get("REC_KERNEL_LINE")
        .cloned()
        .unwrap_or_else(|| "lts".to_string());
    let appearance = os
        .get("REC_APPEARANCE")
        .cloned()
        .unwrap_or_else(|| "dark".to_string());

    let hostname = fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "emberos".to_string());
    let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string());

    let uptime_secs = fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v as u64)
        .unwrap_or(0);

    let load_avg = fs::read_to_string("/proc/loadavg")
        .ok()
        .map(|s| {
            let mut it = s.split_whitespace().filter_map(|p| p.parse::<f64>().ok());
            [
                it.next().unwrap_or(0.0),
                it.next().unwrap_or(0.0),
                it.next().unwrap_or(0.0),
            ]
        })
        .unwrap_or([0.0, 0.0, 0.0]);

    let (cpu_count, cpu_model) = read_cpuinfo();
    let (mem_total_bytes, mem_available_bytes, swap_total_bytes, swap_free_bytes) = read_meminfo();

    Overview {
        os_name,
        os_id,
        os_version,
        desktop,
        kernel_line,
        appearance,
        hostname,
        kernel,
        uptime_secs,
        load_avg,
        cpu_count,
        cpu_model,
        mem_total_bytes,
        mem_available_bytes,
        swap_total_bytes,
        swap_free_bytes,
    }
}

fn read_cpuinfo() -> (usize, String) {
    let text = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let mut count = 0usize;
    let mut model = String::new();
    for line in text.lines() {
        if line.starts_with("processor") {
            count += 1;
        } else if model.is_empty() && line.starts_with("model name") {
            if let Some((_, v)) = line.split_once(':') {
                model = v.trim().to_string();
            }
        }
    }
    if count == 0 {
        count = 1;
    }
    if model.is_empty() {
        model = "x86_64 CPU".to_string();
    }
    (count, model)
}

fn read_meminfo() -> (u64, u64, u64, u64) {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut total = 0u64;
    let mut avail = 0u64;
    let mut swap_total = 0u64;
    let mut swap_free = 0u64;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let kb: u64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let bytes = kb.saturating_mul(1024);
        match key {
            "MemTotal:" => total = bytes,
            "MemAvailable:" => avail = bytes,
            "SwapTotal:" => swap_total = bytes,
            "SwapFree:" => swap_free = bytes,
            _ => {}
        }
    }
    (total, avail, swap_total, swap_free)
}

pub fn list_services() -> Result<serde_json::Value> {
    let out = Command::new("systemctl")
        .args([
            "list-units",
            "--type=service",
            "--all",
            "--no-pager",
            "--output=json",
        ])
        .output()
        .context("running systemctl list-units")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let units: serde_json::Value =
        serde_json::from_slice(&out.stdout).context("parsing systemctl JSON")?;
    Ok(serde_json::json!({ "units": units }))
}

pub fn service_action(unit: &str, action: &str) -> Result<String> {
    if unit.is_empty()
        || !unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
    {
        bail!("invalid unit name");
    }
    if !matches!(
        action,
        "start" | "stop" | "restart" | "reload" | "enable" | "disable"
    ) {
        bail!("unsupported service action '{action}'");
    }
    let out = Command::new("systemctl")
        .args([action, unit])
        .output()
        .context("running systemctl")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(format!("systemctl {action} {unit}: ok"))
}

pub fn journal_logs(unit: Option<&str>, priority: Option<&str>, lines: usize) -> Result<serde_json::Value> {
    let lines = lines.clamp(10, 500);
    let mut cmd = Command::new("journalctl");
    cmd.args(["--no-pager", "-n", &lines.to_string(), "--output=short-iso"]);
    if let Some(unit) = unit.filter(|u| !u.is_empty()) {
        if !unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
        {
            bail!("invalid unit filter");
        }
        cmd.args(["-u", unit]);
    }
    if let Some(prio) = priority.filter(|p| !p.is_empty()) {
        if !matches!(
            prio,
            "emerg" | "alert" | "crit" | "err" | "warning" | "notice" | "info" | "debug"
        ) {
            bail!("invalid priority filter");
        }
        cmd.args(["-p", prio]);
    }
    let out = cmd.output().context("running journalctl")?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let entries: Vec<&str> = text.lines().collect();
    Ok(serde_json::json!({
        "ok": out.status.success(),
        "lines": entries,
        "stderr": String::from_utf8_lossy(&out.stderr).trim(),
    }))
}

pub fn storage_info() -> Result<serde_json::Value> {
    let lsblk = Command::new("lsblk")
        .args([
            "--json",
            "-b",
            "-o",
            "NAME,SIZE,TYPE,FSTYPE,MOUNTPOINTS,MODEL,RO",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .unwrap_or_else(|| serde_json::json!({ "blockdevices": [] }));

    let df_out = Command::new("df")
        .args(["-B1", "--output=source,fstype,size,used,avail,pcent,target", "-x", "tmpfs", "-x", "devtmpfs"])
        .output()
        .ok();

    let mut mounts = Vec::new();
    if let Some(out) = df_out.filter(|o| o.status.success()) {
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() >= 7 {
                mounts.push(serde_json::json!({
                    "source": cols[0],
                    "fstype": cols[1],
                    "size_bytes": cols[2].parse::<u64>().unwrap_or(0),
                    "used_bytes": cols[3].parse::<u64>().unwrap_or(0),
                    "avail_bytes": cols[4].parse::<u64>().unwrap_or(0),
                    "percent": cols[5],
                    "target": cols[6..].join(" "),
                }));
            }
        }
    }

    Ok(serde_json::json!({
        "blockdevices": lsblk.get("blockdevices").cloned().unwrap_or_else(|| serde_json::json!([])),
        "mounts": mounts,
    }))
}

pub fn network_info() -> Result<serde_json::Value> {
    let interfaces = Command::new("ip")
        .args(["-j", "addr", "show"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| serde_json::from_slice::<serde_json::Value>(&o.stdout).ok())
        .unwrap_or_else(|| serde_json::json!([]));

    let firewall = if Path::new("/usr/bin/firewall-cmd").exists() || which_exists("firewall-cmd") {
        let out = Command::new("firewall-cmd").arg("--list-all").output().ok();
        match out {
            Some(o) if o.status.success() => serde_json::json!({
                "installed": true,
                "active": true,
                "summary": String::from_utf8_lossy(&o.stdout).into_owned(),
            }),
            Some(o) => serde_json::json!({
                "installed": true,
                "active": false,
                "summary": String::from_utf8_lossy(&o.stderr).trim().to_string(),
            }),
            None => serde_json::json!({ "installed": false, "active": false, "summary": "" }),
        }
    } else {
        serde_json::json!({ "installed": false, "active": false, "summary": "firewalld is not installed" })
    };

    Ok(serde_json::json!({
        "interfaces": interfaces,
        "firewall": firewall,
    }))
}

pub fn which_exists(program: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(program).is_file())
}
