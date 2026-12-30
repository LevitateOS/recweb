//! What the pages say about the two roots. recab names one state for the root
//! in use and one for the other (`recab status --json`: `booted_state`,
//! `other_state`); recab's `docs/states.md` has the table of what a person sees
//! for each pair. [`says`] is that table. Nothing else in the console works the
//! situation out, and both matches name every state, so that a state without a
//! row does not compile.

use crate::html;
use crate::ui::release;
use serde_json::Value;

/// The root in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Booted {
    Restarting,
    Starting,
    HeldBack,
    NotKept,
    Unknown,
    Kept,
}

/// The other root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Other {
    BeingWritten,
    CopyCutOff,
    ChangeCutOff,
    CannotStart,
    ShouldNotStart,
    DidNotStart,
    NotComparable,
    BothChanged,
    Ahead,
    Behind,
    SameNotChecked,
    Same,
}

/// The two states of a status; `None` when one is missing or a word this
/// console does not know.
pub fn read(status: &Value) -> Option<(Booted, Other)> {
    let booted = match status.get("booted_state").and_then(Value::as_str)? {
        "restarting" => Booted::Restarting,
        "starting" => Booted::Starting,
        "held_back" => Booted::HeldBack,
        "not_kept" => Booted::NotKept,
        "unknown" => Booted::Unknown,
        "kept" => Booted::Kept,
        _ => return None,
    };
    let other = match status.get("other_state").and_then(Value::as_str)? {
        "being_written" => Other::BeingWritten,
        "copy_cut_off" => Other::CopyCutOff,
        "change_cut_off" => Other::ChangeCutOff,
        "cannot_start" => Other::CannotStart,
        "should_not_start" => Other::ShouldNotStart,
        "did_not_start" => Other::DidNotStart,
        "not_comparable" => Other::NotComparable,
        "both_changed" => Other::BothChanged,
        "ahead" => Other::Ahead,
        "behind" => Other::Behind,
        "same_not_checked" => Other::SameNotChecked,
        "same" => Other::Same,
        _ => return None,
    };
    Some((booted, other))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Copy,
    Keep,
    RestartInto,
    /// The way to the one warning.
    Start,
    StartAgain,
    Look,
    Agent,
    Release,
    Log,
}

/// A headline, its line and its buttons.
#[derive(Debug, Default)]
pub struct Part {
    pub headline: String,
    pub line: String,
    pub main: Option<Button>,
    pub also: Vec<Button>,
}

#[derive(Debug, Default)]
pub struct Says {
    /// What leads the page.
    pub lead: Part,
    /// The root in use, under a lead that is about the other one.
    pub below: Option<Part>,
    /// The other root's state, under a lead that is about the one in use.
    pub beside: Option<(String, String)>,
    pub under_booted: String,
    pub under_other: String,
}

/// The facts the words are filled in with.
pub struct Facts {
    pub booted: String,
    pub other: String,
    /// The other root is the boot default, or no root is.
    default_is_other: bool,
    mine: usize,
    its: usize,
    /// `other_write.running`.
    running: Option<bool>,
    what: String,
    release: String,
    pub failed: Vec<String>,
    problems: Vec<String>,
    why: String,
    mounted: bool,
    tried: Option<Value>,
}

impl Facts {
    pub fn of(s: &Value) -> Facts {
        let text = |pointer: &str| s.pointer(pointer).and_then(Value::as_str).unwrap_or("").to_string();
        let booted = text("/booted");
        let other = text("/other");
        Facts {
            default_is_other: text("/boot_default") == other,
            mine: release::changes_of(s, &booted).len(),
            its: release::changes_of(s, &other).len(),
            running: s.pointer("/other_write/running").and_then(Value::as_bool),
            what: text("/other_write/what"),
            release: text("/other_write/release/version"),
            failed: s
                .get("new_failures")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            problems: release::each_without_commands(s.get("other_problems")),
            why: release::without_commands(&text("/relation_note")),
            mounted: !text("/other_mount").is_empty(),
            tried: s.get("other_did_not_start").filter(|v| v.is_object()).cloned(),
            booted,
            other,
        }
    }

    pub fn mounted(&self) -> bool {
        self.mounted
    }

    /// Where the computer goes by itself.
    fn back(&self) -> &str {
        if self.default_is_other {
            &self.other
        } else {
            "what this computer starts by default"
        }
    }

    fn services(&self) -> Option<String> {
        let names: Vec<String> = self.failed.iter().map(|u| release::service_name(u)).collect();
        (!names.is_empty()).then(|| html::list_words(&names))
    }

    /// What failed in the other root when it was tried, and when.
    fn what_failed(&self) -> String {
        let Some(tried) = &self.tried else {
            return "It was tried, and did not start well.".to_string();
        };
        let names: Vec<String> = tried
            .get("failures")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(release::service_name)
            .collect();
        let restarted = tried.get("how").and_then(Value::as_str) == Some("restarted");
        let what = match (names.is_empty(), restarted) {
            (true, true) => "Its start did not finish".to_string(),
            (true, false) => "Something failed".to_string(),
            (false, true) => format!("Its start did not finish: {}", html::list_words(&names)),
            (false, false) => format!("{} did not start", html::list_words(&names)),
        };
        let when = html::when_iso(tried.get("found_at").and_then(Value::as_str).unwrap_or(""));
        if when.is_empty() {
            format!("{what}.")
        } else {
            format!("{what} ({when}).")
        }
    }
}

fn part(headline: impl Into<String>, line: impl Into<String>, main: Option<Button>, also: &[Button]) -> Part {
    Part { headline: headline.into(), line: line.into(), main, also: also.to_vec() }
}

/// The other root's row of the usual case: the words under its letter, and
/// what leads when the root in use is settled.
fn usual(other: Other, f: &Facts) -> (String, Part) {
    let (a, b) = (f.booted.as_str(), f.other.as_str());
    let cut_off = if f.running.is_none() { "Not finished, or still being written" } else { "Not finished" };
    let cannot_tell = || {
        (
            format!("recab cannot tell whether {b} is still being written"),
            format!("When nothing writes into it any more, copy {a} to {b}, or ask for the same change again."),
        )
    };
    let copy = format!("Copy {a} to {b}");
    match other {
        Other::BeingWritten => {
            let headline = match f.what.as_str() {
                "copy" => format!("Copying {a} to {b}"),
                "update" if f.release.is_empty() => format!("A release goes into {b}"),
                "update" => format!("Release {} goes into {b}", f.release),
                _ => format!("{b} is being changed"),
            };
            ("Being written".to_string(), part(headline, format!("You can keep using {a}."), None, &[]))
        }
        Other::CopyCutOff => {
            let (headline, line) = match f.running {
                None => cannot_tell(),
                Some(_) => (format!("{b} is not finished"), format!("{copy} to finish it. {a} is untouched.")),
            };
            (cut_off.to_string(), part(headline, line, Some(Button::Copy), &[]))
        }
        Other::ChangeCutOff => {
            let (headline, line) = match f.running {
                None => cannot_tell(),
                Some(_) => (
                    format!("A change into {b} did not finish"),
                    format!("Ask for the same change again, or copy {a} to {b}."),
                ),
            };
            (cut_off.to_string(), part(headline, line, Some(Button::Agent), &[Button::Copy]))
        }
        Other::CannotStart => (
            "Cannot be started".to_string(),
            part(
                format!("{b} cannot be started"),
                format!("Its boot files are missing. Copying {a} to {b} writes them."),
                Some(Button::Copy),
                &[],
            ),
        ),
        Other::ShouldNotStart => {
            let found = if f.problems.is_empty() {
                "The checks at this start found a problem.".to_string()
            } else {
                f.problems.join(" ")
            };
            (
                "Should not be started".to_string(),
                part(format!("{b} should not be started"), found, Some(Button::Copy), &[Button::Agent, Button::Start]),
            )
        }
        Other::DidNotStart => {
            let back_here = f.tried.as_ref().and_then(|t| t.get("back_to")).and_then(Value::as_str) == Some(a);
            let back = if back_here { format!(" You are back on {a}.") } else { String::new() };
            (
                "Did not start well".to_string(),
                part(
                    format!("{b} did not start well"),
                    format!("{}{back}", f.what_failed()),
                    Some(Button::Agent),
                    &[Button::StartAgain, Button::Copy],
                ),
            )
        }
        Other::NotComparable => {
            let line = if !f.why.is_empty() {
                f.why.clone()
            } else if !f.mounted {
                format!("{b} is not mounted.")
            } else {
                format!("There is no record yet of when they were last the same. {copy} once, and recab can tell from then on.")
            };
            (
                "Not compared".to_string(),
                part("recab cannot tell how A and B compare", line, Some(Button::Copy), &[Button::Start]),
            )
        }
        Other::BothChanged => (
            format!("{} of its own", release::changes_words(f.its)),
            part(
                "A and B each have changes the other does not",
                format!("Copying {a} to {b} erases what only {b} has."),
                Some(Button::Copy),
                &[Button::Start],
            ),
        ),
        Other::Ahead => (
            release::changes_words(f.its),
            part(
                format!("{b} has {} to try", release::changes_words(f.its)),
                release::goes_back_by_itself(b, a),
                Some(Button::RestartInto),
                &[Button::Copy],
            ),
        ),
        Other::Behind => (
            format!("Missing {}", release::changes_words(f.mine)),
            part(
                format!("{b} is older than {a}"),
                format!("It is your way back, until you copy {a} to it."),
                Some(Button::Copy),
                &[Button::Start],
            ),
        ),
        Other::SameNotChecked => (
            "Not looked for changes by hand".to_string(),
            part(
                "A and B have the same programs",
                "Changes made by hand were not looked for.",
                Some(Button::Look),
                &[Button::Copy],
            ),
        ),
        // The table's main button here opens the other root's files. The
        // console has no page for files, so the next one leads.
        Other::Same => (
            "No changes".to_string(),
            part(
                "A and B are the same",
                format!("Changes go into {b}, so there is always one that works."),
                Some(Button::Copy),
                &[Button::Release],
            ),
        ),
    }
}

/// What stands beside a lead about the root in use: the state of the other one
/// as a way back. It takes the restart away where there is none to have.
fn way_back(other: Other, f: &Facts, lead: &mut Part) -> Option<(String, String)> {
    let b = f.other.as_str();
    let mut none = |reason: String| {
        lead.also.retain(|x| *x != Button::RestartInto);
        Some((format!("{b} cannot take over"), reason))
    };
    match other {
        // Leads by itself, see `says`.
        Other::BeingWritten => None,
        Other::CopyCutOff if f.running.is_none() => none(format!("recab cannot tell whether {b} is still being written.")),
        Other::CopyCutOff => none(format!("{b} is not finished.")),
        Other::ChangeCutOff if f.running.is_none() => none(format!("recab cannot tell whether {b} is still being written.")),
        Other::ChangeCutOff => none(format!("A change into {b} did not finish.")),
        Other::CannotStart => none("Its boot files are missing.".to_string()),
        Other::ShouldNotStart => none(if f.problems.is_empty() {
            "The checks at this start found a problem.".to_string()
        } else {
            f.problems.join(" ")
        }),
        Other::DidNotStart => {
            lead.also.retain(|x| *x != Button::RestartInto);
            lead.also.insert(0, Button::StartAgain);
            Some((format!("{b} did not start well either"), f.what_failed()))
        }
        Other::NotComparable
        | Other::BothChanged
        | Other::Ahead
        | Other::Behind
        | Other::SameNotChecked
        | Other::Same => Some((String::new(), format!("{b} is the last one that started well."))),
    }
}

pub fn says(booted: Booted, other: Other, f: &Facts) -> Says {
    let (a, b) = (f.booted.as_str(), f.other.as_str());
    let (under_other, usual) = usual(other, f);
    let back = f.back();
    let (under_booted, own) = match booted {
        Booted::Restarting => (
            format!("Going back to {back}"),
            Some(part(format!("{a} did not start; going back to {back}"), "The computer restarts by itself.", None, &[])),
        ),
        Booted::Starting => (
            "Still starting".to_string(),
            Some(part(
                format!("{a} is still starting"),
                "It stays when it has started well.",
                None,
                &[Button::Keep, Button::Copy],
            )),
        ),
        Booted::HeldBack => {
            let what = f.services().map_or_else(|| "Something failed.".to_string(), |s| format!("{s} did not start."));
            let mut also = vec![Button::RestartInto, Button::Keep, Button::Copy];
            if !f.failed.is_empty() {
                also.push(Button::Log);
            }
            (
                "Not everything started".to_string(),
                Some(part(
                    format!("{a} is running, but not everything started"),
                    format!("{what} The next start goes back to {back}, unless you keep {a}."),
                    Some(Button::Agent),
                    &also,
                )),
            )
        }
        Booted::NotKept => (
            if f.default_is_other {
                format!("The next start uses {b}")
            } else {
                "Neither root is started by default".to_string()
            },
            Some(part(
                format!("The next start does not use {a}"),
                format!("It goes back to {back}, unless you keep {a}."),
                Some(Button::Keep),
                &[Button::RestartInto, Button::Copy],
            )),
        ),
        Booted::Unknown | Booted::Kept => ("You are using this one".to_string(), None),
    };
    let mut says = Says { under_booted, under_other, ..Says::default() };
    let Some(mut own) = own else {
        says.lead = usual;
        return says;
    };
    match (booted, other) {
        // Nothing is offered while the computer goes back.
        (Booted::Restarting, _) => says.lead = own,
        (Booted::Starting, Other::BeingWritten) => {
            says.lead = usual;
            says.lead.also.push(Button::Keep);
        }
        (_, Other::BeingWritten) => {
            // Nothing is restarted into, or copied over, while it is written.
            own.also.retain(|x| !matches!(x, Button::RestartInto | Button::Copy));
            says.lead = usual;
            says.below = Some(own);
        }
        _ => {
            says.beside = way_back(other, f, &mut own);
            says.lead = own;
        }
    }
    says
}
