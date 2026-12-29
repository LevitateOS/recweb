//! Single-root Updater page (`/updater`).

use crate::html::{self, Html};
use crate::server::{http, App, Session};
use crate::ui::release::{self, CardOpts};
use crate::ui::words;
use crate::wire::Failure;
use recmcp::release::Computer;
use serde_json::{json, Value};

pub fn page(app: &App, session: &Session) -> Result<(Html, String, String), Failure> {
    if app.facts.roots == 2 {
        return Err(Failure::new(
            crate::wire::FailureKind::Refused,
            "This system has two roots. Open A and B instead.",
        ));
    }
    let known = session.ask("release.known", json!({}))?;
    let (state, installed) = release::release_state(Some(&known));
    let listed = session.ask("runs.list", json!({})).ok();
    let installed_before = listed
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|r| {
            r.get("op").and_then(Value::as_str) == Some("release.apply")
                && r.pointer("/end/code").and_then(Value::as_i64) == Some(0)
        });

    let mut out = format!("<div class=\"stack\">{}", html::head_text("Updater", "", &[]).0);
    let running = if let Some(inst) = &installed {
        release::installed_words(&inst.os, &inst.version)
    } else if !state.installed_version.is_empty() {
        release::installed_words(&state.os, &state.installed_version)
    } else {
        String::new()
    };
    out.push_str("<h2>Installed release</h2>");
    let installed_line = if running.is_empty() {
        "The release this system runs could not be read.".to_string()
    } else {
        format!("This system runs {running}.")
    };
    out.push_str(&html::say(&installed_line, "").0);
    out.push_str("<h2>Updates</h2>");
    out.push_str(
        &release::release_card(
            &state,
            installed.as_ref(),
            &CardOpts {
                check_url: "/updater/check",
                go_label_tpl: "Install %1",
                go_url: "/updater/apply-ask",
                reinstall_url: None,
                off: false,
                installed_here: "",
                cached: None,
                restart_url: Some("/updater/restart-ask"),
                target_id: "slot",
                card_id: "updater-release-card",
            },
        )
        .0,
    );
    if !installed_before {
        out.push_str(&html::panel(
            Some("This system has one root"),
            "plain",
            &Html("<p>There is no second root to fall back to. The previous kernel stays as a second boot entry.</p>".to_string()),
        ).0);
    }
    out.push_str("</div>");
    Ok((Html(out), "Updater".to_string(), format!("Read at {}", html::clock_hm(crate::session::unix_secs()))))
}

pub fn check(session: &Session) -> Html {
    let known = session.ask("release.known", json!({})).ok();
    let (cached, installed) = release::release_state(known.as_ref());
    let state = match session.ask("release.check", json!({})) {
        Ok(answer) => release::parse_check(&answer),
        Err(err) => release::ReleaseState {
            automatic: cached.automatic,
            ..release::ReleaseState::failed(format!(
                "`recupdate check --json` failed: {}",
                if err.text.is_empty() {
                    "it stopped without saying why.".to_string()
                } else {
                    html::refusal_text(&err)
                }
            ))
        },
    };
    release::release_card(
        &state,
        installed.as_ref(),
        &CardOpts {
            check_url: "/updater/check",
            go_label_tpl: "Install %1",
            go_url: "/updater/apply-ask",
            reinstall_url: None,
            off: false,
            installed_here: "",
            cached: Some(&cached),
            restart_url: Some("/updater/restart-ask"),
            target_id: "slot",
            card_id: "updater-release-card",
        },
    )
}

pub fn apply_ask(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let version = req.query_arg("version").unwrap_or("");
    let finishing = req.query_arg("finishing") == Some("1");
    let known = session.ask("release.known", json!({})).ok();
    let (state, _) = release::release_state(known.as_ref());
    let download = if state.version == version { state.download_bytes } else { 0 };
    let partly = !finishing && state.computer == Computer::PartlyInstalled;
    let first = if finishing {
        format!("The install of release {version} stopped part of the way. It carries on from where it stopped.")
    } else if partly {
        format!(
            "The system itself is release {version} already. {} The missing programs are downloaded while installing and need the network.",
            release::unfinished_words(&state.unfinished)
        )
    } else {
        let dl = if download > 0 {
            format!(" ({})", html::bytes(download))
        } else {
            String::new()
        };
        format!(
            "The system part of release {version}{dl} is downloaded and checked before any file changes; the programs that changed are downloaded while installing and need the network."
        )
    };
    let title = if finishing || partly {
        format!("Finish installing release {version}?")
    } else {
        format!("Install release {version}?")
    };
    let go_label = if finishing || partly {
        "Finish the update".to_string()
    } else {
        format!("Install {version}")
    };
    let go = html::form_button("/updater/apply", &go_label, true, false, &[], "#slot");
    let cancel = Html::raw("<a class=\"b\" href=\"/updater\">Cancel</a>");
    Ok(html::before_page(
        &title,
        &[
            first,
            "The release is installed into this system's one root. Programs that are running keep their old files until they are restarted, so you are asked to restart at the end.".to_string(),
            "This system has one root, so there is no second root to fall back to. The previous kernel stays as a second boot entry.".to_string(),
            words::admin_line(session).to_string(),
        ],
        "recupdate apply --json",
        &go_label,
        &go,
        &cancel,
    ))
}

pub fn restart_ask(session: &Session) -> Html {
    let go = html::form_button("/system/restart", "Restart now", true, false, &[], "#slot");
    let cancel = Html::raw("<a class=\"b\" href=\"/updater\">Cancel</a>");
    release::ask_restart_page(
        session,
        &release::RestartAskOpts {
            status: None,
            single_root: true,
            note: &[],
            title: "Restart now?",
            command: "reboot",
            go_label: "Restart now",
            go_html: &go,
            cancel_html: &cancel,
        },
    )
}
