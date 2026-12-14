//! The Recipe operations of PLAN.md 3.2: the command each one runs, in the
//! order `gui/recipe/src/client.cpp` gives the arguments.

use super::{
    failed, Call, Keep, Prepared, Programs, Read, Schema, Single, READ_LIMIT, UPSTREAM_LIMIT,
};
use crate::wire::{EventSink, Failure, RunTask};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

/// Recipe's JSON carries `schema_version` 1 (`catalog::SCHEMA_VERSION`), in
/// `list`, `installed`, `updates` (both places), `state`, `storage` and `history`
/// (both places).
const JSON_SCHEMA: Schema = Schema::Version(1);

pub(crate) fn build(call: &Call, programs: &Programs) -> Result<Prepared, Failure> {
    let everyone = call.place().everyone();
    let keep = keep_words(call.keep());
    let name = call.text("name").unwrap_or_default();
    let prepared = match call.name() {
        "recipe.list" => read(
            &programs.recipe,
            words(&["list", "--json", "--package-root", store(programs).as_str()]),
            Single::Json(JSON_SCHEMA),
            READ_LIMIT,
        ),
        "recipe.installed" => read(
            &programs.recipe,
            system(everyone, &["installed", "--json"]),
            Single::Json(JSON_SCHEMA),
            READ_LIMIT,
        ),
        "recipe.updates" => read(
            &programs.recipe,
            system(everyone, &["updates", "--json"]),
            Single::Json(JSON_SCHEMA),
            READ_LIMIT,
        ),
        "recipe.upstream" => {
            let mut arguments = vec![
                "updates".to_string(),
                "--upstream".to_string(),
                "--json".to_string(),
            ];
            arguments.extend(call.texts("names").iter().map(|name| name.to_string()));
            read(
                &programs.recipe,
                arguments,
                Single::Json(JSON_SCHEMA),
                UPSTREAM_LIMIT,
            )
        }
        "recipe.state" => read(
            &programs.recipe,
            words(&["state", name, "--json"]),
            Single::Json(JSON_SCHEMA),
            READ_LIMIT,
        ),
        "recipe.storage" => read(
            &programs.recipe,
            words(&["storage", "--json"]),
            Single::Json(JSON_SCHEMA),
            READ_LIMIT,
        ),
        "recipe.history" => read(
            &programs.recipe,
            system(everyone, &["history", "--json"]),
            Single::Json(JSON_SCHEMA),
            READ_LIMIT,
        ),
        // `recipe info` says which file the recipe is; the answer is that file.
        "recipe.read" => read(
            &programs.recipe,
            words(&["info", name, "--package-root", store(programs).as_str()]),
            Single::RecipeText,
            READ_LIMIT,
        ),
        "recipe.install" => {
            let mut arguments = system(everyone, &["install", name, "--machine-events"]);
            arguments.extend(keep);
            arguments.push("--stop-on-stdin-close".to_string());
            run(
                call,
                programs,
                arguments,
                format!("Installing {name}"),
                EventSink::Stderr,
                true,
            )
        }
        "recipe.download" => run(
            call,
            programs,
            words(&[
                "download",
                name,
                "--machine-events",
                "--stop-on-stdin-close",
            ]),
            format!("Downloading {name}"),
            EventSink::Stderr,
            true,
        ),
        "recipe.build" => {
            let mut arguments = words(&["build", name, "--machine-events"]);
            arguments.extend(keep);
            arguments.push("--stop-on-stdin-close".to_string());
            run(
                call,
                programs,
                arguments,
                format!("Building {name}"),
                EventSink::Stderr,
                true,
            )
        }
        "recipe.update" => {
            let names = call.texts("names");
            let list = names.join(", ");
            let mut arguments = system(everyone, &["update"]);
            arguments.extend(names.iter().map(|name| name.to_string()));
            arguments.push("--machine-events".to_string());
            arguments.extend(keep);
            arguments.push("--stop-on-stdin-close".to_string());
            run(
                call,
                programs,
                arguments,
                format!("Updating {list}"),
                EventSink::Stderr,
                true,
            )
        }
        "recipe.remove" => {
            let mut arguments = system(everyone, &["remove", name, "--machine-events"]);
            if call.flag("only_program") {
                arguments.push("--keep".to_string());
            }
            arguments.push("--stop-on-stdin-close".to_string());
            run(
                call,
                programs,
                arguments,
                format!("Removing {name}"),
                EventSink::Stderr,
                true,
            )
        }
        "recipe.cleanup" => {
            let part = match call.text("what") {
                Some("downloads") => "downloads",
                Some("build") => "build material",
                _ => "downloads and build material",
            };
            let mut arguments = vec!["cleanup".to_string()];
            let title = if name.is_empty() {
                arguments.push("--machine-events".to_string());
                format!("Deleting the {part} of everything that is not installed")
            } else {
                arguments.push(name.to_string());
                arguments.push("--machine-events".to_string());
                format!("Deleting the {part} of {name}")
            };
            match call.text("what") {
                Some("downloads") => arguments.push("--downloads".to_string()),
                Some("build") => arguments.push("--build".to_string()),
                _ => {}
            }
            arguments.push("--stop-on-stdin-close".to_string());
            run(call, programs, arguments, title, EventSink::Stderr, true)
        }
        "recipe.cleanup-logs" => run(
            call,
            programs,
            words(&["cleanup", "--logs"]),
            "Deleting the logs".to_string(),
            EventSink::Stderr,
            false,
        ),
        "recipe.remove-image" => run(
            call,
            programs,
            words(&["runtime", "remove"]),
            "Deleting the build image".to_string(),
            EventSink::Stderr,
            false,
        ),
        "recipe.refresh" => {
            let source = call.text("source");
            let mut arguments = vec!["refresh".to_string()];
            arguments.extend(source.map(str::to_string));
            arguments.push("--package-root".to_string());
            arguments.push(store(programs));
            let title = match source {
                Some(source) => format!("Fetching the list of {source}"),
                None => "Fetching every source's list".to_string(),
            };
            run(call, programs, arguments, title, EventSink::Stderr, false)
        }
        "recipe.source-add" => {
            let mut arguments = vec!["source".to_string(), "add".to_string()];
            match (call.text("address"), call.text("folder")) {
                (Some(address), None) => arguments.push(address.to_string()),
                (None, Some(folder)) => {
                    arguments.push("--path".to_string());
                    arguments.push(folder.to_string());
                }
                _ => return Err(super::bad_request("`recipe.source-add` names no source.")),
            }
            arguments.push("--package-root".to_string());
            arguments.push(store(programs));
            run(
                call,
                programs,
                arguments,
                "Adding the source".to_string(),
                EventSink::Stderr,
                false,
            )
        }
        "recipe.source-remove" => {
            let source = call.text("name").unwrap_or_default();
            run(
                call,
                programs,
                words(&[
                    "source",
                    "remove",
                    source,
                    "--package-root",
                    store(programs).as_str(),
                ]),
                format!("Removing the source {source}"),
                EventSink::Stderr,
                false,
            )
        }
        other => {
            return Err(super::bad_request(format!(
                "`{other}` has no Recipe command."
            )))
        }
    };
    Ok(prepared)
}

/// Where the computer's recipes and receipts are, as `RecipeClient::store()`
/// names it; `--dev` may name another with RECWEB_RECIPE_STORE.
fn store(programs: &Programs) -> String {
    programs.recipe_store.display().to_string()
}

/// `--system` in front of the command, as `RecipeClient::lead` puts it.
fn system(everyone: bool, arguments: &[&str]) -> Vec<String> {
    let mut words = Vec::with_capacity(arguments.len() + 1);
    if everyone {
        words.push("--system".to_string());
    }
    words.extend(arguments.iter().map(|word| (*word).to_string()));
    words
}

fn words(arguments: &[&str]) -> Vec<String> {
    arguments.iter().map(|word| (*word).to_string()).collect()
}

fn keep_words(keep: Keep) -> Vec<String> {
    match keep {
        Keep::On => vec!["--keep".to_string()],
        Keep::Off => vec!["--no-keep".to_string()],
        Keep::AsIs => Vec::new(),
    }
}

fn read(program: &Path, arguments: Vec<String>, reading: Single, limit: Duration) -> Prepared {
    let mut command = vec![program.display().to_string()];
    command.extend(arguments);
    Prepared::Read(Read::one(reading, command, limit))
}

fn run(
    call: &Call,
    programs: &Programs,
    arguments: Vec<String>,
    title: String,
    events: EventSink,
    stoppable: bool,
) -> Prepared {
    let mut command = vec![programs.recipe.display().to_string()];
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

/// `recipe.read`: the file the `Recipe:` line of `recipe info` names. A name
/// from the browser never becomes a path on its own; only the path Recipe
/// printed is opened.
pub(crate) fn file_behind_info(argv: &[String], stdout: &str) -> Result<Value, Failure> {
    let text = without_colour(stdout);
    let path = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("Recipe:"))
        .map(str::trim)
        .filter(|path| path.starts_with('/'));
    let Some(path) = path else {
        return Err(failed("`recipe info` did not say which file it is.").with_command(argv));
    };
    // Only a regular file, at most 1 MiB, opened without blocking; a symbolic
    // link is fine when it leads to one.
    let bytes = super::read_regular(Path::new(path)).map_err(|error| {
        failed(format!(
            "`recipe info` named {path}, which cannot be read: {error}"
        ))
        .with_command(argv)
    })?;
    let contents = String::from_utf8_lossy(&bytes).into_owned();
    Ok(Value::String(contents))
}

/// The text without the colour escapes `recipe info` writes for a terminal.
fn without_colour(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\u{1b}' {
            plain.push(character);
            continue;
        }
        // `ESC [ 1 ; 31 m`: the parameters, then one letter.
        if characters.next() != Some('[') {
            continue;
        }
        for parameter in characters.by_ref() {
            if parameter.is_ascii_alphabetic() {
                break;
            }
        }
    }
    plain
}
