//! Gravity Desktop (IDEAS §8): while a window has focus, the desktop becomes a rail on the right of the
//! screen, re-ranked around that window. This module is the model: what the focused window says about
//! the work (`FocusCtx`), how a tile matches it (`rank`, with the reason it is promoted), the strip a
//! collapsed tile shrinks to (`strip_value`), and what the user taught it (`Learn`: pins and "not
//! relevant" weights, ~/.local/state/os/gravity.json). Drawing and the reserved screen edge are rail.rs.
//!
//! Coexistence with tiling: Gravity is off by default and Super+G (os-ctl gravity) toggles it. While it
//! is on, an invisible layer surface reserves `RAIL_W` px on the right edge (a layer-shell exclusive
//! zone), so Hyprland tiles windows beside the rail instead of over it, and the desktop surface under
//! them shows the rail there. With no window focused the bento grid returns at full width (there are no
//! windows to make room for). Turned off, the reserve goes and the windows take the whole width again.
//!
//! Cost: the context is read and the tiles ranked once per focus change (debounced, `DEBOUNCE`), never
//! per frame and never by polling; `rank` is a pure function over tile metadata.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The rail's width, also the screen edge it reserves.
pub const RAIL_W: f32 = 560.0;
/// Focus changes closer together than this (Alt+Tab cycling) rank once, after the last.
pub const DEBOUNCE: Duration = Duration::from_millis(180);
/// At most this many tiles are promoted for a reason (pinned ones come on top of them).
pub const MAX_PROMOTED: usize = 3;
/// The score a tile needs, with a reason, to be promoted.
pub const PROMOTE_AT: f32 = 3.0;
/// A tile updated within this long scores a little for recency.
const RECENT_SECS: f32 = 900.0;
/// Each "not relevant" for a window class and tile scales its score by this (a negative weight that
/// compounds); at most `MAX_DISMISS` count. One is enough to sink an ordinary match below `PROMOTE_AT`.
const DISMISS_FACTOR: f32 = 0.15;
const MAX_DISMISS: u32 = 3;
/// Text of a tile's data looked at for matches.
const DATA_CAP: usize = 4096;
/// A collapsed strip's value is cut to this many characters.
const STRIP_CHARS: usize = 40;

/// Cue weights: what a match on each kind of cue is worth.
const W_BRANCH: f32 = 6.0;
const W_SLUG: f32 = 5.0;
const W_FILE: f32 = 5.0;
const W_REPO: f32 = 4.0;
const W_STEM: f32 = 2.5;
const W_CLASS: f32 = 2.0;
const W_WORD: f32 = 2.0;
const W_WORKSPACE: f32 = 1.5;
/// Where in the tile a cue matched: its title, its kit and source arguments, its data.
const IN_TITLE: f32 = 1.0;
const IN_ARGS: f32 = 0.9;
const IN_DATA: f32 = 0.6;

/// File extensions that make a title word a file name (`tile.rs`), not a domain or a version.
const EXTS: &[&str] = &[
    "rs", "toml", "md", "py", "js", "mjs", "ts", "tsx", "jsx", "go", "c", "h", "cc", "cpp", "hpp", "java", "kt", "rb", "lua", "sh", "json",
    "yaml", "yml", "txt", "html", "css", "scss", "sql", "nix", "zig", "swift", "vue", "svelte", "lock", "conf", "ini", "csv", "pdf", "svg",
    "png", "jpg", "ex", "exs", "hs", "ml", "php", "cs", "dart", "tex", "org",
];

/// Title words that say nothing about the work.
const STOP: &[&str] = &[
    "mozilla", "firefox", "chromium", "chrome", "visual", "studio", "code", "terminal", "window", "untitled", "editor", "files", "browser",
    "private", "browsing", "settings", "welcome", "about", "search", "google", "github", "neovim", "nvim", "zellij", "tmux", "kitty",
    "after", "before", "there", "their", "which", "where", "would", "could", "should", "these", "those", "under", "other", "today",
];

/// What the focused window says about the work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FocusCtx {
    pub class: String,
    pub title: String,
    /// File names in the title (`tile.rs`).
    pub files: Vec<String>,
    /// The git branch: from the working folder's repository, else from the title (`git:(x)`, `[x]`, `on x`).
    pub branch: Option<String>,
    /// The repository's folder name, and `owner/repo` when its origin says.
    pub repo: Option<String>,
    pub slug: Option<String>,
    /// Other distinctive title words.
    pub words: Vec<String>,
    /// The intent workspace the window is on (its name), if it has one.
    pub ws: Option<String>,
}

/// One cue of the context: the token looked for and what a match is worth.
#[derive(Clone, Debug, PartialEq)]
struct Cue {
    token: String,
    weight: f32,
}

impl FocusCtx {
    /// The context of a window from its class and title alone (tests, and windows without a process).
    pub fn from_title(class: &str, title: &str) -> Self {
        let mut ctx = FocusCtx { class: class.to_string(), title: title.to_string(), ..Default::default() };
        ctx.branch = title_branch(title);
        let class_l = class.to_lowercase();
        for raw in tokens(title) {
            let tok = raw.trim_matches(|c: char| c == '.' || c == '-' || c == '#');
            if tok.is_empty() {
                continue;
            }
            let lower = tok.to_lowercase();
            if Some(&lower) == ctx.branch.as_ref() {
                continue;
            }
            if let Some(slug) = as_slug(&lower) {
                ctx.slug.get_or_insert(slug.clone());
                ctx.repo.get_or_insert(slug.rsplit('/').next().unwrap_or_default().to_string());
                continue;
            }
            if lower.contains('/') || lower.starts_with('~') {
                // A path: its last part is a file or the folder the work is in.
                let last = lower.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_string();
                if is_file(&last) {
                    push_unique(&mut ctx.files, last);
                } else if last.len() >= 2 && last != "~" {
                    ctx.repo.get_or_insert(last);
                }
                continue;
            }
            if is_file(&lower) {
                push_unique(&mut ctx.files, lower);
                continue;
            }
            let word = lower.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') && lower.chars().any(char::is_alphabetic);
            if word && lower.chars().count() >= 5 && !STOP.contains(&lower.as_str()) && lower != class_l && ctx.words.len() < 6 {
                push_unique(&mut ctx.words, lower);
            }
        }
        ctx
    }

    /// The full context: the title's, then the working folder's repository (its branch and name win over
    /// what the title suggests).
    pub fn resolve(class: &str, title: &str, cwd: Option<&Path>, ws: Option<String>) -> Self {
        let mut ctx = Self::from_title(class, title);
        ctx.ws = ws;
        if let Some(git) = cwd.and_then(git_info) {
            ctx.repo = Some(git.name);
            if git.branch.is_some() {
                ctx.branch = git.branch;
            }
            if git.slug.is_some() {
                ctx.slug = git.slug;
            }
        }
        ctx.words.retain(|w| Some(w) != ctx.repo.as_ref() && Some(w) != ctx.branch.as_ref());
        ctx
    }

    /// Every cue, strongest first.
    fn cues(&self) -> Vec<Cue> {
        let mut out = Vec::new();
        let mut add = |token: &str, weight: f32| {
            let token = token.to_lowercase();
            if token.chars().count() >= 2 && !out.iter().any(|c: &Cue| c.token == token) {
                out.push(Cue { token, weight });
            }
        };
        // A default branch says nothing about which work this is.
        if let Some(b) = self.branch.as_deref().filter(|b| !matches!(*b, "main" | "master" | "trunk" | "develop" | "HEAD")) {
            add(b, W_BRANCH);
        }
        if let Some(s) = self.slug.as_deref() {
            add(s, W_SLUG);
        }
        for f in &self.files {
            add(f, W_FILE);
        }
        if let Some(r) = self.repo.as_deref().filter(|r| r.chars().count() >= 2) {
            add(r, W_REPO);
        }
        for f in &self.files {
            if let Some((stem, _)) = f.rsplit_once('.') {
                if stem.chars().count() >= 4 {
                    add(stem, W_STEM);
                }
            }
        }
        let class = self.class.to_lowercase();
        let class = class.rsplit('.').next().unwrap_or_default().trim_start_matches("os-");
        if class.chars().count() >= 3 {
            add(class, W_CLASS);
        }
        for w in &self.words {
            add(w, W_WORD);
        }
        out.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        out
    }

    /// A short label of the context for the rail's header: the branch, the file, the repo or the class.
    pub fn label(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        parts.extend(self.branch.as_deref());
        parts.extend(self.files.first().map(String::as_str));
        if parts.is_empty() {
            parts.extend(self.repo.as_deref());
        }
        if parts.is_empty() {
            parts.extend(self.words.iter().take(2).map(String::as_str));
        }
        if parts.is_empty() {
            parts.push(&self.class);
        }
        parts.join(" · ")
    }
}

fn push_unique(v: &mut Vec<String>, s: String) {
    if !v.contains(&s) {
        v.push(s);
    }
}

/// Title tokens: runs of characters that can be part of a name, a path or a branch.
fn tokens(title: &str) -> impl Iterator<Item = &str> {
    title.split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | '~' | '#'))).filter(|t| !t.is_empty())
}

/// `tile.rs`: a stem and a known extension.
fn is_file(tok: &str) -> bool {
    match tok.rsplit_once('.') {
        Some((stem, ext)) => !stem.is_empty() && !stem.ends_with('.') && EXTS.contains(&ext),
        None => false,
    }
}

/// `owner/repo`: exactly two plain parts (not a path from ~ or /, not a file).
fn as_slug(tok: &str) -> Option<String> {
    let (a, b) = tok.split_once('/')?;
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.')) && s.chars().next().is_some_and(char::is_alphanumeric);
    (plain(a) && plain(b) && !b.contains('/') && !is_file(b) && !a.contains('.')).then(|| format!("{a}/{b}"))
}

/// A branch in a title: `git:(fix-timer)`, `[fix-timer]`, `on fix-timer` (prompt themes print the
/// branch so; plain `on <word>` counts only for a word that looks like a branch: a `-` or `/` in it).
fn title_branch(title: &str) -> Option<String> {
    let branchy = |s: &str| {
        let s = s.trim();
        (2..=80).contains(&s.len()) && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/' | '.')) && !is_file(s) && s.chars().any(char::is_alphabetic)
    };
    if let Some(i) = title.find("git:(") {
        let rest = &title[i + 5..];
        if let Some(end) = rest.find(')') {
            if branchy(&rest[..end]) {
                return Some(rest[..end].trim().to_lowercase());
            }
        }
    }
    let mut rest = title;
    while let Some(i) = rest.find('[') {
        let after = &rest[i + 1..];
        let Some(end) = after.find(']') else { break };
        let inner = &after[..end];
        if branchy(inner) && (inner.contains('-') || inner.contains('/')) {
            return Some(inner.trim().to_lowercase());
        }
        rest = &after[end + 1..];
    }
    let words: Vec<&str> = title.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        if *w != "on" {
            continue;
        }
        // Starship's branch glyph (U+E0A0) may sit between.
        let next = words[i + 1..].iter().find(|x| **x != "\u{e0a0}");
        if let Some(b) = next.map(|b| b.trim_end_matches(|c: char| c == ',' || c == ':')) {
            if branchy(b) && (b.contains('-') || b.contains('/')) {
                return Some(b.to_lowercase());
            }
        }
    }
    None
}

/// What a working folder's repository says: its folder name, branch and `owner/repo`.
#[derive(Debug, PartialEq)]
struct Git {
    name: String,
    branch: Option<String>,
    slug: Option<String>,
}

/// Looks up from `cwd` for a `.git` (a folder, or a worktree's `gitdir:` file) and reads its HEAD and
/// origin. Read-only, a few small files.
fn git_info(cwd: &Path) -> Option<Git> {
    let mut dir = Some(cwd);
    for _ in 0..10 {
        let d = dir?;
        let dot = d.join(".git");
        let gitdir = if dot.is_dir() {
            Some(dot.clone())
        } else if dot.is_file() {
            std::fs::read_to_string(&dot).ok().and_then(|t| t.trim().strip_prefix("gitdir:").map(|p| d.join(p.trim())))
        } else {
            None
        };
        if let Some(g) = gitdir {
            let head = std::fs::read_to_string(g.join("HEAD")).unwrap_or_default();
            let branch = head.trim().strip_prefix("ref: refs/heads/").map(|b| b.to_lowercase());
            // A worktree keeps its config in the main repository (`commondir`).
            let common = std::fs::read_to_string(g.join("commondir")).ok().map(|c| g.join(c.trim())).unwrap_or_else(|| g.clone());
            let config = std::fs::read_to_string(common.join("config")).unwrap_or_default();
            return Some(Git {
                name: d.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default(),
                branch,
                slug: origin_slug(&config),
            });
        }
        dir = d.parent();
    }
    None
}

/// `owner/repo` of the `origin` remote in a git config (ssh or https url).
fn origin_slug(config: &str) -> Option<String> {
    let mut in_origin = false;
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_origin = line == "[remote \"origin\"]";
            continue;
        }
        if !in_origin {
            continue;
        }
        let Some(url) = line.strip_prefix("url").map(|r| r.trim_start().trim_start_matches('=').trim()) else { continue };
        let path = url.trim_end_matches('/').trim_end_matches(".git");
        let path = path.rsplit_once(':').filter(|(h, _)| !h.contains("//")).map(|(_, p)| p).unwrap_or(path);
        let mut parts = path.rsplit('/');
        let (repo, owner) = (parts.next()?, parts.next()?);
        if !repo.is_empty() && !owner.is_empty() && !owner.contains(':') {
            return Some(format!("{owner}/{repo}").to_lowercase());
        }
    }
    None
}

/// The working folder of a window's process: of its youngest descendant (a terminal's shell, or what
/// runs in it), else its own. Read-only, from /proc.
pub fn process_cwd(pid: i32) -> Option<PathBuf> {
    if pid <= 0 {
        return None;
    }
    let mut p = pid;
    for _ in 0..4 {
        let kids = std::fs::read_to_string(format!("/proc/{p}/task/{p}/children")).unwrap_or_default();
        match kids.split_whitespace().last().and_then(|k| k.parse::<i32>().ok()) {
            Some(k) => p = k,
            None => break,
        }
    }
    std::fs::read_link(format!("/proc/{p}/cwd")).ok().or_else(|| std::fs::read_link(format!("/proc/{pid}/cwd")).ok())
}

/// What the ranking knows of a tile.
#[derive(Clone, Debug, Default)]
pub struct TileMeta {
    pub id: String,
    pub title: String,
    /// Its kit and its parameters and its source's arguments (url, command, file), as text.
    pub args: String,
    /// Its latest data as text (cut to `DATA_CAP`).
    pub data: String,
    /// The intent workspace it belongs to (None: a global tile).
    pub ws: Option<String>,
    /// Seconds since it was last updated.
    pub age: Option<u64>,
    /// The active workspace shows it.
    pub on_ws: bool,
}

impl TileMeta {
    /// The text of a kit or source object: every string and number in it (keys too), lowercased.
    pub fn args_of(values: &[&Value]) -> String {
        let mut out = String::new();
        for v in values {
            flatten(v, &mut out, usize::MAX);
        }
        out
    }

    pub fn data_of(data: Option<&Value>) -> String {
        let mut out = String::new();
        if let Some(d) = data {
            flatten(d, &mut out, DATA_CAP);
        }
        out
    }
}

fn flatten(v: &Value, out: &mut String, cap: usize) {
    if out.len() >= cap {
        return;
    }
    match v {
        Value::String(s) => {
            out.push_str(&s.to_lowercase());
            out.push(' ');
        }
        Value::Number(n) => {
            out.push_str(&n.to_string());
            out.push(' ');
        }
        Value::Array(a) => a.iter().for_each(|x| flatten(x, out, cap)),
        Value::Object(o) => o.iter().for_each(|(k, x)| {
            out.push_str(&k.to_lowercase());
            out.push(' ');
            flatten(x, out, cap);
        }),
        _ => {}
    }
    if out.len() > cap {
        let mut cut = cap;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
}

/// `tok` occurs in `hay` as a whole token: not inside a longer word (both lowercase).
pub fn has_token(hay: &str, tok: &str) -> bool {
    if tok.is_empty() {
        return false;
    }
    let edge = |c: Option<char>| c.map_or(true, |c| !c.is_alphanumeric());
    let mut from = 0;
    while let Some(i) = hay[from..].find(tok) {
        let at = from + i;
        let end = at + tok.len();
        if edge(hay[..at].chars().next_back()) && edge(hay[end..].chars().next()) {
            return true;
        }
        from = at + hay[at..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// Why a tile was promoted: the cue it matched best, printed as `↔ fix-timer`.
#[derive(Clone, Debug, PartialEq)]
pub struct Reason(pub String);

impl Reason {
    pub fn tag(&self) -> String {
        format!("↔ {}", self.0)
    }
}

/// One tile's place in the rail.
#[derive(Clone, Debug, PartialEq)]
pub struct Ranked {
    pub id: String,
    pub score: f32,
    pub reason: Option<Reason>,
    /// Drawn expanded at the top (pinned, or a reason strong enough); otherwise a collapsed strip.
    pub promoted: bool,
    pub pinned: bool,
}

/// A tile's score against the context and its best reason (before what the user taught).
fn score(ctx: &FocusCtx, cues: &[Cue], t: &TileMeta) -> (f32, Option<Reason>) {
    let title = t.title.to_lowercase();
    let mut total = 0.0;
    let mut best: Option<(f32, String)> = None;
    let mut take = |s: f32, token: &str| {
        total += s;
        if best.as_ref().map_or(true, |(b, _)| s > *b) {
            best = Some((s, token.to_string()));
        }
    };
    for c in cues {
        let at = if has_token(&title, &c.token) {
            IN_TITLE
        } else if has_token(&t.args, &c.token) {
            IN_ARGS
        } else if has_token(&t.data, &c.token) {
            IN_DATA
        } else {
            continue;
        };
        take(c.weight * at, &c.token);
    }
    if let (Some(a), Some(b)) = (ctx.ws.as_deref(), t.ws.as_deref()) {
        if a == b {
            take(W_WORKSPACE, a);
        }
    }
    let reason = best.map(|(_, tok)| Reason(tok));
    if let Some(age) = t.age {
        total += (1.0 - age as f32 / RECENT_SECS).max(0.0);
    }
    (total, reason)
}

/// Ranks the tiles around the focused window. Pinned tiles come first, then up to `MAX_PROMOTED` tiles
/// with a reason and a score of at least `PROMOTE_AT` (strongest first), then the active workspace's
/// other tiles as strips (by score, ties in their desktop order). Tiles of other workspaces show only
/// when promoted or pinned. What the user taught lowers a tile's score for this window class.
pub fn rank(ctx: &FocusCtx, tiles: &[TileMeta], learn: &Learn) -> Vec<Ranked> {
    let cues = ctx.cues();
    let class = ctx.class.to_lowercase();
    let mut all: Vec<(usize, Ranked)> = tiles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let (s, reason) = score(ctx, &cues, t);
            let s = s * learn.weight(&class, &t.id);
            (i, Ranked { id: t.id.clone(), score: s, reason, promoted: false, pinned: learn.is_pinned(&t.id) })
        })
        .collect();
    all.sort_by(|(ia, a), (ib, b)| b.score.total_cmp(&a.score).then(ia.cmp(ib)));
    let mut promoted = 0;
    for (_, r) in all.iter_mut() {
        if r.pinned {
            r.promoted = true;
        } else if promoted < MAX_PROMOTED && r.reason.is_some() && r.score >= PROMOTE_AT {
            r.promoted = true;
            promoted += 1;
        }
    }
    let on_ws: BTreeSet<&str> = tiles.iter().filter(|t| t.on_ws).map(|t| t.id.as_str()).collect();
    all.retain(|(_, r)| r.promoted || on_ws.contains(r.id.as_str()));
    // Pinned first, then the promoted, then the strips; each group keeps the score order.
    all.sort_by_key(|(_, r)| (!r.pinned, !r.promoted));
    all.into_iter()
        .map(|(_, mut r)| {
            if !r.promoted {
                r.reason = None;
            }
            r
        })
        .collect()
}

/// What the user taught: pins (tiles that stay in the rail) and "not relevant" counts per window class
/// and tile. Whether Gravity is on is kept with them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Learn {
    pub on: bool,
    pins: BTreeSet<String>,
    /// class -> tile -> how many times the user said "not relevant".
    muted: BTreeMap<String, BTreeMap<String, u32>>,
}

impl Learn {
    pub fn path() -> PathBuf {
        crate::home_dir().join(".local/state/os/gravity.json")
    }

    pub fn load(path: &Path) -> Self {
        let Some(v) = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return Self::default() };
        Self::from_json(&v)
    }

    fn from_json(v: &Value) -> Self {
        let pins = v["pins"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect();
        let muted = v["muted"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(class, tiles)| {
                let per = tiles.as_object().into_iter().flatten().filter_map(|(t, n)| Some((t.clone(), n.as_u64()?.min(MAX_DISMISS as u64) as u32))).collect();
                (class.clone(), per)
            })
            .collect();
        Self { on: v["on"].as_bool().unwrap_or(false), pins, muted }
    }

    fn to_json(&self) -> Value {
        json!({ "on": self.on, "pins": self.pins, "muted": self.muted })
    }

    pub fn save(&self, path: &Path) {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, self.to_json().to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pins.contains(id)
    }

    /// Pins or unpins a tile; true when it is pinned now.
    pub fn toggle_pin(&mut self, id: &str) -> bool {
        if !self.pins.remove(id) {
            self.pins.insert(id.to_string());
            // Pinned by hand: what the user said against it no longer counts.
            self.muted.values_mut().for_each(|m| {
                m.remove(id);
            });
            return true;
        }
        false
    }

    /// "Not relevant": the tile weighs less next to windows of this class.
    pub fn dismiss(&mut self, class: &str, id: &str) {
        let n = self.muted.entry(class.to_lowercase()).or_default().entry(id.to_string()).or_insert(0);
        *n = (*n + 1).min(MAX_DISMISS);
        self.pins.remove(id);
    }

    /// What the user taught about this tile next to this window class: 1 untouched, less per dismissal.
    pub fn weight(&self, class: &str, id: &str) -> f32 {
        self.muted.get(class).and_then(|m| m.get(id)).map_or(1.0, |n| DISMISS_FACTOR.powi(*n as i32))
    }

    /// Forgets tiles that are gone.
    pub fn retain(&mut self, alive: impl Fn(&str) -> bool) -> bool {
        let before = self.clone();
        self.pins.retain(|p| alive(p));
        self.muted.values_mut().for_each(|m| m.retain(|t, _| alive(t)));
        self.muted.retain(|_, m| !m.is_empty());
        *self != before
    }
}

/// A collapsed tile's one value, beside its title on the strip.
#[derive(Clone, Debug, PartialEq)]
pub enum Primary {
    Text(String),
    /// Open items of a checklist (`3 open`).
    Open(usize),
}

/// The value a collapsed strip shows, from the tile's bound spec: its hero number with its unit (and
/// a weather glyph when it carries one), else a player's track, open checklist items, a timer, a list's
/// first row or the first line of text.
pub fn strip_value(spec: &Value) -> Option<Primary> {
    let mut best: Option<(u8, Primary)> = None;
    visit(spec, &mut best);
    best.map(|(_, p)| match p {
        Primary::Text(t) => Primary::Text(cut(&t, STRIP_CHARS)),
        other => other,
    })
}

fn visit(el: &Value, best: &mut Option<(u8, Primary)>) {
    if best.as_ref().is_some_and(|(r, _)| *r == 0) {
        return;
    }
    if let Some((rank, p)) = candidate(el) {
        if best.as_ref().map_or(true, |(r, _)| rank < *r) {
            *best = Some((rank, p));
        }
    }
    if let Some(kids) = el.get("children").and_then(Value::as_array) {
        for k in kids {
            visit(k, best);
        }
    }
}

/// An element's strip value and its rank (0 is the best kind).
fn candidate(el: &Value) -> Option<(u8, Primary)> {
    let props = el.get("props").unwrap_or(&Value::Null);
    let text = |k: &str| match props.get(k) {
        Some(Value::String(s)) => s.replace("**", "").trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    };
    let kind = el.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        "Metric" | "Display" | "Delta" | "Gauge" | "Countdown" => {
            let value = text("value");
            if value.is_empty() || value.contains("{{") {
                return None;
            }
            let unit = text("unit");
            let label = text("label").to_lowercase();
            let mut out = if unit.is_empty() && !label.is_empty() && value.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-')) {
                // A bare count says what it counts: `1 failing`.
                format!("{value} {label}")
            } else if unit.is_empty() {
                value
            } else if unit.starts_with('°') || unit.starts_with('%') {
                format!("{value}{unit}")
            } else {
                format!("{value} {unit}")
            };
            if let Some(g) = weather_glyph(&text("icon")) {
                out = format!("{out} {g}");
            }
            Some((0, Primary::Text(out)))
        }
        "Badge" => Some((1, Primary::Text(text("text")))).filter(|(_, p)| *p != Primary::Text(String::new())),
        "NowPlaying" => {
            let title = text("title");
            if title.is_empty() {
                return None;
            }
            let playing = match props.get("playing") {
                Some(Value::Bool(b)) => *b,
                Some(Value::String(s)) => matches!(s.to_lowercase().as_str(), "true" | "playing"),
                _ => false,
            };
            let artist = text("artist");
            let head = if playing { "▶" } else { "❚❚" };
            Some((1, Primary::Text(if artist.is_empty() { format!("{head} {title}") } else { format!("{head} {artist} · {title}") })))
        }
        "Checklist" => {
            let items = props.get("items").and_then(Value::as_array)?;
            let open = items.iter().filter(|it| !it.get("done").and_then(Value::as_bool).unwrap_or(false)).count();
            Some((1, Primary::Open(open)))
        }
        "Timer" => {
            let secs = props.get("seconds").and_then(Value::as_u64)?;
            Some((2, Primary::Text(format!("{}:{:02}", secs / 60, secs % 60))))
        }
        "List" => {
            let first = props.get("items").and_then(Value::as_array)?.first()?;
            let t = match first {
                Value::String(s) => s.clone(),
                Value::Object(o) => o.get("title").or_else(|| o.get("text")).and_then(Value::as_str).unwrap_or_default().to_string(),
                _ => String::new(),
            };
            Some((3, Primary::Text(t.replace("**", "")))).filter(|(_, p)| *p != Primary::Text(String::new()))
        }
        "Text" | "Markdown" => {
            let t = text("text");
            let line = t.lines().map(|l| l.trim_start_matches(['#', '-', '*', ' '])).find(|l| !l.trim().is_empty())?.to_string();
            Some((4, Primary::Text(line)))
        }
        _ => None,
    }
}

/// A weather icon name (os-genui's `weather_icon`) as one glyph.
fn weather_glyph(icon: &str) -> Option<&'static str> {
    Some(match icon {
        "sun" => "☀",
        "cloud-sun" => "⛅",
        "cloud" | "cloud-fog" => "☁",
        "cloud-drizzle" | "cloud-rain" => "☂",
        "cloud-snow" => "❄",
        "cloud-lightning" => "ϟ",
        _ => return None,
    })
}

fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n - 1).collect();
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(id: &str, title: &str, args: &str, data: &str, on_ws: bool) -> TileMeta {
        TileMeta { id: id.into(), title: title.into(), args: args.into(), data: data.into(), ws: None, age: None, on_ws }
    }

    /// The bento of the spec's example: CI, issues and reviews of the repo, and everyday tiles.
    fn desk() -> Vec<TileMeta> {
        vec![
            tile("weather", "Istanbul", "url https://api.open-meteo.com", "temperature 14", true),
            tile("ci", "CI", "kit gh_ci params repo deniz/os branch fix-timer", "run 482 failing test tile_refresh_resumes", true),
            tile("issues", "Issues", "kit gh_issues repo deniz/os", "#2041 tile refresh stalls after resume (tile.rs) #2040 dock blur", true),
            tile("media", "Media", "media true player spotify", "floating points", true),
            tile("todo", "Tasks", "", "buy milk", true),
            tile("hn", "Hacker News", "url https://hn.algolia.com", "rust 2027 edition", false),
        ]
    }

    fn ctx() -> FocusCtx {
        FocusCtx { branch: Some("fix-timer".into()), repo: Some("os".into()), slug: Some("deniz/os".into()), ..FocusCtx::from_title("code", "tile.rs - os - Visual Studio Code") }
    }

    #[test]
    fn titles_give_files_branches_and_repos() {
        let c = FocusCtx::from_title("code", "tile.rs - os - Visual Studio Code");
        assert_eq!(c.files, vec!["tile.rs"]);
        assert!(c.words.is_empty(), "editor words are no cue: {:?}", c.words);
        let t = FocusCtx::from_title("os-terminal", "cnr@arch ~/src/os git:(fix-timer) cargo test");
        assert_eq!((t.branch.as_deref(), t.repo.as_deref()), (Some("fix-timer"), Some("os")));
        let s = FocusCtx::from_title("foot", "nvim src/desktop.rs [wip/gravity]");
        assert_eq!((s.files.clone(), s.branch.as_deref()), (vec!["desktop.rs".to_string()], Some("wip/gravity")));
        let star = FocusCtx::from_title("kitty", "os on \u{e0a0} fix-timer");
        assert_eq!(star.branch.as_deref(), Some("fix-timer"));
        // "on" in prose is not a branch, a domain is not a file, a version is neither.
        let prose = FocusCtx::from_title("firefox", "Comments on Rust — github.com — v1.2.3");
        assert_eq!((prose.branch, prose.files.len()), (None, 0));
        let gh = FocusCtx::from_title("firefox", "deniz/os: Pull request #2041 — Mozilla Firefox");
        assert_eq!((gh.slug.as_deref(), gh.repo.as_deref()), (Some("deniz/os"), Some("os")));
    }

    #[test]
    fn the_working_folder_gives_the_repository() {
        let root = std::env::temp_dir().join(format!("gravity-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("os/.git")).unwrap();
        std::fs::create_dir_all(root.join("os/proto/os-shell")).unwrap();
        std::fs::write(root.join("os/.git/HEAD"), "ref: refs/heads/fix-timer\n").unwrap();
        std::fs::write(root.join("os/.git/config"), "[core]\n\tbare = false\n[remote \"origin\"]\n\turl = git@github.com:Deniz/os.git\n").unwrap();
        let c = FocusCtx::resolve("foot", "zsh", Some(&root.join("os/proto/os-shell")), Some("work".into()));
        assert_eq!((c.repo.as_deref(), c.branch.as_deref(), c.slug.as_deref()), (Some("os"), Some("fix-timer"), Some("deniz/os")));
        assert_eq!(c.ws.as_deref(), Some("work"));
        // A worktree: `.git` is a file naming its git folder, whose `commondir` holds the config.
        std::fs::create_dir_all(root.join("os/.git/worktrees/wt")).unwrap();
        std::fs::write(root.join("os/.git/worktrees/wt/HEAD"), "ref: refs/heads/wip/gravity\n").unwrap();
        std::fs::write(root.join("os/.git/worktrees/wt/commondir"), "../..\n").unwrap();
        std::fs::create_dir_all(root.join("wt")).unwrap();
        std::fs::write(root.join("wt/.git"), format!("gitdir: {}\n", root.join("os/.git/worktrees/wt").display())).unwrap();
        let w = FocusCtx::resolve("foot", "zsh", Some(&root.join("wt")), None);
        assert_eq!((w.repo.as_deref(), w.branch.as_deref(), w.slug.as_deref()), (Some("wt"), Some("wip/gravity"), Some("deniz/os")));
        assert_eq!(origin_slug("[remote \"origin\"]\n url = https://github.com/a/b/\n"), Some("a/b".into()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn tokens_match_whole() {
        assert!(has_token("ci for fix-timer", "fix-timer"));
        assert!(has_token("tile.rs:41 panicked", "tile.rs"));
        assert!(!has_token("prefix-timers", "fix-timer"));
        assert!(!has_token("cosmos", "os"));
        assert!(has_token("deniz/os main", "os"));
        assert!(has_token("ö os", "os"), "a multibyte neighbour is an edge");
    }

    #[test]
    fn work_tiles_rise_and_the_rest_collapse() {
        let r = rank(&ctx(), &desk(), &Learn::default());
        let ids: Vec<&str> = r.iter().map(|x| x.id.as_str()).collect();
        let promoted: Vec<&str> = r.iter().filter(|x| x.promoted).map(|x| x.id.as_str()).collect();
        assert_eq!(promoted, vec!["ci", "issues"], "{r:?}");
        // The strips keep their desktop order (no cue), and a tile of another workspace with no reason stays out.
        assert_eq!(&ids[2..], &["weather", "media", "todo"]);
        assert!(!ids.contains(&"hn"));
    }

    #[test]
    fn reasons_name_the_strongest_cue() {
        let r = rank(&ctx(), &desk(), &Learn::default());
        let tag = |id: &str| r.iter().find(|x| x.id == id).and_then(|x| x.reason.as_ref()).map(Reason::tag);
        assert_eq!(tag("ci").as_deref(), Some("↔ fix-timer"));
        // The issues tile names the repo in its arguments (deniz/os) and the file in its data: the slug wins.
        assert_eq!(tag("issues").as_deref(), Some("↔ deniz/os"));
        assert_eq!(tag("weather"), None, "strips carry no reason");
        // Only the file to go on: the tile mentioning it is promoted for it.
        let only_file = FocusCtx::from_title("code", "tile.rs — Visual Studio Code");
        let r = rank(&only_file, &desk(), &Learn::default());
        let issues = r.iter().find(|x| x.id == "issues").unwrap();
        assert!(issues.promoted);
        assert_eq!(issues.reason.as_ref().map(Reason::tag).as_deref(), Some("↔ tile.rs"));
        // A workspace tile next to a window on that workspace.
        let mut tiles = desk();
        tiles[4].ws = Some("work".into());
        let mut c = FocusCtx::from_title("foot", "zsh");
        c.ws = Some("work".into());
        let r = rank(&c, &tiles, &Learn::default());
        let todo = r.iter().find(|x| x.id == "todo").unwrap();
        assert_eq!((todo.promoted, todo.reason.as_ref().map(|x| x.0.as_str())), (false, None), "the workspace alone is not enough");
    }

    #[test]
    fn recency_orders_the_strips() {
        let mut tiles = desk();
        tiles[4].age = Some(60);
        let r = rank(&FocusCtx::from_title("foot", "zsh"), &tiles, &Learn::default());
        assert_eq!(r[0].id, "todo");
        assert!(r.iter().all(|x| !x.promoted));
    }

    #[test]
    fn not_relevant_teaches_per_class() {
        let mut learn = Learn::default();
        learn.dismiss("code", "issues");
        let r = rank(&ctx(), &desk(), &learn);
        let issues = r.iter().find(|x| x.id == "issues").unwrap();
        assert!(!issues.promoted, "one dismissal sinks it for this class: {issues:?}");
        assert!(issues.reason.is_none());
        // Another class is not affected.
        let mut other = ctx();
        other.class = "foot".into();
        assert!(rank(&other, &desk(), &learn).iter().any(|x| x.id == "issues" && x.promoted));
        // The count is capped, and a pin forgives it.
        for _ in 0..10 {
            learn.dismiss("code", "issues");
        }
        assert_eq!(learn.weight("code", "issues"), DISMISS_FACTOR.powi(MAX_DISMISS as i32));
        assert!(learn.toggle_pin("issues"));
        assert_eq!(learn.weight("code", "issues"), 1.0);
    }

    #[test]
    fn pins_stay_on_top() {
        let mut learn = Learn::default();
        learn.toggle_pin("hn");
        let r = rank(&ctx(), &desk(), &learn);
        assert_eq!((r[0].id.as_str(), r[0].pinned, r[0].promoted), ("hn", true, true));
        assert_eq!(r.iter().filter(|x| x.promoted).count(), 3);
        assert!(!learn.toggle_pin("hn"));
        assert!(!learn.is_pinned("hn"));
    }

    #[test]
    fn at_most_three_are_promoted() {
        let tiles: Vec<TileMeta> = (0..6).map(|i| tile(&format!("t{i}"), &format!("fix-timer {i}"), "", "", true)).collect();
        let r = rank(&ctx(), &tiles, &Learn::default());
        assert_eq!(r.iter().filter(|x| x.promoted).count(), MAX_PROMOTED);
        assert_eq!(r.len(), 6);
    }

    #[test]
    fn learning_survives_a_restart() {
        let path = std::env::temp_dir().join(format!("gravity-learn-{}.json", std::process::id()));
        let mut l = Learn { on: true, ..Default::default() };
        l.toggle_pin("ci");
        l.dismiss("Code", "media");
        l.save(&path);
        let back = Learn::load(&path);
        assert_eq!(back, l);
        assert_eq!(back.weight("code", "media"), DISMISS_FACTOR);
        let mut gone = back.clone();
        assert!(gone.retain(|id| id != "media"));
        assert_eq!(gone.weight("code", "media"), 1.0);
        assert!(!gone.retain(|_| true));
        let _ = std::fs::remove_file(&path);
        assert_eq!(Learn::load(&path), Learn::default(), "no file: off, nothing learned");
    }

    #[test]
    fn strips_show_the_primary_value() {
        let weather = json!({ "type": "Stack", "children": [{ "type": "Text", "props": { "text": "Istanbul" } },
            { "type": "Metric", "props": { "label": "now", "value": 14, "unit": "°", "icon": "cloud" } }] });
        assert_eq!(strip_value(&weather), Some(Primary::Text("14° ☁".into())));
        let todo = json!({ "type": "Checklist", "props": { "items": ["milk", { "text": "eggs", "done": true }, { "text": "tea" }, "bread"] } });
        assert_eq!(strip_value(&todo), Some(Primary::Open(3)));
        let media = json!({ "type": "NowPlaying", "props": { "title": "Ratio", "artist": "Floating Points", "playing": true } });
        assert_eq!(strip_value(&media), Some(Primary::Text("▶ Floating Points · Ratio".into())));
        let ci = json!({ "type": "Metric", "props": { "label": "failing jobs", "value": "3", "unit": "failing" } });
        assert_eq!(strip_value(&ci), Some(Primary::Text("3 failing".into())));
        let cpu = json!({ "type": "Gauge", "props": { "value": 61, "unit": "%" } });
        assert_eq!(strip_value(&cpu), Some(Primary::Text("61%".into())));
        let hn = json!({ "type": "List", "props": { "items": ["Prelude 9B open European model that is quite long indeed", "b"] } });
        assert_eq!(strip_value(&hn), Some(Primary::Text("Prelude 9B open European model that is…".into())));
        let note = json!({ "type": "Markdown", "props": { "text": "\n# Plan\n- ship" } });
        assert_eq!(strip_value(&note), Some(Primary::Text("Plan".into())));
        // An unbound value (no data yet) is no value; nothing to show is None.
        assert_eq!(strip_value(&json!({ "type": "Metric", "props": { "value": "{{temp}}" } })), None);
        assert_eq!(strip_value(&json!({ "type": "Chart" })), None);
        assert_eq!(strip_value(&json!({ "type": "Timer", "props": { "seconds": 240 } })), Some(Primary::Text("4:00".into())));
    }

    #[test]
    fn tile_text_is_flattened_and_capped() {
        let args = TileMeta::args_of(&[&json!({ "id": "gh_ci", "params": { "repo": "Deniz/OS", "n": 5 } })]);
        assert!(has_token(&args, "deniz/os") && has_token(&args, "gh_ci"));
        let big = json!({ "items": vec!["x".repeat(100); 100] });
        assert!(TileMeta::data_of(Some(&big)).len() <= DATA_CAP);
    }

    #[test]
    fn the_header_names_the_work() {
        assert_eq!(ctx().label(), "fix-timer · tile.rs");
        assert_eq!(FocusCtx::from_title("firefox", "Inbox").label(), "inbox");
        assert_eq!(FocusCtx::from_title("firefox", "").label(), "firefox");
        assert_eq!(strip_value(&json!({ "type": "Metric", "props": { "label": "Failing", "value": "1" } })), Some(Primary::Text("1 failing".into())));
    }
}
