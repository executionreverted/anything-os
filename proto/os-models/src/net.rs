//! Every request this app makes goes through here, and only to three places: the local Ollama (or
//! llama-server) on the loopback address, ollama.com and huggingface.co. Redirects are not followed, so
//! a reply cannot send a request somewhere else.
use std::time::Duration;

/// The hosts a request may go to (https only for the web ones).
const WEB: [&str; 2] = ["ollama.com", "huggingface.co"];

/// Whether `url` may be requested: http://127.0.0.1 or http://localhost on any port, or https to
/// ollama.com / huggingface.co.
pub fn allowed(url: &str) -> bool {
    let host_of = |rest: &str| rest.split(['/', '?', '#']).next().unwrap_or("").to_string();
    if let Some(rest) = url.strip_prefix("http://") {
        let hp = host_of(rest);
        let host = hp.rsplit_once(':').filter(|(_, p)| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())).map_or(hp.as_str(), |(h, _)| h);
        return host == "127.0.0.1" || host == "localhost";
    }
    if let Some(rest) = url.strip_prefix("https://") {
        let host = host_of(rest);
        return WEB.contains(&host.as_str());
    }
    false
}

pub fn agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_millis(1500)).timeout(timeout).redirects(0).user_agent("os-models").build()
}

fn refuse(url: &str) -> String {
    format!("refused: {url} is not the local engine, ollama.com or huggingface.co")
}

/// GET returning the body as text.
pub fn get_text(url: &str, timeout: Duration) -> Result<String, String> {
    if !allowed(url) {
        return Err(refuse(url));
    }
    agent(timeout).get(url).call().map_err(short)?.into_string().map_err(|e| e.to_string())
}

/// GET returning JSON.
pub fn get_json(url: &str, timeout: Duration) -> Result<serde_json::Value, String> {
    let text = get_text(url, timeout)?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// A request with a JSON body; the reply as text.
pub fn send_json(method: &str, url: &str, body: &serde_json::Value, timeout: Duration) -> Result<String, String> {
    if !allowed(url) {
        return Err(refuse(url));
    }
    agent(timeout).request(method, url).set("content-type", "application/json").send_string(&body.to_string()).map_err(short)?.into_string().map_err(|e| e.to_string())
}

/// A streaming request: the reply's reader (newline-delimited JSON from Ollama).
pub fn stream(url: &str, body: &serde_json::Value, timeout: Duration) -> Result<Box<dyn std::io::Read + Send + Sync + 'static>, String> {
    if !allowed(url) {
        return Err(refuse(url));
    }
    Ok(agent(timeout).post(url).set("content-type", "application/json").send_string(&body.to_string()).map_err(short)?.into_reader())
}

/// "404 · model not found": the status and the server's own message, short.
pub fn short(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let v: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
            let msg = v["error"].as_str().map(str::to_string).unwrap_or(body);
            let msg: String = msg.trim().chars().take(120).collect();
            if msg.is_empty() {
                format!("HTTP {code}")
            } else {
                format!("{code} · {msg}")
            }
        }
        ureq::Error::Transport(t) => t.kind().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_engine_and_two_sites() {
        for ok in ["http://127.0.0.1:11434/api/tags", "http://localhost:8080/health", "https://ollama.com/search?q=x", "https://huggingface.co/api/models?search=x"] {
            assert!(allowed(ok), "{ok}");
        }
        for bad in [
            "http://ollama.com/search",
            "https://evil.com/",
            "https://ollama.com.evil.com/",
            "https://huggingface.co.evil/x",
            "http://127.0.0.1.evil.com:11434/",
            "http://192.168.1.4:11434/api/tags",
            "https://cdn-lfs.huggingface.co/x",
            "file:///etc/passwd",
            "http://user@evil.com/",
            "",
        ] {
            assert!(!allowed(bad), "{bad}");
        }
    }
}
