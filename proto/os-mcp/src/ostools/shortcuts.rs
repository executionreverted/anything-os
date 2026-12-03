//! Keyboard shortcuts (os-keybinds): `shortcuts` lists them, `shortcut_set` changes them (the user is
//! asked first). Both go through ~/.config/os/keybinds.json, the same file Settings > Keyboard
//! shortcuts writes; a change reloads Hyprland, so it applies at once.
use crate::paths;
use crate::registry::{arg, object, ok, Outcome, Tool};
use os_keybinds::{Owner, Run, Shortcuts, VERBS};
use serde_json::{json, Value};

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "shortcuts",
        describe: || {
            "Lists the keyboard shortcuts: every system action (id, label, keys, changed or default) and the user's own \
             shortcuts. Change them with shortcut_set."
                .into()
        },
        schema: || object(json!({}), &[]),
        run: |_| ok(list(&Shortcuts::load()?)),
    },
    Tool {
        name: "shortcut_set",
        describe: || {
            format!(
                "Changes keyboard shortcuts (the user is asked first); applied at once. Keys are \"MODS + KEY\" with \
                 SUPER, CTRL, ALT, SHIFT and an xkb key name (Q, Return, Space, comma, period, slash, F5, Print, \
                 XF86AudioPlay); plain typing keys need SUPER, CTRL or ALT. Actions marked `modifiers only` take just \
                 the modifiers (workspace.go [\"SUPER + ALT\"] binds SUPER+ALT+1-9). set: {{id: [keys...]}} or \
                 {{id: \"none\"}} to unbind; reset: [ids] or \"all\"; add: [{{name, keys, and one of command (a shell \
                 command), osctl (one of: {}) or ask (a prompt the agent receives)}}]; remove: [names of the user's \
                 shortcuts]. Keys another shortcut has are refused unless replace is true (that shortcut then loses \
                 them). Call shortcuts first.",
                VERBS.iter().map(|(v, _, _)| *v).collect::<Vec<_>>().join(", ")
            )
        },
        schema: || {
            object(
                json!({
                    "set": { "type": "object", "description": "{action id: [\"MODS + KEY\", ...] or \"none\"}" },
                    "reset": { "description": "action ids to put back to their defaults, or \"all\"" },
                    "add": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "keys": { "type": "string" },
                                "command": { "type": "string" },
                                "osctl": { "type": "string" },
                                "ask": { "type": "string" }
                            },
                            "required": ["name", "keys"]
                        }
                    },
                    "remove": { "type": "array", "items": { "type": "string" }, "description": "names of the user's own shortcuts" },
                    "replace": { "type": "boolean", "description": "take keys another shortcut has (default false)" }
                }),
                &[],
            )
        },
        run: set,
    },
];

fn tr() -> bool {
    paths::ui_lang() == "tr"
}

fn list(t: &Shortcuts) -> String {
    let mut out = Vec::new();
    for a in &t.actions {
        let keys = t.keys(&a.id);
        let keys = if keys.is_empty() { "none".to_string() } else { keys.join(", ") };
        let mut notes = Vec::new();
        if let Some(each) = &a.each {
            notes.push(format!("modifiers only, over {each}"));
        }
        notes.push(if t.changed(&a.id) { format!("changed, default {}", a.keys.join(", ")) } else { "default".into() });
        out.push(format!("{} | {} | {} | {}", a.id, os_keybinds::label(&a.id, tr()), keys, notes.join("; ")));
    }
    if t.user.custom.is_empty() {
        out.push("No custom shortcuts.".into());
    }
    for c in &t.user.custom {
        let keys = if c.keys.is_empty() { "none" } else { c.keys.as_str() };
        out.push(format!("custom | {} | {} | {}: {}", c.name, keys, c.run.kind(), c.run.text()));
    }
    out.join("\n")
}

/// Who has `entry` for `owner`, unless `replace` (then they lose it).
fn clear_way(t: &mut Shortcuts, owner: &Owner, entry: &str, replace: bool) -> Result<(), String> {
    let with = t.conflicts(owner, entry);
    if with.is_empty() {
        return Ok(());
    }
    if !replace {
        let names: Vec<String> = with.iter().map(|(o, e)| format!("{} ({e})", t.label(o, false))).collect();
        return Err(format!("{entry} is already used by {}; pass replace: true to take it", names.join(", ")));
    }
    with.iter().try_for_each(|(o, e)| t.replace(o, e, None)).map_err(|e| e.to_string())
}

fn set(args: &Value) -> Outcome {
    let mut t = Shortcuts::load()?;
    let replace = args["replace"].as_bool().unwrap_or(false);
    let mut done = Vec::new();

    match &args["reset"] {
        Value::String(s) if s == "all" => {
            t.reset_all();
            done.push("every system shortcut reset to its default".to_string());
        }
        Value::Array(ids) => {
            for id in ids.iter().filter_map(Value::as_str) {
                t.action(id).ok_or_else(|| format!("no shortcut action \"{id}\""))?;
                t.reset(id);
                done.push(format!("{id} reset"));
            }
        }
        Value::Null => {}
        _ => return Err("reset is a list of action ids or \"all\"".into()),
    }

    for name in args["remove"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let i = t.user.custom.iter().position(|c| c.name == name).ok_or_else(|| format!("no custom shortcut named \"{name}\""))?;
        t.user.custom.remove(i);
        done.push(format!("removed {name}"));
    }

    for (id, keys) in args["set"].as_object().into_iter().flatten() {
        let a = t.action(id).ok_or_else(|| format!("no shortcut action \"{id}\""))?.clone();
        let entries: Vec<String> = match keys {
            Value::String(s) if s == "none" => Vec::new(),
            Value::String(s) => vec![s.clone()],
            Value::Array(list) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            _ => return Err(format!("{id}: keys are a list of \"MODS + KEY\" or \"none\"")),
        };
        let entries = entries.iter().map(|e| a.entry(e).map_err(|p| format!("{id}: {e}: {p}"))).collect::<Result<Vec<_>, _>>()?;
        let owner = Owner::Action(id.clone());
        for e in &entries {
            clear_way(&mut t, &owner, e, replace)?;
        }
        t.set(id, &entries).map_err(|p| format!("{id}: {p}"))?;
        done.push(format!("{id}: {}", if entries.is_empty() { "none".into() } else { entries.join(", ") }));
    }

    for c in args["add"].as_array().into_iter().flatten() {
        let name = arg(c, "name");
        let keys = arg(c, "keys");
        if name.is_empty() || keys.is_empty() {
            return Err("add: every shortcut needs a name and keys".into());
        }
        let run = ["command", "osctl", "ask"]
            .iter()
            .find_map(|k| c[*k].as_str().filter(|s| !s.trim().is_empty()).and_then(|s| Run::from_kind(k, s.trim().to_string())))
            .ok_or_else(|| format!("add {name}: give command, osctl or ask"))?;
        if let Run::OsCtl(v) = &run {
            if !VERBS.iter().any(|(verb, _, _)| verb == v) {
                return Err(format!("add {name}: \"{v}\" is not an os-ctl verb shortcuts may run"));
            }
        }
        let entry = os_keybinds::Combo::parse(keys).and_then(|c| c.check().map(|_| c.to_string())).map_err(|p| format!("add {name}: {keys}: {p}"))?;
        clear_way(&mut t, &Owner::Custom(usize::MAX), &entry, replace)?;
        t.add_custom(name, &entry, run).map_err(|p| format!("add {name}: {p}"))?;
        done.push(format!("added {name} ({entry})"));
    }

    if done.is_empty() {
        return Err("nothing to change: give set, reset, add or remove".into());
    }
    t.user.save()?;
    let applied = match os_keybinds::reload() {
        Ok(()) => "Applied.".to_string(),
        Err(e) => format!("Saved, but Hyprland reported: {e}"),
    };
    ok(format!("{}. {applied}", done.join("; ")))
}
