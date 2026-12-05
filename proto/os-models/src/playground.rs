//! The Chat tab is a playground for trying a model, not a chat app: a system prompt and the sampling
//! options that matter when comparing models (temperature, top_p, context, seed) go with each request
//! (/api/chat `options`), and the answer streams with its speed. Stop drops the connection; what had
//! arrived stays in the transcript.
use crate::ollama::ChatChunk;
use serde_json::{json, Map, Value};

/// The options of the next request; empty fields leave the model's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Options {
    pub system: String,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub num_ctx: Option<u64>,
    pub seed: Option<i64>,
}

impl Options {
    /// Parses the fields as typed ("" is the default; a comma works as the decimal point). The error
    /// is the i18n key of the field that is wrong.
    pub fn parse(system: &str, temperature: &str, top_p: &str, num_ctx: &str, seed: &str) -> Result<Options, &'static str> {
        fn num<T: std::str::FromStr>(s: &str, key: &'static str) -> Result<Option<T>, &'static str> {
            let s = s.trim().replace(',', ".");
            if s.is_empty() {
                Ok(None)
            } else {
                s.parse().map(Some).map_err(|_| key)
            }
        }
        let o = Options { system: system.trim().to_string(), temperature: num(temperature, "bad_temp")?, top_p: num(top_p, "bad_top_p")?, num_ctx: num(num_ctx, "bad_ctx")?, seed: num(seed, "bad_seed")? };
        o.check()?;
        Ok(o)
    }

    /// The same ranges as a model's saved settings (ollama::Settings::check).
    pub fn check(&self) -> Result<(), &'static str> {
        if self.temperature.is_some_and(|t| !(0.0..=2.0).contains(&t)) {
            return Err("bad_temp");
        }
        if self.top_p.is_some_and(|t| !(0.0..=1.0).contains(&t)) {
            return Err("bad_top_p");
        }
        if self.num_ctx.is_some_and(|c| !(256..=1_048_576).contains(&c)) {
            return Err("bad_ctx");
        }
        if self.system.chars().count() > 8000 {
            return Err("bad_system");
        }
        Ok(())
    }
}

/// The /api/chat body: the system prompt first, then the conversation, the options when any is set.
pub fn chat_body(model: &str, messages: &[(String, String)], o: &Options) -> Result<Value, String> {
    if !crate::names::model_ok(model) {
        return Err(format!("not a model name: {model}"));
    }
    o.check().map_err(str::to_string)?;
    let mut msgs: Vec<Value> = Vec::new();
    if !o.system.is_empty() {
        msgs.push(json!({ "role": "system", "content": o.system }));
    }
    msgs.extend(messages.iter().map(|(role, content)| json!({ "role": role, "content": content })));
    let mut body = json!({ "model": model, "messages": msgs, "stream": true });
    let mut opts = Map::new();
    if let Some(v) = o.temperature {
        opts.insert("temperature".into(), json!(v));
    }
    if let Some(v) = o.top_p {
        opts.insert("top_p".into(), json!(v));
    }
    if let Some(v) = o.num_ctx {
        opts.insert("num_ctx".into(), json!(v));
    }
    if let Some(v) = o.seed {
        opts.insert("seed".into(), json!(v));
    }
    if !opts.is_empty() {
        body["options"] = Value::Object(opts);
    }
    Ok(body)
}

/// One answer as it streams in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    pub text: String,
    pub done: bool,
    /// Stopped by the user before the end.
    pub stopped: bool,
    pub tps: Option<f64>,
    /// Tokens out.
    pub tokens: Option<u64>,
    pub error: Option<String>,
}

impl Stream {
    pub fn apply(&mut self, c: ChatChunk) {
        self.text.push_str(&c.text);
        if let Some(e) = c.eval {
            self.tps = Some(crate::ollama::tokens_per_sec(e));
            self.tokens = Some(e.0);
        }
        if let Some(e) = c.error {
            self.error = Some(e);
        }
    }

    /// The request is over: a stop is not an error, and what arrived stays.
    pub fn finish(&mut self, r: Result<(), String>) {
        match r {
            Err(e) if e == "cancelled" => self.stopped = true,
            Err(e) => {
                self.error.get_or_insert(e);
            }
            Ok(()) => {}
        }
        self.done = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ollama::{parse_chat_line, read_lines};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn options_as_typed() {
        assert_eq!(Options::parse("", "", "", "", ""), Ok(Options::default()));
        let o = Options::parse("  Be brief. ", "0,7", "0.9", "16384", "42").unwrap();
        assert_eq!(o, Options { system: "Be brief.".into(), temperature: Some(0.7), top_p: Some(0.9), num_ctx: Some(16384), seed: Some(42) });
        assert_eq!(Options::parse("", "hot", "", "", ""), Err("bad_temp"));
        assert_eq!(Options::parse("", "3", "", "", ""), Err("bad_temp"));
        assert_eq!(Options::parse("", "", "1.5", "", ""), Err("bad_top_p"));
        assert_eq!(Options::parse("", "", "", "100", ""), Err("bad_ctx"));
        assert_eq!(Options::parse("", "", "", "", "1.5"), Err("bad_seed"));
        assert_eq!(Options::parse(&"x".repeat(8001), "", "", "", ""), Err("bad_system"));
    }

    #[test]
    fn the_request_body() {
        let msgs = vec![("user".to_string(), "Hi".to_string())];
        let plain = chat_body("llama3.2:3b", &msgs, &Options::default()).unwrap();
        assert_eq!(plain, json!({ "model": "llama3.2:3b", "messages": [{ "role": "user", "content": "Hi" }], "stream": true }));
        let o = Options { system: "Be brief.".into(), temperature: Some(0.2), seed: Some(7), ..Default::default() };
        let b = chat_body("llama3.2:3b", &msgs, &o).unwrap();
        assert_eq!(b["messages"][0], json!({ "role": "system", "content": "Be brief." }));
        assert_eq!(b["messages"][1]["content"], "Hi");
        assert_eq!(b["options"], json!({ "temperature": 0.2, "seed": 7 }));
        assert!(chat_body("bad name", &msgs, &o).is_err());
        assert!(chat_body("m", &msgs, &Options { top_p: Some(2.0), ..Default::default() }).is_err());
    }

    const LINES: &str = "{\"message\":{\"content\":\"Hel\"},\"done\":false}\n{\"message\":{\"content\":\"lo\"},\"done\":false}\n{\"message\":{\"content\":\"\"},\"done\":true,\"eval_count\":298,\"eval_duration\":4799921000}\n";

    #[test]
    fn a_stream_to_its_end() {
        let mut s = Stream::default();
        let cancel = AtomicBool::new(false);
        let r = read_lines(LINES.as_bytes(), &cancel, |l| {
            let c = parse_chat_line(l).unwrap();
            let done = c.done;
            s.apply(c);
            !done
        });
        s.finish(r);
        assert_eq!((s.text.as_str(), s.done, s.stopped, s.tokens, s.error.clone()), ("Hello", true, false, Some(298), None));
        assert!((s.tps.unwrap() - 62.08).abs() < 0.1);
    }

    #[test]
    fn stop_keeps_what_arrived() {
        let mut s = Stream::default();
        let cancel = AtomicBool::new(false);
        let r = read_lines(LINES.as_bytes(), &cancel, |l| {
            s.apply(parse_chat_line(l).unwrap());
            // The user presses stop after the first piece.
            cancel.store(true, Ordering::Relaxed);
            true
        });
        s.finish(r);
        assert_eq!((s.text.as_str(), s.done, s.stopped, s.error.clone(), s.tps), ("Hel", true, true, None, None));
    }

    #[test]
    fn errors_end_the_stream() {
        let mut s = Stream::default();
        s.apply(parse_chat_line(r#"{"error":"model requires more system memory"}"#).unwrap());
        s.finish(Ok(()));
        assert_eq!(s.error.as_deref(), Some("model requires more system memory"));
        let mut s = Stream::default();
        s.finish(Err("connection reset".into()));
        assert!(s.done && !s.stopped && s.error.as_deref() == Some("connection reset"));
    }
}
