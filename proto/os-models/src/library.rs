//! The Ollama library. There is no search API, so the library is read from ollama.com's own pages:
//! the search page (`/search?q=`) lists models with their description, capabilities and sizes, and a
//! model's tags page (`/library/{name}/tags`) lists every tag with its download size and context. Both
//! are server-rendered HTML read with plain string matching; when ollama.com cannot be reached or its
//! markup changes so nothing parses, the built-in list below answers instead (sizes per tag as of
//! late 2026, the Q4_K_M default of each).
use crate::names;
use crate::net;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub name: String,
    pub about: String,
    /// "tools", "thinking", "vision", "embedding".
    pub caps: Vec<String>,
    /// "1b", "3b", "8b"...
    pub sizes: Vec<String>,
    /// "45.7M" (empty in the built-in list).
    pub pulls: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    /// "qwen3:8b".
    pub name: String,
    /// Download size, bytes (0: unknown).
    pub size: u64,
    /// "40K" context window, when listed.
    pub context: String,
}

/// (name, about, caps, [(tag, size in GB)]).
type Builtin = (&'static str, &'static str, &'static [&'static str], &'static [(&'static str, f64)]);

const BUILTIN: &[Builtin] = &[
    ("llama3.2", "Meta's small Llama 3.2 models, good on a laptop", &["tools"], &[("1b", 1.3), ("3b", 2.0)]),
    ("llama3.1", "Meta's Llama 3.1, a solid general model", &["tools"], &[("8b", 4.9), ("70b", 43.0)]),
    ("llama3.3", "Meta's Llama 3.3 70B", &["tools"], &[("70b", 43.0)]),
    ("qwen3", "Alibaba's Qwen3, dense and mixture of experts, with thinking", &["tools", "thinking"], &[("0.6b", 0.52), ("1.7b", 1.4), ("4b", 2.5), ("8b", 5.2), ("14b", 9.3), ("30b", 19.0), ("32b", 20.0)]),
    ("qwen2.5", "Alibaba's Qwen2.5, multilingual, long context", &["tools"], &[("0.5b", 0.4), ("1.5b", 0.99), ("3b", 1.9), ("7b", 4.7), ("14b", 9.0), ("32b", 20.0), ("72b", 47.0)]),
    ("qwen2.5-coder", "Qwen2.5 tuned for code", &["tools"], &[("1.5b", 0.99), ("7b", 4.7), ("14b", 9.0), ("32b", 20.0)]),
    ("gemma3", "Google's Gemma 3, sees images too", &["vision"], &[("1b", 0.82), ("4b", 3.3), ("12b", 8.1), ("27b", 17.0)]),
    ("gemma2", "Google's Gemma 2", &[], &[("2b", 1.6), ("9b", 5.4), ("27b", 16.0)]),
    ("mistral", "Mistral 7B, quick and capable", &["tools"], &[("7b", 4.4)]),
    ("mistral-nemo", "Mistral NeMo 12B with a 128K context", &["tools"], &[("12b", 7.1)]),
    ("mistral-small", "Mistral Small 24B", &["tools"], &[("24b", 14.0)]),
    ("phi4", "Microsoft's Phi-4 14B, strong reasoning for its size", &[], &[("14b", 9.1)]),
    ("phi4-mini", "Microsoft's Phi-4 mini", &["tools"], &[("3.8b", 2.5)]),
    ("deepseek-r1", "DeepSeek-R1 reasoning, distilled into small models", &["thinking"], &[("1.5b", 1.1), ("7b", 4.7), ("8b", 5.2), ("14b", 9.0), ("32b", 20.0), ("70b", 43.0)]),
    ("gpt-oss", "OpenAI's open-weight models", &["tools", "thinking"], &[("20b", 14.0), ("120b", 65.0)]),
    ("granite3.3", "IBM's Granite 3.3", &["tools"], &[("2b", 1.5), ("8b", 4.9)]),
    ("smollm2", "Hugging Face's tiny SmolLM2", &["tools"], &[("135m", 0.27), ("360m", 0.73), ("1.7b", 1.8)]),
    ("llava", "LLaVA, a vision model", &["vision"], &[("7b", 4.7), ("13b", 8.0)]),
    ("nomic-embed-text", "Text embeddings for search and memory", &["embedding"], &[("latest", 0.27)]),
    ("mxbai-embed-large", "Larger text embeddings", &["embedding"], &[("latest", 0.67)]),
    ("bge-m3", "Multilingual embeddings", &["embedding"], &[("latest", 1.2)]),
];

/// The built-in list, filtered by a query (name or description; empty: all).
pub fn builtin(query: &str) -> Vec<Model> {
    let q = query.trim().to_lowercase();
    BUILTIN
        .iter()
        .filter(|(n, a, _, _)| q.is_empty() || n.contains(&q) || a.to_lowercase().contains(&q))
        .map(|(n, a, caps, tags)| Model {
            name: n.to_string(),
            about: a.to_string(),
            caps: caps.iter().map(|c| c.to_string()).collect(),
            sizes: tags.iter().map(|t| t.0.to_string()).filter(|t| t != "latest").collect(),
            pulls: String::new(),
        })
        .collect()
}

/// The built-in tags of a model.
pub fn builtin_tags(name: &str) -> Vec<Tag> {
    BUILTIN
        .iter()
        .find(|b| b.0 == name)
        .map(|(n, _, _, tags)| tags.iter().map(|(t, gb)| Tag { name: format!("{n}:{t}"), size: (gb * 1e9) as u64, context: String::new() }).collect())
        .unwrap_or_default()
}

/// Text between `open`'s end and the next `close`.
fn between<'a>(s: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let i = s.find(open)? + open.len();
    Some(&s[i..i + s[i..].find(close)?])
}

/// Removes tags and decodes the entities ollama.com uses.
fn text_of(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A size pill: "8b", "0.6b", "135m", "8x7b", "e2b" (lowercase: "45.7M" is a download count).
fn is_size(s: &str) -> bool {
    let s = s.trim().to_string();
    let body = s.strip_prefix('e').unwrap_or(&s);
    (body.ends_with('b') || body.ends_with('m')) && body.len() >= 2 && body[..body.len() - 1].chars().all(|c| c.is_ascii_digit() || c == '.' || c == 'x') && body.starts_with(|c: char| c.is_ascii_digit())
}

/// The search page: one model per `<li>` holding an `href="/library/{name}"` link.
pub fn parse_search(html: &str) -> Vec<Model> {
    let mut out: Vec<Model> = Vec::new();
    // "<li " or "<li>", not "<link".
    for item in html.split("<li").skip(1).filter(|i| i.starts_with([' ', '>'])) {
        let Some(name) = between(item, "href=\"/library/", "\"") else { continue };
        if !names::model_ok(name) || name.contains(':') || out.iter().any(|m| m.name == name) {
            continue;
        }
        let about = between(item, "<p", "</p>").and_then(|p| p.split_once('>')).map(|(_, t)| text_of(t)).unwrap_or_default();
        let mut caps = Vec::new();
        let mut sizes = Vec::new();
        for span in item.split("<span").skip(1) {
            let Some(inner) = span.split_once('>').map(|(_, r)| r.split("</span>").next().unwrap_or("")) else { continue };
            let t = text_of(inner);
            if ["tools", "thinking", "vision", "embedding", "cloud"].contains(&t.as_str()) {
                if !caps.contains(&t) {
                    caps.push(t);
                }
            } else if is_size(&t) && !sizes.contains(&t) {
                sizes.push(t);
            }
        }
        let pulls = between(item, "title=\"", " downloads\"").map(|_| ()).and_then(|_| {
            // The visible count beside the download icon ("45.7M").
            let i = item.find(" downloads\"")?;
            between(&item[i..], "<span >", "</span>").or_else(|| between(&item[i..], "<span>", "</span>")).map(text_of)
        });
        // Cloud-only models cannot run here.
        if caps.iter().any(|c| c == "cloud") && sizes.is_empty() {
            continue;
        }
        caps.retain(|c| c != "cloud");
        out.push(Model { name: name.to_string(), about, caps, sizes, pulls: pulls.unwrap_or_default() });
    }
    out
}

/// "5.2GB", "815MB", "1.1TB" → bytes.
pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let i = s.find(|c: char| c.is_ascii_alphabetic())?;
    let n: f64 = s[..i].trim().parse().ok()?;
    let mult = match s[i..].trim().to_ascii_uppercase().as_str() {
        "B" => 1.0,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((n * mult) as u64)
}

/// The tags page: each tag's row (the compact `md:hidden` link) carries "digest • size • context".
pub fn parse_tags_page(html: &str, model: &str) -> Vec<Tag> {
    let prefix = format!("href=\"/library/{model}:");
    let mut out: Vec<Tag> = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(&prefix) {
        rest = &rest[i + prefix.len()..];
        let Some(end) = rest.find('"') else { break };
        let tag = &rest[..end];
        let name = format!("{model}:{tag}");
        if !names::tag_ok(tag) || out.iter().any(|t| t.name == name) {
            continue;
        }
        // The row's text up to the next tag link.
        let row_end = rest[end..].find(&prefix).map_or(rest.len(), |j| end + j);
        let text = text_of(&rest[end..row_end.min(end + 4000)]);
        let mut size = 0;
        let mut context = String::new();
        for w in text.split(['•', '·', '\u{2022}']).map(str::trim) {
            if size == 0 {
                if let Some(b) = w.split_whitespace().last().and_then(parse_size).filter(|_| w.split_whitespace().count() <= 2) {
                    size = b;
                    continue;
                }
            }
            if let Some(c) = w.strip_suffix("context window") {
                context = c.trim().to_string();
            }
        }
        out.push(Tag { name, size, context });
    }
    out
}

const WEB: Duration = Duration::from_secs(12);

/// Searches ollama.com; on failure (or nothing parsed) the built-in list. Returns whether the answer
/// came from the web.
pub fn search(query: &str) -> (Vec<Model>, bool) {
    if query.trim().is_empty() || names::query_ok(query) {
        let url = format!("https://ollama.com/search?q={}", names::encode(query));
        if let Ok(html) = net::get_text(&url, WEB) {
            let found = parse_search(&html);
            if !found.is_empty() {
                return (found, true);
            }
        }
    }
    (builtin(query), false)
}

/// A model's tags from ollama.com, else the built-in ones.
pub fn tags(model: &str) -> Vec<Tag> {
    if names::model_ok(model) && !model.contains(':') {
        if let Ok(html) = net::get_text(&format!("https://ollama.com/library/{model}/tags"), WEB) {
            let found = parse_tags_page(&html, model);
            if !found.is_empty() {
                return found;
            }
        }
    }
    builtin_tags(model)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = r#"<ul role="list">
<li  class="border-t-[0.5px] border-line first:border-t-0">
  <a href="/library/qwen3" class="group grid">
    <div class="flex"><h2 title="qwen3"><span >qwen3</span></h2><span class="flex-none" title="Updated October 10, 2025">1y</span></div>
    <div class="order-last"><span  class="inline-flex">tools</span><span  class="inline-flex">thinking</span></div>
    <p class="mt-1 line-clamp-2">Qwen3 is the latest generation of large language models in Qwen series, offering dense &amp; MoE models.</p>
    <div class="mt-3">
      <span class="inline-flex" title="45,731,421 downloads"><svg width="15"><path d="M12 3.5v12"/></svg><span >45.7M</span></span>
      <span class="inline-flex"><svg><path d="M3.5"/></svg><span >58 tags</span></span>
      <span  class="inline-flex">0.6b</span>
      <span  class="inline-flex">8b</span>
      <span  class="inline-flex">235b</span>
    </div>
  </a>
</li>
<li  class="border-t">
  <a href="/library/nomic-embed-text" class="group grid">
    <p class="mt-1">A high-performing open embedding model.</p>
    <span  class="inline-flex">embedding</span>
  </a>
</li>
<li class="x"><a href="/library/qwen3-max-cloud"><p>Cloud only</p><span class="i">cloud</span></a></li>
<li class="x"><a href="/library/qwen3">duplicate</a></li>
<li class="x"><a href="/blog/post">not a model</a></li>
</ul>"#;

    #[test]
    fn search_page_fixture() {
        let m = parse_search(SEARCH);
        assert_eq!(m.len(), 2, "{m:?}");
        assert_eq!(m[0].name, "qwen3");
        assert_eq!(m[0].about, "Qwen3 is the latest generation of large language models in Qwen series, offering dense & MoE models.");
        assert_eq!(m[0].caps, vec!["tools", "thinking"]);
        assert_eq!(m[0].sizes, vec!["0.6b", "8b", "235b"]);
        assert_eq!(m[0].pulls, "45.7M");
        assert_eq!((m[1].name.as_str(), m[1].caps.clone(), m[1].sizes.is_empty()), ("nomic-embed-text", vec!["embedding".to_string()], true));
        assert!(parse_search("<html>nothing</html>").is_empty());
    }

    const TAGS: &str = r#"
<div class="group px-4 py-3">
  <a href="/library/qwen3:latest" class="md:hidden flex flex-col">
    <span class="group-hover:underline">qwen3:latest</span>
    <div class="flex flex-col text-neutral-500"><span><span class="font-mono">500a1f067a9f</span> • 5.2GB • 40K context window  •
      <span class="hidden sm:inline">Text input • 1 year ago</span></span></div>
  </a>
  <div class="hidden md:flex"><a href="/library/qwen3:latest" class="group-hover:underline">qwen3:latest</a>
  <p class="col-span-2 text-neutral-500">5.2GB</p></div>
</div>
<div class="group px-4 py-3">
  <a href="/library/qwen3:0.6b" class="md:hidden flex flex-col">
    <span>qwen3:0.6b</span><span><span class="font-mono">7df6b6e09427</span> • 523MB • 40K context window • Text input • 1 year ago</span>
  </a>
</div>
<div class="group px-4 py-3">
  <a href="/library/qwen3:235b-a22b-q8_0" class="md:hidden"><span>qwen3:235b-a22b-q8_0</span><span><span>aa</span> • 250GB • 40K context window</span></a>
</div>
<a href="/library/qwen3:bad tag" class="md:hidden">x</a>
"#;

    #[test]
    fn tags_page_fixture() {
        let t = parse_tags_page(TAGS, "qwen3");
        assert_eq!(t.len(), 3, "{t:?}");
        assert_eq!(t[0], Tag { name: "qwen3:latest".into(), size: 5_200_000_000, context: "40K".into() });
        assert_eq!(t[1].size, 523_000_000);
        assert_eq!(t[2].name, "qwen3:235b-a22b-q8_0");
        assert_eq!(t[2].size, 250_000_000_000);
        assert!(parse_tags_page(TAGS, "llama3").is_empty());
    }

    #[test]
    fn sizes_and_pills() {
        assert_eq!(parse_size("5.2GB"), Some(5_200_000_000));
        assert_eq!(parse_size("815MB"), Some(815_000_000));
        assert_eq!(parse_size("40K"), None);
        assert!(is_size("8b") && is_size("0.6b") && is_size("135m") && is_size("8x7b") && is_size("e2b"));
        assert!(!is_size("tools") && !is_size("b") && !is_size("58 tags") && !is_size("45.7M"));
    }

    /// The live pages saved by hand (OS_MODELS_PAGES=dir with search.html and tags.html for qwen3).
    #[test]
    #[ignore]
    fn saved_pages() {
        let Some(dir) = std::env::var_os("OS_MODELS_PAGES").map(std::path::PathBuf::from) else { return };
        let m = parse_search(&std::fs::read_to_string(dir.join("search.html")).unwrap());
        println!("{m:#?}");
        assert!(m.len() >= 5);
        let t = parse_tags_page(&std::fs::read_to_string(dir.join("tags.html")).unwrap(), "qwen3");
        println!("{t:#?}");
        assert!(t.len() >= 5 && t.iter().all(|t| t.size > 0));
    }

    #[test]
    fn the_builtin_list() {
        assert!(builtin("").len() >= 15);
        let q = builtin("qwen");
        assert!(q.iter().all(|m| m.name.contains("qwen") || m.about.to_lowercase().contains("qwen")) && q.len() >= 3);
        assert!(builtin("embed").iter().any(|m| m.name == "nomic-embed-text"));
        let t = builtin_tags("llama3.2");
        assert_eq!(t[1], Tag { name: "llama3.2:3b".into(), size: 2_000_000_000, context: String::new() });
        assert!(builtin_tags("nope").is_empty());
        for (n, _, _, tags) in BUILTIN {
            assert!(names::model_ok(n));
            for (t, _) in *tags {
                assert!(names::model_ok(&format!("{n}:{t}")));
            }
        }
    }
}
