//! What the user keeps: media downloaded from the web (yt-dlp, media.rs) and the documents the agent
//! wrote (artifacts, scrolls.rs).
//!
//! Downloads: paste a link and press the audio or video key (Enter takes audio); the jobs under way show
//! their percent and a × that stops them, the finished ones open in their player when pressed. Grab
//! audio is one key that downloads the audio of the link on the clipboard. Both read `os-mcp
//! media-jobs` and hand the link to the shell (os-genui ops.rs `download`), which hands it to os-mcp.
//!
//! Artifacts: the scroll in dots, the newest documents with their age, a search that filters as it is
//! typed; a press (or Enter on the search: the first match) opens one as the artifacts panel does. It
//! reads `os-mcp artifacts-list` and blooms when a document arrives or changes.
use super::{col, el, row, Cx, Kit, P};
use serde_json::{json, Value};

const KINDS: &[&str] = &["audio", "video"];

pub const KITS: &[Kit] = &[
    Kit { id: "downloads", about: "paste a link, download its audio or video (yt-dlp); progress, then open", params: &[super::p("kind", P::Choice(KINDS))], sizes: &["2x2", "3x2"], build: downloads },
    Kit { id: "grabaudio", about: "one key: download the audio of the link on the clipboard", params: &[], sizes: &["1x1", "2x1"], build: grab_audio },
    Kit { id: "artifacts", about: "the agent's documents, newest first, with a search; a press opens one", params: &[], sizes: &["2x2", "2x1", "3x2"], build: artifacts },
];

/// The widgets whose source is an `os-mcp` command.
pub const IDS: &[&str] = &["downloads", "grabaudio", "artifacts"];

const JOBS_CMD: &str = "os-mcp media-jobs";
const ARTIFACTS_CMD: &str = "os-mcp artifacts-list";

/// The download jobs, often while one runs; no bloom (the percent changes all the time).
fn jobs_source() -> Value {
    json!({ "command": JOBS_CMD, "every": 3 })
}

/// A key's download of the typed link, then the field empties.
fn get(kind: &str) -> Value {
    json!([{ "download": "=state.url", "kind": kind }, { "clear": "url" }])
}

/// The jobs under way (percent, ×) and the finished ones (age; a press opens the file).
fn jobs_list(cx: &Cx, limit: Option<u32>) -> Value {
    let mut props = json!({ "items": "{{rows}}", "fields": ["name", "pct", "ts"], "empty": cx.t("Paste a link from YouTube, SoundCloud and more", "YouTube, SoundCloud ve dahasından bir bağlantı yapıştır") });
    if let Some(n) = limit {
        props["limit"] = json!(n);
    }
    el("Records", props)
}

// ---------------------------------------------------------------------------------------------
// Downloads
// ---------------------------------------------------------------------------------------------

fn downloads(cx: &Cx) -> Result<Value, String> {
    let enter = cx.text("kind").unwrap_or_else(|| "audio".into());
    let field = el("Input", json!({ "key": "url", "placeholder": cx.t("Paste a link", "Bağlantı yapıştır"), "do": get(&enter) }));
    let key = |icon: &str, en: &'static str, tr: &'static str, kind: &str| json!({ "icon": icon, "label": cx.t(en, tr), "do": get(kind) });
    let audio = key("music", "Download audio", "Sesi indir", "audio");
    let video = key("film", "Download video", "Videoyu indir", "video");
    let folder = json!({ "icon": "folder-open", "label": cx.t("Open the folder", "Klasörü aç"), "file": "{{dir}}" });
    let spec = if cx.wide() {
        // The field and its keys across the top; under them the jobs under way (percent, x) beside the
        // finished ones (age, a press opens), each headed with its count. No jobs at all: the one line
        // that says what to paste.
        let keys = el("Keypad", json!({ "key": "get", "columns": 3, "keys": [audio, video, folder] }));
        let getting = el("Records", json!({ "items": "{{= filter(data.rows, r => r.pct)}}", "fields": ["name", "pct"], "label": cx.t("Getting", "İniyor"), "empty": cx.t("Nothing under way", "İnen bir şey yok") }));
        let done = el("Records", json!({ "items": "{{= filter(data.rows, r => !r.pct)}}", "fields": ["name", "ts"], "label": cx.t("Done", "Bitti"), "empty": cx.t("Nothing yet", "Henüz yok") }));
        let mut jobs = row(vec![(6, getting), (6, done)]);
        jobs["props"]["when"] = json!("len(data.rows) > 0");
        let mut none = jobs_list(cx, None);
        none["props"]["when"] = json!("len(data.rows) == 0");
        col(vec![row(vec![(8, field), (4, keys)]), jobs, none])
    } else {
        let keys = el("Keypad", json!({ "key": "get", "columns": 2, "keys": [audio, video] }));
        col(vec![row(vec![(8, field), (4, keys)]), jobs_list(cx, None)])
    };
    Ok(json!({ "title": cx.t("Downloads", "İndirmeler"), "spec": spec, "source": jobs_source() }))
}

// ---------------------------------------------------------------------------------------------
// Grab audio
// ---------------------------------------------------------------------------------------------

fn grab_audio(cx: &Cx) -> Result<Value, String> {
    let key = json!({ "icon": "clipboard-paste", "label": cx.t("Audio of the copied link", "Kopyalanan bağlantı sesi"), "do": { "download": "clipboard", "kind": "audio" } });
    let spec = if crate::taste::dims(&cx.size).0 >= 2 {
        // Beside the key: the newest job, its percent or its age.
        row(vec![(4, el("Keypad", json!({ "key": "grab", "columns": 1, "keys": [key] }))), (8, jobs_list(cx, Some(1)))])
    } else {
        // The key beside how many are under way, and how many are done.
        let count = el("Metric", json!({ "key": "count", "label": cx.t("Getting", "İniyor"), "value": "{{active}}", "delta": format!("{{{{done}}}} {}", cx.t("done", "bitti")) }));
        let mut b = key;
        b["key"] = json!("grab");
        // Two halves (a one-cell body is narrower than twelve grid columns and their gaps).
        json!({ "type": "Stack", "props": { "direction": "horizontal", "gap": 16 }, "children": [el("Button", b), count] })
    };
    Ok(json!({ "title": cx.t("Grab audio", "Sesi kap"), "spec": spec, "source": jobs_source() }))
}

// ---------------------------------------------------------------------------------------------
// Artifacts
// ---------------------------------------------------------------------------------------------

/// A scroll in dots: two rolls wider than the sheet hanging between them, each with the paper's curl at
/// one end (top left, bottom right, as a scroll is drawn), and two lines of text on the sheet.
pub(crate) const SCROLL: [&str; 11] = [
    "0111111111110",
    "1001000000001",
    "0111111111110",
    "0010000000100",
    "0010111110100",
    "0010000000100",
    "0010111000100",
    "0010000000100",
    "0111111111110",
    "1000000001001",
    "0111111111110",
];

/// The documents whose title holds what is typed (any case).
const MATCHES: &str = "filter(data.rows, r => includes(upper(r.name), upper(state.q || '')))";

fn artifacts(cx: &Cx) -> Result<Value, String> {
    let glyph = el("Glyph", json!({ "key": "scroll", "bitmap": SCROLL }));
    let empty = cx.t("No artifacts yet", "Henüz belge yok");
    let source = json!({ "command": ARTIFACTS_CMD, "every": 20, "bloom": true });
    let title = cx.t("Artifacts", "Belgeler");
    if cx.rows() == 1 {
        // The strip: the scroll and the newest.
        let list = el("Records", json!({ "items": "{{rows}}", "fields": ["name", "ts"], "limit": 1, "empty": empty }));
        return Ok(json!({ "title": title, "spec": row(vec![(3, glyph), (9, list)]), "source": source }));
    }
    let search = el("Input", json!({ "key": "q", "placeholder": cx.t("Find", "Bul"), "live": true, "do": { "scroll": format!("={MATCHES}[0].id") }, "cancel": { "clear": "q" } }));
    let list = el("Records", json!({ "items": format!("{{{{= {MATCHES}}}}}"), "fields": ["name", "ts"], "empty": empty }));
    let count = el("Badge", json!({ "key": "count", "icon": "scroll-text", "text": "{{count}}" }));
    let spec = if cx.wide() {
        row(vec![(4, col(vec![glyph, count])), (8, col(vec![search, list]))])
    } else {
        col(vec![row(vec![(3, glyph), (9, search)]), list])
    };
    Ok(json!({ "title": title, "spec": spec, "source": source }))
}

// ---------------------------------------------------------------------------------------------
// Previews: what the commands answer, for the catalog.
// ---------------------------------------------------------------------------------------------

fn ago(secs: u64) -> u64 {
    crate::paths::now_secs().saturating_sub(secs)
}

pub fn jobs_preview(_: bool) -> Value {
    let dir = "/home/you/Downloads/Media";
    json!({
        "active": 2, "done": 6, "dir": dir, "newest": "Blue in Green",
        "rows": [
            { "id": "m1", "name": "Blue in Green", "pct": "42%", "remove": { "cancel_download": "m1" } },
            { "id": "m6", "name": "All Blues", "pct": "8%", "remove": { "cancel_download": "m6" } },
            { "id": "m2", "name": "So What (Live at Newport)", "ts": ago(600), "file": format!("{dir}/So What (Live at Newport) [m2].opus") },
            { "id": "m3", "name": "Flamenco Sketches", "ts": ago(7200), "file": format!("{dir}/Flamenco Sketches [m3].opus") },
            { "id": "m4", "name": "Freddie Freeloader", "ts": ago(86_400), "file": format!("{dir}/Freddie Freeloader [m4].opus") },
            { "id": "m5", "name": "Round Midnight", "ts": ago(172_800), "file": format!("{dir}/Round Midnight [m5].opus") },
            { "id": "m7", "name": "Take Five", "ts": ago(259_200), "file": format!("{dir}/Take Five [m7].opus") },
            { "id": "m8", "name": "Naima", "ts": ago(345_600), "file": format!("{dir}/Naima [m8].opus") }
        ]
    })
}

pub fn artifacts_preview(tr: bool) -> Value {
    let docs: [(&str, &str, &str, u64); 5] = [
        ("trip-plan", "Trip plan for Cappadocia", "Kapadokya gezi planı", 900),
        ("battery-findings", "Laptop battery findings", "Dizüstü pil bulguları", 5400),
        ("morning-brief", "Morning brief", "Sabah özeti", 30_000),
        ("router-setup", "Router setup notes", "Modem kurulum notları", 90_000),
        ("reading-list", "Books for the winter", "Kış için kitaplar", 300_000),
    ];
    let rows: Vec<Value> = docs.iter().map(|(id, en, t, age)| json!({ "id": id, "name": if tr { t } else { en }, "ts": ago(*age), "do": { "scroll": id } })).collect();
    json!({ "count": 12, "newest": rows[0]["name"], "rows": rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand(kit: &str, params: Value, size: &str) -> Value {
        super::super::expand_in(super::super::find(kit).unwrap(), Some(&params), size, false).unwrap().args
    }

    fn walk<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(m) => {
                if m.contains_key("type") {
                    out.push(v);
                }
                m.values().for_each(|x| walk(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }

    fn of_type<'a>(spec: &'a Value, ty: &str) -> Vec<&'a Value> {
        let mut all = Vec::new();
        walk(spec, &mut all);
        all.into_iter().filter(|e| e["type"] == ty).collect()
    }

    /// Every key downloads the typed link (or the copied one) through the checked `download` bridge.
    #[test]
    fn download_keys_hand_the_link_to_the_bridge() {
        use crate::spec::ops::{apply, parse, Clock, Effect};
        let clock = Clock { now: 0.0, today: 0.0 };
        for size in ["2x2", "3x2"] {
            let a = expand("downloads", json!({}), size);
            assert_eq!(a["source"]["command"], JOBS_CMD);
            let keys = of_type(&a["spec"], "Keypad")[0]["props"]["keys"].clone();
            let mut kinds = Vec::new();
            for k in keys.as_array().unwrap().iter().filter(|k| k.get("do").is_some()) {
                let fx = apply(&mut json!({ "url": "https://youtu.be/x" }), &parse(&k["do"]).unwrap(), &Value::Null, clock).unwrap();
                match &fx[0] {
                    Effect::Download { url: Some(u), kind } if u == "https://youtu.be/x" => kinds.push(kind.clone()),
                    other => panic!("{other:?}"),
                }
            }
            assert_eq!(kinds, ["audio", "video"]);
            let enter = &of_type(&a["spec"], "Input")[0]["props"]["do"];
            let mut st = json!({ "url": "https://youtu.be/x" });
            assert!(matches!(&apply(&mut st, &parse(enter).unwrap(), &Value::Null, clock).unwrap()[0], Effect::Download { kind, .. } if kind == "audio"));
            assert!(st.get("url").is_none(), "the field empties");
            // A link that is not one does nothing: the key turns red, the field keeps it.
            assert!(apply(&mut json!({ "url": "rm -rf ~" }), &parse(enter).unwrap(), &Value::Null, clock).is_err());
        }
        let v = expand("downloads", json!({ "kind": "video" }), "2x2");
        assert_eq!(of_type(&v["spec"], "Input")[0]["props"]["do"][0]["kind"], "video", "Enter takes the kind param");
        for size in ["1x1", "2x1"] {
            let g = expand("grabaudio", json!({}), size);
            let keypad = of_type(&g["spec"], "Keypad");
            let key = match keypad.first() {
                Some(k) => &k["props"]["keys"][0],
                None => &of_type(&g["spec"], "Button")[0]["props"],
            };
            let fx = apply(&mut json!({}), &parse(&key["do"]).unwrap(), &Value::Null, clock).unwrap();
            assert_eq!(fx, vec![Effect::Download { url: None, kind: "audio".into() }], "the copied link");
            assert!(key["icon"].is_string(), "icon first");
        }
    }

    /// The search filters by the title in any case; Enter opens the first match the panel's way.
    #[test]
    fn the_artifact_search_filters_and_opens_the_first_match() {
        use crate::spec::expr::{eval, parse as expr, Env};
        use crate::spec::ops::{apply, parse, Clock, Effect};
        let data = artifacts_preview(false);
        let pick = |q: &str| {
            let state = json!({ "q": q });
            let env = Env::new(&state, &data, 0.0, 0.0);
            let v = eval(&expr(&format!("={MATCHES}")).unwrap(), &env).unwrap();
            v.as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(pick("").len(), 5, "everything while nothing is typed");
        assert_eq!(pick("BATTERY"), ["battery-findings"]);
        assert_eq!(pick("in"), ["battery-findings", "morning-brief", "reading-list"]);
        assert_eq!(pick("no"), ["router-setup"], "any case");
        assert!(pick("xyz").is_empty());
        let a = expand("artifacts", json!({}), "2x2");
        let input = of_type(&a["spec"], "Input")[0];
        assert_eq!(input["props"]["live"], true, "it filters as it is typed");
        let enter = parse(&input["props"]["do"]).unwrap();
        let fx = apply(&mut json!({ "q": "plan" }), &enter, &data, Clock { now: 0.0, today: 0.0 }).unwrap();
        assert_eq!(fx, vec![Effect::Scroll("trip-plan".into())]);
        assert!(apply(&mut json!({ "q": "xyz" }), &enter, &data, Clock { now: 0.0, today: 0.0 }).is_err(), "no match: nothing opens");
        assert_eq!(a["source"], json!({ "command": ARTIFACTS_CMD, "every": 20, "bloom": true }), "it blooms when a document arrives");
    }

    #[test]
    fn the_scroll_glyph_is_a_glyph() {
        assert!(SCROLL.iter().all(|r| r.len() == SCROLL[0].len()));
        let lit: usize = SCROLL.iter().map(|r| r.matches('1').count()).sum();
        assert!(lit >= 8 && SCROLL.len() <= 16, "at most 16x16, at least 8 lit (os-genui glyph.rs)");
        // The rolls overhang the sheet on both sides, and their curls sit at opposite ends.
        let first = |r: &str| r.find('1').unwrap();
        assert!(first(SCROLL[1]) < first(SCROLL[5]) && SCROLL[1].rfind('1') > SCROLL[5].rfind('1'));
        assert_eq!(SCROLL[1].chars().rev().collect::<String>(), SCROLL[9], "the bottom curl mirrors the top one");
    }
}
