//! Recipe domain vocabulary, place rules, and shared reads.

use crate::html::{self, esc, url_encode, Html};
use crate::server::Session;
use crate::wire::Failure;
use serde_json::{json, Value};
use std::collections::HashSet;

pub const RESERVED: [&str; 3] = ["system-effects", "effects", "previous-kernel"];

pub fn is_internal(name: &str) -> bool {
    RESERVED.contains(&name)
}

pub fn category_title(id: &str) -> &str {
    match id {
        "office" => "Office",
        "mail" => "Mail",
        "chat" => "Chat",
        "web" => "Web",
        "media" => "Media",
        "graphics" => "Graphics",
        "development" => "Development",
        "games" => "Games",
        "utilities" => "Utilities",
        "drivers-codecs" => "Drivers and codecs",
        other => other,
    }
}

pub fn title_of(recipe: &Value) -> &str {
    recipe
        .pointer("/about/title")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| recipe.get("name").and_then(Value::as_str))
        .unwrap_or("")
}

pub fn origin_name(origin: &Value) -> &str {
    if let Some(t) = origin.get("title").and_then(Value::as_str) {
        if !t.is_empty() {
            return t;
        }
    }
    match origin.get("name").and_then(Value::as_str).unwrap_or("") {
        "local" => "your own recipes",
        "image" => "the recipes shipped with the system",
        other => other,
    }
}

pub fn unavailable_line(recipe: &Value) -> String {
    let why = recipe
        .get("not_runnable_reason")
        .and_then(Value::as_str)
        .unwrap_or("");
    let cut = why.find(" To install it anyway:").unwrap_or(why.len());
    why[..cut].lines().next().unwrap_or("").trim().to_string()
}

pub fn runs_here(recipe: &Value) -> bool {
    recipe.get("runs_here").and_then(Value::as_bool) != Some(false)
}

pub fn program_path(name: &str) -> String {
    format!("/program/{}", url_encode(name))
}

pub fn qualified(list: &Value, name: &str) -> String {
    let found = list
        .get("recipes")
        .and_then(Value::as_array)
        .and_then(|recipes| recipes.iter().find(|r| r.get("name").and_then(Value::as_str) == Some(name)));
    match found.and_then(|r| r.get("source").and_then(Value::as_str)) {
        Some(source) if !source.is_empty() => format!("{source}:{name}"),
        _ => name.to_string(),
    }
}

pub fn is_systemd() -> bool {
    std::path::Path::new("/run/systemd/system").is_dir()
}

pub fn service_command(action: &str, unit: &str) -> String {
    if is_systemd() {
        format!("systemctl {action} -- {unit}")
    } else {
        match action {
            "enable" => format!("rc-update add {unit} default"),
            "disable" => format!("rc-update del {unit} default"),
            _ => format!("rc-service {unit} {action}"),
        }
    }
}

pub fn typed(command: &str) -> String {
    const PREFIXES: [&str; 7] = [
        "recab",
        "recupdate",
        "recipe --system",
        "systemctl",
        "rc-service",
        "rc-update",
        "reboot",
    ];
    let is_root = PREFIXES.iter().any(|p| {
        command
            .strip_prefix(p)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    });
    if is_root {
        format!("sudo {command}")
    } else {
        command.to_string()
    }
}

pub fn remove_command(name: &str, place: &str) -> String {
    let sys = if place == "me" { "" } else { " --system" };
    format!("recipe{sys} remove {name} --machine-events --stop-on-stdin-close")
}

pub fn remove_source_command(name: &str) -> String {
    format!("recipe source remove {name} --package-root /var/lib/recipe")
}

pub fn list_of(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    Value::Null => None,
                    other => Some(other.to_string()),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn me_packages(me: Option<&Value>) -> Vec<Value> {
    me.and_then(|v| v.get("packages"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|item| {
                    item.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| !is_internal(n))
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

pub fn system_only(recipes: &[Value]) -> HashSet<String> {
    let mut named = HashSet::new();
    let system: Vec<&Value> = recipes
        .iter()
        .filter(|r| r.pointer("/about/kind").and_then(Value::as_str) == Some("system"))
        .collect();
    fn needed(name: &str, recipes: &[Value], system: &[&Value], seen: &mut HashSet<String>) -> bool {
        if !seen.insert(name.to_string()) {
            return false;
        }
        if system.iter().any(|r| {
            r.get("deps")
                .and_then(Value::as_array)
                .is_some_and(|deps| deps.iter().any(|d| d.as_str() == Some(name)))
        }) {
            return true;
        }
        recipes.iter().any(|r| {
            r.pointer("/about/kind").and_then(Value::as_str) == Some("library")
                && r.get("deps")
                    .and_then(Value::as_array)
                    .is_some_and(|deps| deps.iter().any(|d| d.as_str() == Some(name)))
                && r.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|rn| needed(rn, recipes, system, seen))
        })
    }
    for recipe in recipes {
        let Some(name) = recipe.get("name").and_then(Value::as_str) else {
            continue;
        };
        let kind = recipe.pointer("/about/kind").and_then(Value::as_str);
        if kind == Some("system")
            || (kind == Some("library") && needed(name, recipes, &system, &mut HashSet::new()))
        {
            named.insert(name.to_string());
        }
    }
    named
}

pub fn update_asks_more(update: &Value) -> bool {
    update
        .get("changes")
        .and_then(Value::as_array)
        .is_some_and(|arr| {
            arr.iter().any(|c| {
                matches!(
                    c.get("kind").and_then(Value::as_str),
                    Some("added" | "raised")
                )
            })
        })
}

pub struct ReadPlaces {
    pub me: Value,
    pub updates_me: Value,
    pub everyone: Option<Value>,
    pub everyone_problem: String,
    pub updates_everyone: Option<Value>,
    pub updates_everyone_problem: String,
    pub history_everyone: Option<Value>,
}

pub fn read_places(session: &Session) -> Result<ReadPlaces, Failure> {
    let me = session.ask("recipe.installed", json!({ "place": "me" }))?;
    let updates_me = session.ask("recipe.updates", json!({ "place": "me" }))?;
    let (everyone, everyone_problem) = soft(session.ask("recipe.installed", json!({ "place": "everyone" })));
    let (updates_everyone, updates_everyone_problem) =
        soft(session.ask("recipe.updates", json!({ "place": "everyone" })));
    let (history_everyone, _) = soft(session.ask("recipe.history", json!({ "place": "everyone" })));
    Ok(ReadPlaces {
        me,
        updates_me,
        everyone,
        everyone_problem,
        updates_everyone,
        updates_everyone_problem,
        history_everyone,
    })
}

pub fn soft(res: Result<Value, Failure>) -> (Option<Value>, String) {
    match res {
        Ok(v) => (Some(v), String::new()),
        Err(e) => (None, html::refusal_text(&e)),
    }
}

pub struct Places {
    pub many: bool,
    pub booted_root: String,
    pub other_root: String,
    pub here: Vec<Value>,
    pub next: Vec<Value>,
}

fn keep_packages(arr: Option<&Vec<Value>>) -> Vec<Value> {
    arr.into_iter()
        .flatten()
        .filter(|item| {
            item.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| !is_internal(n))
        })
        .map(|item| {
            let mut copy = item.clone();
            let is_base = item.get("release").is_some_and(|r| !r.is_null() && r != false && r != "");
            if let Some(obj) = copy.as_object_mut() {
                obj.insert("base".to_string(), json!(is_base));
            }
            copy
        })
        .collect()
}

/// One of the system's own programs (`part_of_system`): updated like any other, never removed.
pub fn part_of_system(item: &Value) -> bool {
    item.get("part_of_system").and_then(Value::as_bool) == Some(true)
}

pub const PART_OF_SYSTEM: &str = "It is part of this system: an update replaces it, and it is not removed.";

fn root_words(many: bool, root: &str, plain: &str) -> String {
    if many && !root.is_empty() {
        format!("{plain} ({root})")
    } else {
        plain.to_string()
    }
}

impl Places {
    pub fn from_everyone(everyone: Option<&Value>) -> Self {
        let many = everyone.and_then(|e| e.get("booted")).is_some_and(Value::is_object);
        let booted_root = if many {
            everyone
                .and_then(|e| e.pointer("/booted/root"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        };
        let other_root = if many {
            everyone
                .and_then(|e| e.pointer("/other/root"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        };
        let here = if many {
            keep_packages(everyone.and_then(|e| e.pointer("/booted/packages")).and_then(Value::as_array))
        } else {
            keep_packages(everyone.and_then(|e| e.get("packages")).and_then(Value::as_array))
        };
        let next = if many {
            keep_packages(everyone.and_then(|e| e.pointer("/other/packages")).and_then(Value::as_array))
        } else {
            Vec::new()
        };
        Places {
            many,
            booted_root,
            other_root,
            here,
            next,
        }
    }

    pub fn target(&self) -> &[Value] {
        if self.many { &self.next } else { &self.here }
    }

    fn running_words(&self) -> String {
        root_words(self.many, &self.booted_root, "the running root")
    }

    fn other_words(&self) -> String {
        root_words(self.many, &self.other_root, "the other root")
    }

    fn root_name(&self) -> &str {
        if self.other_root.is_empty() { "B" } else { &self.other_root }
    }

    pub fn label(&self, place: &str) -> String {
        match place {
            "me" => "For me".to_string(),
            "next" => format!("In {}", self.other_words()),
            _ if self.many => format!("For everyone, in {}", self.running_words()),
            _ => "For everyone".to_string(),
        }
    }

    pub fn where_short(&self, place: &str) -> &'static str {
        match place {
            "me" => "for me",
            "next" => "in the other root",
            _ => "for everyone",
        }
    }

    pub fn title(&self, place: &str) -> String {
        if place == "next" {
            format!("In {} · active when root {} is started", self.other_words(), self.root_name())
        } else if self.many {
            format!("For everyone · in {}, active now", self.running_words())
        } else {
            "For everyone · part of the system, active now".to_string()
        }
    }

    pub fn when(&self, place: &str) -> String {
        if place == "next" {
            format!("active when root {} is started", self.root_name())
        } else if place == "here" && self.many {
            "active now".to_string()
        } else {
            String::new()
        }
    }

    pub fn about(&self, place: &str) -> String {
        if place == "next" {
            format!(" Only {} holds it. It becomes active when root {} is started.", self.other_words(), self.root_name())
        } else if self.many {
            format!(" It is in {}, for everyone, and active now.", self.running_words())
        } else {
            " It is part of this computer's system, for everyone, and active now.".to_string()
        }
    }

    pub fn change(&self, place: &str) -> String {
        if place != "here" {
            return String::new();
        }
        if self.many {
            format!(" The change is written into {}, not into {}, and is active when root {} is started.", self.other_words(), self.running_words(), self.root_name())
        } else {
            " The change is written into this computer's system and is active at once.".to_string()
        }
    }

    pub fn put(&self, only_system: bool) -> String {
        let password = "Asks for the administrator password, unless administrator access is already on.";
        if only_system {
            if self.many {
                format!("It becomes part of the system, so it is written into {} and is active when root {} is started. The running root is not touched. {password}", self.other_words(), self.root_name())
            } else {
                format!("It becomes part of the system, so it is written into this computer's root and is active at once; programs that are already running may need a restart. {password}")
            }
        } else if self.many {
            format!("For everyone: written into {}, not into the running root. It becomes active, for everyone, when root {} is started. The running root is not touched. {password}", self.other_words(), self.root_name())
        } else {
            format!("For everyone: written into this computer's system. It is active at once; programs that are already running may need a restart. {password}")
        }
    }

    pub fn taken_out(&self, place: &str) -> String {
        if !self.many {
            "It is taken out of this computer's system, for everyone, at once. Programs that are already running may need a restart.".to_string()
        } else if place == "next" {
            format!("It is taken out of {}, which is the only root that holds it.", self.other_words())
        } else {
            format!("It is taken out of {}. Root {} keeps it until root {} is started.", self.other_words(), self.booted_root, self.root_name())
        }
    }

    pub fn afterwards(&self, name: &str) -> String {
        let target = self.target();
        let Some(held) = target.iter().find(|item| item.get("name").and_then(Value::as_str) == Some(name)) else {
            return String::new();
        };
        let sessions = held.get("sessions").and_then(Value::as_u64).unwrap_or(0);
        let another = target.iter().any(|item| {
            item.get("name").and_then(Value::as_str) != Some(name)
                && item.get("sessions").and_then(Value::as_u64).unwrap_or(0) > 0
        });
        if sessions == 0 || another {
            return String::new();
        }
        let place = if self.many {
            self.other_words()
        } else {
            "this computer".to_string()
        };
        format!(
            "This is the last desktop in {place}. After it is removed the computer starts to a text login. A desktop can be installed again with Recipe from there: recipe --system install {name}, with the name of the desktop."
        )
    }

    pub fn more(&self, count: usize) -> String {
        if self.many && count > 0 {
            format!(" {count} more only in {}.", self.other_words())
        } else {
            String::new()
        }
    }

    pub fn next_short(&self) -> String {
        if self.other_root.is_empty() {
            "In the other root".to_string()
        } else {
            format!("In root {}", self.other_root)
        }
    }

    pub fn base_about(&self) -> &'static str {
        "The files of the system release this computer runs. A newer release replaces it as a whole; it is not updated or removed like a program. \"Check for updates\" says whether there is one."
    }

    pub fn base_page(&self) -> &'static str {
        if self.many { "/roots" } else { "/updater" }
    }
}

pub struct Marks {
    pub me: Vec<Value>,
    pub everyone: Option<Vec<Value>>,
}

pub fn marks_of(read: &ReadPlaces, places: &Places) -> Marks {
    let mut me: Vec<Value> = read
        .updates_me
        .get("updates")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for item in me_packages(Some(&read.me)) {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(mark) = item.get("update").filter(|u| u.is_object()) else {
            continue;
        };
        let Some(to) = mark.get("to").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        if !me.iter().any(|u| u.get("name").and_then(Value::as_str) == Some(name)) {
            me.push(json!({
                "name": name,
                "from": item.get("version").cloned().unwrap_or(json!("")),
                "to": to,
                "reason": mark.get("reason").cloned().unwrap_or(Value::Null),
            }));
        }
    }
    let everyone = read
        .updates_everyone
        .as_ref()
        .and_then(|u| u.get("updates"))
        .and_then(Value::as_array)
        .map(|updates| {
            let names: HashSet<&str> = places
                .here
                .iter()
                .filter(|item| item.get("base").and_then(Value::as_bool) != Some(true))
                .filter_map(|item| item.get("name").and_then(Value::as_str))
                .collect();
            updates
                .iter()
                .filter(|u| u.get("name").and_then(Value::as_str).is_some_and(|n| names.contains(n)))
                .cloned()
                .collect()
        });
    Marks { me, everyone }
}

pub fn installed_on(item: &Value, read: &ReadPlaces) -> u64 {
    if let Some(at) = item.get("installed_on").and_then(Value::as_u64) {
        if at > 0 {
            return at;
        }
    }
    let is_base = item.get("base").and_then(Value::as_bool) == Some(true);
    let pkg = if is_base {
        "base"
    } else {
        item.get("name").and_then(Value::as_str).unwrap_or("")
    };
    let version = item.get("version").and_then(Value::as_str).unwrap_or("");
    let Some(entries) = read
        .history_everyone
        .as_ref()
        .and_then(|h| h.get("history"))
        .and_then(Value::as_array)
    else {
        return 0;
    };
    let mut found = 0u64;
    for entry in entries {
        if entry.get("package").and_then(Value::as_str) != Some(pkg) {
            continue;
        }
        if entry.get("to").and_then(Value::as_str) != Some(version) {
            continue;
        }
        match entry.get("what").and_then(Value::as_str) {
            None | Some("install") | Some("update") => {
                found = found.max(entry.get("at").and_then(Value::as_u64).unwrap_or(0));
            }
            _ => {}
        }
    }
    found
}

pub fn removal_words(name: &str, recipe: Option<&Value>, place: &str, places: &Places) -> Vec<String> {
    let mut parts = Vec::new();
    if place == "me" {
        let menu = list_of(recipe.and_then(|r| r.pointer("/about/adds/menu")));
        if !menu.is_empty() {
            let t = recipe.map(title_of).unwrap_or(name);
            parts.push(format!("{t} leaves the applications menu and is no longer installed."));
        } else {
            parts.push("It is no longer installed.".to_string());
        }
    } else {
        parts.push(places.taken_out(place));
    }
    parts.push("Whatever is left of its downloads and build is removed with it.".to_string());
    let keeps = list_of(recipe.and_then(|r| r.pointer("/about/keeps")));
    if !keeps.is_empty() {
        parts.push(format!("What it wrote in your home folder stays: {}.", keeps.join(", ")));
    } else {
        parts.push("What it wrote in your home folder stays.".to_string());
    }
    if place != "me" {
        let afterwards = places.afterwards(name);
        if !afterwards.is_empty() {
            parts.push(afterwards);
        }
    }
    parts
}

pub fn went_into(entry: &Value) -> String {
    let root = entry.get("root").and_then(Value::as_str).unwrap_or("");
    if root.is_empty() || root == "/" {
        String::new()
    } else if root.contains('/') {
        format!(", in {root}")
    } else {
        format!(", in root {root}")
    }
}

pub fn change_under_way(read: &ReadPlaces) -> Option<Html> {
    let sc = read
        .everyone
        .as_ref()
        .and_then(|e| e.get("system_change"))
        .filter(|v| v.is_object())
        .or_else(|| {
            read.updates_everyone
                .as_ref()
                .and_then(|e| e.get("system_change"))
                .filter(|v| v.is_object())
        })?;
    let state = sc.get("state").and_then(Value::as_str).unwrap_or("");
    let op = sc.get("operation").and_then(Value::as_str).unwrap_or("");
    let message = sc.get("message").and_then(Value::as_str).unwrap_or("");
    let title = if state == "unknown" {
        "A system change may be running".to_string()
    } else {
        format!(
            "A system change ({op}) {}",
            if state == "running" { "is running" } else { "was interrupted" }
        )
    };
    let mut body = format!("<p>{}</p>", esc(message));
    if state != "running" && state != "unknown" {
        body.push_str("<p class=\"dim\">recweb does not run recovery. Open Terminal and run: sudo recipe --system recover</p>");
    }
    Some(html::panel(Some(&title), "open", &Html(body)))
}

pub fn admin_line(session: &Session) -> &'static str {
    if session.admin_on() {
        "Administrator access is on, so no password is asked."
    } else {
        "Administrator access is off: your password is asked first."
    }
}

pub fn own_back(op: &str) -> &'static str {
    if op.starts_with("recab.") {
        "/roots"
    } else if op.starts_with("release.") {
        "/updater"
    } else {
        ""
    }
}

pub fn back_of(op: &str) -> &'static str {
    if op.starts_with("recipe.source-") || op.starts_with("recipe.refresh") {
        "/sources"
    } else if op.starts_with("recipe.cleanup") || op.starts_with("recipe.remove-image") {
        "/storage"
    } else {
        let own = own_back(op);
        if own.is_empty() { "/installed" } else { own }
    }
}

pub fn own_speaker(op: &str) -> &'static str {
    if op.starts_with("recab.") {
        "recab"
    } else if op.starts_with("release.") {
        "recupdate"
    } else {
        "Recipe"
    }
}

pub fn step_words(word: &str) -> String {
    match word.to_ascii_lowercase().as_str() {
        "download" => "Download".to_string(),
        "build" => "Build".to_string(),
        "install" => "Install".to_string(),
        "cleanup" => "Clean up".to_string(),
        _ => html::cap(word),
    }
}

pub fn system_name(session: &Session) -> String {
    session
        .ask("system.about", json!({}))
        .ok()
        .and_then(|v| v.pointer("/os/name").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default()
}

/// Read the count of available Recipe updates for the Installed rail badge.
pub fn count_updates(session: &Session) -> usize {
    let Ok(read) = read_places(session) else {
        return 0;
    };
    let places = Places::from_everyone(read.everyone.as_ref());
    let marks = marks_of(&read, &places);
    marks.me.len() + marks.everyone.as_ref().map_or(0, Vec::len)
}
