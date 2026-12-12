use crate::jobs::JobManager;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn run_recipe_json(args: &[&str]) -> Result<serde_json::Value> {
    let out = Command::new("recipe")
        .args(args)
        .output()
        .context("running recipe CLI")?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let msg = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else {
            stdout.trim().to_string()
        };
        bail!("{msg}");
    }
    serde_json::from_str(&stdout).context("parsing recipe JSON output")
}

pub fn catalog(system_scope: bool) -> Result<serde_json::Value> {
    if system_scope {
        run_recipe_json(&["--system", "list", "--json"])
    } else {
        run_recipe_json(&["list", "--json"])
    }
}

pub fn installed(system_scope: bool) -> Result<serde_json::Value> {
    if system_scope {
        run_recipe_json(&["--system", "installed", "--json"])
    } else {
        run_recipe_json(&["installed", "--json"])
    }
}

pub fn updates(system_scope: bool) -> Result<serde_json::Value> {
    if system_scope {
        run_recipe_json(&["--system", "updates", "--json"])
    } else {
        run_recipe_json(&["updates", "--json"])
    }
}

pub fn history(system_scope: bool) -> Result<serde_json::Value> {
    if system_scope {
        run_recipe_json(&["--system", "history", "--json"])
    } else {
        run_recipe_json(&["history", "--json"])
    }
}

pub fn storage(system_scope: bool) -> Result<serde_json::Value> {
    if system_scope {
        run_recipe_json(&["--system", "storage", "--json"])
    } else {
        run_recipe_json(&["storage", "--json"])
    }
}

pub fn sources(system_scope: bool) -> Result<serde_json::Value> {
    if system_scope {
        run_recipe_json(&["--system", "source", "list", "--json"])
    } else {
        run_recipe_json(&["source", "list", "--json"])
    }
}

/// Returns the read-only `.rhai` source of a recipe from the selected catalog
/// or local recipe directories, including the exact path it came from.
pub fn read_source(name: &str, system_scope: bool) -> Result<serde_json::Value> {
    validate_recipe_name(name)?;
    let list = catalog(system_scope).ok();
    if let Some(ref value) = list {
        if let Some(entries) = value.get("recipes").and_then(|v| v.as_array()) {
            for entry in entries {
                if entry.get("name").and_then(|v| v.as_str()) == Some(name) {
                    if let Some(path_str) = entry.get("path").and_then(|v| v.as_str()) {
                        let path = PathBuf::from(path_str);
                        if path.is_file() {
                            let source = fs::read_to_string(&path)
                                .with_context(|| format!("reading {}", path.display()))?;
                            return Ok(serde_json::json!({
                                "name": name,
                                "path": path.display().to_string(),
                                "source": source,
                            }));
                        }
                    }
                }
            }
        }
    }
    for dir in [
        PathBuf::from("/usr/share/recipe/recipes"),
        PathBuf::from("/var/lib/recipe/recipes"),
    ] {
        let candidate = dir.join(format!("{name}.rhai"));
        if candidate.is_file() {
            let source = fs::read_to_string(&candidate)
                .with_context(|| format!("reading {}", candidate.display()))?;
            return Ok(serde_json::json!({
                "name": name,
                "path": candidate.display().to_string(),
                "source": source,
            }));
        }
    }
    bail!("could not locate readable .rhai source file for '{name}'")
}

pub fn start_action(
    jobs: &JobManager,
    action: &str,
    name: Option<&str>,
    system_scope: bool,
    source_target: Option<&str>,
    is_local_path: bool,
) -> Result<u64> {
    let mut args: Vec<String> = Vec::new();
    if system_scope {
        args.push("--system".to_string());
    }
    let title = match action {
        "install" => {
            let n = name.context("recipe name required")?;
            validate_recipe_name(n)?;
            args.push("install".to_string());
            args.push(n.to_string());
            format!("Recipe install {n}")
        }
        "update" => {
            let n = name.context("recipe name required")?;
            validate_recipe_name(n)?;
            args.push("update".to_string());
            args.push(n.to_string());
            format!("Recipe update {n}")
        }
        "remove" => {
            let n = name.context("recipe name required")?;
            validate_recipe_name(n)?;
            args.push("remove".to_string());
            args.push(n.to_string());
            format!("Recipe remove {n}")
        }
        "refresh" => {
            args.push("refresh".to_string());
            "Recipe refresh sources".to_string()
        }
        "source-add" => {
            let target = source_target.context("source URL or folder path required")?;
            if target.trim().is_empty() {
                bail!("source URL or folder path must not be empty");
            }
            args.push("source".to_string());
            args.push("add".to_string());
            if is_local_path {
                args.push("--path".to_string());
            }
            args.push(target.trim().to_string());
            format!("Recipe add source {}", target.trim())
        }
        "source-remove" => {
            let n = name.context("source name required")?;
            validate_recipe_name(n)?;
            args.push("source".to_string());
            args.push("remove".to_string());
            args.push(n.to_string());
            format!("Recipe remove source {n}")
        }
        _ => bail!("unsupported recipe action '{action}'"),
    };
    jobs.spawn(title, "recipe".to_string(), args)
}

fn validate_recipe_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
    {
        bail!("invalid recipe name '{name}'");
    }
    Ok(())
}
