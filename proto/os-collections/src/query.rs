//! Queries: which records, in what order, how many. The filter is a tile expression (os-genui
//! expr.rs) over one record, read as `data` ({id, created, updated, ts, …fields}); `now` is unix
//! seconds. `$today`, `$month` and `$year` stand for the local date as text ('2026-12-04',
//! '2026-12', '2026'), so a "this month" total stays true without the agent:
//!
//!   {"collection": "expenses", "where": "slice(data.date, 0, 7) == $month", "sort": "-date", "limit": 20}
//!
//! A query's result is what a `collection` source yields to its tile: {records (flat, sorted, cut to
//! the limit), count (matches before the limit), total (records in the collection), sum: {each
//! number field: its total over the matches}}.
use crate::expr::{self, Env, Expr};
use crate::schema::{Kind, Schema};
use crate::Record;
use serde_json::{json, Map, Value};
use std::cmp::Ordering;

/// Records a query returns by default and at most.
pub const LIMIT_DEFAULT: usize = 100;
pub const LIMIT_MAX: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub filter: Option<String>,
    /// A field (or id, created, updated); a leading `-` sorts descending. Default: newest first.
    pub sort: Option<String>,
    pub limit: Option<usize>,
}

/// The local clock a query reads.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub now: i64,
}

impl Clock {
    pub fn now() -> Clock {
        Clock { now: crate::now_secs() as i64 }
    }

    fn today_start(self) -> f64 {
        let day = crate::schema::local(self.now).date();
        day.and_hms_opt(0, 0, 0)
            .and_then(|t| t.and_local_timezone(chrono::Local).earliest())
            .map_or(0.0, |t| t.timestamp() as f64)
    }
}

impl Query {
    /// {where?, sort?, limit?} (a `collection` source or a collection_query call).
    pub fn from_json(v: &Value) -> Result<Query, String> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let limit = match v.get("limit").filter(|l| !l.is_null()) {
            None => None,
            Some(l) => Some(l.as_u64().filter(|n| *n >= 1).ok_or_else(|| format!("limit: a whole number from 1, got {l}"))? as usize),
        };
        Ok(Query { filter: text("where"), sort: text("sort"), limit })
    }

    /// The filter with `$today`, `$month` and `$year` filled in, parsed.
    fn parsed(&self, clock: Clock) -> Result<Option<Expr>, String> {
        let Some(src) = &self.filter else { return Ok(None) };
        let day = crate::schema::local(clock.now).date();
        let src = src
            .replace("$today", &format!("'{}'", day.format("%Y-%m-%d")))
            .replace("$month", &format!("'{}'", day.format("%Y-%m")))
            .replace("$year", &format!("'{}'", day.format("%Y")));
        expr::parse(&src).map(Some).map_err(|e| format!("where: {e}"))
    }

    fn sort_key(&self) -> (String, bool) {
        match self.sort.as_deref() {
            None => ("created".into(), true),
            Some(s) => match s.strip_prefix('-') {
                Some(f) => (f.trim().to_string(), true),
                None => (s.trim_start_matches('+').trim().to_string(), false),
            },
        }
    }

    /// Checks the query against a schema: the filter parses, the sort names a field.
    pub fn check(&self, schema: &Schema) -> Result<(), String> {
        self.parsed(Clock { now: 0 })?;
        let (field, _) = self.sort_key();
        if !crate::schema::RESERVED.contains(&field.as_str()) && schema.field(&field).is_none() {
            return Err(format!("sort: \"{field}\" is not a field of \"{}\" (fields: {})", schema.name, schema.names().join(", ")));
        }
        if self.limit.is_some_and(|n| n > LIMIT_MAX) {
            return Err(format!("limit: at most {LIMIT_MAX}"));
        }
        Ok(())
    }

    /// The matching records, sorted and cut to the limit, as a source's data (see the module doc).
    pub fn run(&self, schema: &Schema, records: &[Record], clock: Clock) -> Result<Value, String> {
        self.check(schema)?;
        let filter = self.parsed(clock)?;
        let env_now = clock.now as f64;
        let today = clock.today_start();
        let mut hits: Vec<Value> = records
            .iter()
            .map(Record::flat)
            .filter(|flat| match &filter {
                None => true,
                Some(e) => expr::eval(e, &Env { state: &Value::Null, data: flat, now: env_now, today }).is_ok_and(|v| expr::truthy(&v)),
            })
            .collect();
        let (field, desc) = self.sort_key();
        hits.sort_by(|a, b| {
            let (x, y) = (&a[&field], &b[&field]);
            let o = match (x.is_null(), y.is_null()) {
                // A missing value sorts last either way.
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                _ if desc => compare(x, y).reverse(),
                _ => compare(x, y),
            };
            // Ties: the order they were made in, newest first.
            o.then_with(|| compare(&b["created"], &a["created"]))
        });
        let mut sum = Map::new();
        for f in schema.fields.iter().filter(|f| f.kind == Kind::Number) {
            let total: f64 = hits.iter().filter_map(|h| h[&f.name].as_f64()).sum();
            sum.insert(f.name.clone(), expr::number(total).unwrap_or(Value::from(0)));
        }
        let count = hits.len();
        hits.truncate(self.limit.unwrap_or(LIMIT_DEFAULT).min(LIMIT_MAX));
        Ok(json!({ "records": hits, "count": count, "total": records.len(), "sum": sum }))
    }
}

/// Numbers by value, text by its characters, booleans false first.
fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64().partial_cmp(&y.as_f64()).unwrap_or(Ordering::Equal),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (x, y) => expr::text(x).to_lowercase().cmp(&expr::text(y).to_lowercase()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::parse_fields;

    fn schema() -> Schema {
        Schema { name: "expenses".into(), created: 0, fields: parse_fields(&json!([
            {"name": "amount", "type": "number"}, {"name": "note", "type": "text"}, {"name": "date", "type": "date"}])).unwrap() }
    }

    fn rec(id: &str, created: u64, fields: Value) -> Record {
        Record { id: id.into(), created, updated: created, fields: fields.as_object().cloned().unwrap() }
    }

    #[test]
    fn filters_sort_limit_and_sums() {
        let list = vec![
            rec("a", 10, json!({"amount": 12, "note": "lunch", "date": "2026-11-30"})),
            rec("b", 20, json!({"amount": 40, "note": "books", "date": "2026-12-02"})),
            rec("c", 30, json!({"amount": 8.5, "note": "Coffee", "date": "2026-12-03"})),
            rec("d", 40, json!({"note": "no amount", "date": "2026-12-04"})),
        ];
        let clock = Clock { now: 1_796_000_000 }; // 2026-12-01 or so; $month is tested below with a fixed text
        let ids = |v: &Value| v["records"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let all = Query::default().run(&schema(), &list, clock).unwrap();
        assert_eq!(ids(&all), ["d", "c", "b", "a"], "newest first by default");
        assert_eq!((all["count"].clone(), all["total"].clone(), all["sum"]["amount"].clone()), (json!(4), json!(4), json!(60.5)));
        let q = Query { filter: Some("data.amount > 10".into()), sort: Some("amount".into()), limit: None };
        let big = q.run(&schema(), &list, clock).unwrap();
        assert_eq!(ids(&big), ["a", "b"]);
        assert_eq!(big["sum"]["amount"], json!(52));
        let dec = Query { filter: Some("slice(data.date, 0, 7) == '2026-12'".into()), sort: Some("note".into()), limit: Some(2) };
        let r = dec.run(&schema(), &list, clock).unwrap();
        assert_eq!((ids(&r), r["count"].clone()), (vec!["b".to_string(), "c".to_string()], json!(3)), "text sorts without case; count is before the limit");
        let missing_last = Query { sort: Some("-amount".into()), ..Default::default() }.run(&schema(), &list, clock).unwrap();
        assert_eq!(ids(&missing_last), ["b", "a", "c", "d"]);
        assert_eq!(r["records"][0]["ts"], json!(20), "ts is when the record was made (today() reads it)");
    }

    #[test]
    fn date_words_and_bad_queries() {
        let clock = Clock { now: 1_796_000_000 };
        let month = crate::schema::local(clock.now).date().format("%Y-%m").to_string();
        let list = vec![rec("a", 1, json!({"date": format!("{month}-01")})), rec("b", 2, json!({"date": "1999-01-01"}))];
        let q = Query { filter: Some("slice(data.date, 0, 7) == $month".into()), ..Default::default() };
        assert_eq!(q.run(&schema(), &list, clock).unwrap()["count"], json!(1));
        assert!(Query { sort: Some("colour".into()), ..Default::default() }.check(&schema()).unwrap_err().contains("not a field"));
        assert!(Query { filter: Some("data.amount >".into()), ..Default::default() }.check(&schema()).unwrap_err().starts_with("where:"));
        assert!(Query::from_json(&json!({"limit": 0})).is_err());
        assert_eq!(Query::from_json(&json!({"where": " ", "sort": "-date", "limit": 5})).unwrap(), Query { filter: None, sort: Some("-date".into()), limit: Some(5) });
    }
}
