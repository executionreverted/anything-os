//! A collection's schema: its fields, their types, which are required and their defaults; and how a
//! value given for a field is checked and normalised before it is stored.
//!
//!   {"name": "amount", "type": "number", "required": true}
//!   {"name": "category", "type": "enum", "values": ["food", "rent"], "default": "food"}  ("enum(food,rent)")
//!   {"name": "payer", "type": "ref", "collection": "people"}                            ("ref(people)")
//!   {"name": "day", "type": "date", "default": "today"}   {"name": "at", "type": "datetime", "default": "now"}
//!
//! Values are normalised: numbers from numeric text ("12,5" too), booleans from yes/no words, dates as
//! YYYY-MM-DD and datetimes as YYYY-MM-DDTHH:MM:SS (local time), enum values to their declared spelling.
use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Map, Value};

/// Fields a collection has at most.
pub const FIELDS_MAX: usize = 32;
/// The longest text value.
pub const TEXT_MAX: usize = 2000;
const ENUM_MAX: usize = 50;
/// Names a record has of its own: no field may take them.
pub const RESERVED: [&str; 4] = ["id", "created", "updated", "ts"];

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Text,
    Number,
    Bool,
    Date,
    Datetime,
    Enum(Vec<String>),
    /// The id of a record in another collection.
    Ref(String),
}

impl Kind {
    pub fn name(&self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Number => "number",
            Kind::Bool => "bool",
            Kind::Date => "date",
            Kind::Datetime => "datetime",
            Kind::Enum(_) => "enum",
            Kind::Ref(_) => "ref",
        }
    }

    /// "number", "enum(food, rent)", "ref(people)": how the agent and Settings read it.
    pub fn describe(&self) -> String {
        match self {
            Kind::Enum(v) => format!("enum({})", v.join(", ")),
            Kind::Ref(c) => format!("ref({c})"),
            other => other.name().to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub required: bool,
    pub default: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Schema {
    pub name: String,
    pub fields: Vec<Field>,
    pub created: u64,
}

/// A collection name: 1..40 of a-z, 0-9, _ and -, starting with a letter or digit.
pub fn check_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= 40
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if ok {
        Ok(())
    } else {
        Err(format!("\"{name}\" is not a collection name (1 to 40 of a-z, 0-9, _ and -, e.g. \"expenses\")"))
    }
}

/// A field name: the state-key rule of tiles (letters, digits, _ and -), not one of [`RESERVED`].
fn check_field_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !name.starts_with('-');
    if !ok {
        return Err(format!("field \"{name}\": 1 to 40 letters, digits, _ and -"));
    }
    if RESERVED.contains(&name) {
        return Err(format!("field \"{name}\": id, created, updated and ts belong to every record already"));
    }
    Ok(())
}

impl Field {
    pub fn to_json(&self) -> Value {
        let mut v = json!({ "name": self.name, "type": self.kind.name() });
        match &self.kind {
            Kind::Enum(values) => v["values"] = json!(values),
            Kind::Ref(c) => v["collection"] = json!(c),
            _ => {}
        }
        if self.required {
            v["required"] = Value::Bool(true);
        }
        if let Some(d) = &self.default {
            v["default"] = d.clone();
        }
        v
    }

    /// A field as the agent or the schema file writes it.
    pub fn from_json(v: &Value) -> Result<Field, String> {
        let name = v["name"].as_str().unwrap_or("").trim().to_string();
        check_field_name(&name)?;
        let raw = v["type"].as_str().unwrap_or("text").trim();
        let ty = raw.to_ascii_lowercase();
        // enum(...) and ref(...) keep the spelling inside the brackets.
        let inner = |prefix: &str| ty.starts_with(prefix).then(|| &raw[prefix.len()..]).and_then(|r| r.trim().strip_prefix('(')).and_then(|r| r.strip_suffix(')')).map(str::to_string);
        let kind = match ty.as_str() {
            "text" | "string" => Kind::Text,
            "number" | "integer" | "float" => Kind::Number,
            "bool" | "boolean" => Kind::Bool,
            "date" => Kind::Date,
            "datetime" => Kind::Datetime,
            "enum" => Kind::Enum(enum_values(&v["values"])?),
            "ref" => Kind::Ref(v["collection"].as_str().unwrap_or("").trim().to_string()),
            _ => match (inner("enum"), inner("ref")) {
                (Some(list), _) => Kind::Enum(enum_values(&Value::from(list.split(',').map(str::trim).collect::<Vec<_>>()))?),
                (_, Some(c)) => Kind::Ref(c.trim().to_string()),
                _ => return Err(format!("field \"{name}\": type \"{ty}\" is not one of text, number, bool, date, datetime, enum(a,b), ref(collection)")),
            },
        };
        if let Kind::Ref(c) = &kind {
            check_name(c).map_err(|e| format!("field \"{name}\": ref needs a collection: {e}"))?;
        }
        let mut f = Field { name, kind, required: v["required"].as_bool().unwrap_or(false), default: None };
        if let Some(d) = v.get("default").filter(|d| !d.is_null()) {
            // "today" and "now" stay words: they are read when a record is made.
            let keep = matches!((&f.kind, d.as_str()), (Kind::Date, Some("today")) | (Kind::Datetime, Some("now")));
            let value = if keep { d.clone() } else { f.check(d, 0).map_err(|e| format!("default: {e}"))?.unwrap_or(Value::Null) };
            f.default = Some(value).filter(|v| !v.is_null());
        }
        Ok(f)
    }

    /// Checks and normalises a value for this field at `now` (unix seconds). None: no value (null or
    /// empty text). A ref is checked for its form here; the store checks the record exists.
    pub fn check(&self, v: &Value, now: i64) -> Result<Option<Value>, String> {
        let name = &self.name;
        if v.is_null() || v.as_str().is_some_and(|s| s.trim().is_empty()) {
            return Ok(None);
        }
        let bad = |want: &str| Err(format!("{name}: {} is not {want}", short(v)));
        Ok(Some(match &self.kind {
            Kind::Text => {
                let s = match v {
                    Value::String(s) => s.trim().to_string(),
                    Value::Number(_) | Value::Bool(_) => v.to_string(),
                    _ => return bad("text"),
                };
                if s.chars().count() > TEXT_MAX {
                    return Err(format!("{name}: longer than {TEXT_MAX} characters"));
                }
                Value::String(s)
            }
            Kind::Number => match v {
                Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => v.clone(),
                Value::String(s) => match s.trim().replace(',', ".").parse::<f64>() {
                    Ok(x) if x.is_finite() => number(x),
                    _ => return bad("a number"),
                },
                _ => return bad("a number"),
            },
            Kind::Bool => match v {
                Value::Bool(_) => v.clone(),
                Value::Number(n) if n.as_f64() == Some(0.0) || n.as_f64() == Some(1.0) => Value::Bool(n.as_f64() == Some(1.0)),
                Value::String(s) => match s.trim().to_lowercase().as_str() {
                    "true" | "yes" | "on" | "1" | "evet" => Value::Bool(true),
                    "false" | "no" | "off" | "0" | "hayır" | "hayir" => Value::Bool(false),
                    _ => return bad("true or false"),
                },
                _ => return bad("true or false"),
            },
            Kind::Date => match v.as_str().map(str::trim) {
                Some("today") => Value::String(local(now).date().format("%Y-%m-%d").to_string()),
                Some(s) => match parse_date(s) {
                    Some(d) => Value::String(d.format("%Y-%m-%d").to_string()),
                    None => return bad("a date (YYYY-MM-DD)"),
                },
                None => return bad("a date (YYYY-MM-DD)"),
            },
            Kind::Datetime => {
                let t = match v {
                    Value::Number(n) => n.as_f64().filter(|x| *x > 0.0).map(|x| local(x as i64)),
                    Value::String(s) if s.trim() == "now" => Some(local(now)),
                    Value::String(s) => parse_datetime(s.trim()),
                    _ => None,
                };
                match t {
                    Some(t) => Value::String(t.format("%Y-%m-%dT%H:%M:%S").to_string()),
                    None => return bad("a date and time (YYYY-MM-DDTHH:MM)"),
                }
            }
            Kind::Enum(values) => {
                let s = match v {
                    Value::String(s) => s.trim().to_string(),
                    Value::Number(_) => v.to_string(),
                    _ => return bad("text"),
                };
                match values.iter().find(|x| x.to_lowercase() == s.to_lowercase()) {
                    Some(x) => Value::String(x.clone()),
                    None => return Err(format!("{name}: \"{s}\" is not one of {}", values.join(", "))),
                }
            }
            Kind::Ref(c) => match v.as_str().map(str::trim) {
                Some(id) if id_ok(id) => Value::String(id.to_string()),
                _ => return bad(&format!("a record id of \"{c}\"")),
            },
        }))
    }
}

fn enum_values(v: &Value) -> Result<Vec<String>, String> {
    let list: Vec<String> = v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect();
    if list.is_empty() || list.len() > ENUM_MAX || list.iter().any(|s| s.chars().count() > 40) {
        return Err(format!("enum needs 1 to {ENUM_MAX} values (\"values\": [\"a\", \"b\"]), each at most 40 characters"));
    }
    let mut out: Vec<String> = Vec::new();
    for s in list {
        if !out.iter().any(|x| x.to_lowercase() == s.to_lowercase()) {
            out.push(s);
        }
    }
    Ok(out)
}

/// A record id: 1..40 of letters, digits, _ and -.
pub fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 30 {
        format!("{}…", s.chars().take(30).collect::<String>())
    } else {
        s
    }
}

/// Unix seconds as local time.
pub fn local(secs: i64) -> NaiveDateTime {
    Local.timestamp_opt(secs, 0).single().map(|t| t.naive_local()).unwrap_or_default()
}

fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().or_else(|| NaiveDate::parse_from_str(s, "%d.%m.%Y").ok())
}

fn parse_datetime(s: &str) -> Option<NaiveDateTime> {
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&Local).naive_local());
    }
    let s = s.replace(' ', "T");
    ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"].iter().find_map(|f| NaiveDateTime::parse_from_str(&s, f).ok())
}

impl Schema {
    pub fn to_json(&self) -> Value {
        json!({ "name": self.name, "fields": self.fields.iter().map(Field::to_json).collect::<Vec<_>>(), "created": self.created })
    }

    pub fn from_json(v: &Value) -> Result<Schema, String> {
        let name = v["name"].as_str().unwrap_or("").to_string();
        check_name(&name)?;
        let fields = parse_fields(&v["fields"])?;
        Ok(Schema { name, fields, created: v["created"].as_u64().unwrap_or(0) })
    }

    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    pub fn names(&self) -> Vec<&str> {
        self.fields.iter().map(|f| f.name.as_str()).collect()
    }

    /// "amount number*, note text, category enum(food, rent)": the schema on one line (* required).
    pub fn describe(&self) -> String {
        self.fields.iter().map(|f| format!("{} {}{}", f.name, f.kind.describe(), if f.required { "*" } else { "" })).collect::<Vec<_>>().join(", ")
    }

    /// Checks the fields of a new record (`existing` None) or of a change to one (only the given
    /// fields; null clears one). Unknown fields, bad values and missing required fields are errors,
    /// all listed at once. Returns the normalised fields: for a new record with the defaults filled
    /// in; for a change, the record's fields after it.
    pub fn validate(&self, given: &Map<String, Value>, existing: Option<&Map<String, Value>>, now: i64) -> Result<Map<String, Value>, String> {
        let mut errors = Vec::new();
        for k in given.keys().filter(|k| self.field(k).is_none()) {
            errors.push(format!("{k}: no such field in \"{}\" (fields: {})", self.name, self.names().join(", ")));
        }
        let mut out = existing.cloned().unwrap_or_default();
        for f in &self.fields {
            let value = match (given.get(&f.name), existing) {
                (Some(v), _) => f.check(v, now),
                (None, Some(_)) => continue,
                (None, None) => match &f.default {
                    Some(d) => f.check(d, now),
                    None => Ok(None),
                },
            };
            match value {
                Ok(Some(v)) => {
                    out.insert(f.name.clone(), v);
                }
                Ok(None) if f.required => errors.push(format!("{}: required", f.name)),
                Ok(None) => {
                    out.remove(&f.name);
                }
                Err(e) => errors.push(e),
            }
        }
        if errors.is_empty() {
            Ok(out)
        } else {
            Err(errors.join("; "))
        }
    }

    /// This schema with `fields` added (or widened): new fields, more enum values, a new default or
    /// required flag. A field changing its type is refused: records already hold the old type.
    pub fn merged(&self, fields: &[Field]) -> Result<(Schema, Vec<String>), String> {
        let mut next = self.clone();
        let mut changed = Vec::new();
        for f in fields {
            match next.fields.iter_mut().find(|x| x.name == f.name) {
                None => {
                    next.fields.push(f.clone());
                    changed.push(format!("+{}", f.name));
                }
                Some(old) => {
                    let kind = match (&old.kind, &f.kind) {
                        (Kind::Enum(a), Kind::Enum(b)) => {
                            let mut all = a.clone();
                            all.extend(b.iter().filter(|x| !a.iter().any(|y| y.to_lowercase() == x.to_lowercase())).cloned());
                            Kind::Enum(all)
                        }
                        (a, b) if a == b => a.clone(),
                        (a, b) => {
                            return Err(format!(
                                "field \"{}\" is {} and cannot become {}: records already hold it. Add a new field instead",
                                f.name,
                                a.describe(),
                                b.describe()
                            ))
                        }
                    };
                    let new = Field { name: f.name.clone(), kind, required: f.required, default: f.default.clone() };
                    if *old != new {
                        *old = new;
                        changed.push(format!("~{}", f.name));
                    }
                }
            }
        }
        if next.fields.len() > FIELDS_MAX {
            return Err(format!("a collection has at most {FIELDS_MAX} fields"));
        }
        Ok((next, changed))
    }
}

/// The fields of a schema or a create call: a list of field objects (or {name: type} pairs).
pub fn parse_fields(v: &Value) -> Result<Vec<Field>, String> {
    let items: Vec<Value> = match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m
            .iter()
            .map(|(k, t)| {
                let mut o = match t {
                    Value::Object(o) => o.clone(),
                    Value::String(_) => Map::from_iter([("type".to_string(), t.clone())]),
                    _ => Map::new(),
                };
                o.insert("name".into(), json!(k));
                Value::Object(o)
            })
            .collect(),
        _ => return Err("fields: a list like [{\"name\": \"amount\", \"type\": \"number\", \"required\": true}]".into()),
    };
    if items.is_empty() || items.len() > FIELDS_MAX {
        return Err(format!("fields: 1 to {FIELDS_MAX}"));
    }
    let mut out: Vec<Field> = Vec::new();
    for (i, f) in items.iter().enumerate() {
        let f = Field::from_json(f).map_err(|e| format!("fields[{i}]: {e}"))?;
        if out.iter().any(|x| x.name == f.name) {
            return Err(format!("fields[{i}]: \"{}\" twice", f.name));
        }
        out.push(f);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(v: Value) -> Field {
        Field::from_json(&v).unwrap()
    }

    #[test]
    fn types_parse_long_and_short() {
        assert_eq!(f(json!({"name": "c", "type": "enum(food, rent)"})).kind, Kind::Enum(vec!["food".into(), "rent".into()]));
        assert_eq!(f(json!({"name": "c", "type": "enum", "values": ["a", "A", "b"]})).kind, Kind::Enum(vec!["a".into(), "b".into()]));
        assert_eq!(f(json!({"name": "p", "type": "ref(people)"})).kind, Kind::Ref("people".into()));
        assert!(Field::from_json(&json!({"name": "id", "type": "text"})).unwrap_err().contains("every record"));
        assert!(Field::from_json(&json!({"name": "x", "type": "blob"})).unwrap_err().contains("not one of"));
        assert!(Field::from_json(&json!({"name": "x", "type": "number", "default": "abc"})).is_err());
        assert_eq!(f(json!({"name": "d", "type": "date", "default": "today"})).default, Some(json!("today")));
        let fields = parse_fields(&json!({"amount": "number", "note": {"type": "text", "required": true}})).unwrap();
        assert_eq!((fields[0].kind.clone(), fields[1].required), (Kind::Number, true));
    }

    #[test]
    fn values_are_normalised() {
        let n = f(json!({"name": "n", "type": "number"}));
        assert_eq!(n.check(&json!("12,5"), 0).unwrap(), Some(json!(12.5)));
        assert_eq!(n.check(&json!(" 7 "), 0).unwrap(), Some(json!(7)));
        assert!(n.check(&json!("seven"), 0).unwrap_err().contains("not a number"));
        assert_eq!(n.check(&json!(""), 0).unwrap(), None);
        let b = f(json!({"name": "b", "type": "bool"}));
        assert_eq!(b.check(&json!("yes"), 0).unwrap(), Some(json!(true)));
        let d = f(json!({"name": "d", "type": "date"}));
        assert_eq!(d.check(&json!("4.12.2026"), 0).unwrap(), Some(json!("2026-12-04")));
        assert!(d.check(&json!("2026-13-01"), 0).is_err());
        let t = f(json!({"name": "t", "type": "datetime"}));
        assert_eq!(t.check(&json!("2026-12-04 09:30"), 0).unwrap(), Some(json!("2026-12-04T09:30:00")));
        let e = f(json!({"name": "e", "type": "enum(Food, Rent)"}));
        assert_eq!(e.check(&json!("food"), 0).unwrap(), Some(json!("Food")));
        assert!(e.check(&json!("fun"), 0).unwrap_err().contains("one of Food, Rent"));
    }

    #[test]
    fn records_validate_against_the_schema() {
        let s = Schema { name: "expenses".into(), created: 0, fields: parse_fields(&json!([
            {"name": "amount", "type": "number", "required": true},
            {"name": "note", "type": "text"},
            {"name": "kind", "type": "enum(food, rent)", "default": "food"}])).unwrap() };
        let rec = s.validate(json!({"amount": "12"}).as_object().unwrap(), None, 0).unwrap();
        assert_eq!(Value::Object(rec.clone()), json!({"amount": 12, "kind": "food"}));
        let err = s.validate(json!({"note": "x", "colour": "red", "kind": "fun"}).as_object().unwrap(), None, 0).unwrap_err();
        assert!(err.contains("colour: no such field") && err.contains("amount: required") && err.contains("\"fun\" is not one of"), "{err}");
        let changed = s.validate(json!({"note": "lunch"}).as_object().unwrap(), Some(&rec), 0).unwrap();
        assert_eq!(Value::Object(changed), json!({"amount": 12, "kind": "food", "note": "lunch"}));
        assert!(s.validate(json!({"amount": null}).as_object().unwrap(), Some(&rec), 0).unwrap_err().contains("amount: required"));
    }

    #[test]
    fn schemas_grow_but_do_not_change_types() {
        let s = Schema { name: "x".into(), created: 0, fields: parse_fields(&json!([{"name": "a", "type": "number"}, {"name": "k", "type": "enum(x)"}])).unwrap() };
        let (next, changed) = s.merged(&parse_fields(&json!([{"name": "b", "type": "text"}, {"name": "k", "type": "enum(y)"}])).unwrap()).unwrap();
        assert_eq!(changed, vec!["+b", "~k"]);
        assert_eq!(next.field("k").unwrap().kind, Kind::Enum(vec!["x".into(), "y".into()]));
        assert!(s.merged(&parse_fields(&json!([{"name": "a", "type": "text"}])).unwrap()).unwrap_err().contains("cannot become text"));
        assert_eq!(Schema::from_json(&next.to_json()).unwrap(), next);
    }
}
