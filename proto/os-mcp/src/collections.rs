//! Collections (os-collections): named, typed record stores under ~/.local/share/os/collections that
//! tiles share with each other and with the agent. The tools make one, read it, add or change a
//! record and delete one; the activity ledger (os-shell ledger.rs) can undo the writes. Tiles bind to a
//! collection with a `collection` source, save into one from a Form (to:"@name") and change records
//! with insert/update/delete operations; render_ui checks all of that against the schema here.
use crate::registry::{arg, object, ok, opt, Outcome, Tool};
use os_collections::schema::parse_fields as parse_fields_value;
use os_collections::{Clock, Kind, Query, Schema, Store};
use serde_json::{json, Map, Value};

/// Records collection_query returns by default and at most.
const QUERY_DEFAULT: usize = 20;
const QUERY_MAX: usize = 200;

/// The render_ui paragraph on collections, with the worked example of two tiles sharing one.
pub const BRIEF: &str = "COLLECTIONS: data that outlives a tile or is shared by several (expenses, habits, reading list, \
contacts) goes in a collection, not in a tile's state: collection_create first (typed fields), then tiles bind to it. \
Source {\"collection\": \"expenses\", \"where\": \"slice(data.date, 0, 7) == $month\", \"sort\": \"-date\", \"limit\": 20} \
yields {records, count, total, sum: {<number field>: total}} and updates whenever anyone writes it (where reads the record \
as data; $today $month $year are the local date). A Form saves into it with to:\"@expenses\" (field keys = field \
names); a Records lists it with collection + items:\"{{records}}\" (x deletes, load edits); ops insert, update and \
delete write it from any key. Example, two tiles on one collection:\n\
1) expense-add: {\"type\":\"Form\",\"props\":{\"key\":\"entry\",\"to\":\"@expenses\"},\"children\":[{\"type\":\"Input\",\"props\":{\"key\":\"amount\",\"placeholder\":\"Amount\"}},{\"type\":\"Input\",\"props\":{\"key\":\"note\",\"placeholder\":\"What for\"}}]}\n\
2) expense-month, source {\"collection\":\"expenses\",\"where\":\"slice(data.date, 0, 7) == $month\"}: {\"type\":\"Metric\",\"props\":{\"key\":\"total\",\"label\":\"This month\",\"value\":\"{{sum.amount}}\",\"unit\":\"TRY\"}}\n\
(collection_create expenses with amount number required, note text, date date default today.)";

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "collection_create",
        describe: || {
            "Makes a collection: a typed record store tiles and you share (expenses, habits, contacts). Field \
             types: text, number, bool, date, datetime, enum(a,b), ref(collection); required and default \
             (today, now) optional. Called again it adds fields (types never change)."
                .into()
        },
        schema: || {
            object(
                json!({
                    "name": { "type": "string", "description": "a-z, 0-9, _ and -, e.g. expenses" },
                    "fields": {
                        "type": "array",
                        "description": "[{name, type, required?, default?, values? (enum), collection? (ref)}]",
                        "items": { "type": "object" }
                    }
                }),
                &["name", "fields"],
            )
        },
        run: create,
    },
    Tool {
        name: "collection_query",
        describe: || {
            "Reads a collection's records: where (an expression over one record as data, e.g. \"data.amount > \
             100\"; $today $month $year), sort (a field, -field for descending; default newest first), limit \
             (default 20). Without name it lists the collections with their fields and counts."
                .into()
        },
        schema: || {
            object(
                json!({
                    "name": { "type": "string" },
                    "where": { "type": "string" },
                    "sort": { "type": "string" },
                    "limit": { "type": "integer", "description": "1 to 200" }
                }),
                &[],
            )
        },
        run: query,
    },
    Tool {
        name: "collection_upsert",
        describe: || {
            "Adds a record to a collection, or changes one when record has the id of an existing record (only \
             the fields given change; null clears one). Checked against the schema. Undoable from the \
             activity ledger."
                .into()
        },
        schema: || {
            object(
                json!({
                    "name": { "type": "string" },
                    "record": { "type": "object", "description": "the fields, e.g. {\"amount\": 12.5, \"note\": \"lunch\"}; add \"id\" to change that record" }
                }),
                &["name", "record"],
            )
        },
        run: upsert,
    },
    Tool {
        name: "collection_delete",
        describe: || "Deletes one record of a collection by id. Undoable from the activity ledger.".into(),
        schema: || object(json!({ "name": { "type": "string" }, "id": { "type": "string" } }), &["name", "id"]),
        run: delete,
    },
];

/// Makes a collection with these fields unless it has them already (kits.rs: a data kit on a collection).
pub fn ensure(name: &str, fields: &Value) -> Result<(), String> {
    let fields = parse_fields_value(fields)?;
    Store::open().create(name, &fields).map(|_| ())
}

thread_local! {
    /// Collections a kit is about to make or widen: the tile is checked against them before anything
    /// is written (`with_planned`).
    static PLANNED: std::cell::RefCell<Vec<Schema>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Runs `f` (a tile's checks) as if the collection `planned` ({name, fields}, a kit's `_collection`)
/// already had these fields; nothing is written. `ensure` makes it once the tile is valid.
pub fn with_planned<T>(planned: Option<&Value>, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let Some(c) = planned else { return f() };
    let schema = Store::open().plan(c["name"].as_str().unwrap_or(""), &parse_fields_value(&c["fields"])?)?.schema;
    PLANNED.with(|p| p.borrow_mut().push(schema));
    let out = f();
    PLANNED.with(|p| p.borrow_mut().pop());
    out
}

/// A collection's schema, a planned one first.
fn schema_of(store: &Store, name: &str) -> Result<Schema, String> {
    PLANNED.with(|p| p.borrow().iter().rev().find(|s| s.name == name).cloned()).map_or_else(|| store.schema(name), Ok)
}

fn create(args: &Value) -> Outcome {
    let name = arg(args, "name");
    let fields = parse_fields_value(opt(args, "fields").unwrap_or(&Value::Null))?;
    let c = Store::open().create(name, &fields)?;
    let head = if c.new {
        format!("Made collection \"{name}\"")
    } else if c.changed.is_empty() {
        format!("\"{name}\" already has these fields; nothing changed")
    } else {
        format!("Changed \"{name}\" ({})", c.changed.join(", "))
    };
    ok(format!("{head}: {} (* required). Tiles bind to it with source {{\"collection\": \"{name}\"}}.", c.schema.describe()))
}

fn query(args: &Value) -> Outcome {
    let store = Store::open();
    let name = arg(args, "name");
    if name.is_empty() {
        let list = store.list();
        if list.is_empty() {
            return ok("No collections yet.");
        }
        let rows: Vec<String> = list.iter().map(|i| format!("- {} ({} records): {}", i.schema.name, i.count, i.schema.describe())).collect();
        return ok(rows.join("\n"));
    }
    let mut q = Query::from_json(args)?;
    q.limit = Some(q.limit.unwrap_or(QUERY_DEFAULT).min(QUERY_MAX));
    let v = store.query(name, &q, Clock::now())?;
    let records = v["records"].as_array().cloned().unwrap_or_default();
    let sums: Vec<String> = v["sum"].as_object().into_iter().flatten().map(|(k, s)| format!("{k} {s}")).collect();
    let mut out = format!("{} of {} records match", v["count"], v["total"]);
    if !sums.is_empty() {
        out.push_str(&format!("; sum: {}", sums.join(", ")));
    }
    if records.len() < v["count"].as_u64().unwrap_or(0) as usize {
        out.push_str(&format!("; showing {}", records.len()));
    }
    for r in records {
        out.push('\n');
        out.push_str(&r.to_string());
    }
    ok(out)
}

fn upsert(args: &Value) -> Outcome {
    let name = arg(args, "name");
    let mut fields: Map<String, Value> = opt(args, "record").and_then(Value::as_object).cloned().ok_or("record: an object of fields")?;
    let id = match fields.remove("id") {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::Null) | None => None,
        Some(other) => return Err(format!("record.id: {other} is not a record id")),
    };
    for k in ["created", "updated", "ts"] {
        fields.remove(k);
    }
    let saved = Store::open().upsert(name, id.as_deref(), &fields)?;
    let what = if saved.before.is_some() { "Changed" } else { "Added" };
    ok(format!("{what} record {} in \"{name}\": {}", saved.record.id, Value::Object(saved.record.fields)))
}

fn delete(args: &Value) -> Outcome {
    let (name, id) = (arg(args, "name"), arg(args, "id"));
    let gone = Store::open().delete(name, id)?;
    ok(format!("Deleted record {} from \"{name}\": {}", gone.id, Value::Object(gone.fields)))
}

/// A `collection` source: the collection exists and the query fits its schema. Returns lint lines.
pub fn check_source(src: &Value) -> Result<Vec<String>, String> {
    let name = src["collection"].as_str().ok_or("source.collection: a collection name")?;
    let schema = schema_of(&Store::open(), name).map_err(|e| format!("source.collection: {e}"))?;
    let q = Query::from_json(src).map_err(|e| format!("source: {e}"))?;
    q.check(&schema).map_err(|e| format!("source: {e}"))?;
    let mut lints = Vec::new();
    if let Some(m) = src.as_object() {
        for k in m.keys().filter(|k| !["collection", "where", "sort", "limit", "every"].contains(&k.as_str())) {
            lints.push(format!("SOURCE {k} ignored (a collection source takes where, sort and limit)"));
        }
        if m.contains_key("every") {
            lints.push("SOURCE EVERY ignored: a collection source updates when the collection changes".into());
        }
    }
    Ok(lints)
}

/// A `collection` source's data now (what the shell will bind).
pub fn fetch(src: &Value) -> Result<Value, String> {
    let name = src["collection"].as_str().unwrap_or("");
    let store = Store::open();
    Query::from_json(src)?.run(&schema_of(&store, name)?, &store.records(name)?, Clock::now())
}

/// Checks a tile's trees against the collections they use: Forms that save into one, Records that list
/// one, operations that write one, and the tile's own collection source. Returns (errors, lints).
pub fn check_tile(trees: &[&Value], source: Option<&Value>) -> (Vec<String>, Vec<String>) {
    let mut c = Check { store: Store::open(), source: source.and_then(|s| s["collection"].as_str()).map(str::to_string), errors: Vec::new(), lints: Vec::new() };
    for (i, t) in trees.iter().enumerate() {
        c.walk(t, if i == 0 { "spec" } else { "detail" });
    }
    (c.errors, c.lints)
}

struct Check {
    store: Store,
    /// The collection the tile's source reads.
    source: Option<String>,
    errors: Vec<String>,
    lints: Vec<String>,
}

/// The fields of a form: the keys of the Input, Segmented, Toggle and Slider elements inside it.
fn form_fields<'a>(el: &'a Value, out: &mut Vec<(&'a str, &'a Value)>) {
    for c in el["children"].as_array().into_iter().flatten() {
        let ty = c["type"].as_str().unwrap_or("");
        match c["props"]["key"].as_str() {
            Some(k) if ["Input", "Segmented", "Toggle", "Slider", "Stepper", "Checklist"].contains(&ty) => out.push((k, c)),
            _ => form_fields(c, out),
        }
    }
}

impl Check {
    fn schema(&mut self, name: &str, at: &str) -> Option<Schema> {
        match schema_of(&self.store, name) {
            Ok(s) => Some(s),
            Err(e) => {
                self.errors.push(format!("{at}: {e}"));
                None
            }
        }
    }

    fn walk(&mut self, v: &Value, at: &str) {
        match v {
            Value::Object(m) => {
                match m.get("type").and_then(Value::as_str) {
                    Some("Form") => self.form(v, at),
                    Some("Records") => self.records(v, at),
                    _ => {}
                }
                self.op(m, at);
                for (k, x) in m {
                    self.walk(x, &format!("{at}.{k}"));
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    self.walk(x, &format!("{at}[{i}]"));
                }
            }
            _ => {}
        }
    }

    fn form(&mut self, el: &Value, at: &str) {
        let Some(name) = el["props"]["to"].as_str().and_then(|t| t.strip_prefix('@')) else { return };
        let Some(schema) = self.schema(name, &format!("{at}.props.to")) else { return };
        let mut fields = Vec::new();
        form_fields(el, &mut fields);
        for (key, c) in &fields {
            let Some(f) = schema.field(key) else {
                self.errors.push(format!("{at}: field key \"{key}\" is not in \"{name}\" (fields: {})", schema.names().join(", ")));
                continue;
            };
            // A Segmented's options are values the field must take.
            if let (Kind::Enum(values), Some(opts)) = (&f.kind, c["props"]["options"].as_array()) {
                for o in opts.iter().filter_map(Value::as_str).filter(|o| !values.iter().any(|v| v.eq_ignore_ascii_case(o))) {
                    self.errors.push(format!("{at}: option \"{o}\" of {key} is not one of {}", values.join(", ")));
                }
            }
        }
        for f in schema.fields.iter().filter(|f| f.required && f.default.is_none()) {
            if !fields.iter().any(|(k, _)| *k == f.name) {
                self.errors.push(format!("{at}: \"{name}\" requires {}: add a field with key \"{}\"", f.name, f.name));
            }
        }
    }

    fn records(&mut self, el: &Value, at: &str) {
        let p = &el["props"];
        let Some(name) = p["collection"].as_str() else { return };
        let Some(schema) = self.schema(name, &format!("{at}.props.collection")) else { return };
        if !p["items"].as_str().is_some_and(|s| s.trim().starts_with("{{records")) {
            self.errors.push(format!("{at}: a Records of a collection shows its source's records: items \"{{{{records}}}}\""));
        }
        if self.source.as_deref() != Some(name) {
            self.errors.push(format!("{at}: the tile needs source {{\"collection\": \"{name}\"}} for these records"));
        }
        let known = |k: &str| schema.field(k).is_some() || os_collections::schema::RESERVED.contains(&k);
        for k in p["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|k| !known(k)) {
            self.lints.push(format!("RECORDS FIELD {at}: \"{k}\" is not in \"{name}\" (fields: {})", schema.names().join(", ")));
        }
        if let Some(check) = p["check"].as_str() {
            if schema.field(check).map(|f| &f.kind) != Some(&Kind::Bool) {
                self.errors.push(format!("{at}.props.check: \"{check}\" must be a bool field of \"{name}\""));
            }
        }
    }

    /// An operation that writes a collection: insert, update, delete, or submit to "@name".
    fn op(&mut self, m: &Map<String, Value>, at: &str) {
        let name = if let Some(to) = m.get("submit").and(m.get("to")).and_then(Value::as_str).and_then(|t| t.strip_prefix('@')) {
            to
        } else {
            match ["insert", "update", "delete"].iter().find_map(|k| m.get(*k).and_then(Value::as_str)) {
                Some(n) if m.contains_key("value") || m.contains_key("id") => n,
                _ => return,
            }
        };
        let Some(schema) = self.schema(name, at) else { return };
        let Some(value) = m.get("value").and_then(Value::as_object) else { return };
        for (k, v) in value {
            match schema.field(k) {
                None => self.errors.push(format!("{at}.value: \"{k}\" is not in \"{name}\" (fields: {})", schema.names().join(", "))),
                // Literal values are checked now; expressions when the key is pressed.
                Some(f) if !v.as_str().is_some_and(|s| s.trim_start().starts_with('=')) => {
                    if let Err(e) = f.check(v, 0) {
                        self.errors.push(format!("{at}.value: {e}"));
                    }
                }
                Some(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_are_checked_against_the_schema() {
        let dir = std::env::temp_dir().join(format!("os-mcp-coll-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::at(&dir);
        store.create("expenses", &parse_fields_value(&json!([{"name": "amount", "type": "number", "required": true}, {"name": "note", "type": "text"}, {"name": "kind", "type": "enum(food, rent)"}, {"name": "paid", "type": "bool"}])).unwrap()).unwrap();
        let mut c = Check { store, source: None, errors: Vec::new(), lints: Vec::new() };
        let form = json!({"type": "Form", "props": {"key": "e", "to": "@expenses"}, "children": [
            {"type": "Input", "props": {"key": "note"}}, {"type": "Input", "props": {"key": "colour"}},
            {"type": "Segmented", "props": {"key": "kind", "options": ["food", "fun"]}}]});
        c.walk(&form, "spec");
        let e = c.errors.join("\n");
        assert!(e.contains("\"colour\" is not in \"expenses\"") && e.contains("requires amount") && e.contains("option \"fun\""), "{e}");
        c.errors.clear();
        let list = json!({"type": "Records", "props": {"collection": "expenses", "fields": ["note", "ts", "size"], "check": "note"}});
        c.walk(&list, "spec");
        let e = c.errors.join("\n");
        assert!(e.contains("items") && e.contains("needs source") && e.contains("must be a bool"), "{e}");
        assert!(c.lints[0].contains("\"size\" is not in"), "{:?}", c.lints);
        c.errors.clear();
        c.source = Some("expenses".into());
        c.walk(&json!({"type": "Records", "props": {"collection": "expenses", "items": "{{records}}", "check": "paid"}}), "spec");
        c.walk(&json!({"type": "Button", "props": {"label": "Tip", "do": [{"insert": "expenses", "value": {"amount": "=state.n", "kind": "snacks"}}, {"delete": "ghosts", "id": "x"}]}}), "spec");
        let e = c.errors.join("\n");
        assert!(e.contains("\"snacks\" is not one of food, rent") && e.contains("no collection \"ghosts\"") && !e.contains("Records"), "{e}");
    }
}
