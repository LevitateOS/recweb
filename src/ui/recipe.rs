//! Server-rendered Recipe pages: Browse, Installed, Program, Sources, Storage.

use crate::html::{self, esc, url_encode, Html};
use crate::server::{http, Session};
use crate::ui::words::{self, Places, ReadPlaces};
use crate::wire::{Failure, FailureKind};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

fn read_status_recipes(list: &Value) -> String {
    let used: HashSet<&str> = list
        .get("recipes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r.get("source").and_then(Value::as_str))
        .collect();
    let sources: Vec<&Value> = list
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|s| s.get("name").and_then(Value::as_str).is_some_and(|n| used.contains(n)))
        .collect();
    let at = html::clock_hm(crate::session::unix_secs());
    match sources.len() {
        0 => format!("No source has recipes, read at {at}"),
        1 => format!("Recipes from {}, read at {at}", words::origin_name(sources[0])),
        n => format!("Recipes from {n} sources, read at {at}"),
    }
}

fn find_update<'a>(updates: &'a [Value], name: &str) -> Option<&'a Value> {
    updates
        .iter()
        .find(|u| u.get("name").and_then(Value::as_str) == Some(name))
}

fn is_proprietary(recipe: &Value) -> bool {
    recipe
        .pointer("/about/license")
        .and_then(Value::as_str)
        .is_some_and(|l| l.len() >= 11 && l[..11].eq_ignore_ascii_case("proprietary"))
}

// ------------------------------------------------------------------ /browse

pub fn browse(session: &Session, req: &http::Request) -> Result<(Html, String, String), Failure> {
    let list = session.ask("recipe.list", json!({}))?;
    let read = words::read_places(session)?;
    let status_text = read_status_recipes(&list);
    let q = req.query_arg("q").unwrap_or("").trim();
    let category = req.query_arg("category").unwrap_or("").trim();
    let source = req.query_arg("source").unwrap_or("").trim();
    let content = render_browse(&list, &read, q, category, source);
    let title = if !q.is_empty() {
        format!("Search: {q}")
    } else if !category.is_empty() {
        words::category_title(category).to_string()
    } else {
        "All software".to_string()
    };
    Ok((content, title, status_text))
}

fn browse_heading(active_origins: &[&Value], q: &str, category: &str, source: &str) -> (String, String) {
    let header_title = if !q.is_empty() {
        format!("Search: {q}")
    } else if !category.is_empty() {
        words::category_title(category).to_string()
    } else {
        "All software".to_string()
    };
    let mut sub = String::new();
    if !q.is_empty() && !category.is_empty() {
        sub.push_str(&format!("Only in {}. ", words::category_title(category)));
    }
    if let Some(o) = active_origins.iter().find(|o| o.get("name").and_then(Value::as_str) == Some(source)) {
        sub.push_str(&format!("Only what {} has. ", words::origin_name(o)));
    }
    sub.push_str("Each one is installed from a recipe you can read.");
    (header_title, sub)
}

pub fn browse_list(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let list = session.ask("recipe.list", json!({}))?;
    let read = words::read_places(session)?;
    let q = req.query_arg("q").unwrap_or("").trim();
    let category = req.query_arg("category").unwrap_or("").trim();
    let source = req.query_arg("source").unwrap_or("").trim();
    let origins: Vec<&Value> = list
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let (header_title, sub) = browse_heading(&origins, q, category, source);
    let mut out = render_browse_results(&list, &read, q, category, source).into_string();
    out.push_str(&format!(
        "<h1 id=\"browse-title\" hx-swap-oob=\"outerHTML\">{}</h1>\
         <p id=\"browse-sub\" class=\"dim\" hx-swap-oob=\"outerHTML\">{}</p>",
        esc(&header_title),
        esc(&sub)
    ));
    Ok(Html(out))
}

fn render_browse(list: &Value, read: &ReadPlaces, q: &str, category: &str, source: &str) -> Html {
    let recipes: Vec<&Value> = list
        .get("recipes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| r.pointer("/about/kind").and_then(Value::as_str) != Some("library"))
        .collect();
    let origins: Vec<&Value> = list
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let active_origins: Vec<&Value> = origins
        .iter()
        .copied()
        .filter(|o| {
            let name = o.get("name").and_then(Value::as_str).unwrap_or("");
            recipes
                .iter()
                .any(|r| r.get("source").and_then(Value::as_str) == Some(name))
        })
        .collect();
    let mut kinds: Vec<&str> = Vec::new();
    for r in &recipes {
        if let Some(id) = r.pointer("/about/category").and_then(Value::as_str) {
            if !id.is_empty() && !kinds.contains(&id) {
                kinds.push(id);
            }
        }
    }

    let mut source_opts = format!(
        "<option value=\"\"{}>From all sources</option>",
        if source.is_empty() { " selected" } else { "" }
    );
    for o in &active_origins {
        let name = o.get("name").and_then(Value::as_str).unwrap_or("");
        let sel = if name == source { " selected" } else { "" };
        source_opts.push_str(&format!(
            "<option value=\"{}\"{sel}>From {}</option>",
            esc(name),
            esc(words::origin_name(o))
        ));
    }
    let mut kind_opts = format!(
        "<option value=\"\"{}>All kinds</option>",
        if category.is_empty() { " selected" } else { "" }
    );
    for id in kinds {
        let sel = if id == category { " selected" } else { "" };
        kind_opts.push_str(&format!(
            "<option value=\"{}\"{sel}>{}</option>",
            esc(id),
            esc(words::category_title(id))
        ));
    }

    let results = render_browse_results(list, read, q, category, source);
    let (header_title, sub) = browse_heading(&active_origins, q, category, source);

    Html(format!(
        "<div class=\"stack\">\
           <div class=\"hd\"><div><h1 id=\"browse-title\">{}</h1><p id=\"browse-sub\" class=\"dim\">{}</p></div></div>\
           <form class=\"row\" hx-get=\"/browse/list\" hx-target=\"#browse-results\" hx-swap=\"outerHTML\" hx-trigger=\"input changed delay:200ms, change, submit\" hx-push-url=\"false\">\
             <input class=\"f\" type=\"search\" name=\"q\" value=\"{}\" aria-label=\"Search software\" placeholder=\"Search by name or by what it does\" style=\"flex: 1 1 300px\">\
             <select class=\"f grow\" name=\"source\" aria-label=\"Recipes from\">{source_opts}</select>\
             <select class=\"f grow\" name=\"category\" aria-label=\"Kind of software\">{kind_opts}</select>\
           </form>\
           {}\
         </div>",
        esc(&header_title),
        esc(&sub),
        esc(q),
        results.0
    ))
}

fn render_browse_results(list: &Value, read: &ReadPlaces, q: &str, category: &str, source: &str) -> Html {
    let all_recipes: Vec<Value> = list
        .get("recipes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let recipes: Vec<&Value> = all_recipes
        .iter()
        .filter(|r| r.pointer("/about/kind").and_then(Value::as_str) != Some("library"))
        .collect();
    let origins: Vec<&Value> = list
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let sources_used: HashSet<&str> = recipes
        .iter()
        .filter_map(|r| r.get("source").and_then(Value::as_str))
        .collect();

    let places = Places::from_everyone(read.everyone.as_ref());
    let me_held: HashSet<String> = words::me_packages(Some(&read.me))
        .into_iter()
        .filter_map(|p| p.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let here_held: HashSet<&str> = places
        .here
        .iter()
        .filter_map(|p| p.get("name").and_then(Value::as_str))
        .collect();
    let next_held: HashSet<&str> = places
        .next
        .iter()
        .filter_map(|p| p.get("name").and_then(Value::as_str))
        .collect();
    let marks = words::marks_of(read, &places);
    let system = words::system_only(&all_recipes);

    let needle = q.to_ascii_lowercase();
    let mut shown: Vec<&Value> = recipes
        .iter()
        .copied()
        .filter(|r| {
            if !category.is_empty()
                && r.pointer("/about/category").and_then(Value::as_str) != Some(category)
            {
                return false;
            }
            if !source.is_empty() && r.get("source").and_then(Value::as_str) != Some(source) {
                return false;
            }
            if needle.is_empty() {
                return true;
            }
            let name = r.get("name").and_then(Value::as_str).unwrap_or("");
            let title = words::title_of(r);
            let desc = r.get("description").and_then(Value::as_str).unwrap_or("");
            name.to_ascii_lowercase().contains(&needle)
                || title.to_ascii_lowercase().contains(&needle)
                || desc.to_ascii_lowercase().contains(&needle)
        })
        .collect();
    shown.sort_by(|a, b| {
        words::title_of(a)
            .to_ascii_lowercase()
            .cmp(&words::title_of(b).to_ascii_lowercase())
    });

    let mut out = String::from("<section id=\"browse-results\" class=\"panel rows\">");
    if shown.is_empty() {
        let msg = if !q.is_empty() {
            format!("No recipe in the added sources matches “{q}”. Your own agent can write one — see Sources.")
        } else {
            "No recipes in the added sources yet. Your own agent can write one — see Sources.".to_string()
        };
        out.push_str(&format!(
            "<div class=\"r\" style=\"justify-items:center;padding:22px\"><span class=\"dim\">{}</span></div>",
            esc(&msg)
        ));
        out.push_str("</section>");
        return Html(out);
    }

    for r in shown {
        let name = r.get("name").and_then(Value::as_str).unwrap_or("");
        let title = words::title_of(r);
        let desc = r.get("description").and_then(Value::as_str).unwrap_or("");
        let version = r.get("version").and_then(Value::as_str).unwrap_or("");
        let cat = r.pointer("/about/category").and_then(Value::as_str).unwrap_or("");
        let src = r.get("source").and_then(Value::as_str).unwrap_or("");
        let origin = origins.iter().find(|o| o.get("name").and_then(Value::as_str) == Some(src));
        let path = words::program_path(name);
        let named = words::qualified(list, name);

        let update = if let Some(u) = find_update(&marks.me, name) {
            Some((u, "me"))
        } else {
            marks
                .everyone
                .as_deref()
                .and_then(|arr| find_update(arr, name))
                .map(|u| (u, "everyone"))
        };
        let is_held = me_held.contains(name) || here_held.contains(name) || next_held.contains(name);
        let unavail = if words::runs_here(r) {
            String::new()
        } else {
            let line = words::unavailable_line(r);
            if line.is_empty() {
                "Not available on this system.".to_string()
            } else {
                line
            }
        };

        let mut words_col = format!(
            "<div><a href=\"{}\"><strong>{}</strong></a><p>{}</p>",
            esc(&path),
            esc(&html::cut(title, 80)),
            esc(&html::cut(desc, 300))
        );
        if is_proprietary(r) {
            words_col.push_str("<p class=\"warn\">Proprietary software</p>");
        }
        if !unavail.is_empty() && !is_held {
            words_col.push_str(&format!("<p class=\"dim\">{}</p>", esc(&html::cut(&unavail, 300))));
        }
        words_col.push_str("</div>");

        let mut where_col = format!("<div class=\"dim hp\">{}", esc(words::category_title(cat)));
        if sources_used.len() > 1 {
            if let Some(o) = origin {
                where_col.push_str(&format!("<br>from {}", esc(words::origin_name(o))));
            }
        }
        where_col.push_str("</div>");

        let end_col = if let Some((u, place)) = update {
            if words::update_asks_more(u) {
                format!(
                    "<a class=\"b\" href=\"{}\" title=\"May use more than before. Read what changes, then press Update.\">Update</a>",
                    esc(&path)
                )
            } else {
                html::form_button(
                    "/recipe/update",
                    "Update",
                    false,
                    false,
                    &[("place", place), ("name", &named)],
                    "#slot",
                )
                .0
            }
        } else if !is_held && !unavail.is_empty() {
            "<span class=\"dim\">Not available</span>".to_string()
        } else if !is_held {
            let place = if !me_held.contains(name) && !system.contains(name) {
                Some("me")
            } else if !here_held.contains(name) && !next_held.contains(name) {
                Some("everyone")
            } else {
                None
            };
            if let Some(p) = place {
                html::form_button(
                    "/recipe/install",
                    "Install",
                    false,
                    false,
                    &[("place", p), ("name", &named)],
                    "#slot",
                )
                .0
            } else {
                String::new()
            }
        } else if next_held.contains(name) && !me_held.contains(name) && !here_held.contains(name) {
            format!("<span class=\"dim\">{}</span>", esc(&places.next_short()))
        } else {
            "<span class=\"dim\">Installed</span>".to_string()
        };

        let tile = title
            .chars()
            .next()
            .map(|c| c.to_lowercase().to_string())
            .unwrap_or_default();
        out.push_str(&format!(
            "<div class=\"r br\"><span class=\"tile\" aria-hidden=\"true\">{}</span>{words_col}{where_col}<span class=\"dim hp\">{}</span><span class=\"end\">{end_col}</span></div>",
            esc(&tile),
            esc(version)
        ));
    }
    out.push_str("</section>");
    Html(out)
}

// ------------------------------------------------------------------ /installed

pub fn installed(session: &Session, req: &http::Request) -> Result<(Html, String, String), Failure> {
    let list = session.ask("recipe.list", json!({}))?;
    let read = words::read_places(session)?;
    let sys_name = words::system_name(session);
    let sel_group = req.query_arg("sel_group").unwrap_or("");
    let sel_name = req.query_arg("sel_name").unwrap_or("");
    let upstream = session
        .ui
        .lock()
        .map(|ui| (ui.upstream_checked, ui.upstream_installed.clone()))
        .unwrap_or_default();
    let status_text = read_status_recipes(&list);
    let (content, badge) = render_installed(&list, &read, &sys_name, sel_group, sel_name, upstream.0, &upstream.1);
    if let Ok(mut ui) = session.ui.lock() {
        ui.badge_loaded = true;
        ui.badge_count = badge;
    }
    Ok((content, "Installed".to_string(), status_text))
}

pub fn installed_upstream(session: &Session) -> Result<(Html, String, String), Failure> {
    let list = session.ask("recipe.list", json!({}))?;
    let read = words::read_places(session)?;
    let places = Places::from_everyone(read.everyone.as_ref());
    let mut names: Vec<String> = Vec::new();
    for item in words::me_packages(Some(&read.me)) {
        if let Some(n) = item.get("name").and_then(Value::as_str) {
            names.push(words::qualified(&list, n));
        }
    }
    for item in places.here.iter().chain(places.next.iter()) {
        if item.get("base").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(n) = item.get("name").and_then(Value::as_str) {
            let q = words::qualified(&list, n);
            if !names.contains(&q) {
                names.push(q);
            }
        }
    }
    let answer = session.ask("recipe.upstream", json!({ "names": names }))?;
    let map: HashMap<String, Value> = answer
        .get("upstream")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let n = item.get("name").and_then(Value::as_str)?.to_string();
            Some((n, item.clone()))
        })
        .collect();
    if let Ok(mut ui) = session.ui.lock() {
        ui.upstream_checked = true;
        ui.upstream_installed = map.clone();
    }
    let sys_name = words::system_name(session);
    let (content, badge) = render_installed(&list, &read, &sys_name, "", "", true, &map);
    if let Ok(mut ui) = session.ui.lock() {
        ui.badge_loaded = true;
        ui.badge_count = badge;
    }
    Ok((content, "Installed".to_string(), read_status_recipes(&list)))
}

fn render_installed(
    list: &Value,
    read: &ReadPlaces,
    sys_name: &str,
    sel_group: &str,
    sel_name: &str,
    upstream_checked: bool,
    upstream_map: &HashMap<String, Value>,
) -> (Html, usize) {
    let mut recipes: HashMap<&str, &Value> = HashMap::new();
    for r in list.get("recipes").and_then(Value::as_array).into_iter().flatten() {
        if let Some(n) = r.get("name").and_then(Value::as_str) {
            recipes.entry(n).or_insert(r);
        }
    }
    let places = Places::from_everyone(read.everyone.as_ref());
    let mine = words::me_packages(Some(&read.me));
    let marks = words::marks_of(read, &places);
    let me_updates = &marks.me;
    let sys_updates = marks.everyone.as_deref().unwrap_or(&[]);

    let name_of = |n: &str| {
        recipes
            .get(n)
            .map(|r| html::cut(words::title_of(r), 80))
            .unwrap_or_else(|| n.to_string())
    };
    let needed_by = |name: &str| -> Vec<String> {
        let mut out: Vec<String> = places
            .target()
            .iter()
            .filter(|item| {
                item.get("name").and_then(Value::as_str) != Some(name)
                    && item.get("base").and_then(Value::as_bool) != Some(true)
                    && item
                        .get("dependencies")
                        .and_then(Value::as_array)
                        .is_some_and(|deps| deps.iter().any(|d| d.as_str() == Some(name)))
            })
            .filter_map(|item| item.get("name").and_then(Value::as_str).map(name_of))
            .collect();
        out.sort();
        out
    };

    let mut for_everyone: Vec<&Value> = Vec::new();
    let mut for_me: Vec<&Value> = Vec::new();
    let mut left_out: Vec<&Value> = Vec::new();
    let mut cannot_run: Vec<&Value> = Vec::new();
    for u in me_updates {
        let n = u.get("name").and_then(Value::as_str).unwrap_or("");
        if recipes.get(n).is_some_and(|r| !words::runs_here(r)) {
            cannot_run.push(u);
        } else if u.get("changes").is_some_and(Value::is_array) && words::update_asks_more(u) {
            left_out.push(u);
        } else {
            for_me.push(u);
        }
    }
    for u in sys_updates {
        let n = u.get("name").and_then(Value::as_str).unwrap_or("");
        if recipes.get(n).is_some_and(|r| !words::runs_here(r)) {
            cannot_run.push(u);
        } else if u.get("changes").is_some_and(Value::is_array) && words::update_asks_more(u) {
            left_out.push(u);
        } else {
            for_everyone.push(u);
        }
    }

    let me_count = mine
        .iter()
        .filter(|i| i.get("base").and_then(Value::as_bool) != Some(true))
        .count();
    let here_count = places
        .here
        .iter()
        .filter(|i| i.get("base").and_then(Value::as_bool) != Some(true))
        .count();
    let here_names: HashSet<&str> = places
        .here
        .iter()
        .filter_map(|i| i.get("name").and_then(Value::as_str))
        .collect();
    let next_count = places
        .next
        .iter()
        .filter(|i| i.get("base").and_then(Value::as_bool) != Some(true))
        .count();
    let next_only = places
        .next
        .iter()
        .filter(|i| {
            i.get("base").and_then(Value::as_bool) != Some(true)
                && i.get("name").and_then(Value::as_str).is_some_and(|n| !here_names.contains(n))
        })
        .count();
    let me_size: u64 = mine
        .iter()
        .filter_map(|i| i.get("size_bytes").and_then(Value::as_u64))
        .sum();
    let update_count = me_updates.len() + sys_updates.len();

    let mut summary = if me_count == 0 && here_count == 0 && next_count == 0 {
        "Nothing is installed from recipes yet.".to_string()
    } else {
        let mut s = format!(
            "{}: {me_count} for me, {here_count} for everyone.",
            html::counted(me_count + here_count, "program", "programs")
        );
        s.push_str(&places.more(next_only));
        s
    };
    let _ = &mut summary;

    let mut heading = format!("<div><h1>Installed</h1><p class=\"dim\">{}</p>", esc(&summary));
    if !read.everyone_problem.is_empty() {
        heading.push_str(&format!(
            "<p class=\"dim\">This computer's own software could not be read: {}</p>",
            esc(&read.everyone_problem)
        ));
    }
    if update_count > 0 {
        heading.push_str(&format!(
            "<p class=\"dim\">{} can be updated now: the recipes name a newer version.</p>",
            esc(&html::counted(update_count, "program", "programs"))
        ));
    }
    if upstream_checked {
        let newer = upstream_map
            .values()
            .filter(|v| v.get("newer").and_then(Value::as_bool) == Some(true))
            .count();
        let line = if newer > 0 {
            format!(
                "Upstream has a newer version than the recipe installs for {}. Nothing to press for those: the recipe has to be updated first.",
                html::counted(newer, "program", "programs")
            )
        } else {
            "Upstream has nothing newer than the recipes install.".to_string()
        };
        heading.push_str(&format!("<p class=\"dim\">{}</p>", esc(&line)));
    }
    heading.push_str("</div>");

    let mut actions = String::from("<div class=\"row\">");
    let check_dis = if mine.is_empty() && places.here.is_empty() && places.next.is_empty() {
        " disabled"
    } else {
        ""
    };
    actions.push_str(&format!(
        "<button class=\"b\" type=\"button\" hx-post=\"/installed/upstream\" hx-target=\"#slot\"{check_dis}>Check for updates</button>"
    ));
    if !for_everyone.is_empty() || !for_me.is_empty() {
        let mut fields = Vec::new();
        for u in &for_everyone {
            if let Some(n) = u.get("name").and_then(Value::as_str) {
                fields.push(("everyone", words::qualified(list, n)));
            }
        }
        for u in &for_me {
            if let Some(n) = u.get("name").and_then(Value::as_str) {
                fields.push(("me", words::qualified(list, n)));
            }
        }
        let mut form = String::from("<form class=\"inline-form\" hx-post=\"/recipe/update-all\" hx-target=\"#slot\">");
        for (k, v) in fields {
            form.push_str(&html::hidden_input(k, &v).0);
        }
        form.push_str("<button class=\"b p\" type=\"submit\">Update all</button></form>");
        actions.push_str(&form);
    }
    actions.push_str("</div>");

    let mut out = format!("<div class=\"stack\"><div class=\"hd\">{heading}{actions}</div>");

    // Side notes about Update all exclusions / unknown changes / admin problem
    let mut side = String::new();
    if !left_out.is_empty() {
        let takes: Vec<String> = for_everyone
            .iter()
            .chain(for_me.iter())
            .filter_map(|u| u.get("name").and_then(Value::as_str).map(name_of))
            .collect();
        let waiting: Vec<String> = left_out
            .iter()
            .filter_map(|u| u.get("name").and_then(Value::as_str).map(name_of))
            .collect();
        side.push_str("<p class=\"dim\">");
        if !takes.is_empty() {
            side.push_str(&esc(&format!("Update all takes {}. ", html::list_words(&takes))));
        }
        side.push_str(&esc(&format!(
            "{} {} for more. ",
            html::list_words(&waiting),
            if left_out.len() > 1 {
                "wait: their newer recipes ask"
            } else {
                "waits: its newer recipe asks"
            }
        )));
        for (i, u) in left_out.iter().enumerate() {
            if i > 0 {
                side.push_str(" · ");
            }
            let n = u.get("name").and_then(Value::as_str).unwrap_or("");
            let p = words::program_path(n);
            let lbl = if left_out.len() > 1 {
                format!("See what {} asks", name_of(n))
            } else {
                "See what it asks".to_string()
            };
            side.push_str(&format!(
                "<a class=\"l\" href=\"{}\">{}</a>",
                esc(&p),
                esc(&lbl)
            ));
        }
        side.push_str("</p>");
    }
    if !cannot_run.is_empty() {
        let names: Vec<String> = cannot_run
            .iter()
            .filter_map(|u| u.get("name").and_then(Value::as_str).map(name_of))
            .collect();
        side.push_str(&format!(
            "<p class=\"dim\">Left out of Update all: {}. This system cannot run the newer recipe; each program's page says why.</p>",
            esc(&html::list_words(&names))
        ));
    }
    if !read.updates_everyone_problem.is_empty() {
        let why = if read.updates_everyone_problem.contains("Permission denied") {
            "What can be updated for everyone can be read only with administrator access. Turn it on in the top bar to see it.".to_string()
        } else {
            format!("What can be updated for everyone could not be read: {}.", read.updates_everyone_problem)
        };
        side.push_str(&format!(
            "<p class=\"dim\">{} No mark for the system's software is shown, and Update all leaves it out.</p>",
            esc(&why)
        ));
    }
    if !side.is_empty() {
        out.push_str(&format!("<div class=\"stack\">{side}</div>"));
    }

    if let Some(sc) = words::change_under_way(read) {
        out.push_str(&sc.0);
    }

    // Group tables
    let mut groups: Vec<(&str, &str, String, &[Value])> = Vec::new();
    if !mine.is_empty() {
        let sz = if me_size > 0 {
            format!(", {}", html::bytes(me_size))
        } else {
            String::new()
        };
        groups.push((
            "me",
            "me",
            format!("For me · works at once, for you only · {}{sz}", html::counted(me_count, "program", "programs")),
            &mine,
        ));
    }
    if !places.here.is_empty() {
        groups.push((
            "here",
            "here",
            format!("{} · {}", places.title("here"), html::counted(here_count, "program", "programs")),
            &places.here,
        ));
    }
    if !places.next.is_empty() {
        groups.push((
            "next",
            "next",
            format!("{} · {}", places.title("next"), html::counted(next_count, "program", "programs")),
            &places.next,
        ));
    }

    let mut chosen_item: Option<(&str, &Value)> = None;
    for (gkey, place, gtitle, items) in &groups {
        let is_sys = *place != "me";
        out.push_str(&format!("<h2>{}</h2>", esc(gtitle)));
        out.push_str("<div class=\"tw\"><table class=\"t\"><thead><tr>");
        out.push_str("<th style=\"width:28%\">Name</th>");
        out.push_str("<th class=\"hp\" style=\"width:12%\">Version</th>");
        out.push_str("<th style=\"width:21%\">Update</th>");
        out.push_str("<th class=\"hp\" style=\"width:20%\">Newer upstream</th>");
        out.push_str("<th class=\"hp\" style=\"width:12%\">Installed</th>");
        if !is_sys {
            out.push_str("<th class=\"hp\" style=\"width:7%\">Size</th>");
        }
        out.push_str("</tr></thead><tbody>");
        for item in *items {
            let iname = item.get("name").and_then(Value::as_str).unwrap_or("");
            let ver = item.get("version").and_then(Value::as_str).unwrap_or("");
            let is_base = item.get("base").and_then(Value::as_bool) == Some(true);
            let is_sel = sel_group == *gkey && sel_name == iname;
            if is_sel {
                chosen_item = Some((*place, item));
            }
            let display_name = if is_base {
                let s = if sys_name.is_empty() { "This system" } else { sys_name };
                format!("{s} {ver}, the base system")
            } else {
                let mut n = name_of(iname);
                if is_sys && recipes.get(iname).and_then(|r| r.pointer("/about/kind")).and_then(Value::as_str) == Some("library") {
                    let nb = needed_by(iname);
                    if !nb.is_empty() {
                        n = format!("{n} · comes with {}", nb.join(", "));
                    }
                }
                n
            };
            let upd_cell = if is_base {
                String::new()
            } else {
                let mark = if *place == "me" {
                    find_update(me_updates, iname)
                } else if *place == "here" {
                    find_update(sys_updates, iname)
                } else {
                    None
                };
                match mark {
                    Some(u) if u.get("reason").and_then(Value::as_str) == Some("recipe") => {
                        "Update, another recipe".to_string()
                    }
                    Some(u) => format!("Update to {}", u.get("to").and_then(Value::as_str).unwrap_or("")),
                    None => String::new(),
                }
            };
            let up_cell = if is_base {
                String::new()
            } else {
                upstream_map
                    .get(iname)
                    .filter(|v| v.get("newer").and_then(Value::as_bool) == Some(true))
                    .map(|v| format!("upstream has {}", v.get("latest").and_then(Value::as_str).unwrap_or("")))
                    .unwrap_or_default()
            };
            let day_cell = if is_base && !is_sys {
                String::new()
            } else {
                html::day(words::installed_on(item, read), true)
            };
            let row_cls = if is_sel { " class=\"sel\"" } else { "" };
            let url = format!("/installed?sel_group={}&sel_name={}", url_encode(gkey), url_encode(iname));
            out.push_str(&format!("<tr{row_cls}>"));
            out.push_str(&format!(
                "<td><button type=\"button\" hx-get=\"{}\" hx-target=\"#slot\">{}</button></td>",
                esc(&url),
                esc(&display_name)
            ));
            out.push_str(&format!("<td class=\"hp\">{}</td>", esc(if is_base { "" } else { ver })));
            out.push_str(&format!("<td>{}</td>", esc(&upd_cell)));
            out.push_str(&format!("<td class=\"hp\">{}</td>", esc(&up_cell)));
            out.push_str(&format!("<td class=\"hp\">{}</td>", esc(&day_cell)));
            if !is_sys {
                let sz = item
                    .get("size_bytes")
                    .and_then(Value::as_u64)
                    .filter(|&n| n > 0)
                    .map(html::bytes)
                    .unwrap_or_default();
                out.push_str(&format!("<td class=\"hp\">{}</td>", esc(&sz)));
            }
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></div>");
    }

    if groups.is_empty() {
        out.push_str(&html::panel(
            Some("Nothing installed from recipes yet"),
            "plain",
            &Html("<p class=\"dim\">Everything installed here comes from a recipe. Browse shows the recipes in the added sources. A missing program can get a recipe written — your own agent can write one in Sources.</p><div class=\"row\"><a class=\"b\" href=\"/browse\">Browse the recipes</a></div>".to_string()),
        ).0);
    }

    if let Some((place, item)) = chosen_item {
        let iname = item.get("name").and_then(Value::as_str).unwrap_or("");
        let ver = item.get("version").and_then(Value::as_str).unwrap_or("");
        let is_base = item.get("base").and_then(Value::as_bool) == Some(true);
        let place_arg = if place == "me" { "me" } else { "everyone" };
        let recipe = recipes.get(iname).copied();
        let display = name_of(iname);
        let blocked = if place == "me" || is_base {
            Vec::new()
        } else {
            needed_by(iname)
        };
        let mark = if is_base {
            None
        } else if place == "me" {
            find_update(me_updates, iname)
        } else if place == "here" {
            find_update(sys_updates, iname)
        } else {
            None
        };
        let mut about = if is_base {
            places.base_about().to_string()
        } else {
            let mut s = recipe
                .and_then(|r| r.get("description").and_then(Value::as_str))
                .map(|d| html::cut(d, 300))
                .unwrap_or_else(|| {
                    if words::part_of_system(item) {
                        String::new()
                    } else {
                        "Its recipe is gone: no recipe for it is in the collection or the added sources any more — add the folder or source it came from to update it.".to_string()
                    }
                });
            if !s.is_empty() && !s.ends_with(['.', '!', '?', '…']) {
                s.push('.');
            }
            if words::part_of_system(item) {
                s = format!("{s} {}", words::PART_OF_SYSTEM).trim_start().to_string();
            }
            if place == "me" {
                s.push_str(" It is in your own store: only you have it.");
            } else {
                s.push_str(&places.about(place));
            }
            if !blocked.is_empty() {
                s.push_str(&format!(
                    " Needed by: {}. It cannot be removed while {} installed: remove {} first.",
                    blocked.join(", "),
                    if blocked.len() == 1 { "it is" } else { "they are" },
                    if blocked.len() == 1 { "it" } else { "them" }
                ));
            }
            s
        };
        let _ = &mut about;

        let mut body = String::from("<div class=\"row\" style=\"flex-wrap:wrap\"><div style=\"flex:1 1 420px\">");
        body.push_str(&format!(
            "<h2>{}</h2><p class=\"dim\">{}</p></div><div class=\"row\">",
            esc(format!("{display} {}", if is_base { "" } else { ver }).trim()),
            esc(&about)
        ));
        if !is_base {
            let p = words::program_path(iname);
            body.push_str(&format!(
                "<a class=\"b\" href=\"{}\">Its page</a>",
                esc(&p)
            ));
        } else {
            let bp = places.base_page();
            body.push_str(&format!(
                "<a class=\"b p\" href=\"{bp}\">Check for updates</a>"
            ));
        }
        if !is_base && !words::part_of_system(item) && blocked.is_empty() {
            let ask_url = format!(
                "/recipe/remove-ask?name={}&place={}&version={}&from=installed",
                url_encode(iname),
                url_encode(place),
                url_encode(ver)
            );
            body.push_str(&format!(
                "<button class=\"b\" type=\"button\" hx-get=\"{}\" hx-target=\"#slot\">Remove…</button>",
                esc(&ask_url)
            ));
        }
        if let Some(u) = mark {
            if words::update_asks_more(u) {
                let p = words::program_path(iname);
                body.push_str(&format!(
                    "<a class=\"b p\" href=\"{}\">Update</a>",
                    esc(&p)
                ));
            } else {
                let named = words::qualified(list, iname);
                body.push_str(
                    &html::form_button(
                        "/recipe/update",
                        "Update",
                        true,
                        false,
                        &[("place", place_arg), ("name", &named)],
                        "#slot",
                    )
                    .0,
                );
            }
        }
        body.push_str("</div></div>");
        if let Some(u) = mark {
            let what = if u.get("reason").and_then(Value::as_str) == Some("recipe") {
                format!("the recipe has changed for the installed version {ver}")
            } else {
                format!("the recipe installs {}", u.get("to").and_then(Value::as_str).unwrap_or(""))
            };
            body.push_str(&format!(
                "<p><strong>Update: {what}.{}</strong></p>",
                esc(&places.change(place))
            ));
        }
        out.push_str(&format!("<section class=\"panel sticky\">{body}</section>"));
    }

    out.push_str("</div>");
    (Html(out), update_count)
}

// ------------------------------------------------------------------ /program/<name>

pub fn program(session: &Session, name: &str, req: &http::Request) -> Result<(Html, String, String), Failure> {
    if name.is_empty() {
        return Err(Failure::new(FailureKind::BadRequest, "No program was named."));
    }
    let list = session.ask("recipe.list", json!({}))?;
    let read = words::read_places(session)?;
    let person_state = session.ask("recipe.state", json!({ "name": name })).ok();
    let chosen_place = req.query_arg("place").unwrap_or("");
    let show_code = req.query_arg("source").is_some();
    let upstream = session
        .ui
        .lock()
        .ok()
        .and_then(|ui| ui.recipe_upstream.get(name).cloned());
    let recipe = list
        .get("recipes")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|r| r.get("name").and_then(Value::as_str) == Some(name)));

    let content = render_program(
        session,
        name,
        recipe,
        &list,
        &read,
        person_state.as_ref(),
        chosen_place,
        upstream.as_ref(),
        show_code,
    );
    let title = recipe.map(words::title_of).unwrap_or(name).to_string();
    Ok((content, title, read_status_recipes(&list)))
}

pub fn program_source(session: &Session, name: &str) -> Result<Html, Failure> {
    let list = session.ask("recipe.list", json!({}))?;
    let named = words::qualified(&list, name);
    let origin = list
        .get("recipes")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|r| r.get("name").and_then(Value::as_str) == Some(name)))
        .and_then(|r| r.get("source").and_then(Value::as_str))
        .and_then(|src| {
            list.get("sources")
                .and_then(Value::as_array)
                .and_then(|arr| arr.iter().find(|s| s.get("name").and_then(Value::as_str) == Some(src)))
        });
    let from_line = origin
        .map(|o| format!("From {}. ", words::origin_name(o)))
        .unwrap_or_default();
    match session.ask("recipe.read", json!({ "name": named })) {
        Ok(value) => {
            let text = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
            let body = format!(
                "<p class=\"dim\">{from_line}This is the file Recipe runs for it. You can read it here; it cannot be changed from this window.</p>\
                 <pre class=\"code\" tabindex=\"0\" aria-label=\"The recipe\">{}</pre>\
                 <div class=\"row\"><button class=\"b\" type=\"button\" hx-get=\"/ui/empty\" hx-target=\"#program-code\" hx-swap=\"innerHTML\">Close</button></div>",
                esc(&html::cut(&text, 12000))
            );
            Ok(html::panel(Some("The recipe"), "plain", &Html(body)))
        }
        Err(err) => {
            let body = format!(
                "<p>{}</p><div class=\"row\"><button class=\"b\" type=\"button\" hx-get=\"/ui/empty\" hx-target=\"#program-code\" hx-swap=\"innerHTML\">Close</button></div>",
                esc(&html::refusal_text(&err))
            );
            Ok(html::panel(Some("The recipe"), "wrong", &Html(body)))
        }
    }
}

pub fn program_upstream(session: &Session, name: &str, req: &http::Request) -> Result<(Html, String, String), Failure> {
    let list = session.ask("recipe.list", json!({}))?;
    let named = words::qualified(&list, name);
    let answer = session.ask("recipe.upstream", json!({ "names": [named] }))?;
    if let Some(entry) = answer
        .get("upstream")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|u| u.get("name").and_then(Value::as_str) == Some(name)))
    {
        if let Ok(mut ui) = session.ui.lock() {
            ui.recipe_upstream.insert(name.to_string(), entry.clone());
        }
    }
    program(session, name, req)
}

#[allow(clippy::too_many_arguments)]
fn render_program(
    _session: &Session,
    name: &str,
    recipe: Option<&Value>,
    list: &Value,
    read: &ReadPlaces,
    person_state: Option<&Value>,
    chosen_place_arg: &str,
    upstream: Option<&Value>,
    _show_code: bool,
) -> Html {
    let places = Places::from_everyone(read.everyone.as_ref());
    let me_pkgs = words::me_packages(Some(&read.me));
    let me_item = me_pkgs.iter().find(|p| p.get("name").and_then(Value::as_str) == Some(name));
    let here_item = places.here.iter().find(|p| p.get("name").and_then(Value::as_str) == Some(name));
    let next_item = places.next.iter().find(|p| p.get("name").and_then(Value::as_str) == Some(name));

    let mut held: Vec<(&str, &Value)> = Vec::new();
    if let Some(i) = me_item { held.push(("me", i)); }
    if let Some(i) = here_item { held.push(("here", i)); }
    if let Some(i) = next_item { held.push(("next", i)); }

    let Some(recipe) = recipe else {
        // Installed software outlives its recipe: receipt view.
        if held.is_empty() {
            return Html(format!(
                "<div class=\"stack\"><a class=\"back\" href=\"/browse\">‹ All software</a>{}</div>",
                html::panel(
                    Some(&format!("There is no program called {name}")),
                    "wrong",
                    &Html("<p>No recipe in the added sources has this name, and nothing installed has it. Browse lists the recipes in those sources — a missing program can get a recipe written for it in Sources.</p><div class=\"row\"><a class=\"b\" href=\"/browse\">Browse the recipes</a></div>".to_string()),
                ).0
            ));
        }
        let ver = held[0].1.get("version").and_then(Value::as_str).unwrap_or("");
        let own = words::part_of_system(held[0].1);
        let mut out = format!(
            "<div class=\"stack\"><a class=\"back\" href=\"/installed\">‹ Installed</a>\
             <div class=\"hd\" style=\"align-items:flex-start;gap:16px\">\
               <span class=\"tile big\" aria-hidden=\"true\">{}</span>\
               <div style=\"flex:1 1 360px\"><h1>{}</h1><p>{} This page says what its receipt says.</p><p class=\"dim\">Version {}</p></div>\
             </div>",
            esc(&name.chars().next().map(|c| c.to_lowercase().to_string()).unwrap_or_default()),
            esc(name),
            if own { words::PART_OF_SYSTEM } else { "Its recipe is gone: no recipe for it is in the collection or in the added sources any more — add the folder or source it came from to update it." },
            esc(ver)
        );
        let origins = list.get("sources").and_then(Value::as_array);
        for (place, item) in &held {
            if item.get("base").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let mut rows = vec![
                ("Name", Html::text(item.get("name").and_then(Value::as_str).unwrap_or(""))),
                ("Version", Html::text(item.get("version").and_then(Value::as_str).unwrap_or(""))),
            ];
            if let Some(d) = item.get("installed_on").and_then(Value::as_u64).filter(|&d| d > 0) {
                rows.push(("Installed on", Html::text(&html::day(d, false))));
            }
            if let Some(sz) = item.get("size_bytes").and_then(Value::as_u64).filter(|&s| s > 0) {
                rows.push(("Size", Html::text(&html::bytes(sz))));
            }
            let from_text = match item.get("source").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                Some(src) => {
                    let oname = origins
                        .and_then(|arr| arr.iter().find(|o| o.get("name").and_then(Value::as_str) == Some(src)))
                        .map(words::origin_name)
                        .unwrap_or(src);
                    let commit = item.get("commit").and_then(Value::as_str).unwrap_or("");
                    if commit.is_empty() {
                        format!("The source {oname}")
                    } else {
                        format!("The source {oname}, at commit {commit}")
                    }
                }
                None => "The receipt names no source: Recipe records one only for a recipe fetched from a remote source.".to_string(),
            };
            rows.push(("It came from", Html::text(&from_text)));
            if let Some(rf) = item.get("recipe").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                rows.push(("Its recipe file", Html::text(rf)));
            }
            let title = if held.len() > 1 {
                format!("What its receipt says ({})", places.label(place).to_lowercase())
            } else {
                "What its receipt says".to_string()
            };
            out.push_str(&html::panel(Some(&title), "plain", &html::facts(&rows)).0);
        }
        let mut rem_btns = String::from("<div class=\"row\">");
        for (place, item) in &held {
            if item.get("base").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let v = item.get("version").and_then(Value::as_str).unwrap_or("");
            let ask_url = format!(
                "/recipe/remove-ask?name={}&place={}&version={}",
                url_encode(name),
                url_encode(place),
                url_encode(v)
            );
            rem_btns.push_str(&format!(
                "<button class=\"b\" type=\"button\" hx-get=\"{}\" hx-target=\"#slot\">Remove…</button>",
                esc(&ask_url)
            ));
        }
        rem_btns.push_str("</div>");
        if !own {
            out.push_str(&html::panel(Some("Remove"), "plain", &Html(format!("<p class=\"dim\">The program is removed; its recipe is not needed for that.</p>{rem_btns}"))).0);
        }
        out.push_str("</div>");
        return Html(out);
    };

    let all_recipes = list.get("recipes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let origins = list.get("sources").and_then(Value::as_array);
    let src = recipe.get("source").and_then(Value::as_str).unwrap_or("");
    let origin = origins.and_then(|arr| arr.iter().find(|o| o.get("name").and_then(Value::as_str) == Some(src)));
    let marks = words::marks_of(read, &places);
    let me_upd = find_update(&marks.me, name);
    let sys_upd = marks.everyone.as_deref().and_then(|arr| find_update(arr, name));
    let upd_of = |place: &str| {
        if place == "me" { me_upd } else if place == "here" && here_item.is_some() { sys_upd } else { None }
    };
    let named = words::qualified(list, name);
    let only_system = words::system_only(all_recipes).contains(name);
    let mut free: Vec<&str> = Vec::new();
    if me_item.is_none() && !only_system { free.push("me"); }
    if here_item.is_none() && next_item.is_none() { free.push("everyone"); }
    let chosen_place = if !chosen_place_arg.is_empty() && free.contains(&chosen_place_arg) {
        chosen_place_arg
    } else {
        free.first().copied().unwrap_or("")
    };
    let needed_by: Vec<String> = {
        let mut v: Vec<String> = places
            .target()
            .iter()
            .filter(|i| {
                i.get("name").and_then(Value::as_str) != Some(name)
                    && i.get("base").and_then(Value::as_bool) != Some(true)
                    && i.get("dependencies")
                        .and_then(Value::as_array)
                        .is_some_and(|deps| deps.iter().any(|d| d.as_str() == Some(name)))
            })
            .filter_map(|i| {
                let n = i.get("name").and_then(Value::as_str)?;
                let found = all_recipes.iter().find(|r| r.get("name").and_then(Value::as_str) == Some(n));
                Some(found.map(words::title_of).unwrap_or(n).to_string())
            })
            .collect();
        v.sort();
        v
    };

    let available = words::runs_here(recipe);
    let title = words::title_of(recipe);
    let desc = recipe.get("description").and_then(Value::as_str).unwrap_or("");
    let ver = recipe.get("version").and_then(Value::as_str).unwrap_or("");
    let cat = recipe.pointer("/about/category").and_then(Value::as_str).unwrap_or("");
    let mut meta_parts = vec![format!("Version {ver} in the recipe")];
    if !cat.is_empty() {
        meta_parts.push(words::category_title(cat).to_string());
    }
    if let Some(o) = origin {
        meta_parts.push(html::cut(&format!("from {}", words::origin_name(o)), 160));
    }

    let mut prose = format!(
        "<div style=\"flex:1 1 360px\"><h1>{}</h1><p>{}</p><p class=\"dim\">{}</p>",
        esc(&html::cut(title, 80)),
        esc(&html::cut(desc, 300)),
        esc(&meta_parts.join(" · "))
    );
    if is_proprietary(recipe) {
        let lic = recipe.pointer("/about/license").and_then(Value::as_str).unwrap_or("proprietary");
        prose.push_str(&format!("<p class=\"warn\">Proprietary software. Its licence: {}.</p>", esc(lic)));
    }
    if !available {
        prose.push_str(&format!(
            "<p>{}</p>",
            esc(&html::cut(format!("Not available on this system. {}", words::unavailable_line(recipe)).trim(), 400))
        ));
    }
    prose.push_str("</div>");

    let mut actions = String::from("<div class=\"row\">");
    for (place, item) in &held {
        if item.get("base").and_then(Value::as_bool) == Some(true) || upd_of(place).is_none() {
            continue;
        }
        let label = if held.len() > 1 || *place != "me" {
            format!("Update {}", places.where_short(place))
        } else {
            "Update".to_string()
        };
        let p_arg = if *place == "me" { "me" } else { "everyone" };
        let inc = if *place == "me" { Some("#program-keep") } else { None };
        actions.push_str(
            &html::form_button_inc(
                "/recipe/update",
                &label,
                true,
                false,
                &[("place", p_arg), ("name", &named)],
                "#slot",
                inc,
            )
            .0,
        );
    }
    if available && !free.is_empty() {
        let prog_path = words::program_path(name);
        if free.len() > 1 {
            actions.push_str(&format!(
                "<select class=\"f\" name=\"place\" aria-label=\"Where Install puts it\" hx-get=\"{}\" hx-target=\"#slot\">",
                esc(&prog_path)
            ));
            for p in &free {
                let sel = if *p == chosen_place { " selected" } else { "" };
                let lbl = if *p == "me" { "For me" } else { "For everyone" };
                actions.push_str(&format!("<option value=\"{p}\"{sel}>{lbl}</option>"));
            }
            actions.push_str("</select>");
        }
        let label = if !held.is_empty() && free.len() == 1 {
            format!("Install {}", if free[0] == "me" { "for me" } else { "for everyone" })
        } else {
            "Install".to_string()
        };
        let inc = if chosen_place == "me" { Some("#program-keep") } else { None };
        actions.push_str(
            &html::form_button_inc(
                "/recipe/install",
                &label,
                true,
                false,
                &[("place", chosen_place), ("name", &named)],
                "#slot",
                inc,
            )
            .0,
        );
    }
    for (place, item) in &held {
        if item.get("base").and_then(Value::as_bool) == Some(true) || words::part_of_system(item) {
            continue;
        }
        if *place != "me" && !needed_by.is_empty() {
            continue;
        }
        let v = item.get("version").and_then(Value::as_str).unwrap_or("");
        let label = if held.len() > 1 {
            format!("Remove {}", places.where_short(place))
        } else {
            "Remove…".to_string()
        };
        let ask_url = format!(
            "/recipe/remove-ask?name={}&place={}&version={}",
            url_encode(name),
            url_encode(place),
            url_encode(v)
        );
        actions.push_str(&format!(
            "<button class=\"b\" type=\"button\" hx-get=\"{}\" hx-target=\"#slot\">{}</button>",
            esc(&ask_url),
            esc(&label)
        ));
    }
    if held.is_empty() && recipe.get("state").and_then(Value::as_str).is_some_and(|s| !s.is_empty() && s != "none") {
        let ask_url = format!("/recipe/cleanup-ask?name={}", url_encode(name));
        actions.push_str(&format!(
            "<button class=\"b\" type=\"button\" hx-get=\"{}\" hx-target=\"#slot\">Remove</button>",
            esc(&ask_url)
        ));
    }
    actions.push_str("</div>");

    let note = if !free.is_empty() && available {
        "Install starts at once"
    } else if !available && held.is_empty() {
        "Not available on this system"
    } else if !held.is_empty() && !held.iter().any(|(p, _)| upd_of(p).is_some()) {
        "Installed"
    } else {
        "Update starts at once"
    };

    let tile = title.chars().next().map(|c| c.to_lowercase().to_string()).unwrap_or_default();
    let mut out = format!(
        "<div class=\"stack\">\
           <a class=\"back\" href=\"/browse\">‹ All software</a>\
           <div class=\"hd\" style=\"align-items:flex-start;gap:16px\">\
             <span class=\"tile big\" aria-hidden=\"true\">{}</span>\
             {prose}\
             <div class=\"side\">{actions}<span class=\"dim\">{note}</span></div>\
           </div>",
        esc(&tile)
    );
    if !free.is_empty() && available && !chosen_place.is_empty() {
        let sent = if chosen_place == "me" {
            "For me: into your own folder. It works at once, for you only. No password.".to_string()
        } else {
            places.put(only_system)
        };
        out.push_str(&format!("<p class=\"dim\">{}</p>", esc(&sent)));
    }
    for (place, _) in &held {
        if let Some(u) = upd_of(place) {
            let (cls, text) = update_changes_words(u, read, name);
            out.push_str(&format!("<p class=\"{cls}\">{}</p>", esc(&text)));
        }
    }

    // Left column: State, Where it is, What it may use
    let disk = me_item
        .and_then(|i| i.get("on_disk"))
        .or_else(|| person_state.and_then(|s| s.get("on_disk")));
    let disk_dl = disk.and_then(|d| d.get("downloads")).and_then(Value::as_u64).unwrap_or(0);
    let disk_build = disk.and_then(|d| d.get("build")).and_then(Value::as_u64).unwrap_or(0);
    let disk_unfin = disk.and_then(|d| d.get("unfinished")).and_then(Value::as_u64).unwrap_or(0);
    let on_disk_total = disk_dl + disk_build + disk_unfin;

    let mut state_body = String::new();
    let store_state = person_state.and_then(|s| s.get("state")).and_then(Value::as_str).unwrap_or("");
    let now_sentence = if held.len() == 1 {
        format!("Installed, version {}.", held[0].1.get("version").and_then(Value::as_str).unwrap_or(""))
    } else if held.len() > 1 {
        let v0 = held[0].1.get("version").and_then(Value::as_str).unwrap_or("");
        if held.iter().all(|(_, i)| i.get("version").and_then(Value::as_str) == Some(v0)) {
            format!("Installed, version {v0}.")
        } else {
            let parts: Vec<String> = held
                .iter()
                .map(|(p, i)| {
                    format!(
                        "{} {}",
                        places.label(p).to_lowercase(),
                        i.get("version").and_then(Value::as_str).unwrap_or("")
                    )
                })
                .collect();
            format!("Installed in {} places: {}.", held.len(), parts.join(", "))
        }
    } else if store_state == "downloaded" {
        "Downloaded. Not built or installed.".to_string()
    } else if store_state == "built" {
        "Built. Not installed.".to_string()
    } else if on_disk_total > 0 {
        "Nothing is installed. Part of its downloads or an unfinished run is here.".to_string()
    } else {
        "Nothing of it is here.".to_string()
    };
    state_body.push_str(&format!("<p>{}</p>", esc(&now_sentence)));
    let mut dparts = Vec::new();
    if disk_dl > 0 { dparts.push(format!("downloads {}", html::bytes(disk_dl))); }
    if disk_build > 0 { dparts.push(format!("build {}", html::bytes(disk_build))); }
    if disk_unfin > 0 { dparts.push(format!("unfinished run {}", html::bytes(disk_unfin))); }
    if !dparts.is_empty() {
        state_body.push_str(&format!("<p class=\"dim\">On disk beside the installed files: {}.</p>", esc(&dparts.join(", "))));
    }
    for (place, item) in &held {
        if let Some(u) = upd_of(place) {
            let iv = item.get("version").and_then(Value::as_str).unwrap_or("");
            let what = if u.get("reason").and_then(Value::as_str) == Some("recipe") {
                format!("the recipe has changed for the installed version {iv}")
            } else {
                format!("the recipe installs {}, the installed version is {iv}", u.get("to").and_then(Value::as_str).unwrap_or(""))
            };
            state_body.push_str(&format!("<p>Update: {what}.{}</p>", esc(&places.change(place))));
        }
    }
    if let Some(mi) = me_item {
        let hidden: Vec<&str> = mi
            .get("hidden")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|h| h.get("hidden").and_then(Value::as_str))
            .collect();
        if !hidden.is_empty() {
            state_body.push_str(&format!(
                "<p class=\"warn\">Its commands come before {} on your PATH. Run the full path for the system one.</p>",
                esc(&hidden.join(", "))
            ));
        }
    }
    if !needed_by.is_empty() && held.iter().any(|(p, i)| *p != "me" && i.get("base").and_then(Value::as_bool) != Some(true)) {
        state_body.push_str(&format!(
            "<p class=\"dim\">Needed by {}, so it cannot be removed while they are installed. Remove those first.</p>",
            esc(&needed_by.join(", "))
        ));
    }
    if let Some(up) = upstream {
        if let Some(err) = up.get("error").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            state_body.push_str(&format!("<p class=\"dim\">Upstream could not be asked about this one: {}</p>", esc(err)));
        } else if up.get("newer").and_then(Value::as_bool) == Some(true) {
            let latest = up.get("latest").and_then(Value::as_str).unwrap_or("");
            let rver = up.get("recipe_version").and_then(Value::as_str).unwrap_or(ver);
            state_body.push_str(&format!(
                "<p class=\"warn\"><strong>Newer upstream: upstream has {}, this recipe installs {}</strong></p>",
                esc(latest),
                esc(rver)
            ));
            state_body.push_str("<p class=\"dim\">Nothing to press here. Recipe never changes a recipe: the recipe has to be updated by hand, or by your own agent in your own window.</p>");
            let mut issue_facts = vec![
                format!("The recipe installs version {rver}."),
                format!("Upstream has version {latest}."),
            ];
            if !held.is_empty() {
                issue_facts.push(format!("Installed here: {}.", held[0].1.get("version").and_then(Value::as_str).unwrap_or("")));
            }
            if let Some(how) = up.get("how").and_then(Value::as_str) {
                issue_facts.push(format!("How Recipe asked upstream: {how}."));
            }
            if let Some(rp) = recipe.get("path").and_then(Value::as_str) {
                issue_facts.push(format!("The recipe file: {rp}"));
            }
            issue_facts.push("Recipe pins one version and its checksum; changing the version means changing the pin and the checksum.".to_string());
            let copy = format!(
                "The issue:\nThe recipe for {name} installs {rver}, but upstream has {latest}.\n\nThe facts:\n- {}\n",
                issue_facts.join("\n- ")
            );
            state_body.push_str(&format!("<div class=\"row\">{}</div>", html::copy_for_agent(&copy).0));
        }
    }
    if recipe.get("upstream").is_some_and(|v| !v.is_null() && v != false) {
        let up_url = format!("/program/{}/upstream", url_encode(name));
        state_body.push_str(&format!(
            "<div class=\"row\"><button class=\"b\" type=\"button\" hx-post=\"{}\" hx-target=\"#slot\">Check for updates</button>",
            esc(&up_url)
        ));
        if let Some(up) = upstream {
            if up.get("error").is_none_or(Value::is_null)
                && up.get("newer").and_then(Value::as_bool) != Some(true)
            {
                let rver = up.get("recipe_version").and_then(Value::as_str).unwrap_or(ver);
                state_body.push_str(&format!(
                    "<span class=\"dim\">Upstream has nothing newer than {}.</span>",
                    esc(rver)
                ));
            }
        }
        state_body.push_str("</div>");
    } else {
        state_body.push_str("<p class=\"dim\">This recipe does not say where its newest version is, so Recipe cannot look for one.</p>");
    }
    let state_panel = html::panel(Some("State"), "plain", &Html(state_body));

    // Where it is panel
    let mut where_rows: Vec<(String, Html)> = Vec::new();
    for place in ["here", "next", "me"] {
        if place == "next" && next_item.is_none() { continue; }
        if place == "me" && me_item.is_none() && only_system { continue; }
        let item = match place {
            "me" => me_item,
            "here" => here_item,
            _ => next_item,
        };
        let value = match item {
            None => "Not installed".to_string(),
            Some(i) => {
                let mut parts = vec![format!("Version {}", i.get("version").and_then(Value::as_str).unwrap_or(""))];
                let d = if place == "me" {
                    i.get("installed_on").and_then(Value::as_u64).unwrap_or(0)
                } else {
                    words::installed_on(i, read)
                };
                if d > 0 { parts.push(format!("installed on {}", html::day(d, false))); }
                if let Some(sz) = i.get("size_bytes").and_then(Value::as_u64).filter(|&s| s > 0) {
                    parts.push(html::bytes(sz));
                }
                let w = places.when(place);
                if !w.is_empty() { parts.push(w); }
                let mut v = parts.join(" · ");
                if place != "me" && !needed_by.is_empty() {
                    v.push_str(&format!(". Needed by: {}.", needed_by.join(", ")));
                }
                v
            }
        };
        where_rows.push((places.label(place), Html::text(&value)));
    }
    let where_refs: Vec<(&str, Html)> = where_rows.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let where_panel = html::panel(Some("Where it is"), "plain", &html::facts(&where_refs));

    // What it may use panel
    let needs = recipe.get("needs");
    let net_list: Vec<String> = words::list_of(needs.and_then(|n| n.get("network")));
    let net_html = if net_list.is_empty() {
        Html::text("none")
    } else {
        let pretty: Vec<String> = net_list.iter().map(|e| endpoint_text(e)).collect();
        Html::text(&format!("{}. Nothing else.", pretty.join(", ")))
    };
    let mut use_rows: Vec<(&str, Html)> = vec![("Network", net_html)];
    if let Some(max_b) = needs.and_then(|n| n.get("network_max_bytes")).and_then(Value::as_u64).filter(|&b| b > 0) {
        use_rows.push(("Download", Html::text(&format!("up to {}", html::bytes(max_b)))));
    }
    if let Some(mem) = needs.and_then(|n| n.get("memory_mib")).and_then(Value::as_u64).filter(|&m| m > 0) {
        use_rows.push(("Memory", Html::text(&format!("up to {}", html::bytes(mem * 1_048_576)))));
    }
    let disk_lim = needs
        .and_then(|n| n.get("storage_max_bytes"))
        .and_then(Value::as_u64)
        .filter(|&b| b > 0)
        .map(|b| format!("up to {} while it builds", html::bytes(b)))
        .unwrap_or_else(|| "the standard limit".to_string());
    use_rows.push(("Disk", Html::text(&disk_lim)));
    if let Some(secs) = needs.and_then(|n| n.get("timeout_secs")).and_then(Value::as_u64).filter(|&s| s > 0) {
        let tw = if secs >= 120 {
            let m = secs / 60;
            format!("up to {m} {}", if m == 1 { "minute" } else { "minutes" })
        } else {
            format!("up to {secs} {}", if secs == 1 { "second" } else { "seconds" })
        };
        use_rows.push(("Time", Html::text(&tw)));
    }
    use_rows.push(("Your files", Html::text("none while it is built")));
    let use_body = format!(
        "<p class=\"dim\">What the recipe allows while it runs. The sandbox refuses anything else.</p>{}",
        html::facts(&use_rows).0
    );
    let use_panel = html::panel(Some("What it may use"), "plain", &Html(use_body));

    // Right column: What comes with it + The recipe
    let about = recipe.get("about");
    let adds_words = adds_words(recipe);
    let mut with_rows: Vec<(&str, Html)> = vec![(
        "It adds",
        Html::text(if adds_words.is_empty() { "its files only" } else { &adds_words }),
    )];
    match about.and_then(|a| a.get("after_install")).and_then(Value::as_str) {
        Some("restart") => with_rows.push(("Afterwards", Html::text("The computer must be restarted."))),
        Some("log-in-again") => with_rows.push(("Afterwards", Html::text("You must log in again."))),
        _ => {}
    }
    let deps = words::list_of(recipe.get("deps"));
    let shown_names = |arr: &[String]| {
        arr.iter()
            .map(|n| {
                all_recipes
                    .iter()
                    .find(|r| r.get("name").and_then(Value::as_str) == Some(n.as_str()))
                    .map(words::title_of)
                    .unwrap_or(n.as_str())
                    .to_string()
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !deps.is_empty() {
        with_rows.push(("Needs", Html::text(&format!("{}, installed with it", shown_names(&deps)))));
    }
    let build_only: Vec<String> = words::list_of(recipe.get("build_deps"))
        .into_iter()
        .filter(|d| !deps.contains(d))
        .collect();
    if !build_only.is_empty() {
        with_rows.push(("To build it", Html::text(&shown_names(&build_only))));
    }
    let keeps = words::list_of(about.and_then(|a| a.get("keeps")));
    if !keeps.is_empty() {
        with_rows.push((
            "It keeps",
            Html::text(&format!("its settings in {}. They stay when it is removed.", keeps.join(", "))),
        ));
    }
    if let Some(lic) = about.and_then(|a| a.get("license")).and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let s = if is_proprietary(recipe) {
            format!("{lic} (proprietary, not free software)")
        } else {
            lic.to_string()
        };
        with_rows.push(("Licence", Html::text(&s)));
    }
    if let Some(hp) = about.and_then(|a| a.get("homepage")).and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let link = html::safe_external_url(hp)
            .map(|u| {
                let host = u
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .split('/')
                    .next()
                    .unwrap_or(u);
                Html(format!(
                    "<a class=\"l\" href=\"{}\" rel=\"noreferrer noopener\" target=\"_blank\" title=\"{}\">{}</a>",
                    esc(u),
                    esc(u),
                    esc(host)
                ))
            })
            .unwrap_or_else(|| Html::text(&html::cut(hp, 120)));
        with_rows.push(("Home page", link));
    }
    let details = about.and_then(|a| a.get("details")).and_then(Value::as_str).unwrap_or("");
    if !details.is_empty() {
        with_rows.push(("About", Html::text(&html::cut(details, 800))));
    } else if about.and_then(|a| a.get("homepage")).is_none() && about.and_then(|a| a.get("license")).is_none() {
        with_rows.push(("About", Html::text("This recipe says nothing about itself yet.")));
    }
    let with_panel = html::panel(Some("What comes with it"), "plain", &html::facts(&with_rows));

    let base_file = recipe
        .get("path")
        .and_then(Value::as_str)
        .and_then(|p| p.rsplit('/').next())
        .unwrap_or("");
    let source_url = format!("/program/{}/source", url_encode(name));
    let mut r_body = format!(
        "<div class=\"row\" style=\"flex-wrap:nowrap;align-items:flex-start\">\
           <div class=\"row\" style=\"flex:1 1 auto;min-width:0\"><h2>The recipe</h2>{}{}\
           </div>\
           <button class=\"b\" type=\"button\" hx-get=\"{}\" hx-target=\"#program-code\" hx-swap=\"innerHTML\">Read it</button>\
         </div>",
        if base_file.is_empty() { String::new() } else { format!("<span class=\"m\">{}</span>", esc(base_file)) },
        origin.map(|o| format!("<span class=\"dim\">from {}</span>", esc(words::origin_name(o)))).unwrap_or_default(),
        esc(&source_url)
    );
    // One step at a time inside native <details> — zero JS needed.
    let raw_place = held.first().map(|(p, _)| *p).unwrap_or(free.first().copied().unwrap_or("everyone"));
    let step_place = if raw_place == "me" { "me" } else { "everyone" };
    let steps_list = words::list_of(recipe.get("steps"));
    let keep_checked = if recipe.get("keep").and_then(Value::as_bool) == Some(true) {
        " checked"
    } else {
        ""
    };
    let mut steps_html = String::from("<details class=\"steps-details\"><summary class=\"l\">One step at a time</summary><div class=\"stack\" style=\"margin-top:10px\">");
    steps_html.push_str("<p class=\"dim\">Download, Build and Clean up work in your own store: Recipe does not yet do these steps for everyone from here.</p>");
    if steps_list.iter().any(|s| s == "download") {
        steps_html.push_str(&format!(
            "<div class=\"row\" style=\"justify-content:space-between;align-items:flex-start\">\
               <div><strong>Download</strong><small class=\"dim\">Holds {} on disk.</small></div>\
               <div class=\"row\">{} {}</div>\
             </div>",
            esc(&html::bytes(disk_dl)),
            html::form_button("/recipe/step", "Download", false, false, &[("step", "download"), ("name", &named)], "#slot").0,
            html::form_button("/recipe/cleanup", "Remove the download", false, disk_dl == 0, &[("name", &named), ("what", "downloads")], "#slot").0
        ));
    }
    if steps_list.iter().any(|s| s == "build") {
        let held_b = disk_build + disk_unfin;
        steps_html.push_str(&format!(
            "<div class=\"row\" style=\"justify-content:space-between;align-items:flex-start\">\
               <div><strong>Build</strong><small class=\"dim\">Holds {} on disk.</small></div>\
               <div class=\"row\">{} {}</div>\
             </div>",
            esc(&html::bytes(held_b)),
            html::form_button_inc("/recipe/step", "Build", false, false, &[("step", "build"), ("name", &named)], "#slot", Some("#program-keep")).0,
            html::form_button("/recipe/cleanup", "Remove the build", false, held_b == 0, &[("name", &named), ("what", "build")], "#slot").0
        ));
    }
    let removable = !held.is_empty()
        && held[0].1.get("base").and_then(Value::as_bool) != Some(true)
        && !words::part_of_system(held[0].1)
        && (held[0].0 == "me" || needed_by.is_empty());
    steps_html.push_str(&format!(
        "<div class=\"row\" style=\"justify-content:space-between;align-items:flex-start\">\
           <div><strong>Install</strong><small class=\"dim\">{}</small></div>\
           <div class=\"row\">{} {}</div>\
         </div>",
        esc("Puts its files in place."),
        html::form_button("/recipe/install", "Install", false, false, &[("place", step_place), ("name", &named)], "#slot").0,
        html::form_button(
            "/recipe/remove",
            "Remove only the program",
            false,
            !removable,
            &[("place", if !held.is_empty() && held[0].0 == "me" { "me" } else { "everyone" }), ("name", name), ("only_program", "1")],
            "#slot"
        ).0
    ));
    steps_html.push_str(&format!(
        "<div class=\"row\" style=\"justify-content:space-between;align-items:flex-start\">\
           <div><strong>Clean up</strong><small class=\"dim\">Deletes its downloads and build material. The installed program stays. Holds {} on disk.</small></div>\
           <div class=\"row\">{}</div>\
         </div>",
        esc(&html::bytes(on_disk_total)),
        html::form_button("/recipe/cleanup", "Clean up", false, on_disk_total == 0, &[("name", &named)], "#slot").0
    ));
    steps_html.push_str(&format!(
        "<label class=\"row\"><input type=\"checkbox\" id=\"program-keep\" name=\"keep\" value=\"1\"{keep_checked}> Keep downloads and build after installing</label>\
         <p class=\"dim\">Off: an install deletes them when it is done. On: they stay, and Storage lists them as kept.</p>\
         </div></details>"
    ));
    r_body.push_str(&steps_html);
    let recipe_panel = html::panel(None, "plain", &Html(r_body));

    out.push_str(&format!(
        "<div class=\"wide\"><div class=\"stack\">{}{}{}</div><div class=\"stack\">{}{}</div></div>\
         <div id=\"program-code\"></div></div>",
        state_panel.0, where_panel.0, use_panel.0, with_panel.0, recipe_panel.0
    ));
    Html(out)
}

fn endpoint_text(endpoint: &str) -> String {
    match endpoint.rsplit_once(':') {
        Some((host, "443")) => host.to_string(),
        Some((host, port)) => format!("{host} (port {port})"),
        None => endpoint.to_string(),
    }
}

fn adds_words(recipe: &Value) -> String {
    let menu = words::list_of(recipe.pointer("/about/adds/menu"));
    let programs = words::list_of(recipe.pointer("/about/adds/programs"));
    let mut parts = Vec::new();
    if !menu.is_empty() {
        parts.push(format!("the menu entry {}", menu.join(", ")));
    }
    if programs.len() == 1 {
        parts.push(format!("the program {}", programs[0]));
    } else if programs.len() > 1 {
        parts.push(format!("the programs {}", programs.join(", ")));
    }
    parts.join(" and ")
}

fn update_changes_words(update: &Value, read: &ReadPlaces, name: &str) -> (&'static str, String) {
    let Some(changes) = update.get("changes").and_then(Value::as_array) else {
        let reason = read
            .updates_everyone
            .as_ref()
            .and_then(|u| u.get("unknown_changes"))
            .and_then(Value::as_array)
            .and_then(|arr| arr.iter().find(|one| one.get("name").and_then(Value::as_str) == Some(name)))
            .and_then(|one| one.get("reason").and_then(Value::as_str))
            .unwrap_or("Recipe has no record of what the installed recipe asked for.");
        return ("warn", format!("What the newer recipe may use is not known. {reason}"));
    };
    if changes.is_empty() {
        return ("dim", "What it may use is the same as before: the update asks for nothing new.".to_string());
    }
    let parts: Vec<String> = changes
        .iter()
        .map(|c| {
            let field = c.get("field").and_then(Value::as_str).unwrap_or("");
            let title = match field {
                "network" => "Network",
                "network_max_bytes" => "Download",
                "inputs" => "Reads",
                "outputs" => "Writes",
                "memory_mib" => "Memory",
                "storage_max_bytes" => "Disk",
                "timeout_secs" => "Time",
                other => other,
            };
            let before = c.get("before").and_then(Value::as_str).unwrap_or("");
            let after = c.get("after").and_then(Value::as_str).unwrap_or("");
            let kind = c.get("kind").and_then(Value::as_str).unwrap_or("");
            let desc = match kind {
                "added" => format!("adds {after}"),
                "raised" => format!("raises from {before} to {after}"),
                "removed" => format!("removes {before}"),
                "lowered" => format!("lowers from {before} to {after}"),
                _ => format!("{before} → {after}"),
            };
            format!("{title}: {desc}.")
        })
        .collect();
    ("warn", format!("What it may use changes: {}", parts.join(" ")))
}

// ------------------------------------------------------------------ /sources

pub fn sources(session: &Session, req: &http::Request) -> Result<(Html, String, String), Failure> {
    let list = session.ask("recipe.list", json!({}))?;
    let add_open = req.query_arg("add") == Some("1");
    let content = render_sources(&list, add_open);
    Ok((content, "Sources".to_string(), read_status_recipes(&list)))
}

fn render_sources(list: &Value, add_open: bool) -> Html {
    let origins: Vec<&Value> = list
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let problems: Vec<&Value> = list
        .get("problems")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let recipes: Vec<&Value> = list
        .get("recipes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let count_from = |src: &str| {
        recipes
            .iter()
            .filter(|r| {
                r.get("source").and_then(Value::as_str) == Some(src)
                    && r.pointer("/about/kind").and_then(Value::as_str) != Some("library")
            })
            .count()
    };

    let fetch_all = html::form_button("/sources/refresh", "Fetch all again", false, false, &[], "#slot");
    let add_toggle = if add_open {
        "<a class=\"b\" href=\"/sources\">Add a source…</a>"
    } else {
        "<a class=\"b\" href=\"/sources?add=1\">Add a source…</a>"
    };
    let mut out = format!(
        "<div class=\"stack\">{}",
        html::head_text(
            "Sources",
            "Where recipes come from: repositories whose list is fetched, and folders on this computer. Nothing is installed from a source until you ask.",
            &[fetch_all, Html::raw(add_toggle)]
        )
        .0
    );

    if add_open {
        let body = "<p class=\"dim\">A repository of recipes is fetched and its list read again when it changes. A folder is read as it is; Recipe can read recipes of your own from one.</p>\
            <form class=\"row\" hx-post=\"/sources/add\" hx-target=\"#slot\">\
              <input class=\"f\" type=\"text\" name=\"address\" aria-label=\"The address of a repository of recipes\" placeholder=\"https://…\" style=\"flex:1 1 320px\" required>\
              <button class=\"b p\" type=\"submit\">Add this address</button>\
            </form>\
            <form class=\"row\" hx-post=\"/sources/add\" hx-target=\"#slot\">\
              <input class=\"f\" type=\"text\" name=\"folder\" aria-label=\"A folder on this computer\" placeholder=\"/home/you/my-recipes\" style=\"flex:1 1 320px\" required>\
              <button class=\"b p\" type=\"submit\">Add this folder</button>\
            </form>\
            <p class=\"dim\">The folder must be one this computer can read. Recipe reads its .rhai files, one recipe for each.</p>";
        out.push_str(&html::panel(Some("Add a source"), "plain", &Html(body.to_string())).0);
    }

    if let Some(own_path) = origins
        .iter()
        .find(|o| o.get("name").and_then(Value::as_str) == Some("local"))
        .and_then(|o| o.get("path").and_then(Value::as_str))
        .filter(|s| !s.is_empty())
    {
        let copy = format!(
            "Write or fix recipes in {own_path}: one .rhai file for each recipe. Recipe reads the recipes in that folder and no other.\nCheck a recipe you wrote with: recipe info FILE.rhai"
        );
        let body = format!(
            "<p>An agent that writes or fixes recipes must be pointed at the recipes root: the folder whose recipes Recipe really reads. Copy for agent gives it that folder and how a recipe is written.</p>\
             <div class=\"row\">\
               <a class=\"b\" href=\"/sources?add=1\">Add my recipe folder…</a>\
               {}\
             </div>",
            html::copy_for_agent(&copy).0
        );
        out.push_str(&html::panel(Some("Use your own recipes, and your own agent"), "plain", &Html(body)).0);
    }

    for o in &origins {
        let oname = o.get("name").and_then(Value::as_str).unwrap_or("");
        let title = words::origin_name(o);
        let twin = origins
            .iter()
            .any(|other| !std::ptr::eq(*other, *o) && words::origin_name(other) == title);
        let heading = if twin { format!("{title} ({oname})") } else { title.to_string() };
        let kind = o.get("kind").and_then(Value::as_str).unwrap_or("");
        let loc = if kind == "remote" {
            o.get("address").and_then(Value::as_str).unwrap_or("")
        } else {
            o.get("path").and_then(Value::as_str).unwrap_or("")
        };
        let count = count_from(oname);
        let problem = o.get("problem").and_then(Value::as_str).unwrap_or("");
        let state_line = if !problem.is_empty() {
            html::cut(problem, 300)
        } else if kind != "remote" {
            "A folder on this computer, read as it is".to_string()
        } else if let Some(checked) = o.get("checked").and_then(Value::as_u64).filter(|&t| t > 0) {
            format!("Its list was fetched {}", html::when_recent(checked))
        } else {
            "Its list was never fetched".to_string()
        };
        let mut acts = String::new();
        if count > 0 {
            let b_url = format!("/browse?source={}", url_encode(oname));
            acts.push_str(&format!(
                "<a class=\"b\" href=\"{}\">Show its recipes</a>",
                esc(&b_url)
            ));
        }
        if kind == "remote" {
            acts.push_str(
                &html::form_button("/sources/refresh", "Fetch again", false, false, &[("source", oname)], "#slot").0,
            );
        }
        if !matches!(oname, "local" | "image") && kind != "release" {
            let ask_url = format!("/sources/remove-ask?name={}", url_encode(oname));
            acts.push_str(&format!(
                "<button class=\"b\" type=\"button\" hx-get=\"{}\" hx-target=\"#slot\">Remove…</button>",
                esc(&ask_url)
            ));
        }
        let state_cls = if !problem.is_empty() { " class=\"warn\"" } else { "" };
        out.push_str(&format!(
            "<section class=\"panel\"><div class=\"row\">\
               <div style=\"flex:1 1 340px;min-width:0\">\
                 <h2>{}</h2>\
                 <p class=\"dim m\">{}</p>\
                 <p{state_cls}>{}. {}.</p>\
               </div>\
               {acts}\
             </div></section>",
            esc(&heading),
            esc(&html::cut(loc, 200)),
            esc(&html::counted(count, "recipe", "recipes")),
            esc(&state_line)
        ));
    }
    if origins.is_empty() {
        out.push_str(&html::panel(
            Some("recipe named no source"),
            "plain",
            &Html("<p class=\"dim\">Recipe answered with no source at all. Add one above to give it recipes.</p>".to_string()),
        ).0);
    }
    if !problems.is_empty() {
        let mut pbody = String::from("<p class=\"dim\">They are not offered until they can be.</p>");
        for p in &problems {
            let file = p
                .get("path")
                .and_then(Value::as_str)
                .and_then(|s| s.rsplit('/').next())
                .unwrap_or("");
            let msg = p.get("problem").and_then(Value::as_str).unwrap_or("");
            pbody.push_str(&format!(
                "<div class=\"row\" style=\"align-items:flex-start\"><span class=\"m\" style=\"min-width:130px\">{}</span><span style=\"flex:1 1 240px\">{}</span></div>",
                esc(file),
                esc(&html::cut(msg, 300))
            ));
        }
        out.push_str(&html::panel(
            Some(&html::counted(problems.len(), "recipe could not be read", "recipes could not be read")),
            "plain",
            &Html(pbody),
        ).0);
    }
    out.push_str("</div>");
    Html(out)
}

// ------------------------------------------------------------------ /storage

pub fn storage(session: &Session) -> Result<(Html, String, String), Failure> {
    let list = session.ask("recipe.list", json!({}))?;
    let storage = session.ask("recipe.storage", json!({}))?;
    let (history, history_problem) = words::soft(session.ask("recipe.history", json!({ "place": "me" })));
    let (history_everyone, history_everyone_problem) =
        words::soft(session.ask("recipe.history", json!({ "place": "everyone" })));
    let (everyone, _) = words::soft(session.ask("recipe.installed", json!({ "place": "everyone" })));
    let recipes = list.get("recipes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let kinds = storage.get("kinds").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let total = storage
        .get("total_bytes")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| kinds.iter().filter_map(|k| k.get("bytes").and_then(Value::as_u64)).sum());
    let kind_bytes = |name: &str| {
        kinds
            .iter()
            .find(|k| k.get("kind").and_then(Value::as_str) == Some(name))
            .and_then(|k| k.get("bytes").and_then(Value::as_u64))
            .unwrap_or(0)
    };
    let not_installed = ["downloaded", "built", "kept", "unfinished"]
        .iter()
        .map(|k| kind_bytes(k))
        .sum::<u64>();

    let clean_all = html::form_button(
        "/recipe/cleanup",
        "Clean up everything not installed",
        false,
        not_installed == 0,
        &[],
        "#slot",
    );
    let mut out = format!(
        "<div class=\"stack\">{}",
        html::head_text(
            &format!("Recipe holds {} on this computer", html::bytes(total)),
            "One line for each kind of what it keeps, with a way to remove it.",
            &[clean_all]
        )
        .0
    );

    let name_of = |n: &str| {
        recipes
            .iter()
            .find(|r| r.get("name").and_then(Value::as_str) == Some(n))
            .map(|r| html::cut(words::title_of(r), 80))
            .unwrap_or_else(|| n.to_string())
    };
    let kind_meta = [
        ("installed", "Installed programs", "The files of what is installed. A program is removed from Installed."),
        ("downloaded", "Downloaded", "Downloads of programs that are not installed."),
        ("built", "Built", "Build material and results of programs that are not installed."),
        ("kept", "Kept by choice", "Downloads and build material of installed programs that have the keep option."),
        ("unfinished", "Unfinished runs", "What a run that was interrupted left behind."),
        ("build_image", "Build image", "The cached compiler image. It is fetched again when a recipe needs it."),
        ("logs", "Logs", "Diagnostic logs of runs."),
    ];
    let mut rows = String::from("<section class=\"panel rows\">");
    for (kname, title, desc) in kind_meta {
        let Some(kind) = kinds.iter().find(|k| k.get("kind").and_then(Value::as_str) == Some(kname)) else {
            continue;
        };
        let b = kind.get("bytes").and_then(Value::as_u64).unwrap_or(0);
        let removable = kind.get("removable").and_then(Value::as_bool) == Some(true);
        let path = kind.get("path").and_then(Value::as_str).unwrap_or("");
        let words_text = if path.is_empty() {
            desc.to_string()
        } else {
            format!("{desc} In {path}.")
        };
        let programs = kind.get("programs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
        let action = match kname {
            "installed" => "<a class=\"b\" href=\"/installed\">Show what is installed</a>".to_string(),
            "build_image" => html::form_button("/recipe/remove-image", "Remove", false, !removable || b == 0, &[], "#slot").0,
            "logs" => html::form_button("/recipe/cleanup-logs", "Remove", false, !removable || b == 0, &[], "#slot").0,
            "downloaded" => html::form_button("/recipe/cleanup", "Remove", false, !removable || b == 0, &[("what", "downloads")], "#slot").0,
            "built" => html::form_button("/recipe/cleanup", "Remove", false, !removable || b == 0, &[("what", "build")], "#slot").0,
            _ if programs.is_empty() => "<button class=\"b\" type=\"button\" disabled>Remove</button>".to_string(),
            _ => String::new(),
        };
        rows.push_str(&format!(
            "<div class=\"r st\"><div><strong>{}</strong><small>{}</small></div><span>{}</span><span class=\"end\">{action}</span></div>",
            esc(title),
            esc(&words_text),
            esc(&html::bytes(b))
        ));
        if matches!(kname, "downloaded" | "built" | "kept" | "unfinished") {
            for prog in programs {
                let pname = prog.get("name").and_then(Value::as_str).unwrap_or("");
                if pname.is_empty() || pname.starts_with('.') {
                    continue;
                }
                let pb = prog.get("bytes").and_then(Value::as_u64).unwrap_or(0);
                let named = words::qualified(&list, pname);
                let btn = match kname {
                    "downloaded" => html::form_button("/recipe/cleanup", "Remove", false, !removable, &[("name", &named), ("what", "downloads")], "#slot").0,
                    "kept" => html::form_button("/recipe/cleanup", "Remove", false, !removable, &[("name", &named)], "#slot").0,
                    _ => html::form_button("/recipe/cleanup", "Remove", false, !removable, &[("name", &named), ("what", "build")], "#slot").0,
                };
                rows.push_str(&format!(
                    "<div class=\"r st\"><div><small>{}</small></div><span class=\"dim\">{}</span><span class=\"end\">{btn}</span></div>",
                    esc(&name_of(pname)),
                    esc(&html::bytes(pb))
                ));
            }
        }
    }
    rows.push_str("</section>");
    out.push_str(&rows);

    if everyone.is_some() {
        out.push_str(&html::panel(
            Some("Software of the system"),
            "plain",
            &Html("<p class=\"dim\">Recipe reports no size for the system's own software.</p>".to_string()),
        ).0);
    }

    // History
    let mut done: Vec<(u64, Value, String)> = Vec::new();
    let mut known = false;
    if let Some(arr) = history.as_ref().and_then(|h| h.get("history")).and_then(Value::as_array) {
        known = true;
        for entry in arr {
            let at = entry.get("at").and_then(Value::as_u64).unwrap_or(0);
            done.push((at, entry.clone(), "for me".to_string()));
        }
    }
    if let Some(arr) = history_everyone.as_ref().and_then(|h| h.get("history")).and_then(Value::as_array) {
        known = true;
        for entry in arr {
            let at = entry.get("at").and_then(Value::as_u64).unwrap_or(0);
            done.push((at, entry.clone(), format!("for everyone{}", words::went_into(entry))));
        }
    }
    done.sort_by_key(|a| std::cmp::Reverse(a.0));

    out.push_str("<div class=\"row\"><h2>What was done</h2><span class=\"dim\">Newest first. Recipe keeps the newest entries of this record.</span></div>");
    let mut hbody = String::from("<section class=\"panel rows\">");
    if !done.is_empty() {
        for (at, entry, place) in &done {
            let pkg = entry.get("package").and_then(Value::as_str).unwrap_or("");
            let name = name_of(pkg);
            let what = entry.get("what").and_then(Value::as_str).unwrap_or("");
            let from = entry.get("from").and_then(Value::as_str).unwrap_or("");
            let to = entry.get("to").and_then(Value::as_str).unwrap_or("");
            let src = entry.get("source").and_then(Value::as_str).unwrap_or("");
            let mut sentence = match what {
                "install" => {
                    if !from.is_empty() && from != to {
                        format!("Installed {name} {to}, over {from}")
                    } else {
                        format!("Installed {name} {to}")
                    }
                }
                "update" => {
                    if !from.is_empty() && from != to {
                        format!("Updated {name} from {from} to {to}")
                    } else {
                        format!("Updated {name} to {to}")
                    }
                }
                "remove" => {
                    if !from.is_empty() {
                        format!("Removed {name} {from}")
                    } else {
                        format!("Removed {name}")
                    }
                }
                _ => {
                    if !pkg.is_empty() {
                        format!("{what} {pkg}")
                    } else {
                        what.to_string()
                    }
                }
            };
            if matches!(what, "install" | "update") && !src.is_empty() {
                sentence.push_str(&format!(", from {src}"));
            }
            hbody.push_str(&format!(
                "<div class=\"r need\"><div><strong>{}</strong></div><span class=\"dim end\">{} · {}</span></div>",
                esc(&sentence),
                esc(&html::when_recent(*at)),
                esc(place)
            ));
        }
    } else {
        let msg = if known {
            "Nothing has been done to the installed software yet"
        } else {
            "Recipe could not say what was done."
        };
        hbody.push_str(&format!("<p class=\"dim\">{msg}</p>"));
    }
    if !history_problem.is_empty() {
        hbody.push_str(&format!("<p class=\"dim\">What was done for you could not be read: {}</p>", esc(&history_problem)));
    }
    if !history_everyone_problem.is_empty() {
        hbody.push_str(&format!("<p class=\"dim\">What was done for everyone could not be read: {}</p>", esc(&history_everyone_problem)));
    }
    hbody.push_str("</section>");
    out.push_str(&hbody);
    out.push_str("</div>");
    Ok((Html(out), "Storage".to_string(), format!("Read at {}", html::clock_hm(crate::session::unix_secs()))))
}

// ------------------------------------------------------------------ confirm screens

pub fn remove_ask(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let name = req.query_arg("name").unwrap_or("");
    let place = req.query_arg("place").unwrap_or("me");
    let version = req.query_arg("version").unwrap_or("");
    let list = session.ask("recipe.list", json!({}))?;
    let read = words::read_places(session)?;
    let places = Places::from_everyone(read.everyone.as_ref());
    let recipe = list
        .get("recipes")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|r| r.get("name").and_then(Value::as_str) == Some(name)));
    let display = recipe.map(words::title_of).unwrap_or(name);
    let place_arg = if place == "me" { "me" } else { "everyone" };
    let mut happens = words::removal_words(name, recipe, place, &places);
    if place != "me" {
        happens.push(words::admin_line(session).to_string());
    }
    let title = if version.is_empty() {
        format!("Remove {display}?")
    } else {
        format!("Remove {display} {version}?")
    };
    let go = html::form_button(
        "/recipe/remove",
        &format!("Remove {display}"),
        true,
        false,
        &[("place", place_arg), ("name", name)],
        "#slot",
    );
    let back_url = if req.query_arg("from").unwrap_or("") == "installed" {
        "/installed".to_string()
    } else {
        words::program_path(name)
    };
    let cancel = Html(format!(
        "<a class=\"b\" href=\"{}\">Cancel</a>",
        esc(&back_url)
    ));
    Ok(html::before_page(
        &title,
        &happens,
        &words::remove_command(name, place),
        &format!("Remove {display}"),
        &go,
        &cancel,
    ))
}

pub fn cleanup_ask(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let name = req.query_arg("name").unwrap_or("");
    let list = session.ask("recipe.list", json!({}))?;
    let recipe = list
        .get("recipes")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|r| r.get("name").and_then(Value::as_str) == Some(name)));
    let display = recipe.map(words::title_of).unwrap_or(name);
    let named = words::qualified(&list, name);
    let go = html::form_button(
        "/recipe/cleanup",
        "Remove what is left",
        true,
        false,
        &[("name", &named)],
        "#slot",
    );
    let back_url = words::program_path(name);
    let cancel = Html(format!(
        "<a class=\"b\" href=\"{}\">Cancel</a>",
        esc(&back_url)
    ));
    Ok(html::before_page(
        &format!("Remove what is left of {display}?"),
        &["Nothing of it is installed. Whatever is left of its downloads and build is removed.".to_string()],
        &format!("recipe cleanup {named} --machine-events --stop-on-stdin-close"),
        "Remove what is left",
        &go,
        &cancel,
    ))
}

pub fn source_remove_ask(session: &Session, req: &http::Request) -> Result<Html, Failure> {
    let name = req.query_arg("name").unwrap_or("");
    let list = session.ask("recipe.list", json!({}))?;
    let display = list
        .get("sources")
        .and_then(Value::as_array)
        .and_then(|arr| arr.iter().find(|o| o.get("name").and_then(Value::as_str) == Some(name)))
        .map(words::origin_name)
        .unwrap_or(name);
    let go = html::form_button(
        "/sources/remove",
        &format!("Remove {display}"),
        true,
        false,
        &[("name", name)],
        "#slot",
    );
    let cancel = Html::raw("<a class=\"b\" href=\"/sources\">Cancel</a>");
    Ok(html::before_page(
        &format!("Remove the source {display}?"),
        &[
            "Its recipes are no longer offered. What was installed from it stays installed.".to_string(),
            words::admin_line(session).to_string(),
        ],
        &words::remove_source_command(name),
        &format!("Remove {display}"),
        &go,
        &cancel,
    ))
}
