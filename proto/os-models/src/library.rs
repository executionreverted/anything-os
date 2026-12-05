//! The Ollama library. There is no search API, so the library is read from ollama.com's own pages:
//! the search page (`/search?q=`) lists models with their description, capabilities and sizes, and a
//! model's tags page (`/library/{name}/tags`) lists every tag with its download size and context. Both
//! are server-rendered HTML read with plain string matching; when ollama.com cannot be reached or its
//! markup changes so nothing parses, the curated catalogue answers instead (catalog.json beside
//! Cargo.toml, built into the program: family, licence, context, capabilities and each tag's
//! parameters and download size). Web results are enriched from it by name.
use crate::names;
use crate::net;
use serde_json::Value;
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub name: String,
    pub about: String,
    /// "tools", "thinking", "vision", "embedding".
    pub caps: Vec<String>,
    /// "1b", "3b", "8b"...
    pub sizes: Vec<String>,
    /// "45.7M" (empty in the catalogue).
    pub pulls: String,
    /// "llama", "qwen3" (catalogue only).
    pub family: String,
    /// "Apache 2.0" (catalogue only).
    pub license: String,
    /// The trained context window, tokens (catalogue only).
    pub context: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tag {
    /// "qwen3:8b".
    pub name: String,
    /// Download size, bytes (0: unknown).
    pub size: u64,
    /// "40K" context window, when listed.
    pub context: String,
    /// "8.2B" (catalogue only).
    pub params: String,
    /// "Q4_K_M" (catalogue only).
    pub quant: String,
}

/// One model of the catalogue with its tags.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub model: Model,
    pub tags: Vec<Tag>,
}

const CATALOG_JSON: &str = include_str!("../catalog.json");

/// Reads the catalogue; an entry with a bad name or tag is left out rather than failing the whole list.
pub fn parse_catalog(text: &str) -> Result<Vec<Entry>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = v["models"].as_array().ok_or("no \"models\" list")?;
    let strs = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    Ok(list
        .iter()
        .filter_map(|m| {
            let name = m["name"].as_str().filter(|n| names::model_ok(n) && !n.contains(':'))?;
            let quant = m["quant"].as_str().unwrap_or("").to_string();
            let tags: Vec<Tag> = m["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| {
                    let tag = t["tag"].as_str().filter(|t| names::tag_ok(t))?;
                    Some(Tag {
                        name: format!("{name}:{tag}"),
                        size: (t["gb"].as_f64().unwrap_or(0.0) * 1e9) as u64,
                        context: String::new(),
                        params: t["params"].as_str().unwrap_or("").to_string(),
                        quant: t["quant"].as_str().map(str::to_string).unwrap_or_else(|| quant.clone()),
                    })
                })
                .collect();
            let model = Model {
                name: name.to_string(),
                about: m["about"].as_str().unwrap_or("").to_string(),
                caps: strs(&m["caps"]),
                sizes: tags.iter().filter_map(|t| t.name.split_once(':').map(|(_, s)| s.to_string())).filter(|t| t != "latest").collect(),
                pulls: String::new(),
                family: m["family"].as_str().unwrap_or("").to_string(),
                license: m["license"].as_str().unwrap_or("").to_string(),
                context: m["context"].as_u64(),
            };
            Some(Entry { model, tags })
        })
        .collect())
}

pub fn catalog() -> &'static [Entry] {
    static CATALOG: OnceLock<Vec<Entry>> = OnceLock::new();
    CATALOG.get_or_init(|| parse_catalog(CATALOG_JSON).unwrap_or_default())
}

/// The catalogue, filtered by a query (name, family or description; empty: all).
pub fn builtin(query: &str) -> Vec<Model> {
    let q = query.trim().to_lowercase();
    catalog()
        .iter()
        .map(|e| &e.model)
        .filter(|m| q.is_empty() || m.name.contains(&q) || m.family.contains(&q) || m.about.to_lowercase().contains(&q))
        .cloned()
        .collect()
}

/// The catalogue's tags of a model.
pub fn builtin_tags(name: &str) -> Vec<Tag> {
    catalog().iter().find(|e| e.model.name == name).map(|e| e.tags.clone()).unwrap_or_default()
}

/// The catalogue's facts filled into a web result (family, licence, context; the web's own
/// description and capabilities win).
pub fn enrich(m: &mut Model) {
    if let Some(e) = catalog().iter().find(|e| e.model.name == m.name) {
        m.family.clone_from(&e.model.family);
        m.license.clone_from(&e.model.license);
        m.context = e.model.context;
        if m.about.is_empty() {
            m.about.clone_from(&e.model.about);
        }
    }
}

/// Fills the catalogue's parameters and quant into web tags of the same name (their sizes stay).
pub fn enrich_tags(tags: &mut [Tag]) {
    for t in tags {
        let Some((model, _)) = t.name.split_once(':') else { continue };
        if let Some(c) = catalog().iter().find(|e| e.model.name == model).and_then(|e| e.tags.iter().find(|c| c.name == t.name)) {
            t.params.clone_from(&c.params);
            t.quant.clone_from(&c.quant);
        }
    }
}

/// The capability filters of the library.
pub const CAPS: [&str; 4] = ["tools", "vision", "thinking", "embedding"];

/// Whether a model has the capability (`None`: no filter).
pub fn has_cap(m: &Model, cap: Option<&str>) -> bool {
    cap.is_none_or(|c| m.caps.iter().any(|x| x == c))
}

/// The smallest download of a model the catalogue knows, bytes.
pub fn smallest(name: &str) -> Option<u64> {
    catalog().iter().find(|e| e.model.name == name)?.tags.iter().map(|t| t.size).filter(|s| *s > 0).min()
}

/// "128K" for a context window in tokens.
pub fn context_text(tokens: u64) -> String {
    // Round thousands (128000) as they are; everything else in binary K (131072, 40960).
    if tokens >= 1000 && tokens % 1000 == 0 {
        format!("{}K", tokens / 1000)
    } else if tokens >= 1024 {
        format!("{}K", (tokens as f64 / 1024.0).round() as u64)
    } else {
        tokens.to_string()
    }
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
        out.push(Model { name: name.to_string(), about, caps, sizes, pulls: pulls.unwrap_or_default(), ..Default::default() });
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
        out.push(Tag { name, size, context, ..Default::default() });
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
            let mut found = parse_search(&html);
            found.iter_mut().for_each(enrich);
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
            let mut found = parse_tags_page(&html, model);
            enrich_tags(&mut found);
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
        assert_eq!(t[0], Tag { name: "qwen3:latest".into(), size: 5_200_000_000, context: "40K".into(), ..Default::default() });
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
    fn the_shipped_catalogue() {
        // Every entry of the shipped file survives the checks: none was dropped for a bad name.
        let raw: Value = serde_json::from_str(CATALOG_JSON).unwrap();
        assert_eq!(catalog().len(), raw["models"].as_array().unwrap().len());
        assert!(catalog().len() >= 30);
        for e in catalog() {
            let m = &e.model;
            assert!(!m.about.is_empty() && !m.license.is_empty() && !m.family.is_empty(), "{}", m.name);
            assert!(m.context.is_some_and(|c| c >= 512), "{}", m.name);
            assert!(m.caps.iter().all(|c| CAPS.contains(&c.as_str())), "{}", m.name);
            assert!(!e.tags.is_empty(), "{}", m.name);
            for t in &e.tags {
                assert!(names::model_ok(&t.name) && t.size > 0, "{}", t.name);
                assert!(crate::fit::params_b(&t.params).is_some(), "{}: {}", t.name, t.params);
            }
            assert_eq!(catalog().iter().filter(|x| x.model.name == m.name).count(), 1, "{} twice", m.name);
        }
        assert!(builtin("").len() >= 30);
        let q = builtin("qwen");
        assert!(q.iter().all(|m| m.name.contains("qwen") || m.family.contains("qwen") || m.about.to_lowercase().contains("qwen")) && q.len() >= 3);
        assert!(builtin("embed").iter().any(|m| m.name == "nomic-embed-text"));
        let t = builtin_tags("llama3.2");
        assert_eq!(t[1], Tag { name: "llama3.2:3b".into(), size: 2_000_000_000, context: String::new(), params: "3.2B".into(), quant: "Q4_K_M".into() });
        assert!(builtin_tags("nope").is_empty());
        assert_eq!(builtin_tags("gpt-oss")[0].quant, "MXFP4");
        assert_eq!(smallest("qwen3"), Some(520_000_000));
        assert_eq!(smallest("nope"), None);
    }

    #[test]
    fn catalogue_parsing_drops_bad_entries() {
        let c = parse_catalog(r#"{"models":[
            {"name":"ok","about":"a","caps":["tools"],"license":"MIT","context":4096,"quant":"Q4_K_M","tags":[{"tag":"1b","params":"1B","gb":0.7},{"tag":"bad tag","gb":1}]},
            {"name":"bad name","tags":[]},
            {"name":"x:y","tags":[]}
        ]}"#)
        .unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].tags.len(), 1);
        assert_eq!(c[0].tags[0], Tag { name: "ok:1b".into(), size: 700_000_000, context: String::new(), params: "1B".into(), quant: "Q4_K_M".into() });
        assert_eq!(c[0].model.sizes, vec!["1b"]);
        assert!(parse_catalog("[]").is_err() && parse_catalog("nope").is_err());
    }

    #[test]
    fn web_results_take_the_catalogue_facts() {
        let mut m = Model { name: "qwen3".into(), about: "From the web".into(), ..Default::default() };
        enrich(&mut m);
        assert_eq!((m.about.as_str(), m.license.as_str(), m.context), ("From the web", "Apache 2.0", Some(40960)));
        let mut unknown = Model { name: "nobody".into(), ..Default::default() };
        enrich(&mut unknown);
        assert_eq!(unknown, Model { name: "nobody".into(), ..Default::default() });
        let mut tags = vec![Tag { name: "qwen3:8b".into(), size: 5_300_000_000, ..Default::default() }, Tag { name: "qwen3:8b-fp16".into(), ..Default::default() }];
        enrich_tags(&mut tags);
        assert_eq!((tags[0].params.as_str(), tags[0].quant.as_str(), tags[0].size), ("8.2B", "Q4_K_M", 5_300_000_000));
        assert!(tags[1].params.is_empty());
    }

    #[test]
    fn filters_and_context() {
        let m = Model { caps: vec!["tools".into(), "vision".into()], ..Default::default() };
        assert!(has_cap(&m, None) && has_cap(&m, Some("vision")) && !has_cap(&m, Some("embedding")));
        assert_eq!(context_text(131072), "128K");
        assert_eq!(context_text(40960), "40K");
        assert_eq!(context_text(128000), "128K");
        assert_eq!(context_text(512), "512");
    }
}
