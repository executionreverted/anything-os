//! Importing a GGUF file as an Ollama model: the file is hashed (`sha256sum`, argv), sent to the
//! engine as a blob over its API (POST /api/blobs/sha256:<hex>; skipped when the engine already has
//! it), then /api/create makes the model from it under the chosen name, with an optional system
//! prompt. The engine runs as its own user, so the file is never handed over by path: it travels
//! through the API, and nothing outside the engine's folder changes.
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Where an import is.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Hashing,
    /// Bytes sent of the total.
    Sending(u64, u64),
    Creating,
    Done(String),
    Failed(String),
}


/// Whether `path` is a GGUF file (its magic, not only its name). The error is an i18n key.
pub fn check_file(path: &Path) -> Result<u64, &'static str> {
    let meta = std::fs::metadata(path).map_err(|_| "imp_no_file")?;
    if !meta.is_file() {
        return Err("imp_no_file");
    }
    let mut magic = [0u8; 4];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut magic)).map_err(|_| "imp_no_file")?;
    if &magic != b"GGUF" {
        return Err("imp_not_gguf");
    }
    Ok(meta.len())
}

/// A model name from a file name: "Qwen3-8B-Q4_K_M.gguf" -> "qwen3-8b:q4_k_m" (the quant, when the
/// name ends with one, becomes the tag).
pub fn name_from_file(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let clean: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
    let clean = clean.trim_matches(['-', '.', '_']).to_string();
    // A trailing quant ("q4_k_m", "q8_0", "f16", "iq3_xxs", "bf16") becomes the tag.
    let is_quant = |s: &str| {
        let s = s.trim_start_matches('i');
        (s.starts_with('q') && s[1..].starts_with(|c: char| c.is_ascii_digit())) || s == "f16" || s == "bf16" || s == "f32"
    };
    let out = match clean.rsplit_once(['-', '.']) {
        Some((base, q)) if is_quant(q) && !base.is_empty() => format!("{base}:{q}"),
        _ => clean,
    };
    if crate::names::model_ok(&out) {
        out
    } else {
        "imported".into()
    }
}

/// The hex SHA-256 of a file (`sha256sum -- <path>`, as argv).
pub fn sha256(path: &Path) -> Result<String, String> {
    let out = Command::new("sha256sum").arg("--").arg(path).stdin(Stdio::null()).output().map_err(|e| format!("sha256sum: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    parse_sum(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| "sha256sum: no digest".into())
}

pub fn parse_sum(out: &str) -> Option<String> {
    let hex = out.split_whitespace().next()?.trim_start_matches('\\');
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// The /api/create body: the model from the blob, its file name kept, the system prompt if any.
pub fn create_body(name: &str, file_name: &str, hex: &str, system: &str) -> Result<Value, String> {
    if !crate::names::model_ok(name) {
        return Err(format!("not a model name: {name}"));
    }
    if parse_sum(hex).is_none() {
        return Err("not a digest".into());
    }
    let file: String = file_name.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect();
    let file = if file.ends_with(".gguf") { file } else { "model.gguf".into() };
    let mut body = json!({ "model": name, "files": { file: format!("sha256:{hex}") }, "stream": false });
    if !system.trim().is_empty() {
        body["system"] = json!(system.trim());
    }
    Ok(body)
}

/// Whether the engine already holds the blob (HEAD: 200 yes, 404 no).
pub fn blob_exists(base: &str, hex: &str) -> Result<bool, String> {
    let url = format!("{base}/api/blobs/sha256:{hex}");
    if !crate::net::allowed(&url) {
        return Err("refused".into());
    }
    match crate::net::agent(Duration::from_secs(10)).head(&url).call() {
        Ok(_) => Ok(true),
        Err(ureq::Error::Status(404, _)) => Ok(false),
        Err(e) => Err(crate::net::short(e)),
    }
}

/// A reader that counts what passed and stops when cancelled.
struct Counting<R> {
    inner: R,
    sent: u64,
    each: Box<dyn FnMut(u64) + Send>,
    cancel: std::sync::Arc<AtomicBool>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.sent += n as u64;
        (self.each)(self.sent);
        Ok(n)
    }
}

/// Sends the file as the blob `sha256:<hex>`; `each` gets the bytes sent so far.
pub fn send_blob(base: &str, hex: &str, path: &Path, cancel: std::sync::Arc<AtomicBool>, each: impl FnMut(u64) + Send + 'static) -> Result<(), String> {
    let url = format!("{base}/api/blobs/sha256:{hex}");
    if !crate::net::allowed(&url) {
        return Err("refused".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let reader = Counting { inner: std::io::BufReader::with_capacity(1 << 20, file), sent: 0, each: Box::new(each), cancel };
    crate::net::agent(Duration::from_secs(3600))
        .post(&url)
        .set("content-type", "application/octet-stream")
        .set("content-length", &len.to_string())
        .send(reader)
        .map(|_| ())
        .map_err(crate::net::short)
}

/// The whole import, reporting each step.
pub fn run(base: &str, path: &Path, name: &str, system: &str, cancel: std::sync::Arc<AtomicBool>, step: impl Fn(Step) + Send + Sync + Clone + 'static) -> Result<String, String> {
    let total = check_file(path).map_err(|k| crate::i18n::t(k).to_string())?;
    step(Step::Hashing);
    let hex = sha256(path)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    if !blob_exists(base, &hex)? {
        step(Step::Sending(0, total));
        let s = step.clone();
        send_blob(base, &hex, path, cancel.clone(), move |n| s(Step::Sending(n, total)))?;
    }
    step(Step::Creating);
    let file_name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    let body = create_body(name, &file_name, &hex, system)?;
    let text = crate::net::send_json("POST", &format!("{base}/api/create"), &body, Duration::from_secs(600))?;
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if let Some(e) = v["error"].as_str() {
        return Err(e.to_string());
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{route, serve};
    use std::sync::Arc;

    fn temp(test: &str, name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("os-models-import-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn names_from_files() {
        assert_eq!(name_from_file(Path::new("/m/Qwen3-8B-Q4_K_M.gguf")), "qwen3-8b:q4_k_m");
        assert_eq!(name_from_file(Path::new("/m/gemma-3-4b-it.Q6_K.gguf")), "gemma-3-4b-it:q6_k");
        assert_eq!(name_from_file(Path::new("/m/Mistral-7B-Instruct-v0.3-IQ3_XXS.gguf")), "mistral-7b-instruct-v0.3:iq3_xxs");
        assert_eq!(name_from_file(Path::new("/m/phi4-f16.gguf")), "phi4:f16");
        assert_eq!(name_from_file(Path::new("/m/my model (final).gguf")), "my-model--final");
        assert_eq!(name_from_file(Path::new("/m/tiny.gguf")), "tiny");
        assert_eq!(name_from_file(Path::new("/m/....gguf")), "imported");
    }

    #[test]
    fn files_and_digests() {
        let good = temp("files", "a.gguf", b"GGUF\x03\x00\x00\x00rest");
        let bad = temp("files", "b.gguf", b"PK\x03\x04");
        assert_eq!(check_file(&good), Ok(12));
        assert_eq!(check_file(&bad), Err("imp_not_gguf"));
        assert_eq!(check_file(Path::new("/nonexistent/x.gguf")), Err("imp_no_file"));
        assert_eq!(check_file(good.parent().unwrap()), Err("imp_no_file"));
        // sha256sum's own output, also its escaped form for odd file names.
        let hex = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        assert_eq!(parse_sum(&format!("{hex}  /m/a.gguf\n")).as_deref(), Some(hex));
        assert_eq!(parse_sum(&format!("\\{hex}  /m/a\\nb.gguf\n")).as_deref(), Some(hex));
        assert_eq!(parse_sum("abc  x"), None);
        let p = temp("files", "test.txt", b"test");
        assert_eq!(sha256(&p).unwrap(), hex);
        std::fs::remove_dir_all(good.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_create_body() {
        let hex = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        let b = create_body("qwen3-8b:q4_k_m", "Qwen3-8B-Q4_K_M.gguf", hex, "  Be brief. ").unwrap();
        assert_eq!(b, json!({ "model": "qwen3-8b:q4_k_m", "files": { "Qwen3-8B-Q4_K_M.gguf": format!("sha256:{hex}") }, "stream": false, "system": "Be brief." }));
        assert_eq!(create_body("m", "../../etc/passwd", hex, "").unwrap()["files"], json!({ "model.gguf": format!("sha256:{hex}") }));
        assert!(create_body("bad name", "a.gguf", hex, "").is_err());
        assert!(create_body("m", "a.gguf", "nothex", "").is_err());
    }

    #[test]
    fn an_import_against_a_mock_engine() {
        let path = temp("run", "tiny-Q8_0.gguf", b"GGUF\x03\x00\x00\x00weights");
        let hex = sha256(&path).unwrap();
        let blob = format!("/api/blobs/sha256:{hex}");
        let mock = serve(vec![
            route("HEAD", &blob, 404, ""),
            route("POST", &blob, 201, ""),
            route("POST", "/api/create", 200, r#"{"status":"success"}"#),
        ]);
        let steps = Arc::new(std::sync::Mutex::new(Vec::new()));
        let s = steps.clone();
        let name = name_from_file(&path);
        let r = run(&mock.base, &path, &name, "", Arc::new(AtomicBool::new(false)), move |st| s.lock().unwrap().push(st));
        assert_eq!(r, Ok("tiny:q8_0".to_string()));
        let steps = steps.lock().unwrap().clone();
        assert_eq!(steps.first(), Some(&Step::Hashing));
        assert!(steps.contains(&Step::Sending(15, 15)));
        assert_eq!(steps.last(), Some(&Step::Creating));
        let seen = mock.seen.lock().unwrap().clone();
        assert_eq!(seen.iter().map(|(m, p, _)| format!("{m} {p}")).collect::<Vec<_>>(), vec![format!("HEAD {blob}"), format!("POST {blob}"), "POST /api/create".into()]);
        assert_eq!(seen[1].2, b"GGUF\x03\x00\x00\x00weights".to_vec());
        let create: Value = serde_json::from_slice(&seen[2].2).unwrap();
        assert_eq!(create["files"]["tiny-Q8_0.gguf"], format!("sha256:{hex}"));

        // The engine already has the blob: nothing is sent again.
        let mock = serve(vec![route("HEAD", &blob, 200, ""), route("POST", "/api/create", 200, r#"{"status":"success"}"#)]);
        assert!(run(&mock.base, &path, "tiny", "Short answers.", Arc::new(AtomicBool::new(false)), |_| {}).is_ok());
        assert_eq!(mock.requests().len(), 2);

        // The engine refuses the file.
        let mock = serve(vec![route("HEAD", &blob, 200, ""), route("POST", "/api/create", 400, r#"{"error":"unsupported architecture"}"#)]);
        let e = run(&mock.base, &path, "tiny", "", Arc::new(AtomicBool::new(false)), |_| {}).unwrap_err();
        assert!(e.contains("unsupported architecture"), "{e}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
