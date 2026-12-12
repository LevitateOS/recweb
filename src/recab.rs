use crate::jobs::JobManager;
use crate::system::which_exists;
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// Reports the system's update/root mode:
/// - "ab": recab is present and active (booted root locked, other root unlocked).
/// - "mutable": single root without A/B; uses recupdate directly.
pub fn status() -> Result<serde_json::Value> {
    let has_recab = Path::new("/usr/bin/recab").is_file() || which_exists("recab");
    let has_recupdate = Path::new("/usr/bin/recupdate").is_file() || which_exists("recupdate");

    let recab_status = if has_recab {
        Command::new("recab")
            .args(["--json", "status"])
            .output()
            .ok()
            .and_then(|out| {
                if out.status.success() {
                    serde_json::from_slice::<serde_json::Value>(&out.stdout).ok()
                } else {
                    None
                }
            })
    } else {
        None
    };

    let mode = if recab_status.is_some() {
        "ab"
    } else {
        "mutable"
    };

    let update_check = if has_recupdate {
        Command::new("recupdate")
            .args(["check", "--json"])
            .output()
            .ok()
            .and_then(|out| {
                if out.status.success() {
                    serde_json::from_slice::<serde_json::Value>(&out.stdout).ok()
                } else {
                    Some(serde_json::json!({
                        "error": String::from_utf8_lossy(&out.stderr).trim().to_string()
                    }))
                }
            })
    } else {
        None
    };

    Ok(serde_json::json!({
        "mode": mode,
        "has_recab": has_recab,
        "has_recupdate": has_recupdate,
        "recab": recab_status,
        "update_check": update_check,
    }))
}

pub fn start_copy_to_other(jobs: &JobManager, discard_changes: bool) -> Result<u64> {
    let mut args = vec!["copy".to_string()];
    if discard_changes {
        args.push("--discard-changes".to_string());
    }
    jobs.spawn(
        "Make the other root a copy of the booted root".to_string(),
        "recab".to_string(),
        args,
    )
}

pub fn start_ab_update(jobs: &JobManager, discard_changes: bool) -> Result<u64> {
    let mut args = vec!["update".to_string()];
    if discard_changes {
        args.push("--discard-changes".to_string());
    }
    jobs.spawn(
        "Install system update into the unlocked root".to_string(),
        "recab".to_string(),
        args,
    )
}

pub fn start_mutable_update(jobs: &JobManager) -> Result<u64> {
    jobs.spawn(
        "Apply system update (recupdate)".to_string(),
        "recupdate".to_string(),
        vec!["apply".to_string()],
    )
}

pub fn boot_other(cancel: bool) -> Result<serde_json::Value> {
    let mut cmd = Command::new("recab");
    cmd.args(["--json", "boot-other"]);
    if cancel {
        cmd.arg("--cancel");
    }
    let out = cmd.output().context("running recab boot-other")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|_| serde_json::json!({ "ok": true })))
}

pub fn reboot_system() -> Result<serde_json::Value> {
    let out = Command::new("systemctl")
        .arg("reboot")
        .output()
        .context("running systemctl reboot")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(serde_json::json!({ "rebooting": true }))
}
