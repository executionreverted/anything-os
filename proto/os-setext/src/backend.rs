//! Reading and writing a row's value, and running its commands. Every command is an argv run without
//! a shell, with stdin closed, a time limit and a cap on what it prints; a set command gets the value
//! (already checked against the row: a choice is one of its options, a number is in range, text is one
//! line that does not start with '-') as its `{value}` argument.
use crate::policy::{self, Env};
use crate::{Bind, Format, Kind, Row};
use serde_json::{Map, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long a get/set/status command may take; actions get longer.
pub const TIMEOUT: Duration = Duration::from_secs(3);
pub const ACTION_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_OUT: usize = 64 * 1024;

/// A value from a control or from a file's `default`.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Bool(bool),
    Num(f64),
    Text(String),
}

impl Input {
    pub fn from_json(v: &Value) -> Input {
        match v {
            Value::Bool(b) => Input::Bool(*b),
            Value::Number(n) => Input::Num(n.as_f64().unwrap_or(0.0)),
            Value::String(s) => Input::Text(s.clone()),
            other => Input::Text(other.to_string()),
        }
    }
}

/// A scalar as the text a command or an ini file sees ("true", "5", "0.5", "auto").
pub fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

fn num(f: f64) -> Value {
    serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
}

/// Checks a value for a row and gives what is written. Errors are short and name the rule.
pub fn check(row: &Row, input: &Input) -> Result<Value, String> {
    match (&row.kind, input) {
        (Kind::Toggle { on, off }, Input::Bool(b)) => Ok(if *b { on.clone() } else { off.clone() }),
        (Kind::Toggle { on, off }, other) => {
            let t = match other {
                Input::Text(s) => s.clone(),
                Input::Num(n) => text_of(&num(*n)),
                Input::Bool(_) => unreachable!(),
            };
            [on, off].into_iter().find(|v| text_of(v) == t).cloned().ok_or_else(|| format!("\"{t}\" is neither {} nor {}", text_of(on), text_of(off)))
        }
        (Kind::Choice(opts), input) => {
            let t = match input {
                Input::Text(s) => s.clone(),
                Input::Num(n) => text_of(&num(*n)),
                Input::Bool(b) => b.to_string(),
            };
            opts.iter().find(|o| o.value == t).map(|o| Value::String(o.value.clone())).ok_or_else(|| format!("\"{t}\" is not one of the options"))
        }
        (Kind::Number { min, max, step, .. }, input) => {
            let n = match input {
                Input::Num(n) => *n,
                Input::Text(s) => s.trim().parse::<f64>().map_err(|_| format!("\"{s}\" is not a number"))?,
                Input::Bool(_) => return Err("a number".into()),
            };
            if !n.is_finite() || n < *min - 1e-9 || n > *max + 1e-9 {
                return Err(format!("{} is outside {}..{}", text_of(&num(n)), text_of(&num(*min)), text_of(&num(*max))));
            }
            let snapped = (((n - min) / step).round() * step + min).clamp(*min, *max);
            // Integral steps keep integers (a toml integer stays one).
            let integral = step.fract() == 0.0 && min.fract() == 0.0;
            Ok(if integral { Value::from(snapped.round() as i64) } else { num((snapped * 1e6).round() / 1e6) })
        }
        (Kind::Text | Kind::Path | Kind::Color, Input::Text(s)) => {
            let s = s.trim();
            if s.chars().count() > 500 || s.chars().any(char::is_control) {
                return Err("one line of at most 500 characters".into());
            }
            if s.starts_with('-') {
                return Err("may not start with '-'".into());
            }
            match &row.kind {
                Kind::Path if !s.is_empty() && !(s.starts_with('/') || s.starts_with("~/") || s == "~") => Err("a path starting with / or ~/".into()),
                Kind::Color if !color_ok(s) => Err("a colour like #3a7bd5".into()),
                _ => Ok(Value::String(s.to_string())),
            }
        }
        (Kind::Text | Kind::Path | Kind::Color, _) => Err("text".into()),
        _ => Err("this row has no value".into()),
    }
}

/// #rgb, #rrggbb or #rrggbbaa.
pub fn color_ok(s: &str) -> bool {
    s.strip_prefix('#').is_some_and(|h| matches!(h.len(), 3 | 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A toggle's state from a read value (None: neither on nor off).
pub fn as_bool(row: &Row, v: &Value) -> Option<bool> {
    match (&row.kind, &row.bind) {
        (_, Some(Bind::Unit(_))) => Some(matches!(v.as_str(), Some("enabled" | "enabled-runtime" | "linked" | "alias"))),
        (Kind::Toggle { on, off }, _) => {
            let t = text_of(v);
            if t == text_of(on) {
                Some(true)
            } else if t == text_of(off) {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    }
}

// ----- commands ------------------------------------------------------------------------------------

/// What a command printed and whether it succeeded.
pub struct Ran {
    pub ok: bool,
    pub out: String,
    pub err: String,
}

/// Runs an argv (program checked again: the machine may have changed since the file was read).
pub fn run(argv: &[String], timeout: Duration, env: &Env) -> Result<Ran, String> {
    let prog = policy::program(argv.first().map(String::as_str).unwrap_or(""), env)?;
    let mut child = Command::new(&prog)
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .current_dir(&env.home)
        .spawn()
        .map_err(|e| format!("{}: {e}", argv[0]))?;
    let pipe = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = r {
                let _ = r.take(MAX_OUT as u64).read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = pipe(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = pipe(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} took longer than {} s", argv[0], timeout.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(15)),
        }
    };
    Ok(Ran { ok: status.success(), out: out.join().unwrap_or_default(), err: err.join().unwrap_or_default() })
}

fn first_line(s: &str) -> String {
    let l = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut t: String = l.chars().filter(|c| !c.is_control()).take(160).collect();
    if l.chars().count() > 160 {
        t.push('…');
    }
    t
}

/// Runs an argv that must succeed; its first output line.
pub fn run_ok(argv: &[String], timeout: Duration, env: &Env) -> Result<String, String> {
    let r = run(argv, timeout, env)?;
    if r.ok {
        Ok(first_line(&r.out))
    } else {
        let why = first_line(&r.err);
        Err(if why.is_empty() { format!("{} failed", argv[0]) } else { why })
    }
}

fn argv(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// A status row's line: the first line the command prints, whatever its exit status (`systemctl
/// is-active` says "inactive" and exits 3); an error only when it prints nothing.
pub fn status(row: &Row, env: &Env) -> Result<String, String> {
    let Kind::Status { cmd, .. } = &row.kind else { return Err("not a status row".into()) };
    let r = run(cmd, TIMEOUT, env)?;
    match (first_line(&r.out), first_line(&r.err)) {
        (out, _) if !out.is_empty() => Ok(out),
        (_, err) if !err.is_empty() => Err(err),
        _ => Err(format!("{} printed nothing", cmd[0])),
    }
}

/// An action row's button: its output's first line.
pub fn action(row: &Row, env: &Env) -> Result<String, String> {
    match &row.kind {
        Kind::Action { run, .. } => run_ok(run, ACTION_TIMEOUT, env),
        _ => Err("not an action row".into()),
    }
}

// ----- GVariant (gsettings, dconf) -------------------------------------------------------------------

fn gvariant(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        other => text_of(other),
    }
}

/// Parses the scalar GVariant text gsettings and dconf print ("'dark'", "true", "uint32 5", "0.5").
pub fn parse_gvariant(s: &str) -> Option<Value> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let s = ["uint32 ", "int32 ", "uint64 ", "int64 ", "byte ", "uint16 ", "int16 ", "@s ", "@b "].iter().find_map(|p| s.strip_prefix(p)).unwrap_or(s);
    if let Some(inner) = s.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')).or_else(|| s.strip_prefix('"').and_then(|r| r.strip_suffix('"'))) {
        let mut out = String::new();
        let mut esc = false;
        for c in inner.chars() {
            if esc {
                out.push(c);
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else {
                out.push(c);
            }
        }
        return Some(Value::String(out));
    }
    match s {
        "true" => Some(Value::Bool(true)),
        "false" => Some(Value::Bool(false)),
        _ => s.parse::<f64>().ok().map(num).or_else(|| Some(Value::String(s.to_string()))),
    }
}

// ----- files ------------------------------------------------------------------------------------------

fn read_text(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn write_text(path: &Path, text: &str, env: &Env) -> Result<(), String> {
    policy::real_place_ok(path, &env.home)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = path.with_extension(format!("{}.os-tmp", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

fn json_get(root: &Value, field: &str) -> Option<Value> {
    field.split('.').try_fold(root, |v, k| v.get(k)).filter(|v| !v.is_null()).cloned()
}

fn json_set(root: &mut Value, field: &str, value: Value) -> Result<(), String> {
    let parts: Vec<&str> = field.split('.').collect();
    let mut at = root;
    for (i, k) in parts.iter().enumerate() {
        if !at.is_object() {
            if at.is_null() {
                *at = Value::Object(Map::new());
            } else {
                return Err(format!("{} is not an object", parts[..i].join(".")));
            }
        }
        let m = at.as_object_mut().expect("object");
        if i + 1 == parts.len() {
            m.insert(k.to_string(), value);
            return Ok(());
        }
        at = m.entry(k.to_string()).or_insert(Value::Null);
    }
    Ok(())
}

pub fn toml_item_to_json(item: &toml_edit::Item) -> Option<Value> {
    match item {
        toml_edit::Item::Value(v) => Some(toml_value_to_json(v)),
        toml_edit::Item::Table(t) => Some(Value::Object(t.iter().filter_map(|(k, i)| toml_item_to_json(i).map(|v| (k.to_string(), v))).collect())),
        toml_edit::Item::ArrayOfTables(a) => Some(Value::Array(a.iter().map(|t| Value::Object(t.iter().filter_map(|(k, i)| toml_item_to_json(i).map(|v| (k.to_string(), v))).collect())).collect())),
        toml_edit::Item::None => None,
    }
}

fn toml_value_to_json(v: &toml_edit::Value) -> Value {
    use toml_edit::Value as T;
    match v {
        T::String(s) => Value::String(s.value().clone()),
        T::Integer(i) => Value::from(*i.value()),
        T::Float(f) => num(*f.value()),
        T::Boolean(b) => Value::Bool(*b.value()),
        T::Datetime(d) => Value::String(d.value().to_string()),
        T::Array(a) => Value::Array(a.iter().map(toml_value_to_json).collect()),
        T::InlineTable(t) => Value::Object(t.iter().map(|(k, v)| (k.to_string(), toml_value_to_json(v))).collect()),
    }
}

pub fn json_to_toml_value(v: &Value) -> toml_edit::Value {
    match v {
        Value::Bool(b) => (*b).into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.into(),
            None => n.as_f64().unwrap_or(0.0).into(),
        },
        Value::String(s) => s.as_str().into(),
        Value::Array(a) => toml_edit::Value::Array(a.iter().map(json_to_toml_value).collect()),
        Value::Object(m) => toml_edit::Value::InlineTable(m.iter().map(|(k, v)| (k.as_str(), json_to_toml_value(v))).collect()),
        Value::Null => "".into(),
    }
}

fn toml_get(text: &str, field: &str) -> Result<Option<Value>, String> {
    let doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.message().to_string())?;
    let mut item = doc.as_item();
    for k in field.split('.') {
        match item.get(k) {
            Some(i) => item = i,
            None => return Ok(None),
        }
    }
    Ok(toml_item_to_json(item))
}

fn toml_set(text: &str, field: &str, value: &Value) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.message().to_string())?;
    let parts: Vec<&str> = field.split('.').collect();
    let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
    for k in &parts[..parts.len() - 1] {
        if table.get(k).is_none() {
            let mut t = toml_edit::Table::new();
            t.set_implicit(true);
            table.insert(k, toml_edit::Item::Table(t));
        }
        table = table.get_mut(k).and_then(|i| i.as_table_like_mut()).ok_or_else(|| format!("{k} is not a table"))?;
    }
    let last = parts[parts.len() - 1];
    // Keep the comment and spacing around an existing value.
    let mut new = json_to_toml_value(value);
    match table.get_mut(last) {
        Some(item) => {
            if let Some(old) = item.as_value() {
                *new.decor_mut() = old.decor().clone();
            }
            *item = toml_edit::Item::Value(new);
        }
        None => {
            table.insert(last, toml_edit::Item::Value(new));
        }
    }
    Ok(doc.to_string())
}

/// `section.key` (the last dot splits) or a top-level `key`.
fn ini_split(field: &str) -> (Option<&str>, &str) {
    match field.rsplit_once('.') {
        Some((s, k)) => (Some(s), k),
        None => (None, field),
    }
}

fn ini_line(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    if t.starts_with('#') || t.starts_with(';') || t.starts_with('[') {
        return None;
    }
    let (k, v) = t.split_once('=')?;
    Some((k.trim(), v.trim()))
}

fn ini_section(line: &str) -> Option<&str> {
    let t = line.trim();
    t.strip_prefix('[').and_then(|r| r.strip_suffix(']')).map(str::trim)
}

fn ini_get(text: &str, field: &str) -> Option<Value> {
    let (want, key) = ini_split(field);
    let mut sec: Option<&str> = None;
    let mut found = None;
    for line in text.lines() {
        if let Some(s) = ini_section(line) {
            sec = Some(s);
        } else if let Some((k, v)) = ini_line(line) {
            if sec == want && k == key {
                let v = v.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(v);
                found = Some(Value::String(v.to_string()));
            }
        }
    }
    found
}

/// Sets `key=value` in place (the last occurrence wins when reading, so the last one changes), or adds it
/// at the end of its section (top-level keys go before the first section).
fn ini_set(text: &str, field: &str, value: &str) -> String {
    let (want, key) = ini_split(field);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut sec: Option<String> = None;
    let mut last_match = None;
    let mut section_end = None;
    let mut first_section = None;
    for (i, line) in lines.iter().enumerate() {
        if let Some(s) = ini_section(line) {
            first_section.get_or_insert(i);
            sec = Some(s.to_string());
            continue;
        }
        let here = sec.as_deref() == want;
        if here && !line.trim().is_empty() {
            section_end = Some(i);
        }
        if let Some((k, _)) = ini_line(line) {
            if here && k == key {
                last_match = Some(i);
            }
        }
    }
    if let Some(i) = last_match {
        let lead = lines[i][..lines[i].find('=').unwrap_or(0)].to_string();
        lines[i] = format!("{lead}={value}");
        if lead.ends_with(' ') {
            lines[i] = format!("{lead}= {value}");
        }
    } else if let Some(s) = want {
        let header = lines.iter().position(|l| ini_section(l) == Some(s));
        match (header, section_end) {
            (Some(h), end) => lines.insert(end.unwrap_or(h).max(h) + 1, format!("{key}={value}")),
            (None, _) => {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(format!("[{s}]"));
                lines.push(format!("{key}={value}"));
            }
        }
    } else {
        let at = match (section_end, first_section) {
            (Some(e), _) => e + 1,
            (None, Some(f)) => f,
            (None, None) => lines.len(),
        };
        lines.insert(at, format!("{key}={value}"));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

// ----- read / write ------------------------------------------------------------------------------------

fn typed(row: &Row, v: Value) -> Value {
    match (&row.kind, &v) {
        (Kind::Number { .. }, Value::String(s)) => s.trim().parse::<f64>().ok().map(num).unwrap_or(v),
        _ => v,
    }
}

/// The row's current value (None: the backend has none; the row's `default` then shows).
pub fn read(row: &Row, env: &Env) -> Result<Option<Value>, String> {
    let v = match &row.bind {
        Some(Bind::File { path, format, field, .. }) => match read_text(path)? {
            None => None,
            Some(text) => match format {
                Format::Toml => toml_get(&text, field)?,
                Format::Json => json_get(&serde_json::from_str(&text).map_err(|e| format!("{}: {e}", crate::tilde(path, &env.home)))?, field),
                Format::Ini => ini_get(&text, field),
            },
        },
        Some(Bind::Command { get, .. }) => Some(Value::String(run_ok(get, TIMEOUT, env)?)).filter(|v| v.as_str() != Some("")),
        Some(Bind::Unit(u)) => {
            // "disabled" exits 1 but prints its state; no output at all means systemd could not answer.
            let r = run(&argv(&["systemctl", "--user", "is-enabled", u]), TIMEOUT, env)?;
            match (first_line(&r.out), first_line(&r.err)) {
                (out, _) if !out.is_empty() => Some(Value::String(out)),
                (_, err) => return Err(if err.is_empty() { format!("systemd does not know {u}") } else { err }),
            }
        }
        Some(Bind::Gsettings { schema, key }) => parse_gvariant(&run_ok(&argv(&["gsettings", "get", schema, key]), TIMEOUT, env)?),
        Some(Bind::Dconf(p)) => parse_gvariant(&run_ok(&argv(&["dconf", "read", p]), TIMEOUT, env)?),
        None => None,
    };
    Ok(v.map(|v| typed(row, v)))
}

/// Writes a value already passed through `check`.
pub fn write(row: &Row, value: &Value, env: &Env) -> Result<(), String> {
    match &row.bind {
        Some(Bind::File { path, format, field, .. }) => {
            let text = read_text(path)?.unwrap_or_default();
            let out = match format {
                Format::Toml => toml_set(&text, field, value)?,
                Format::Json => {
                    let mut root: Value = if text.trim().is_empty() { Value::Object(Map::new()) } else { serde_json::from_str(&text).map_err(|e| format!("{}: {e}", crate::tilde(path, &env.home)))? };
                    json_set(&mut root, field, value.clone())?;
                    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n"
                }
                Format::Ini => ini_set(&text, field, &text_of(value)),
            };
            write_text(path, &out, env)
        }
        Some(Bind::Command { set, .. }) => {
            let v = text_of(value);
            let args: Vec<String> = set.iter().map(|a| if a == "{value}" { v.clone() } else { a.clone() }).collect();
            run_ok(&args, TIMEOUT, env).map(|_| ())
        }
        Some(Bind::Unit(u)) => {
            let verb = if value == &Value::Bool(true) { "enable" } else { "disable" };
            run_ok(&argv(&["systemctl", "--user", verb, "--now", u]), ACTION_TIMEOUT, env).map(|_| ())
        }
        Some(Bind::Gsettings { schema, key }) => run_ok(&argv(&["gsettings", "set", schema, key, &gvariant(value)]), TIMEOUT, env).map(|_| ()),
        Some(Bind::Dconf(p)) => run_ok(&argv(&["dconf", "write", p, &gvariant(value)]), TIMEOUT, env).map(|_| ()),
        None => Err("this row has no value".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse, Ext};
    use serde_json::json;
    use std::path::PathBuf;

    struct Home(PathBuf);
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn home(tag: &str) -> (Home, Env) {
        let h = std::env::temp_dir().join(format!("setext-be-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        std::fs::create_dir_all(&h).unwrap();
        let env = Env { home: h.clone(), path: vec![PathBuf::from("/usr/bin")] };
        (Home(h), env)
    }

    fn ext(rows: Value, env: &Env) -> Ext {
        parse(&json!({"id": "t", "title": "T", "rows": rows}), false, env).unwrap()
    }

    #[test]
    fn checks_values() {
        let (_h, env) = home("check", );
        let x = ext(
            json!([
                {"key": "t", "label": "T", "type": "toggle", "on": "yes", "off": "no", "dconf": "/a/b"},
                {"key": "n", "label": "N", "type": "slider", "min": 0, "max": 100, "step": 5, "dconf": "/a/c"},
                {"key": "f", "label": "F", "type": "number", "min": 0, "max": 1, "step": 0.1, "dconf": "/a/d"},
                {"key": "c", "label": "C", "type": "choice", "options": ["a", "b"], "dconf": "/a/e"},
                {"key": "p", "label": "P", "type": "path", "dconf": "/a/f"},
                {"key": "k", "label": "K", "type": "color", "dconf": "/a/g"},
                {"key": "s", "label": "S", "type": "text", "dconf": "/a/h"}
            ]),
            &env,
        );
        let r = |k: &str| x.row(k).unwrap();
        assert_eq!(check(r("t"), &Input::Bool(true)), Ok(json!("yes")));
        assert_eq!(check(r("t"), &Input::Text("no".into())), Ok(json!("no")));
        assert!(check(r("t"), &Input::Text("maybe".into())).is_err());
        assert_eq!(check(r("n"), &Input::Num(42.0)), Ok(json!(40)));
        assert!(check(r("n"), &Input::Num(101.0)).is_err());
        assert_eq!(check(r("f"), &Input::Num(0.33)), Ok(json!(0.3)));
        assert_eq!(check(r("c"), &Input::Text("b".into())), Ok(json!("b")));
        assert!(check(r("c"), &Input::Text("z".into())).is_err());
        assert!(check(r("p"), &Input::Text("relative".into())).is_err());
        assert_eq!(check(r("p"), &Input::Text("~/Videos".into())), Ok(json!("~/Videos")));
        assert!(check(r("k"), &Input::Text("red".into())).is_err());
        assert!(check(r("k"), &Input::Text("#3a7bd5".into())).is_ok());
        assert!(check(r("s"), &Input::Text("--output=/etc".into())).unwrap_err().contains("'-'"));
        assert!(check(r("s"), &Input::Text("a\nb".into())).is_err());
        assert_eq!(as_bool(r("t"), &json!("yes")), Some(true));
        assert_eq!(as_bool(r("t"), &json!("other")), None);
    }

    #[test]
    fn ini_keeps_the_rest_of_the_file() {
        let text = "# mpv\nvolume=80\n\n[default]\nfs=yes\n";
        assert_eq!(ini_get(text, "volume"), Some(json!("80")));
        assert_eq!(ini_get(text, "default.fs"), Some(json!("yes")));
        assert_eq!(ini_get(text, "hwdec"), None);
        assert_eq!(ini_set(text, "volume", "100"), "# mpv\nvolume=100\n\n[default]\nfs=yes\n");
        assert_eq!(ini_set(text, "hwdec", "auto"), "# mpv\nvolume=80\nhwdec=auto\n\n[default]\nfs=yes\n");
        assert_eq!(ini_set(text, "default.fs", "no"), "# mpv\nvolume=80\n\n[default]\nfs=no\n");
        assert_eq!(ini_set(text, "default.ontop", "yes"), "# mpv\nvolume=80\n\n[default]\nfs=yes\nontop=yes\n");
        assert_eq!(ini_set(text, "extra.x", "1"), "# mpv\nvolume=80\n\n[default]\nfs=yes\n\n[extra]\nx=1\n");
        assert_eq!(ini_set("", "a", "1"), "a=1\n");
        assert_eq!(ini_set("[s]\nk = 1\n", "s.k", "2"), "[s]\nk = 2\n");
    }

    #[test]
    fn toml_and_json_files() {
        let (h, env) = home("files");
        let x = ext(
            json!([
                {"key": "a", "label": "A", "type": "toggle", "file": "~/.config/app/c.toml", "field": "ui.dark"},
                {"key": "b", "label": "B", "type": "slider", "min": 0, "max": 10, "file": "~/.config/app/c.toml", "field": "size"},
                {"key": "j", "label": "J", "type": "text", "file": "~/.config/app/c.json", "field": "user.name"}
            ]),
            &env,
        );
        let (a, b, j) = (x.row("a").unwrap(), x.row("b").unwrap(), x.row("j").unwrap());
        assert_eq!(read(a, &env), Ok(None));
        let path = h.0.join(".config/app/c.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "# my app\nsize = 3 # px\n").unwrap();
        write(a, &check(a, &Input::Bool(true)).unwrap(), &env).unwrap();
        write(b, &check(b, &Input::Num(7.0)).unwrap(), &env).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# my app\nsize = 7 # px\n"), "{text}");
        assert!(text.contains("[ui]\ndark = true"), "{text}");
        assert_eq!(read(a, &env), Ok(Some(json!(true))));
        assert_eq!(read(b, &env), Ok(Some(json!(7))));
        write(j, &json!("Ada"), &env).unwrap();
        assert_eq!(read(j, &env), Ok(Some(json!("Ada"))));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(h.0.join(".config/app/c.json")).unwrap()).unwrap();
        assert_eq!(v, json!({"user": {"name": "Ada"}}));
    }

    #[test]
    #[cfg(unix)]
    fn a_link_placed_later_is_refused_on_write() {
        let (h, env) = home("late");
        let x = ext(json!([{"key": "j", "label": "J", "type": "text", "file": "~/.config/app/c.json", "field": "x"}]), &env);
        std::fs::create_dir_all(h.0.join(".config/os")).unwrap();
        std::os::unix::fs::symlink(h.0.join(".config/os"), h.0.join(".config/app")).unwrap();
        assert!(write(x.row("j").unwrap(), &json!("v"), &env).unwrap_err().contains("leads to"));
        assert!(!h.0.join(".config/os/c.json").exists());
    }

    #[test]
    fn commands_get_the_value_as_one_argument() {
        let (_h, env) = home("cmd");
        let x = ext(
            json!([
                {"key": "c", "label": "C", "type": "text", "command": {"get": ["echo", "  hello world  "], "set": ["printf", "%s", "{value}"]}},
                {"key": "s", "label": "S", "type": "status", "status": ["echo", "v1.2"]},
                {"key": "slow", "label": "Slow", "type": "status", "status": ["sleep", "10"]},
                {"key": "bad", "label": "Bad", "type": "status", "status": ["false"]},
                {"key": "go", "label": "Go", "type": "action", "button": "Go", "run": ["echo", "done; rm -rf /"]}
            ]),
            &env,
        );
        let c = x.row("c").unwrap();
        assert_eq!(read(c, &env), Ok(Some(json!("hello world"))));
        assert!(write(c, &json!("a b; $(reboot)"), &env).is_ok());
        assert_eq!(status(x.row("s").unwrap(), &env), Ok("v1.2".into()));
        let t = Instant::now();
        assert!(status(x.row("slow").unwrap(), &env).unwrap_err().contains("longer"));
        assert!(t.elapsed() < Duration::from_secs(6));
        assert!(status(x.row("bad").unwrap(), &env).unwrap_err().contains("printed nothing"));
        assert_eq!(action(x.row("go").unwrap(), &env), Ok("done; rm -rf /".into()));
    }

    #[test]
    fn gvariant_text() {
        assert_eq!(parse_gvariant("'prefer-dark'"), Some(json!("prefer-dark")));
        assert_eq!(parse_gvariant("'it\\'s'"), Some(json!("it's")));
        assert_eq!(parse_gvariant("uint32 5"), Some(json!(5.0)));
        assert_eq!(parse_gvariant("true"), Some(json!(true)));
        assert_eq!(parse_gvariant(""), None);
        assert_eq!(gvariant(&json!("it's")), "'it\\'s'");
        assert_eq!(gvariant(&json!(3)), "3");
    }
}
