//! Notes tools: the user's second brain, the Markdown vault Obsidian, the note view (os-note) and the
//! vault tiles share (os-notes: ~/Notes, or the vault Obsidian has open). Paths are vault-relative and
//! cannot leave the vault. notes_write only creates a note or appends to one, never replaces text;
//! it asks the user first (opencode.json `os_notes_write`), like save_anywhere.
use crate::registry::{arg, object, ok, Outcome, Tool};
use os_notes::{Query, Vault};
use serde_json::{json, Value};

/// Text notes_read returns at most.
const READ_MAX: usize = 60_000;
/// Text one notes_write adds at most.
const WRITE_MAX: usize = 20_000;

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "notes_search",
        describe: || {
            "Searches the user's notes vault (their second brain: Markdown notes, also open in Obsidian). query: words, \
             a note with ANY of them is found (search a topic with its synonyms in both languages in one call); \
             pattern: a case-insensitive regex over the text; tag: notes with that #tag (nested tags count under \
             their parent); links_to: notes linking to that note. With nothing given it lists the newest notes. \
             Each hit gives the note's path, title, tags and the matching lines with their numbers."
                .into()
        },
        schema: || {
            object(
                json!({
                    "query": { "type": "string" },
                    "pattern": { "type": "string", "description": "case-insensitive regex" },
                    "tag": { "type": "string", "description": "a tag, with or without #" },
                    "links_to": { "type": "string", "description": "a note's name or vault path" },
                    "limit": { "type": "integer", "description": "default 15, at most 50" }
                }),
                &[],
            )
        },
        run: search,
    },
    Tool {
        name: "notes_read",
        describe: || {
            "Reads one note of the vault by its vault-relative path (\"Projects/Plan.md\"; .md may be left out; \
             \"today\" is today's daily note). Lines are numbered."
                .into()
        },
        schema: || object(json!({ "path": { "type": "string" } }), &["path"]),
        run: read,
    },
    Tool {
        name: "notes_write",
        describe: || {
            "Adds to the user's notes vault (the user is asked first): mode create writes a new note (never an \
             existing one), mode append adds text at the end of a note, making it when missing. path is \
             vault-relative (\"Ideas/Garden.md\"); \"today\" is today's daily note (Daily/YYYY-MM-DD.md). Write \
             Markdown in the user's language; link related notes with [[Note name]] and tag with #tag. File \
             durable reference knowledge here (a project's decisions, a recipe, a contact's details the user \
             gave); quick facts about the user belong in memory, dated items in the calendar (calendar_add), remind or day_note."
                .into()
        },
        schema: || {
            object(
                json!({
                    "path": { "type": "string" },
                    "text": { "type": "string" },
                    "mode": { "type": "string", "enum": ["create", "append"], "description": "default append" }
                }),
                &["path", "text"],
            )
        },
        run: write,
    },
    Tool {
        name: "notes_links",
        describe: || {
            "A note's links: the notes it links to ([[wikilinks]] and Markdown links; unresolved ones marked) and \
             its backlinks (the notes that link to it)."
                .into()
        },
        schema: || object(json!({ "path": { "type": "string" } }), &["path"]),
        run: links,
    },
];

fn vault() -> Result<Vault, String> {
    let v = Vault::open();
    if v.exists() {
        Ok(v)
    } else {
        Err(format!("The notes vault {} does not exist (the user removed it).", v.root.display()))
    }
}

/// "today" (or "daily") is today's daily note.
fn note_path(args: &Value) -> String {
    match arg(args, "path").trim() {
        "today" | "daily" => os_notes::today_rel(),
        p => p.to_string(),
    }
}

fn search(args: &Value) -> Outcome {
    let v = vault()?;
    let text = |k: &str| Some(arg(args, k).trim().to_string()).filter(|s| !s.is_empty());
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15).clamp(1, 50) as usize;
    let hits = v.search(&Query { words: arg(args, "query").to_string(), pattern: text("pattern"), tag: text("tag"), links_to: text("links_to"), limit })?;
    if hits.is_empty() {
        return ok("No note matches.");
    }
    let rows: Vec<String> = hits
        .iter()
        .map(|h| {
            let tags = if h.tags.is_empty() { String::new() } else { format!(" [{}]", h.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ")) };
            let lines: String = h.lines.iter().map(|(n, l)| format!("\n    {n}: {l}")).collect();
            format!("- {} \"{}\"{tags}{lines}", h.rel, h.title)
        })
        .collect();
    ok(rows.join("\n"))
}

fn read(args: &Value) -> Outcome {
    let v = vault()?;
    let rel = note_path(args);
    let text = v.read(&rel)?;
    let shown = v.rel(&v.path(&rel)?).unwrap_or(rel);
    let mut out = format!("{shown}\n");
    let mut size = 0;
    for (i, l) in text.lines().enumerate() {
        size += l.len() + 8;
        if size > READ_MAX {
            out.push_str(&format!("(cut at line {}: the note goes on)\n", i + 1));
            break;
        }
        out.push_str(&format!("{:>4}  {l}\n", i + 1));
    }
    ok(out)
}

fn write(args: &Value) -> Outcome {
    let v = vault()?;
    let rel = note_path(args);
    let text = arg(args, "text");
    if text.trim().is_empty() {
        return Err("text is empty".into());
    }
    if text.len() > WRITE_MAX {
        return Err(format!("text is {} KB; write at most {} KB at once", text.len() / 1024, WRITE_MAX / 1024));
    }
    match arg(args, "mode") {
        "create" => {
            let body = if text.ends_with('\n') { text.to_string() } else { format!("{text}\n") };
            let made = v.create(&rel, &body)?;
            ok(format!("Created {made} in the vault."))
        }
        "" | "append" => {
            let made = v.append(&rel, text)?;
            ok(format!("Added {} line(s) to {made}.", text.trim_end().lines().count()))
        }
        other => Err(format!("mode is create or append, not \"{other}\"")),
    }
}

fn links(args: &Value) -> Outcome {
    let v = vault()?;
    let l = v.links_of(&note_path(args))?;
    let out: Vec<String> = l.outgoing.iter().map(|t| match &t.rel {
        Some(r) if *r != t.name && format!("{}.md", t.name) != *r => format!("  {} -> {r}", t.name),
        Some(r) => format!("  {r}"),
        None => format!("  {} (no such note yet)", t.name),
    }).collect();
    let back: Vec<String> = l.backlinks.iter().map(|b| format!("  {b}")).collect();
    let none = || vec!["  none".to_string()];
    ok(format!(
        "{}\nLinks to:\n{}\nLinked from:\n{}",
        l.rel,
        if out.is_empty() { none() } else { out }.join("\n"),
        if back.is_empty() { none() } else { back }.join("\n")
    ))
}
