//! Bays (os-bay): an isolated, disposable copy of a repo per coding task. bay_discard asks the user first
//! (`os_bay_discard` in /etc/os/opencode.json); through `os-mcp tool` nobody asks.
use crate::registry::{arg, object, ok, Outcome, Tool};
use os_bay::bay::{self, CreateOpts, LandHow};
use serde_json::{json, Value};

/// The most of a diff a bay_diff result carries.
const DIFF_MAX: usize = 60_000;

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "bay_create",
        describe: || {
            "Makes a bay: an instant, isolated copy of a git repo (btrfs snapshot or reflink copy, so node_modules, \
             target/ and .env are already there) on its own branch bay/<name>. Use one for risky or parallel coding \
             work (a refactor, an experiment, a dependency upgrade, several agents on one repo) instead of editing \
             the user's checkout: work only inside the returned tree path, run commands there with \
             `os-bay run <name> -- <cmd>` (its own scope and sandbox), then bay_land for review. Not for a one-line fix \
             the user asked to make in place."
                .into()
        },
        schema: || {
            object(
                json!({
                    "repo": { "type": "string", "description": "any folder inside the git repo (absolute or ~/...)" },
                    "name": { "type": "string", "pattern": "^[a-z0-9][a-z0-9-]{0,47}$", "description": "optional; a-z 0-9 -, at most 48 (default: from the repo's name)" },
                    "intent": { "type": "string", "description": "one line: what the task is" }
                }),
                &["repo"],
            )
        },
        run: create,
    },
    Tool {
        name: "bay_list",
        describe: || "Lists the bays: name, tree path, origin repo, branch, state (ready, running, frozen, landed, closed), processes.".into(),
        schema: || object(json!({}), &[]),
        run: |_| ok(Value::Array(bay::list().iter().map(|b| os_bay::to_json(b, None)).collect()).to_string()),
    },
    Tool {
        name: "bay_status",
        describe: || "One bay in detail: its changes against the base commit, commits ahead, processes, the disk space it holds alone and the free space, warnings.".into(),
        schema: name_schema,
        run: |a| {
            let b = open(a)?;
            let s = bay::status(&b);
            ok(os_bay::to_json(&b, Some(&s)).to_string())
        },
    },
    Tool {
        name: "bay_diff",
        describe: || "A bay's whole change against its base as one patch (commits, edits and new files; ignored files left out). Long patches are cut; the result says so.".into(),
        schema: name_schema,
        run: |a| {
            let b = open(a)?;
            let p = bay::diff(&b)?;
            if p.is_empty() {
                return ok(format!("Bay {} has no changes.", b.meta.name));
            }
            ok(cut(&p, DIFF_MAX))
        },
    },
    Tool {
        name: "bay_land",
        describe: || {
            "Hands a bay's work back for the user's review, never merged: how \"branch\" (default) puts it in the origin \
             repo as branch bay/<name> without touching the user's checkout; \"patch\" writes a patch file in the bay's \
             folder. Tell the user where it is and how to review it."
                .into()
        },
        schema: || {
            object(
                json!({
                    "name": { "type": "string", "pattern": "^[a-z0-9][a-z0-9-]{0,47}$" },
                    "how": { "type": "string", "enum": ["branch", "patch"] }
                }),
                &["name"],
            )
        },
        run: |a| {
            let mut b = open(a)?;
            let how = match arg(a, "how") {
                "" | "branch" => LandHow::Branch,
                "patch" => LandHow::Patch(b.paths.dir.join("land.patch")),
                other => return Err(format!("how: {other:?} is not branch or patch")),
            };
            ok(bay::land(&mut b, how)?)
        },
    },
    Tool {
        name: "bay_discard",
        describe: || {
            "Deletes a bay for good: stops every process in it and deletes its copy and its uncommitted work (the user is \
             asked first). Land anything worth keeping first. Never for a bay another agent is working in."
                .into()
        },
        schema: name_schema,
        run: |a| {
            let b = open(a)?;
            bay::discard(&b.meta.name)?;
            ok(format!("Discarded bay {}.", b.meta.name))
        },
    },
];

fn name_schema() -> Value {
    object(json!({ "name": { "type": "string", "pattern": "^[a-z0-9][a-z0-9-]{0,47}$" } }), &["name"])
}

fn open(a: &Value) -> Result<bay::Bay, String> {
    let name = arg(a, "name");
    os_bay::name::validate(name)?;
    bay::open(name)
}

fn expand(p: &str) -> std::path::PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => os_bay::paths::home().join(rest),
        None if p == "~" => os_bay::paths::home(),
        None => std::path::PathBuf::from(p),
    }
}

fn create(a: &Value) -> Outcome {
    let repo = arg(a, "repo");
    if repo.is_empty() {
        return Err("repo is required".into());
    }
    let name = Some(arg(a, "name")).filter(|n| !n.is_empty()).map(str::to_string);
    let intent = Some(arg(a, "intent")).filter(|n| !n.is_empty()).map(str::to_string);
    let c = bay::create(CreateOpts { repo: expand(repo), name, harness: Some("os".into()), intent })?;
    let mut text = format!(
        "Bay {} is ready on branch {} ({}).\ntree: {}\nWork only in the tree. Run commands with: os-bay run {} -- <cmd>",
        c.meta.name,
        c.meta.branch,
        c.meta.backend.word(),
        c.tree.display(),
        c.meta.name
    );
    for w in &c.warnings {
        text.push_str(&format!("\nnote: {w}"));
    }
    ok(text)
}

/// At most `max` bytes, cut at a char boundary, with a note.
fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[cut: {} of {} bytes shown; run `os-bay diff <name>` for all of it]", &s[..end], end, s.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_are_objects_with_known_required_keys() {
        let names: Vec<&str> = TOOLS.iter().map(|t| t.name).collect();
        assert_eq!(names, ["bay_create", "bay_list", "bay_status", "bay_diff", "bay_land", "bay_discard"]);
        for t in TOOLS {
            let s = (t.schema)();
            assert_eq!(s["type"], "object", "{}", t.name);
            let props = s["properties"].as_object().unwrap();
            for r in s["required"].as_array().unwrap() {
                assert!(props.contains_key(r.as_str().unwrap()), "{}: required {r} is not a property", t.name);
            }
            assert!((t.describe)().len() > 40, "{}", t.name);
        }
        let req = |n: &str| (TOOLS.iter().find(|t| t.name == n).unwrap().schema)()["required"].clone();
        assert_eq!(req("bay_create"), json!(["repo"]));
        assert_eq!(req("bay_discard"), json!(["name"]));
        assert_eq!(req("bay_list"), json!([]));
        assert_eq!((TOOLS[4].schema)()["properties"]["how"]["enum"], json!(["branch", "patch"]));
    }

    #[test]
    fn name_pattern_matches_os_bay_rules() {
        // The schema's pattern and os-bay's validation agree on these.
        for (n, good) in [("fix-1", true), ("a", true), ("-x", false), ("Fix", false), ("a_b", false)] {
            let pat_ok = n.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && n.len() <= 48;
            assert_eq!(pat_ok, good, "{n}");
            assert_eq!(os_bay::name::validate(n).is_ok(), good, "{n}");
        }
    }

    #[test]
    fn descriptions_say_when_to_use_a_bay() {
        let d = (TOOLS[0].describe)();
        assert!(d.contains("risky") && d.contains("parallel"));
        assert!((TOOLS[5].describe)().contains("asked first"));
    }

    #[test]
    fn discard_asks_in_the_shipped_permission_config() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/etc/os/opencode.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(v["permission"]["os_bay_discard"], "ask");
    }

    #[test]
    fn bad_names_are_refused_before_touching_anything() {
        for n in ["", "../x", "A", "-rf"] {
            assert!(open(&json!({ "name": n })).is_err(), "{n}");
        }
    }

    #[test]
    fn long_diffs_are_cut() {
        assert_eq!(cut("abc", 10), "abc");
        let c = cut(&"é".repeat(10), 5);
        assert!(c.starts_with("éé\n[cut: 4 of 20 bytes"));
    }
}
