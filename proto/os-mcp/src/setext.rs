//! Settings sections for installed apps (os-setext): after installing something with settings, the
//! agent describes them once and Settings shows them under INSTALLED with its own controls. A section
//! the agent adds is marked as the agent's and stays inert (nothing is read, written or run) until the
//! user has reviewed what it touches and pressed ENABLE in Settings; any later change needs a new review.
use crate::inbox;
use crate::paths::{home_dir, settings, ui_lang};
use crate::registry::{arg, object, ok, Outcome, Tool};
use chrono::Local;
use os_setext::store::{self, Dirs};
use os_setext::{describe, tilde, Env};
use serde_json::{json, Value};

const FORMAT: &str = "\
section: {id: \"a-z0-9-\" (the file name), title: {en, tr}, icon?: Lucide name (package, film, globe, terminal, music, \
gamepad-2, code), group?: apps|media|devices|network|system|other, words?: search words in both languages, rows: [row, ...] (1-40)}. \
row: {key: \"a-z0-9_-\", label: {en, tr}, hint?: {en, tr}, type, ...}. type: toggle {on?, off?: the values written, \
default true/false} | choice {options: [\"v\"] or [{value, label: {en, tr}}]} | slider / number {min, max, step?, suffix?} | \
text | secret (masked; also any text row whose key or label says token, key, password) | path | color (#rrggbb) | \
action {button: {en, tr}, run: argv} | info {text: {en, tr}} | status {status: argv, every?: seconds 5-3600, its first line \
is shown}. A value row (toggle, choice, slider, number, text, secret, path, color) has exactly one backend: \
file: \"~/.config/app/config.toml\" + field: \"dotted.key\" (+ format?: toml|json|ini, from the extension; ini fields are \
\"section.key\" or a top-level \"key\"; the file must be in ~/.config, ~/.local/share or a plain home folder, never \
shell profiles, autostart, systemd, hypr, ~/.config/os, keys) | command: {get: argv, set: argv with the whole argument \
\"{value}\" once} | systemd_unit: \"name.service\" (toggle only: enable --now / disable --now) | gsettings: {schema, key} | \
dconf: \"/path/key\". default?: shown while the backend has none. confirm?: true for anything not reversible (asks twice). \
argv is a JSON array, program first, never a shell string: the program must be installed by the system (/usr, /opt, \
flatpak), and shells, interpreters, sudo/env-style wrappers, file readers (cat, head), rm/mv/cp/dd and installers are refused.";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "settings_section_add",
        describe: || {
            format!(
                "After you install an app that has settings (or the user asks to reach some config from Settings), add a \
                 Settings section for it: Settings shows it under INSTALLED with the OS's own controls, in search too. \
                 It is saved as the agent's and does nothing until the user reviews what it touches and enables it in \
                 Settings (they get a notification); tell them. Errors name their place (rows[2].min: ...): fix those \
                 and call again. replace: true changes an existing section of yours (it needs a new review). {FORMAT}"
            )
        },
        schema: || {
            object(
                json!({
                    "section": { "type": "object", "description": "the section (see the format above)" },
                    "replace": { "type": "boolean", "description": "change an existing section with this id" }
                }),
                &["section"],
            )
        },
        run: add,
    },
    Tool {
        name: "settings_section_list",
        describe: || {
            "Lists the Settings sections under INSTALLED: id, title, system / user / agent, enabled or waiting for the \
             user's review, its file, and the errors of a file Settings cannot use. With id: every row and what it \
             reads, writes or runs."
                .into()
        },
        schema: || object(json!({ "id": { "type": "string" } }), &[]),
        run: list,
    },
    Tool {
        name: "settings_section_remove",
        describe: || "Removes a Settings section of the user's or yours by id (its file goes to the attic). System sections stay.".into(),
        schema: || object(json!({ "id": { "type": "string" } }), &["id"]),
        run: remove,
    },
];

fn dirs() -> (Dirs, Env) {
    let env = Env::current();
    (Dirs::current(&env.home), env)
}

fn add(args: &Value) -> Outcome {
    let (dirs, env) = dirs();
    let Some(section) = args.get("section").filter(|v| v.is_object()) else {
        return Err(format!("give section: an object. {FORMAT}"));
    };
    let replace = args["replace"].as_bool().unwrap_or(false);
    let stamp = Local::now().format("%Y-%m-%d %H:%M").to_string();
    let (file, x) = store::add(&dirs, &env, section, replace, &stamp).map_err(|e| format!("The section was not saved. Fix:\n{}", e.join("\n")))?;
    let tr = ui_lang() == "tr";
    let title = x.title.get(tr).to_string();
    let text = if tr {
        format!("\"{title}\" ayar bölümü incelemenizi bekliyor: Ayarlar › Eklentiler")
    } else {
        format!("The settings section \"{title}\" waits for your review: Settings › Installed")
    };
    let _ = inbox::send(&format!("/notify {}", json!({ "title": if tr { "Ayarlar" } else { "Settings" }, "text": text, "level": "quiet" })));
    ok(format!(
        "Saved {} ({} rows). It is inert until the user enables it in Settings > Installed (os-settings installed opens it); \
         they were notified. Tell them it is there and what it changes.",
        tilde(&file, &home_dir()),
        x.rows.len()
    ))
}

fn list(args: &Value) -> Outcome {
    let (dirs, env) = dirs();
    let all = store::load(&dirs, &env);
    let s = settings();
    let tr = ui_lang() == "tr";
    let want = arg(args, "id");
    if !want.is_empty() {
        let l = all.iter().rev().find(|l| l.id == want).ok_or_else(|| format!("no section \"{want}\""))?;
        let mut out = vec![format!("{} | {} | {}", l.id, tilde(&l.file, &home_dir()), state(l, &s))];
        match &l.ext {
            Ok(x) => {
                for r in &x.rows {
                    let what = describe(r);
                    out.push(format!("- {} ({}) {}{}", r.key, r.label.get(tr), type_name(r), if what.is_empty() { String::new() } else { format!(": {what}") }));
                }
            }
            Err(errs) => out.extend(errs.iter().map(|e| format!("error {e}"))),
        }
        return ok(out.join("\n"));
    }
    if all.is_empty() {
        return ok(format!("No sections yet (folders {} and {}).", dirs.system.display(), tilde(&dirs.user, &home_dir())));
    }
    let lines: Vec<String> = all
        .iter()
        .map(|l| {
            let title = l.ext.as_ref().map(|x| x.title.get(tr).to_string()).unwrap_or_default();
            let rows = l.ext.as_ref().map(|x| format!("{} rows", x.rows.len())).unwrap_or_default();
            format!("{} | {} | {} | {} | {} | {}", l.id, title, l.origin().key(), state(l, &s), rows, tilde(&l.file, &home_dir()))
        })
        .collect();
    ok(lines.join("\n"))
}

fn type_name(r: &os_setext::Row) -> &'static str {
    use os_setext::Kind;
    match &r.kind {
        Kind::Toggle { .. } => "toggle",
        Kind::Choice(_) => "choice",
        Kind::Number { slider: true, .. } => "slider",
        Kind::Number { .. } => "number",
        Kind::Text if r.secret => "secret",
        Kind::Text => "text",
        Kind::Path => "path",
        Kind::Color => "color",
        Kind::Action { .. } => "action",
        Kind::Info(_) => "info",
        Kind::Status { .. } => "status",
    }
}

fn state(l: &store::Loaded, settings: &Value) -> String {
    match &l.ext {
        Err(e) => format!("invalid ({} errors; settings_section_list id shows them)", e.len()),
        Ok(_) if l.needs_review(settings) => "waiting for the user's review".into(),
        Ok(_) => "enabled".into(),
    }
}

fn remove(args: &Value) -> Outcome {
    let (dirs, env) = dirs();
    let id = arg(args, "id");
    let entry = store::remove(&dirs, &env.home, id)?;
    ok(format!("Removed section {id}; its file is in the attic ({}).", tilde(&entry, &home_dir())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_setext::{GROUPS, TYPES};

    #[test]
    fn the_format_names_every_type_and_group() {
        let d = (TOOLS[0].describe)();
        for t in TYPES.iter().chain(&GROUPS) {
            assert!(d.contains(t), "{t}");
        }
        assert!(d.contains("{value}") && d.contains("never a shell string"));
    }
}
