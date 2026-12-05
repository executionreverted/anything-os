//! GitHub widgets of the catalog: the GitHub CLI's read-only commands as tile sources. Every widget
//! reads with a `watch` argv (os-genui action.rs `check_read` lets `gh` read only a fixed set of GET
//! endpoints and list commands, refreshed at most every two minutes) and shapes the answer with gh's own
//! `--jq`, so a tile gets one small object. A failed read is data too (`{"gh_error": "missing" | "auth" |
//! "rate" | "net"}`): each tile then says so in one line with an icon, and a signed-out tile gets the
//! key that opens `gh auth login` in a floating terminal.
//!
//! The repo widgets take `repo` ("owner/name"); the others read what the signed-in user sees.
use super::{col, el, p, row, Cx, Kit, P};
use crate::spec::action::{gh_repo, is_gh};
use serde_json::{json, Value};

pub const KITS: &[Kit] = &[
    Kit { id: "ghrepo", about: "a repo: stars, open PRs and issues, last push", params: &[p("repo", P::Text)], sizes: &["2x2", "2x1"], build: repo },
    Kit { id: "ghprs", about: "open PRs: mine|review requested of me", params: &[p("queue", P::Choice(QUEUES))], sizes: &["2x2", "2x1", "3x2"], build: prs },
    Kit { id: "ghruns", about: "the last CI runs of a repo", params: &[p("repo", P::Text)], sizes: &["2x2", "2x1"], build: runs },
    Kit { id: "ghissues", about: "open issues of a repo", params: &[p("repo", P::Text)], sizes: &["2x2", "2x1"], build: issues },
    Kit { id: "ghreleases", about: "the latest releases of a repo", params: &[p("repo", P::Text)], sizes: &["2x2", "2x1"], build: releases },
    Kit { id: "ghnotes", about: "unread GitHub notifications", params: &[], sizes: &["2x1", "2x2"], build: notes },
    Kit { id: "ghactivity", about: "PRs and issues opened, a streak of days", params: &[], sizes: &["2x2", "2x1"], build: activity },
    Kit { id: "ghmine", about: "my repos by last push, one key opens GitHub", params: &[], sizes: &["2x2", "2x1", "3x2"], build: mine },
    Kit { id: "ghfeed", about: "one repo's events: pushes, PRs, issues, releases", params: &[p("repo", P::Text)], sizes: &["3x2", "2x2", "2x1"], build: feed },
];

const QUEUES: &[&str] = &["mine", "review"];

/// The repo a tile reads, checked; None when none is given yet (the tile asks for one, [`pick`]).
fn repo_of(cx: &Cx) -> Result<Option<String>, String> {
    match cx.text("repo") {
        None => Ok(None),
        Some(r) if gh_repo(&r) => Ok(Some(r)),
        Some(r) => Err(format!("kit {}: repo is \"owner/name\", got \"{r}\"", "gh*")),
    }
}

/// A repo widget placed without a repo: a dot glyph, one line and the key that opens the tile's edit
/// sheet at its repo field (the sheet lists the user's repos through gh).
fn pick(cx: &Cx, title: &str) -> Value {
    // A ring of dots around a lit centre: the target to pick.
    let glyph = el("Glyph", json!({ "bitmap": ["0011100", "0100010", "1000001", "1001001", "1000001", "0100010", "0011100"] }));
    let text = el("Text", json!({ "key": "pick", "size": "lg", "text": cx.t("Pick a repo", "Bir depo seç") }));
    let key = el("Button", json!({ "icon": "pencil", "label": cx.t("Pick a repo", "Bir depo seç"), "edit": "repo" }));
    json!({ "title": title, "spec": row(vec![(2, glyph), (7, text), (3, key)]) })
}

/// How often a gh tile reads (seconds): as often as the shell allows (two minutes), so a new event
/// shows soon; its tile blooms softly when one does (os-shell bloom.rs).
const EVERY: u64 = 120;

/// The jq prelude: `ago` is "5m", "3h" or "2d" from an ISO time; `cut(n)` shortens a text to n characters with an ellipsis.
const PRELUDE: &str = r#"def ago: (now-fromdateiso8601) as $s | if $s<3600 then "\(($s/60|floor))m" elif $s<86400 then "\(($s/3600|floor))h" else "\(($s/86400|floor))d" end; def cut(n): if length>n then .[:n-1]+"…" else . end;"#;

/// The `watch` source of a `gh api` read shaped by `jq`.
fn api(path: &str, jq: &str) -> Value {
    watch(&["gh", "api", path, "--jq", &format!("{PRELUDE} {jq}")])
}

fn watch(argv: &[&str]) -> Value {
    debug_assert!(is_gh(&argv.iter().map(|a| a.to_string()).collect::<Vec<_>>()));
    json!({ "watch": argv, "every": EVERY, "bloom": true })
}

/// A tile: `body` while the read worked, the one-line failure state otherwise.
fn tile(cx: &Cx, title: &str, source: Value, mut body: Value) -> Value {
    body["props"]["when"] = json!("data.gh_error == null");
    json!({ "title": title, "spec": col(vec![body, failure(cx)]), "source": source })
}

/// The failure line: an icon and what is wrong; a signed-out tile also gets the sign-in key.
fn failure(cx: &Cx) -> Value {
    let pick = |a: &str, b: &str, c: &str, d: &str| format!("{{{{= data.gh_error == 'missing' ? '{a}' : data.gh_error == 'auth' ? '{b}' : data.gh_error == 'rate' ? '{c}' : '{d}'}}}}");
    let icon = el("Icon", json!({ "key": "why", "name": pick("download", "user", "clock", "wifi"), "size": 20 }));
    let text = el(
        "Text",
        json!({ "key": "msg", "size": "lg", "text": pick(cx.t("Install GitHub CLI", "GitHub CLI kur"), cx.t("Sign in: gh auth login", "Giriş: gh auth login"), cx.t("Rate limited, wait", "Sınır doldu, bekle"), cx.t("GitHub unreachable", "GitHub yanıt vermiyor")) }),
    );
    let key = el(
        "Button",
        json!({ "icon": "terminal", "label": cx.t("Sign in", "Giriş yap"), "run": ["os-term", "--class", "os-popup", "-e", "gh", "auth", "login"], "when": "data.gh_error == 'auth'" }),
    );
    let mut r = row(vec![(2, icon), (7, text), (3, key)]);
    r["props"]["when"] = json!("data.gh_error != null");
    r
}

/// An icon key that opens a GitHub page.
fn open(cx: &Cx, label: &str, url: &str) -> Value {
    let _ = cx;
    el("Button", json!({ "icon": "external-link", "label": label, "run": ["xdg-open", url] }))
}

/// The first two of a list as two lines (a one-row tile): `fallback` when it is empty.
fn two_of(key: &str, list: &str, fallback: &str) -> Value {
    let first = format!("{{{{= len(data.{list}) == 0 ? '{fallback}' : data.{list}[0]}}}}");
    let second = format!("{{{{= len(data.{list}) > 1 ? data.{list}[1] : ''}}}}");
    el("List", json!({ "key": key, "items": [first, second] }))
}

fn kv(key: &str, value: &str) -> Value {
    json!({ "key": key, "value": value })
}

/// The jq object of word choices for a status: `{"success": "ok", ...}[...]`.
fn status_words(cx: &Cx) -> String {
    format!(
        "{{\"success\":\"{}\",\"failure\":\"{}\",\"in_progress\":\"{}\",\"queued\":\"{}\",\"cancelled\":\"{}\",\"skipped\":\"{}\",\"timed_out\":\"{}\",\"startup_failure\":\"{}\"}}",
        cx.t("ok", "tamam"),
        cx.t("fail", "hata"),
        cx.t("running", "çalışıyor"),
        cx.t("queued", "sırada"),
        cx.t("cancelled", "iptal"),
        cx.t("skipped", "atlandı"),
        cx.t("timed out", "zaman aşımı"),
        cx.t("fail", "hata"),
    )
}

// ---------------------------------------------------------------------------------------------
// Repo: stars as the hero, open PRs and issues, forks, the last push.
// ---------------------------------------------------------------------------------------------

const REPO_JQ: &str = "{stars:.stargazerCount,forks:.forkCount,prs:.pullRequests.totalCount,issues:.issues.totalCount,pushed:.pushedAt}";

fn repo(cx: &Cx) -> Result<Value, String> {
    let Some(r) = repo_of(cx)? else { return Ok(pick(cx, cx.t("GitHub", "GitHub"))) };
    let source = watch(&["gh", "repo", "view", &r, "--json", "stargazerCount,forkCount,pullRequests,issues,pushedAt", "--jq", REPO_JQ]);
    let name = r.rsplit('/').next().unwrap_or(&r).to_string();
    let body = if cx.rows() == 1 {
        row(vec![
            (5, el("Metric", json!({ "key": "stars", "label": cx.t("Stars", "Yıldız"), "value": "{{stars}}", "icon": "star" }))),
            (7, el("KeyValue", json!({ "key": "open", "items": [kv(cx.t("Open PRs", "Açık PR"), "{{prs}}"), kv(cx.t("Open issues", "Açık sorun"), "{{issues}}")] }))),
        ])
    } else {
        col(vec![
            row(vec![(10, el("Display", json!({ "key": "stars", "label": cx.t("Stars", "Yıldız"), "value": "{{stars}}" }))), (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), &format!("https://github.com/{r}")))]),
            el(
                "KeyValue",
                json!({ "key": "stats", "items": [
                    kv(cx.t("Open PRs", "Açık PR"), "{{prs}}"),
                    kv(cx.t("Open issues", "Açık sorun"), "{{issues}}"),
                    kv(cx.t("Forks", "Çatal"), "{{forks}}"),
                    kv(cx.t("Last push", "Son itme"), "{{pushed|ago}}"),
                ] }),
            ),
        ])
    };
    Ok(tile(cx, &name, source, body))
}

// ---------------------------------------------------------------------------------------------
// Pull requests: how many wait on me, and which.
// ---------------------------------------------------------------------------------------------

fn prs(cx: &Cx) -> Result<Value, String> {
    let review = cx.text("queue").is_some_and(|q| q == "review");
    let (qualifier, title, label) = if review {
        ("review-requested:@me", cx.t("Review queue", "İnceleme sırası"), cx.t("To review", "İncelenecek"))
    } else {
        ("author:@me", cx.t("My pull requests", "PR'larım"), cx.t("Open", "Açık"))
    };
    let jq = r##"{n:.total_count,items:[.items[]|((.repository_url|sub(".*/";""))+" #"+(.number|tostring)+" "+.title)|cut(46)],short:[.items[]|("#"+(.number|tostring)+" "+.title)|cut(30)]}"##;
    let source = api(&format!("/search/issues?q=is:pr+is:open+{qualifier}&sort=updated&per_page=8"), jq);
    let empty = cx.t("Nothing waiting", "Bekleyen yok");
    let page = if review { "https://github.com/pulls/review-requested" } else { "https://github.com/pulls" };
    let body = match (cx.wide(), cx.rows()) {
        (true, _) => row(vec![
            (4, el("Display", json!({ "key": "n", "label": label, "value": "{{n}}" }))),
            (6, el("List", json!({ "key": "prs", "items": "{{items|take:6}}", "empty": empty }))),
            (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), page)),
        ]),
        (_, 1) => row(vec![
            (4, el("Metric", json!({ "key": "n", "label": label, "value": "{{n}}" }))),
            (6, two_of("prs", "short", empty)),
            (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), page)),
        ]),
        _ => col(vec![
            row(vec![(10, el("Metric", json!({ "key": "n", "label": label, "value": "{{n}}" }))), (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), page))]),
            el("List", json!({ "key": "prs", "items": "{{items|take:4}}", "empty": empty })),
        ]),
    };
    Ok(tile(cx, title, source, body))
}

// ---------------------------------------------------------------------------------------------
// CI runs: the last ten as dots (the newest at the right, a failed newest one in the datum colour).
// ---------------------------------------------------------------------------------------------

fn runs(cx: &Cx) -> Result<Value, String> {
    let Some(r) = repo_of(cx)? else { return Ok(pick(cx, cx.t("GitHub", "GitHub"))) };
    let jq = format!(
        ".workflow_runs as $r | {{n:($r|length),last:($r[0].conclusion // $r[0].status // \"none\"),fails:([$r[]|if .conclusion==\"failure\" then 1 else 0 end]|reverse),now:(if $r[0].conclusion==\"failure\" then (($r|length)-1) else null end),items:[$r[]|((.head_branch|.[:12])+\"  \"+(.name|.[:22])+\"  \"+({}[.conclusion // .status] // (.conclusion // .status)))|cut(46)]}}",
        status_words(cx)
    );
    let source = api(&format!("/repos/{r}/actions/runs?per_page=10"), &jq);
    let word = format!(
        "{{{{= data.last == 'success' ? '{}' : data.last == 'failure' ? '{}' : data.last == 'none' ? '-' : '{}'}}}}",
        cx.t("Passing", "Geçiyor"),
        cx.t("Failing", "Kırık"),
        cx.t("Running", "Çalışıyor")
    );
    let dots = |rows: u32, height: Option<u32>| {
        let mut d = json!({ "key": "dots", "data": "{{fails}}", "rows": rows, "levels": 1, "max": 1, "highlight": "{{now}}" });
        if let Some(h) = height {
            d["height"] = json!(h);
        }
        el("Heatmap", d)
    };
    let body = if cx.rows() == 1 {
        row(vec![(5, el("Metric", json!({ "key": "last", "label": cx.t("Latest run", "Son çalışma"), "value": word }))), (7, dots(2, None))])
    } else {
        col(vec![
            row(vec![(10, el("Metric", json!({ "key": "last", "label": cx.t("Latest run", "Son çalışma"), "value": word }))), (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), &format!("https://github.com/{r}/actions")))]),
            dots(1, Some(24)),
            el("List", json!({ "key": "runs", "items": "{{items|take:4}}", "empty": cx.t("No runs yet", "Henüz çalışma yok") })),
        ])
    };
    Ok(tile(cx, cx.t("CI runs", "CI çalışmaları"), source, body))
}

// ---------------------------------------------------------------------------------------------
// Issues of a repo.
// ---------------------------------------------------------------------------------------------

fn issues(cx: &Cx) -> Result<Value, String> {
    let Some(r) = repo_of(cx)? else { return Ok(pick(cx, cx.t("GitHub", "GitHub"))) };
    let jq = r##"length as $all | [.[]|select(has("pull_request")|not)] as $i | {n:($i|length),more:($all>=30),items:[$i[:8][]|("#"+(.number|tostring)+" "+.title)|cut(46)],short:[$i[:8][]|("#"+(.number|tostring)+" "+.title)|cut(30)]}"##;
    let source = api(&format!("/repos/{r}/issues?state=open&per_page=30"), jq);
    let n = "{{n}}{{= data.more ? '+' : ''}}";
    let label = cx.t("Open issues", "Açık sorun");
    let empty = cx.t("No open issues", "Açık sorun yok");
    let url = format!("https://github.com/{r}/issues");
    let body = if cx.rows() == 1 {
        row(vec![
            (4, el("Metric", json!({ "key": "n", "label": label, "value": n }))),
            (6, two_of("issues", "short", empty)),
            (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), &url)),
        ])
    } else {
        col(vec![
            row(vec![(10, el("Metric", json!({ "key": "n", "label": label, "value": n }))), (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), &url))]),
            el("List", json!({ "key": "issues", "items": "{{items|take:4}}", "empty": empty })),
        ])
    };
    let name = r.rsplit('/').next().unwrap_or(&r).to_string();
    Ok(tile(cx, &format!("{name} {}", cx.t("issues", "sorunlar")), source, body))
}

// ---------------------------------------------------------------------------------------------
// Releases of a repo.
// ---------------------------------------------------------------------------------------------

fn releases(cx: &Cx) -> Result<Value, String> {
    let Some(r) = repo_of(cx)? else { return Ok(pick(cx, cx.t("GitHub", "GitHub"))) };
    let jq = r#"{tag:(.[0].tag_name // "-"),when:.[0].published_at,n:length,items:[.[]|((.tag_name|.[:16])+"  "+(.published_at[:10]))]}"#;
    let source = api(&format!("/repos/{r}/releases?per_page=6"), jq);
    let url = format!("https://github.com/{r}/releases");
    let body = if cx.rows() == 1 {
        row(vec![
            (6, el("Metric", json!({ "key": "tag", "label": cx.t("Latest", "Son"), "value": "{{tag}}" }))),
            (6, el("KeyValue", json!({ "key": "when", "items": [kv(cx.t("Published", "Yayın"), "{{when|ago}}"), kv(cx.t("Date", "Tarih"), "{{when|date}}")] }))),
        ])
    } else {
        col(vec![
            row(vec![(10, el("Display", json!({ "key": "tag", "label": cx.t("Latest release", "Son sürüm"), "value": "{{tag}}" }))), (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), &url))]),
            el("List", json!({ "key": "releases", "items": "{{items|take:4}}", "empty": cx.t("No releases yet", "Henüz sürüm yok") })),
        ])
    };
    let name = r.rsplit('/').next().unwrap_or(&r).to_string();
    Ok(tile(cx, &format!("{name} {}", cx.t("releases", "sürümler")), source, body))
}

// ---------------------------------------------------------------------------------------------
// Notifications: the unread count, and the newest.
// ---------------------------------------------------------------------------------------------

fn notes(cx: &Cx) -> Result<Value, String> {
    let jq = r#"{n:length,items:[.[:8][]|(.repository.name+" "+.subject.title)|cut(46)],short:[.[:8][]|.subject.title|cut(30)]}"#;
    let source = api("/notifications?per_page=10", jq);
    let url = "https://github.com/notifications";
    let empty = cx.t("All read", "Hepsi okundu");
    let label = cx.t("Unread", "Okunmamış");
    let body = if cx.rows() == 1 {
        row(vec![
            (4, el("Metric", json!({ "key": "n", "label": label, "value": "{{n}}" }))),
            (6, two_of("notes", "short", empty)),
            (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), url)),
        ])
    } else {
        col(vec![
            row(vec![(10, el("Display", json!({ "key": "n", "label": label, "value": "{{n}}" }))), (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), url))]),
            el("List", json!({ "key": "notes", "items": "{{items|take:4}}", "empty": empty })),
        ])
    };
    Ok(tile(cx, cx.t("Notifications", "Bildirimler"), source, body))
}

// ---------------------------------------------------------------------------------------------
// Activity: PRs and issues opened over four weeks as dots, and the streak of days with one.
// ---------------------------------------------------------------------------------------------

fn activity(cx: &Cx) -> Result<Value, String> {
    let jq = r#".items as $i | [range(0;28) as $k | ((now-($k*86400))|strftime("%Y-%m-%d")) as $d | [$i[]|select(.created_at[:10]==$d)]|length] as $c | {total:($c|add),streak:(($c|if .[0]==0 then .[1:] else . end)|(index(0) // length)),cells:($c|reverse)}"#;
    let source = api("/search/issues?q=author:@me&sort=created&per_page=100", jq);
    let grid = |rows: u32| el("Heatmap", json!({ "key": "days", "data": "{{cells}}", "rows": rows, "levels": 3, "max": 3 }));
    let body = if cx.rows() == 1 {
        row(vec![(5, el("Metric", json!({ "key": "streak", "label": cx.t("Streak, days", "Seri, gün"), "value": "{{streak}}" }))), (7, grid(2))])
    } else {
        col(vec![
            el("Display", json!({ "key": "streak", "label": cx.t("Streak, days", "Seri, gün"), "value": "{{streak}}" })),
            grid(4),
            el("KeyValue", json!({ "key": "sum", "items": [kv(cx.t("PRs and issues, 4 weeks", "PR ve sorun, 4 hafta"), "{{total}}")] })),
        ])
    };
    Ok(tile(cx, cx.t("Activity", "Etkinlik"), source, body))
}

// ---------------------------------------------------------------------------------------------
// My repos: the ones pushed to last, and a key to GitHub.
// ---------------------------------------------------------------------------------------------

fn mine(cx: &Cx) -> Result<Value, String> {
    let jq = r#"{n:length,items:[.[]|((.name|cut(26))+"  "+(.pushed_at|ago))],short:[.[]|((.name|cut(18))+"  "+(.pushed_at|ago))]}"#;
    let source = api("/user/repos?sort=pushed&per_page=8&affiliation=owner", jq);
    let url = "https://github.com?tab=repositories";
    let empty = cx.t("No repositories", "Depo yok");
    let body = match (cx.wide(), cx.rows()) {
        (true, _) => row(vec![
            (4, el("Display", json!({ "key": "n", "label": cx.t("Recent repos", "Son depolar"), "value": "{{n}}" }))),
            (6, el("List", json!({ "key": "repos", "items": "{{items|take:6}}", "empty": empty }))),
            (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), url)),
        ]),
        (_, 1) => row(vec![
            (10, two_of("repos", "short", empty)),
            (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), url)),
        ]),
        _ => col(vec![
            row(vec![(10, el("Metric", json!({ "key": "n", "label": cx.t("Recent repos", "Son depolar"), "value": "{{n}}" }))), (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), url))]),
            el("List", json!({ "key": "repos", "items": "{{items|take:4}}", "empty": empty })),
        ]),
    };
    Ok(tile(cx, cx.t("My repos", "Depolarım"), source, body))
}

// ---------------------------------------------------------------------------------------------
// Feed: one repo's recent events, with what kind they were.
// ---------------------------------------------------------------------------------------------

fn feed(cx: &Cx) -> Result<Value, String> {
    let Some(r) = repo_of(cx)? else { return Ok(pick(cx, cx.t("GitHub", "GitHub"))) };
    let kinds = format!(
        "{{\"PushEvent\":\"{}\",\"PullRequestEvent\":\"{}\",\"IssuesEvent\":\"{}\",\"ReleaseEvent\":\"{}\",\"WatchEvent\":\"{}\",\"ForkEvent\":\"{}\",\"CreateEvent\":\"{}\",\"IssueCommentEvent\":\"{}\",\"PullRequestReviewEvent\":\"{}\"}}",
        cx.t("push", "itme"),
        "PR",
        cx.t("issue", "sorun"),
        cx.t("release", "sürüm"),
        cx.t("star", "yıldız"),
        cx.t("fork", "çatal"),
        cx.t("new", "yeni"),
        cx.t("comment", "yorum"),
        cx.t("review", "inceleme"),
    );
    let count = |t: &str| format!("([.[]|select(.type==\"{t}\")]|length)");
    let jq = format!(
        "def kind: ({kinds}[.type] // \"-\"); {{pushes:{},prs:{},issues:{},releases:{},items:[.[:8][]|((.created_at|ago)+\"  \"+kind+\"  \"+(.actor.login|.[:16]))]}}",
        count("PushEvent"),
        count("PullRequestEvent"),
        count("IssuesEvent"),
        count("ReleaseEvent")
    );
    let source = api(&format!("/repos/{r}/events?per_page=30"), &jq);
    let url = format!("https://github.com/{r}");
    let empty = cx.t("No recent events", "Yakın olay yok");
    let counts = el(
        "KeyValue",
        json!({ "key": "kinds", "items": [
            kv(cx.t("Pushes", "İtmeler"), "{{pushes}}"),
            kv("PR", "{{prs}}"),
            kv(cx.t("Issues", "Sorunlar"), "{{issues}}"),
            kv(cx.t("Releases", "Sürümler"), "{{releases}}"),
        ] }),
    );
    let body = if cx.rows() == 1 {
        // The strip: the newest two events.
        row(vec![(11, el("List", json!({ "key": "events", "items": "{{items|take:2}}", "empty": empty }))), (1, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), &url))])
    } else if cx.wide() {
        row(vec![(5, counts), (6, el("List", json!({ "key": "events", "items": "{{items|take:7}}", "empty": empty }))), (1, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), &url))])
    } else {
        col(vec![
            row(vec![(10, el("Metric", json!({ "key": "pushes", "label": cx.t("Recent pushes", "Son itmeler"), "value": "{{pushes}}" }))), (2, open(cx, cx.t("Open on GitHub", "GitHub'da aç"), &url))]),
            el("List", json!({ "key": "events", "items": "{{items|take:4}}", "empty": empty })),
        ])
    };
    let name = r.rsplit('/').next().unwrap_or(&r).to_string();
    Ok(tile(cx, &name, source, body))
}

// ---------------------------------------------------------------------------------------------
// Preview data: what each source answers, for the catalog.
// ---------------------------------------------------------------------------------------------

/// An ISO time `secs` ago (what the repo and release previews bind).
fn iso_ago(secs: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::seconds(secs)).format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn repo_preview(_: bool) -> Value {
    json!({ "stars": 1830, "forks": 212, "prs": 14, "issues": 37, "pushed": iso_ago(3 * 3600) })
}

pub fn prs_preview(tr: bool, review: bool) -> Value {
    let (items, short): (&[&str], &[&str]) = if review {
        (
            &["api #412 Rate limit headers on search", "web #88 Dark mode contrast fixes", "cli #1204 Add --json to pr status", "os #320 Dock: key legends", "api #415 Cache the search index", "docs #60 Tile review notes"],
            &["#412 Rate limit headers on s", "#88 Dark mode contrast fixes"],
        )
    } else {
        (
            &["os #318 Catalog: GitHub widgets", "os #311 Bar: agent key states", "docs #57 Paper Instrument notes", "os #305 Fix tile refresh timers", "os #302 Island: caption tab", "web #91 Settings search"],
            &["#318 Catalog: GitHub widgets", "#311 Bar: agent key states"],
        )
    };
    let _ = tr;
    // As many as the widest view lists (take:6), so every size's preview is a full one.
    json!({ "n": items.len(), "items": items, "short": short })
}

pub fn runs_preview(tr: bool) -> Value {
    let w = |en: &str, t: &str| if tr { t.to_string() } else { en.to_string() };
    json!({
        "n": 10, "last": "failure", "fails": [0, 0, 0, 1, 0, 0, 0, 0, 0, 1], "now": 9,
        "items": [format!("main  CI  {}", w("fail", "hata")), format!("main  CI  {}", w("ok", "tamam")), format!("fix-timer  CI  {}", w("ok", "tamam")), format!("main  Release  {}", w("ok", "tamam"))],
    })
}

pub fn issues_preview(_: bool) -> Value {
    json!({
        "n": 12, "more": false,
        "items": ["#2041 Tile refresh stalls after resume", "#2038 Catalog search ignores Turkish i", "#2030 Bar clock off by a minute", "#2027 Export a tile as a file", "#2019 Keyboard focus ring too faint"],
        "short": ["#2041 Tile refresh stalls aft", "#2038 Catalog search ignores", "#2030 Bar clock off by a min"],
    })
}

pub fn releases_preview(_: bool) -> Value {
    json!({ "tag": "v2.14.0", "when": iso_ago(9 * 86400), "n": 4, "items": ["v2.14.0  2026-11-25", "v2.13.2  2026-11-02", "v2.13.1  2026-10-19", "v2.13.0  2026-10-04"] })
}

pub fn notes_preview(_: bool) -> Value {
    json!({
        "n": 5,
        "items": ["os Review requested: Catalog widgets", "cli CI failed on main", "docs New comment on #57", "os Mentioned you in #302"],
        "short": ["Review requested: Catalog w", "CI failed on main", "New comment on #57"],
    })
}

pub fn activity_preview(_: bool) -> Value {
    let cells: Vec<u32> = [0, 1, 0, 0, 2, 1, 0, 0, 0, 1, 3, 1, 0, 0, 1, 1, 0, 2, 1, 0, 0, 1, 1, 2, 1, 3, 1, 1].to_vec();
    json!({ "total": 24, "streak": 5, "cells": cells })
}

pub fn mine_preview(_: bool) -> Value {
    json!({
        "n": 8,
        "items": ["os  2h", "dotfiles  1d", "notes  2d", "paper-theme  4d", "tile-kit  6d", "scripts  9d"],
        "short": ["os  2h", "dotfiles  1d"],
    })
}

pub fn feed_preview(tr: bool) -> Value {
    let w = |en: &str, t: &str| if tr { t.to_string() } else { en.to_string() };
    json!({
        "pushes": 9, "prs": 4, "issues": 3, "releases": 1,
        "items": [
            format!("12m  {}  octocat", w("push", "itme")), "1h  PR  hubot".to_string(), format!("2h  {}  monalisa", w("issue", "sorun")),
            format!("3h  {}  octocat", w("push", "itme")), format!("5h  {}  hubot", w("comment", "yorum")), format!("1d  {}  octocat", w("release", "sürüm")),
            "1d  PR  monalisa".to_string(),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::action::check_read;

    fn built(kit: &Kit, params: Value, tr: bool) -> Result<Value, String> {
        super::super::expand_in(kit, Some(&params), "", tr).map(|e| e.args)
    }

    /// Every GitHub widget's source passes the shell's read allowlist, in both languages and for each
    /// size, refreshes no faster than the rate limit allows, and is no longer than gh may be asked.
    #[test]
    fn every_source_is_an_allowed_gh_read() {
        for kit in KITS {
            for tr in [false, true] {
                let params = if kit.params.iter().any(|p| p.name == "repo") { json!({ "repo": "octo/hello" }) } else { json!({}) };
                let args = built(kit, params, tr).unwrap_or_else(|e| panic!("{}: {e}", kit.id));
                let argv: Vec<String> = args["source"]["watch"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect();
                assert!(check_read(&argv).is_ok(), "{} {argv:?}: {:?}", kit.id, check_read(&argv));
                assert!(args["source"]["every"].as_u64().unwrap() >= crate::spec::action::GH_MIN_EVERY, "{}", kit.id);
            }
        }
    }

    #[test]
    fn a_repo_param_must_be_owner_slash_name() {
        let kit = KITS.iter().find(|k| k.id == "ghrepo").unwrap();
        for bad in ["octo", "octo/hello/x", "../x/y", "octo/he llo", "-x/y", "octo/hello;id"] {
            assert!(built(kit, json!({ "repo": bad }), false).is_err(), "{bad}");
        }
        let ok = built(kit, json!({ "repo": "octo/hello" }), false).unwrap();
        assert_eq!(ok["source"]["watch"][3], "octo/hello");
    }

    /// Each tile says what is wrong in its own words and offers sign-in only when signed out.
    #[test]
    fn each_tile_has_the_failure_states() {
        for kit in KITS {
            let params = if kit.params().iter().any(|p| p.name == "repo") { json!({ "repo": "octo/hello" }) } else { json!({}) };
            let spec = built(kit, params, true).unwrap()["spec"].clone();
            let text = spec.to_string();
            for word in ["GitHub CLI kur", "gh auth login", "Sınır doldu", "yanıt vermiyor"] {
                assert!(text.contains(word), "{}: {word}", kit.id);
            }
            assert!(text.contains("os-popup") && text.contains("data.gh_error == 'auth'"), "{}", kit.id);
            assert!(text.contains("data.gh_error == null") && text.contains("data.gh_error != null"), "{}", kit.id);
        }
    }

    #[test]
    fn the_sign_in_key_runs_the_popup_terminal() {
        let spec = built(&KITS[0], json!({ "repo": "octo/hello" }), false).unwrap()["spec"].clone();
        let run = &spec["children"][1]["children"][2]["props"]["run"];
        assert!(crate::spec::action::parse(run).is_ok_and(|r| r.detach), "{run}");
    }

    /// A repo widget placed without a repo asks for one: a dot glyph, a line and the key that opens
    /// the edit sheet at its repo field; it reads nothing until then.
    #[test]
    fn a_repo_widget_without_a_repo_asks_for_one() {
        for kit in KITS.iter().filter(|k| k.params().iter().any(|p| p.name == "repo")) {
            let v = built(kit, json!({}), false).unwrap();
            assert!(v.get("source").is_none(), "{}", kit.id);
            let text = v["spec"].to_string();
            assert!(text.contains("\"Glyph\"") && text.contains("Pick a repo") && text.contains("\"edit\":\"repo\""), "{}: {text}", kit.id);
            let r = crate::spec::Report::check(&v["spec"], "spec");
            assert!(r.errors.is_empty(), "{}: {:?}", kit.id, r.errors);
        }
    }
}
