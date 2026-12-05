//! Hugging Face GGUF models: search through the public API (`/api/models?filter=gguf&search=`) and a
//! repo's files (`/api/models/{repo}/tree/main`), one row per quant. Ollama pulls a quant as
//! `hf.co/{user}/{repo}:{quant}`. Split files (`-00001-of-00003.gguf`) are summed into one quant, and
//! projector files (`mmproj-*`, vision adapters) are left out of the list.
use crate::names;
use crate::net;
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    pub id: String,
    pub downloads: u64,
    pub likes: u64,
}

pub fn parse_search(v: &Value) -> Vec<Repo> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str().or(m["modelId"].as_str())?;
            if !names::hf_repo_ok(id) || m["private"].as_bool() == Some(true) || m["gated"].as_bool() == Some(true) {
                return None;
            }
            Some(Repo { id: id.to_string(), downloads: m["downloads"].as_u64().unwrap_or(0), likes: m["likes"].as_u64().unwrap_or(0) })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quant {
    /// "Q4_K_M".
    pub quant: String,
    pub size: u64,
    /// Files it is split into.
    pub parts: usize,
}

/// The quant label in a GGUF file name: the last `-` or `.` separated token that looks like one
/// ("Llama-3.2-3B-Instruct-Q4_K_M.gguf" → Q4_K_M, "model.UD-Q4_K_XL.gguf" → UD-Q4_K_XL).
pub fn quant_of(file: &str) -> Option<String> {
    let base = file.rsplit('/').next()?.strip_suffix(".gguf")?;
    // A split file's "-00001-of-00003" tail.
    let base = match base.rsplit_once("-of-") {
        Some((head, tail)) if tail.chars().all(|c| c.is_ascii_digit()) => head.rsplit_once('-').map_or(head, |(h, _)| h),
        _ => base,
    };
    let looks = |t: &str| {
        let u = t.to_ascii_uppercase();
        let core = u.strip_prefix("UD-").unwrap_or(&u);
        (core.starts_with('Q') || core.starts_with("IQ") || core.starts_with("TQ")) && core.chars().nth(if core.starts_with('Q') { 1 } else { 2 }).is_some_and(|c| c.is_ascii_digit())
            || ["F16", "BF16", "F32", "FP16"].contains(&core)
    };
    // "UD-Q4_K_XL": the prefix belongs to the label.
    let tokens: Vec<&str> = base.split(['-', '.']).collect();
    for i in (0..tokens.len()).rev() {
        if looks(tokens[i]) {
            let q = if i > 0 && tokens[i - 1].eq_ignore_ascii_case("UD") { format!("UD-{}", tokens[i]) } else { tokens[i].to_string() };
            return names::tag_ok(&q).then_some(q);
        }
    }
    None
}

/// A repo's quants from its file tree, smallest first.
pub fn parse_tree(v: &Value) -> Vec<Quant> {
    let mut out: Vec<Quant> = Vec::new();
    for f in v.as_array().into_iter().flatten() {
        if f["type"].as_str() != Some("file") {
            continue;
        }
        let Some(path) = f["path"].as_str() else { continue };
        let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
        if name.starts_with("mmproj") || name.contains("imatrix") {
            continue;
        }
        let Some(q) = quant_of(path) else { continue };
        let size = f["lfs"]["size"].as_u64().or(f["size"].as_u64()).unwrap_or(0);
        match out.iter_mut().find(|x| x.quant == q) {
            Some(x) => {
                x.size += size;
                x.parts += 1;
            }
            None => out.push(Quant { quant: q, size, parts: 1 }),
        }
    }
    out.sort_by_key(|q| q.size);
    out
}

const WEB: Duration = Duration::from_secs(15);

pub fn search(query: &str) -> Result<Vec<Repo>, String> {
    if !names::query_ok(query) {
        return Err("bad query".into());
    }
    let url = format!("https://huggingface.co/api/models?filter=gguf&search={}&sort=downloads&direction=-1&limit=30", names::encode(query));
    Ok(parse_search(&net::get_json(&url, WEB)?))
}

/// The quants at the top of the repo and one folder down (large quants are often split into a folder
/// per quant).
pub fn quants(repo: &str) -> Result<Vec<Quant>, String> {
    if !names::hf_repo_ok(repo) {
        return Err(format!("not a repo: {repo}"));
    }
    let v = net::get_json(&format!("https://huggingface.co/api/models/{repo}/tree/main"), WEB)?;
    let mut all = parse_tree(&v);
    let dirs: Vec<String> = v.as_array().into_iter().flatten().filter(|f| f["type"] == "directory").filter_map(|f| f["path"].as_str().map(str::to_string)).collect();
    for d in dirs.iter().take(12) {
        if !d.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
            continue;
        }
        if let Ok(sub) = net::get_json(&format!("https://huggingface.co/api/models/{repo}/tree/main/{d}"), WEB) {
            for q in parse_tree(&sub) {
                if !all.iter().any(|x| x.quant == q.quant) {
                    all.push(q);
                }
            }
        }
    }
    all.sort_by_key(|q| q.size);
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn search_fixture() {
        let v: Value = serde_json::from_str(
            r#"[{"_id":"6a7d","id":"unsloth/Qwen3-8B-GGUF","likes":6128,"private":false,"downloads":8965700,"tags":["gguf"],"modelId":"unsloth/Qwen3-8B-GGUF"},
               {"_id":"x","id":"bartowski/Llama-3.2-3B-Instruct-GGUF","likes":200,"downloads":120000},
               {"_id":"y","id":"someone/private","private":true},
               {"_id":"z","id":"weird id/with space"}]"#,
        )
        .unwrap();
        let r = parse_search(&v);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0], Repo { id: "unsloth/Qwen3-8B-GGUF".into(), downloads: 8965700, likes: 6128 });
        assert!(parse_search(&json!({"error": "x"})).is_empty());
    }

    #[test]
    fn quant_labels() {
        assert_eq!(quant_of("Llama-3.2-3B-Instruct-Q4_K_M.gguf").as_deref(), Some("Q4_K_M"));
        assert_eq!(quant_of("Llama-3.2-3B-Instruct-IQ3_M.gguf").as_deref(), Some("IQ3_M"));
        assert_eq!(quant_of("Qwen3-8B-UD-Q4_K_XL.gguf").as_deref(), Some("UD-Q4_K_XL"));
        assert_eq!(quant_of("model.Q8_0.gguf").as_deref(), Some("Q8_0"));
        assert_eq!(quant_of("Q8_0/Qwen3-32B-Q8_0-00001-of-00002.gguf").as_deref(), Some("Q8_0"));
        assert_eq!(quant_of("phi-4-BF16.gguf").as_deref(), Some("BF16"));
        assert_eq!(quant_of("README.md"), None);
        assert_eq!(quant_of("Qwen3-8B.gguf"), None);
    }

    #[test]
    fn tree_fixture() {
        let v: Value = serde_json::from_str(
            r#"[{"type":"directory","oid":"c895","size":0,"path":"BF16"},
                {"type":"file","oid":"c311","size":4238,"path":".gitattributes"},
                {"type":"file","oid":"6d2b","size":16056478688,"lfs":{"oid":"ede1","size":16056478688,"pointerSize":136},"path":"Qwen3-27B-Q4_0.gguf"},
                {"type":"file","oid":"b07b","size":1599668768,"lfs":{"size":1599668768},"path":"Qwen3-27B-IQ3_M.gguf"},
                {"type":"file","size":900000000,"lfs":{"size":900000000},"path":"mmproj-F16.gguf"},
                {"type":"file","size":10,"path":"Qwen3-27B-Q8_0-00001-of-00002.gguf","lfs":{"size":15000000000}},
                {"type":"file","size":10,"path":"Qwen3-27B-Q8_0-00002-of-00002.gguf","lfs":{"size":14000000000}},
                {"type":"file","size":5,"path":"imatrix.gguf"}]"#,
        )
        .unwrap();
        let q = parse_tree(&v);
        assert_eq!(q.len(), 3, "{q:?}");
        assert_eq!(q[0], Quant { quant: "IQ3_M".into(), size: 1599668768, parts: 1 });
        assert_eq!(q[2], Quant { quant: "Q8_0".into(), size: 29_000_000_000, parts: 2 });
        assert_eq!(names::hf_ref("unsloth/Qwen3-27B-GGUF", &q[1].quant).as_deref(), Some("hf.co/unsloth/Qwen3-27B-GGUF:Q4_0"));
    }
}
