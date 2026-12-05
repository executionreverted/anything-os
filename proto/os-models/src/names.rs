//! Model names, tags, Hugging Face repos and quant labels are checked before they reach a request
//! body, a URL or an argv. Nothing here is ever handed to a shell; the checks still keep the names to
//! the shapes Ollama and Hugging Face use, so a pasted string cannot smuggle a path, a query or an
//! option into a request.

/// The longest model reference accepted.
const MAX_LEN: usize = 200;

/// One part of a name: letters, digits, `.`, `_`, `-`, not starting with `.` or `-`.
fn part_ok(p: &str) -> bool {
    !p.is_empty() && p.len() <= 96 && !p.starts_with(['.', '-']) && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// A tag: letters, digits, `.`, `_`, `-` (Ollama's `3b`, `q4_K_M`, `latest`; Hugging Face's `Q4_K_M`).
pub fn tag_ok(t: &str) -> bool {
    !t.is_empty() && t.len() <= 128 && !t.starts_with(['.', '-']) && t.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// An Ollama model reference: `name`, `name:tag`, `namespace/name[:tag]` or
/// `hf.co/user/repo[:quant]` (also `huggingface.co/...`).
pub fn model_ok(m: &str) -> bool {
    if m.is_empty() || m.len() > MAX_LEN || m.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let (path, tag) = match m.rsplit_once(':') {
        Some((p, t)) => (p, Some(t)),
        None => (m, None),
    };
    if tag.is_some_and(|t| !tag_ok(t)) {
        return false;
    }
    let parts: Vec<&str> = path.split('/').collect();
    let host_ok = |h: &str| h == "hf.co" || h == "huggingface.co";
    match parts.as_slice() {
        [name] => part_ok(name),
        [ns, name] => part_ok(ns) && part_ok(name) && !host_ok(ns),
        [host, user, repo] => host_ok(host) && part_ok(user) && part_ok(repo),
        _ => false,
    }
}

/// A Hugging Face repo id: `user/repo`.
pub fn hf_repo_ok(r: &str) -> bool {
    matches!(r.split('/').collect::<Vec<_>>().as_slice(), [u, n] if part_ok(u) && part_ok(n))
}

/// What Ollama pulls for a Hugging Face GGUF quant: `hf.co/{user}/{repo}:{quant}`.
pub fn hf_ref(repo: &str, quant: &str) -> Option<String> {
    (hf_repo_ok(repo) && tag_ok(quant)).then(|| format!("hf.co/{repo}:{quant}"))
}

/// The settings variant of a model: `os-<base name and tag>`, lowercase. A variant of a variant is
/// itself.
pub fn variant_of(model: &str) -> String {
    let path = model.rsplit_once(':').map_or(model, |(p, _)| p);
    let base = path.rsplit('/').next().unwrap_or(path);
    let tag = model.rsplit_once(':').map(|(_, t)| t).filter(|t| *t != "latest");
    if base.starts_with("os-") {
        return model.strip_suffix(":latest").unwrap_or(model).to_string();
    }
    let mut out = String::from("os-");
    out.push_str(&base.to_ascii_lowercase());
    if let Some(t) = tag {
        out.push('-');
        out.push_str(&t.to_ascii_lowercase());
    }
    out.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).take(MAX_LEN).collect()
}

/// A search query for ollama.com or the Hugging Face API: printable, short; percent-encoded by the
/// caller.
pub fn query_ok(q: &str) -> bool {
    let q = q.trim();
    !q.is_empty() && q.chars().count() <= 80 && !q.chars().any(char::is_control)
}

/// Percent-encodes a query string value (RFC 3986 unreserved kept).
pub fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.trim().bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_and_tags() {
        for ok in ["llama3.2", "llama3.2:3b", "qwen2.5:7b-instruct-q4_K_M", "library/mistral:latest", "hf.co/bartowski/Llama-3.2-3B-Instruct-GGUF:Q4_K_M", "huggingface.co/user/repo", "os-llama3.2-3b", "nomic-embed-text"] {
            assert!(model_ok(ok), "{ok}");
        }
        for bad in [
            "", "llama 3", "../etc/passwd", "a/b/c", "x:", ":tag", "-rm", ".hidden", "a:b:c", "hf.co/onlyuser", "hf.co/u/r/x", "evil.com/u/r", "name;id", "name$(x)", "na\nme", "a:--x", "a/../b",
        ] {
            assert!(!model_ok(bad), "{bad:?}");
        }
        assert!(!model_ok(&"a".repeat(201)));
        assert!(tag_ok("Q4_K_M") && tag_ok("latest") && !tag_ok("") && !tag_ok("-x") && !tag_ok("a/b"));
    }

    #[test]
    fn hugging_face_refs() {
        assert!(hf_repo_ok("bartowski/Llama-3.2-3B-Instruct-GGUF"));
        assert!(!hf_repo_ok("bartowski") && !hf_repo_ok("a/b/c") && !hf_repo_ok("a/..") && !hf_repo_ok("a b/c"));
        assert_eq!(hf_ref("unsloth/Qwen3-8B-GGUF", "Q4_K_M").as_deref(), Some("hf.co/unsloth/Qwen3-8B-GGUF:Q4_K_M"));
        assert_eq!(hf_ref("unsloth/Qwen3-8B-GGUF", "Q4 K"), None);
        assert!(model_ok(&hf_ref("unsloth/Qwen3-8B-GGUF", "UD-Q4_K_XL").unwrap()));
    }

    #[test]
    fn variants() {
        assert_eq!(variant_of("llama3.2:3b"), "os-llama3.2-3b");
        assert_eq!(variant_of("mistral"), "os-mistral");
        assert_eq!(variant_of("mistral:latest"), "os-mistral");
        assert_eq!(variant_of("hf.co/bartowski/Llama-3.2-3B-Instruct-GGUF:Q4_K_M"), "os-llama-3.2-3b-instruct-gguf-q4_k_m");
        assert_eq!(variant_of("os-llama3.2-3b:latest"), "os-llama3.2-3b");
        assert_eq!(variant_of("os-llama3.2-3b"), "os-llama3.2-3b");
        assert!(model_ok(&variant_of("hf.co/a/B:Q8_0")));
    }

    #[test]
    fn queries() {
        assert!(query_ok("qwen coder") && !query_ok("  ") && !query_ok(&"x".repeat(81)) && !query_ok("a\u{7}"));
        assert_eq!(encode(" qwen 2.5&x=1 "), "qwen%202.5%26x%3D1");
        assert_eq!(encode("ç"), "%C3%A7");
    }
}
