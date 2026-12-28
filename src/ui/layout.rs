//! Full HTML shell, top bar, navigation rails, sign-in screen, admin modals,
//! status footer, and OOB chrome updates.

use crate::html::{self, esc, Html};
use crate::server::{App, Session};
use crate::ui::words;
use serde_json::{json, Value};

pub struct ChromeOpts<'a> {
    pub active_path: &'a str,
    pub title: &'a str,
    pub status_text: &'a str,
    pub show_again: bool,
    pub again_url: &'a str,
}

fn rail_groups(app: &App) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    let two_roots = app.facts.roots != 1;
    let mut server = vec![
        ("/overview", "Overview"),
        ("/services", "Services"),
        ("/logs", "Logs"),
        ("/disks", "Disks"),
        ("/network", "Network"),
    ];
    if app.facts.firewall {
        server.push(("/firewall", "Firewall"));
    }
    server.push(("/terminal", "Terminal"));
    vec![
        (
            "Recipe",
            vec![
                ("/browse", "Browse"),
                ("/installed", "Installed"),
                ("/sources", "Sources"),
                ("/storage", "Storage"),
            ],
        ),
        (
            if two_roots { "Recab" } else { "Updater" },
            if two_roots {
                vec![("/roots", "A and B")]
            } else {
                vec![("/updater", "System release")]
            },
        ),
        ("Server", server),
    ]
}

fn normalize_nav(app: &App, path: &str) -> String {
    if path == "/roots" && app.facts.roots == 1 {
        "/updater".to_string()
    } else if path.starts_with("/program/") {
        "/browse".to_string()
    } else {
        path.to_string()
    }
}

pub fn render_rail(app: &App, id: &str, label: &str, active_path: &str, badge: usize, oob: bool) -> Html {
    let active = normalize_nav(app, active_path);
    let oob_attr = if oob { " hx-swap-oob=\"outerHTML\"" } else { "" };
    let mut out = format!(
        "<nav id=\"{}\" class=\"rail\" aria-label=\"{}\"{oob_attr}>",
        esc(id),
        esc(label)
    );
    for (group_title, entries) in rail_groups(app) {
        out.push_str("<div class=\"g\">");
        out.push_str(group_title);
        out.push_str("</div>");
        for (href, title) in entries {
            let on = href == active;
            let cls = if on { " class=\"on\" aria-current=\"page\"" } else { "" };
            let badge_html = if href == "/installed" {
                render_badge(id, badge, false).0
            } else {
                String::new()
            };
            out.push_str(&format!(
                "<a href=\"{href}\" hx-get=\"{href}\" hx-target=\"#slot\" hx-push-url=\"true\"{cls}><span>{title}</span>{badge_html}</a>"
            ));
        }
    }
    out.push_str("</nav>");
    Html(out)
}

pub fn render_badge(rail_id: &str, count: usize, oob: bool) -> Html {
    let id = format!("{rail_id}-installed-badge");
    let oob_attr = if oob { " hx-swap-oob=\"outerHTML\"" } else { "" };
    if count > 0 {
        Html(format!(
            "<span id=\"{}\" class=\"badge\" aria-label=\"{count} can be updated\"{oob_attr}>{count}</span>",
            esc(&id)
        ))
    } else {
        Html(format!(
            "<span id=\"{}\" class=\"badge gone\"{oob_attr}></span>",
            esc(&id)
        ))
    }
}

pub fn render_running_btn(active_runs: &[Value], oob: bool) -> Html {
    let oob_attr = if oob { " hx-swap-oob=\"outerHTML\"" } else { "" };
    if active_runs.is_empty() {
        return Html(format!(
            "<a id=\"running-btn\" class=\"acc run gone\" href=\"/installed\"{oob_attr}></a>"
        ));
    }
    let ids: Vec<&str> = active_runs
        .iter()
        .filter_map(|r| r.get("id").and_then(Value::as_str))
        .collect();
    let href = format!("/run/{}", ids.join(","));
    let count = active_runs.len();
    let words = if count == 1 {
        "A change is running".to_string()
    } else {
        format!("{count} changes are running")
    };
    let titles: Vec<&str> = active_runs
        .iter()
        .map(|r| {
            r.get("title")
                .and_then(Value::as_str)
                .or_else(|| r.get("op").and_then(Value::as_str))
                .or_else(|| r.get("id").and_then(Value::as_str))
                .unwrap_or("")
        })
        .collect();
    let title_str = titles.join("; ");
    let aria = format!(
        "{words}: {title_str}. Go to {}.",
        if count == 1 { "it" } else { "them" }
    );
    Html(format!(
        "<a id=\"running-btn\" class=\"acc run\" href=\"{}\" hx-get=\"{}\" hx-target=\"#slot\" hx-push-url=\"true\" aria-label=\"{}\" title=\"{}\"{oob_attr}><span class=\"hp\">{}</span><span class=\"pp\">{count} running</span></a>",
        esc(&href),
        esc(&href),
        esc(&aria),
        esc(&title_str),
        esc(&words)
    ))
}

pub fn render_access_btn(session: &Session, oob: bool) -> Html {
    let admin = session.admin_on();
    let oob_attr = if oob { " hx-swap-oob=\"outerHTML\"" } else { "" };
    let cls = if admin { "acc on" } else { "acc" };
    let url = if admin { "/ui/admin-off" } else { "/ui/admin-ask" };
    let aria = if admin {
        "Administrator access is on. Press to turn it off."
    } else {
        "Limited access. Press to turn on administrator access."
    };
    let word = if admin { "Administrator" } else { "Limited" };
    Html(format!(
        "<button id=\"access-btn\" class=\"{cls}\" type=\"button\" hx-get=\"{url}\" hx-target=\"#veil\" hx-swap=\"innerHTML\" aria-label=\"{aria}\"{oob_attr}>{}<span>{word}<i> access</i></span></button>",
        html::lock_svg(admin)
    ))
}

pub fn render_limited_notice(session: &Session, oob: bool) -> Html {
    let admin = session.admin_on();
    let hidden = if admin { " hidden" } else { "" };
    let oob_attr = if oob { " hx-swap-oob=\"outerHTML\"" } else { "" };
    Html(format!(
        "<section id=\"limited-notice\" class=\"panel\"{hidden}{oob_attr}><div class=\"row\"><p style=\"flex:1 1 420px\">You have limited access. You can read everything and change your own software. Changes for everyone need administrator access.</p><button class=\"b p\" type=\"button\" hx-get=\"/ui/admin-ask\" hx-target=\"#veil\" hx-swap=\"innerHTML\">Turn on administrator access…</button></div></section>"
    ))
}

pub fn render_status_said(text: &str, oob: bool) -> Html {
    let oob_attr = if oob { " hx-swap-oob=\"outerHTML\"" } else { "" };
    Html(format!(
        "<span id=\"status-said\" class=\"said\" role=\"status\" aria-live=\"polite\"{oob_attr}>{}</span>",
        esc(text)
    ))
}

pub fn render_again_btn(show: bool, url: &str, oob: bool) -> Html {
    let hidden = if show { "" } else { " hidden" };
    let oob_attr = if oob { " hx-swap-oob=\"outerHTML\"" } else { "" };
    Html(format!(
        "<button id=\"again-btn\" type=\"button\" hx-get=\"{}\" hx-target=\"#slot\"{hidden}{oob_attr}>Read again</button>",
        esc(url)
    ))
}

pub fn render_title_oob(title: &str) -> Html {
    Html(format!("<title>{}</title>", esc(title)))
}

/// Active runs list helper (empty if helper fails).
pub fn active_runs(session: &Session) -> Vec<Value> {
    session
        .ask("runs.list", json!({}))
        .ok()
        .and_then(|v| v.as_array().cloned())
        .map(|arr| {
            arr.into_iter()
                .filter(|r| {
                    r.get("end").is_none_or(Value::is_null)
                        && r.get("running").and_then(Value::as_bool) != Some(false)
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn cached_or_fresh_badge(session: &Session) -> usize {
    let (has_val, val) = session
        .ui
        .lock()
        .map(|ui| (ui.badge_loaded, ui.badge_count))
        .unwrap_or((false, 0));
    if has_val {
        return val;
    }
    let count = words::count_updates(session);
    if let Ok(mut ui) = session.ui.lock() {
        ui.badge_loaded = true;
        ui.badge_count = count;
    }
    count
}

fn htmx_head_tags(title: &str) -> String {
    format!(
        "<meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"color-scheme\" content=\"dark\">\
         <meta name=\"htmx-config\" content='{{\
           \"includeIndicatorStyles\":false,\
           \"allowScriptTags\":false,\
           \"allowEval\":false,\
           \"selfRequestsOnly\":true,\
           \"responseHandling\":[\
             {{\"code\":\"204\",\"swap\":false}},\
             {{\"code\":\"[23]..\",\"swap\":true}},\
             {{\"code\":\"40[01349]\",\"swap\":true}},\
             {{\"code\":\"410\",\"swap\":true}},\
             {{\"code\":\"5..\",\"swap\":true}}\
           ]\
         }}'>\
         <title>{}</title>\
         <link rel=\"stylesheet\" href=\"/style.css\">\
         <link rel=\"stylesheet\" href=\"/server.css\">\
         <link rel=\"stylesheet\" href=\"/vendor/xterm.css\">\
         <script src=\"/vendor/htmx.min.js\" defer></script>\
         <script src=\"/vendor/sse.min.js\" defer></script>\
         <script src=\"/recweb.js\" defer></script>",
        esc(title)
    )
}

/// Full HTML page for a signed-in session.
pub fn page_document(app: &App, session: &Session, opts: &ChromeOpts<'_>, content: &Html) -> Html {
    let host = if app.facts.host.is_empty() {
        "this server"
    } else {
        app.facts.host.as_str()
    };
    let os_label = [app.facts.os_name.as_str(), app.facts.os_version.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let runs = active_runs(session);
    let badge = cached_or_fresh_badge(session);
    let release_href = if app.facts.roots != 1 { "/roots" } else { "/updater" };
    let look = app.facts.look;

    let out = format!(
        "<!doctype html>\
         <html lang=\"en\"><head>{}</head>\
         <body>\
         <div id=\"rw-root\" class=\"rw rel {look} dark\" data-look=\"{look}\">\
         <a class=\"skiplink\" href=\"#page\">Skip to the page</a>\
         <header class=\"top\">\
           <a class=\"id\" href=\"/overview\" hx-get=\"/overview\" hx-target=\"#slot\" hx-push-url=\"true\">\
             {}<span><b>{}</b><span class=\"who\">{}</span></span>\
           </a>\
           <span class=\"sp hp\"></span>\
           {}\
           {}\
           <span class=\"who\">{}</span>\
           <button class=\"acc out\" type=\"button\" hx-post=\"/sign-out\">Sign out</button>\
         </header>\
         <details class=\"mbtn\" id=\"mobile-menu\"><summary>Pages</summary>{}</details>\
         <div class=\"body\">\
           {}\
           <main class=\"page\" id=\"page\" tabindex=\"-1\">\
             {}\
             <div id=\"slot\" class=\"slot\">{}</div>\
           </main>\
         </div>\
         <footer class=\"status\">\
           {}\
           {}\
           <span class=\"sp\"></span>\
           <a href=\"{release_href}\" hx-get=\"{release_href}\" hx-target=\"#slot\" hx-push-url=\"true\">Check for updates</a>\
           <button id=\"look-btn\" type=\"button\" data-toggle-look>Light look</button>\
         </footer>\
         <div id=\"veil\" class=\"veil\"></div>\
         <div id=\"offline-banner\" class=\"gate\" hidden>\
           <div class=\"ask\" role=\"status\">\
             <h1>Waiting for the server</h1>\
             <p>recweb is not answering. It may be restarting. This page keeps trying.</p>\
             <p id=\"offline-long\" hidden>It has been away for more than 5 minutes. Look at the server itself: is it powered on and on the network? On its console, run: systemctl status recweb</p>\
           </div>\
         </div>\
         <div id=\"poll-hook\" hidden data-poll-visible hx-get=\"/ui/poll\" hx-trigger=\"every 5s\" hx-headers='{{\"X-Recweb-Auto\":\"1\"}}' hx-swap=\"none\"></div>\
         </div>\
         </body></html>",
        htmx_head_tags(opts.title),
        html::logo_svg(look),
        esc(host),
        esc(&os_label),
        render_running_btn(&runs, false).0,
        render_access_btn(session, false).0,
        esc(&session.user),
        render_rail(app, "rail-mobile", "Pages menu", opts.active_path, badge, false).0,
        render_rail(app, "rail-desktop", "Pages", opts.active_path, badge, false).0,
        render_limited_notice(session, false).0,
        content.0,
        render_status_said(opts.status_text, false).0,
        render_again_btn(opts.show_again, opts.again_url, false).0,
    );
    Html(out)
}

/// Partial HTML response for an HTMX navigation or refresh into `#slot`, with OOB chrome updates.
pub fn page_fragment(app: &App, session: &Session, opts: &ChromeOpts<'_>, content: &Html) -> Html {
    let badge = cached_or_fresh_badge(session);
    let runs = active_runs(session);
    let mut out = content.0.clone();
    out.push_str(&render_title_oob(opts.title).0);
    out.push_str(&render_rail(app, "rail-desktop", "Pages", opts.active_path, badge, true).0);
    out.push_str(&render_rail(app, "rail-mobile", "Pages menu", opts.active_path, badge, true).0);
    out.push_str(&render_status_said(opts.status_text, true).0);
    out.push_str(&render_again_btn(opts.show_again, opts.again_url, true).0);
    out.push_str(&render_running_btn(&runs, true).0);
    out.push_str(&render_access_btn(session, true).0);
    out.push_str(&render_limited_notice(session, true).0);
    Html(out)
}

/// Full sign-in page document.
pub fn sign_in_document(app: &App, error_text: Option<&str>) -> Html {
    let host = if app.facts.host.is_empty() {
        "this server"
    } else {
        app.facts.host.as_str()
    };
    let os_label = [app.facts.os_name.as_str(), app.facts.os_version.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let look = app.facts.look;
    let err_html = match error_text {
        Some(msg) if !msg.is_empty() => {
            format!("<p id=\"sign-in-error\" class=\"err\" role=\"alert\">{}</p>", esc(msg))
        }
        _ => "<p id=\"sign-in-error\" class=\"err gone\" role=\"alert\"></p>".to_string(),
    };
    Html(format!(
        "<!doctype html>\
         <html lang=\"en\"><head>{}</head>\
         <body>\
         <div id=\"rw-root\" class=\"rw rel {look} dark\" data-look=\"{look}\">\
         <header class=\"top\">\
           <span class=\"id\">{}<span><b>{}</b><span class=\"who\">{}</span></span></span>\
         </header>\
         <div class=\"gate\">\
           <form hx-post=\"/sign-in\" hx-target=\"#sign-in-error\" hx-swap=\"outerHTML\" hx-disabled-elt=\"find button[type=submit]\">\
             <h1>Sign in to {}</h1>\
             <label class=\"lab\">User name<input class=\"f\" type=\"text\" name=\"user\" autocomplete=\"username\" required autofocus></label>\
             <label class=\"lab\">Password<input class=\"f\" type=\"password\" name=\"password\" autocomplete=\"current-password\" required></label>\
             <button class=\"b p\" type=\"submit\">Sign in</button>\
             <p class=\"dim\">Use your account on this server. You start with limited access.</p>\
             {err_html}\
           </form>\
         </div>\
         </div>\
         </body></html>",
        htmx_head_tags("Sign in"),
        html::logo_svg(look),
        esc(host),
        esc(&os_label),
        esc(host),
    ))
}

/// Modal dialog asking for the administrator password, optionally carrying a
/// pending HTMX action to replay immediately after unlocking.
pub struct RetryAction<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub body: &'a str,
    pub target: &'a str,
}

pub fn admin_ask_modal(
    session: &Session,
    error: Option<&str>,
    retry: Option<&RetryAction<'_>>,
) -> Html {
    let err_html = match error {
        Some(msg) if !msg.is_empty() => format!("<p class=\"err\" role=\"alert\">{}</p>", esc(msg)),
        _ => String::new(),
    };
    let mut hidden = String::new();
    if let Some(r) = retry {
        hidden.push_str(&html::hidden_input("retry_method", r.method).0);
        hidden.push_str(&html::hidden_input("retry_path", r.path).0);
        hidden.push_str(&html::hidden_input("retry_query", r.query).0);
        hidden.push_str(&html::hidden_input("retry_body", r.body).0);
        hidden.push_str(&html::hidden_input("retry_target", r.target).0);
    }
    Html(format!(
        "<form class=\"ask\" role=\"dialog\" aria-modal=\"true\" aria-label=\"Turn on administrator access\" tabindex=\"-1\" hx-post=\"/admin\" hx-target=\"#veil\" hx-swap=\"innerHTML\">\
           <h2>Turn on administrator access</h2>\
           <p>Enter the password of {} once. Until you turn it off or sign out, changes to this server run as root without asking again.</p>\
           <label class=\"lab\">Password<input class=\"f\" type=\"password\" name=\"password\" autocomplete=\"current-password\" required autofocus></label>\
           <p class=\"dim\">Reading pages and changing your own software keep running as you.</p>\
           {hidden}{err_html}\
           <div class=\"row foot\">\
             <button class=\"b\" type=\"button\" data-close-veil hx-get=\"/ui/empty\" hx-target=\"#veil\" hx-swap=\"innerHTML\">Cancel</button>\
             <button class=\"b p\" type=\"submit\">Turn on</button>\
           </div>\
         </form>",
        esc(&session.user),
    ))
}

pub fn admin_off_modal() -> Html {
    Html(
        "<div class=\"ask\" role=\"dialog\" aria-modal=\"true\" aria-label=\"Administrator access is on\" tabindex=\"-1\">\
           <h2>Administrator access is on</h2>\
           <p>Changes to this server run as root. It turns off by itself when you sign out, when this session ends, and after 15 minutes without a click.</p>\
           <p>A run that has started finishes either way.</p>\
           <div class=\"row foot\">\
             <button class=\"b\" type=\"button\" data-close-veil hx-get=\"/ui/empty\" hx-target=\"#veil\" hx-swap=\"innerHTML\">Keep it on</button>\
             <button class=\"b p\" type=\"button\" hx-post=\"/admin/off\" hx-target=\"#veil\" hx-swap=\"innerHTML\" autofocus>Turn off</button>\
           </div>\
         </div>"
            .to_string(),
    )
}
