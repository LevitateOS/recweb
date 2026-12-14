//! The operations a browser may ask for: the table of PLAN.md 3.2, and the
//! answers recweb makes itself rather than passing a command's JSON through.
//!
//! The rows' form, the checks of their arguments and Recipe's own rows are
//! recmcp's. Here are the sets that only a server has, recab's in `recab.rs`
//! and the system's in `system.rs`, and what those two share.
//!
//! Nothing here decides anything about software, roots or releases: each row
//! names the command its app names, in the order its app gives the arguments,
//! and recweb shows what it says.
//!
//! The helper asks two things: [`find`] for the row of a name, whose `who`
//! says which helper runs it, and [`prepare`] for what carries it out.

pub use recmcp::ops::{Prepared, Who};

use crate::wire::Failure;
use recmcp::ops::{self, tool, Context, Op};
use recmcp::wire::By;
use recmcp::Surface;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

pub mod recab;
pub mod system;

/// Everything recweb can do. It refuses any name that is not in here.
pub static SURFACE: Surface = Surface {
    program: "recweb",
    version: env!("CARGO_PKG_VERSION"),
    sets: &[
        ops::recipe::OPS,
        ops::recipe::SYSTEM_SOURCES,
        recab::OPS,
        system::OPS,
    ],
    // Its pages for `recweb mcp` come here.
    files: &[],
    // Where Recipe keeps the system's store and its sources. `--dev` names
    // another with RECWEB_RECIPE_STORE, as RECIPE_GUI_PACKAGE_ROOT does for
    // the apps.
    store: Some("/var/lib/recipe"),
};

/// The row of an operation, by the name the browser asked for.
pub fn find(name: &str) -> Option<&'static Op> {
    SURFACE.find(name)
}

/// Check an ask that came from a browser against the table, and work out what
/// carries it out.
pub fn prepare(name: &str, args: Value, dev: bool) -> Result<Prepared, Failure> {
    let op = find(name).ok_or_else(|| ops::unknown(name))?;
    ops::prepare(op, &args, &Context::new(&SURFACE, dev, By::Browser))
}

// ---------------------------------------------------------------- the programs

/// The programs and facts the operations name. Outside `--dev` these are the
/// system's own; with it, the `RECWEB_*` variables name others, for running
/// against the stand-ins.
#[derive(Debug, Clone)]
pub struct Programs {
    pub recab: PathBuf,
    pub recupdate: PathBuf,
    pub reboot: PathBuf,
    /// One root or two: `/usr/lib/recab/immutable` or
    /// `/var/lib/recab/installation.json` exists, as `releaseInstaller()`
    /// in `gui/kit/release.cpp` decides.
    pub ab: bool,
    /// The folder `recupdate` keeps `available.json` in.
    pub recupdate_state: PathBuf,
    /// The release file this system was built from.
    pub release_file: PathBuf,
}

impl Programs {
    /// The programs and facts, read in one place.
    pub fn read(context: &Context) -> Programs {
        let named = |variable: &str, default: PathBuf| -> PathBuf {
            context.named(variable).unwrap_or(default)
        };
        let ab = match (context.dev, std::env::var("RECWEB_AB").ok().as_deref()) {
            (true, Some("1")) => true,
            (true, Some("0")) => false,
            _ => {
                std::path::Path::new("/usr/lib/recab/immutable").exists()
                    || std::path::Path::new("/var/lib/recab/installation.json").exists()
            }
        };
        Programs {
            recab: named("RECAB", PathBuf::from(tool("recab"))),
            recupdate: named("RECUPDATE", PathBuf::from(tool("recupdate"))),
            reboot: named("REBOOT", PathBuf::from(tool("reboot"))),
            ab,
            recupdate_state: named("RECUPDATE_STATE", PathBuf::from("/var/lib/recupdate")),
            release_file: named(
                "RELEASE_FILE",
                PathBuf::from("/usr/lib/levitate/release.json"),
            ),
        }
    }
}

// ------------------------------------------------- recweb's own six answers

/// `system.about`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct About {
    pub host: String,
    pub os: Os,
    /// One root or two: two when `/usr/lib/recab/immutable` or
    /// `/var/lib/recab/installation.json` exists.
    pub roots: u8,
    pub kernel: String,
    /// Seconds since the machine started.
    pub uptime_secs: u64,
    pub load: [f64; 3],
    pub cpus: u32,
    pub memory: Memory,
    pub swap: Swap,
    /// Units that failed, by name.
    pub failed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Os {
    pub id: String,
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memory {
    /// Bytes.
    pub total: u64,
    /// Bytes.
    pub available: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Swap {
    /// Bytes.
    pub total: u64,
    /// Bytes.
    pub free: u64,
}

/// `system.who`: every session in the machine's login records (utmp) whose
/// process is still there, this person's own other sessions included. The
/// browser sign-ins of recweb are not in those records, so there is nothing of
/// the asking person's own present session to leave out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhoElseList {
    pub others: Vec<WhoElse>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhoElse {
    pub user: String,
    /// The terminal, as `pts/1` or `tty1`.
    pub line: String,
    /// Where from: the host or address, else the terminal.
    pub from: String,
    /// Unix seconds.
    pub since: u64,
}

/// `services.list`: what systemd has, and what of it carries this page.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ServicesList {
    Available {
        available: bool,
        services: Vec<Service>,
    },
    /// No systemd, or nothing could be read.
    Missing { available: bool, why: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Service {
    pub unit: String,
    pub description: String,
    pub active: String,
    pub sub: String,
    pub enabled: String,
    /// Stopping or disabling this unit takes this page away.
    pub carries_page: bool,
}

/// `logs.read`: oldest first.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LogsRead {
    Available {
        available: bool,
        /// True when a person sees less than root sees.
        partial: bool,
        lines: Vec<LogLine>,
    },
    /// No journal, or nothing could be read.
    Missing { available: bool, why: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogLine {
    pub cursor: String,
    /// Unix seconds.
    pub at: u64,
    /// 0 to 7, as journalctl numbers them.
    pub priority: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub text: String,
}

/// `disks.read`: lsblk's tree, and what is mounted where.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisksRead {
    /// lsblk's own `blockdevices` tree.
    pub disks: Value,
    pub mounts: Vec<Mount>,
    /// Why `disks` is empty, when `lsblk` failed: its own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mount {
    pub source: String,
    #[serde(rename = "type")]
    pub fs_type: String,
    pub target: String,
    /// Bytes.
    pub size: u64,
    /// Bytes.
    pub used: u64,
    /// Bytes.
    pub free: u64,
}

/// `network.read`: addresses, the gateway, and what the firewall lets in.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkRead {
    pub links: Vec<Link>,
    /// The default route's gateway; left out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
    /// Why `links` and `gateway` are empty, when `ip` failed: its own words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links_why: Option<String>,
    pub firewall: Firewall,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    pub addresses: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Firewall {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The zone the page is changed in: the active zone that has the default
    /// route's interface, else the default zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// What that zone lets in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<Vec<Open>>,
    /// Every active zone, that one first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zones: Option<Vec<Zone>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub zone: String,
    /// True for the firewall's default zone.
    pub default: bool,
    pub interfaces: Vec<String>,
    pub open: Vec<Open>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Open {
    pub kind: OpenKind,
    /// The service's name, or the port as written.
    pub name: String,
    /// The ports this opens, as `"22/tcp"`.
    pub ports: Vec<String>,
    /// Closing this takes this page away.
    pub carries_page: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenKind {
    Service,
    Port,
}
