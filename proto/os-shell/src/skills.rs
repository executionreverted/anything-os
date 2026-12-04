//! Agent skills for the `$` picker: SKILL.md folders from the OS and from the coding harnesses
//! (Claude Code, OpenCode, Codex). Scanned off the UI thread; each entry keeps the harness it
//! came from, and names are deduplicated preferring the OS, then the active harness.
use crate::i18n;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A scan older than this is refreshed when the picker opens.
const STALE: Duration = Duration::from_secs(30);
/// Folders searched below ~/.claude/plugins for a `skills` folder.
const PLUGIN_DEPTH: usize = 4;
/// Rows the picker lists.
const MAX_MATCHES: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Os,
    Claude,
    OpenCode,
    Codex,
}

impl Source {
    /// Small mono tag shown in the picker row.
    pub fn tag(self) -> &'static str {
        match self {
            Source::Os => "OS",
            Source::Claude => "CLAUDE",
            Source::OpenCode => "OPENCODE",
            Source::Codex => "CODEX",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// Absolute path of the SKILL.md.
    pub path: PathBuf,
    pub source: Source,
}

/// The skills found by the last scan.
pub struct Library {
    pub list: Vec<Skill>,
    scanned: Option<Instant>,
    scanning: bool,
}

impl Library {
    pub fn new() -> Self {
        Self { list: Vec::new(), scanned: None, scanning: false }
    }

    /// Marks a scan as started when none is running and the last one is missing or stale.
    pub fn begin_scan(&mut self) -> bool {
        if self.scanning || self.scanned.is_some_and(|t| t.elapsed() < STALE) {
            return false;
        }
        self.scanning = true;
        true
    }

    pub fn finish_scan(&mut self, list: Vec<Skill>) {
        self.list = list;
        self.scanned = Some(Instant::now());
        self.scanning = false;
    }

    /// Skills whose name or description contains `query` (case-insensitive), minus the ones already chosen.
    pub fn matches(&self, query: &str, chosen: &[Skill]) -> Vec<Skill> {
        let q = i18n::lower(query);
        self.list
            .iter()
            .filter(|s| !chosen.iter().any(|c| c.path == s.path))
            .filter(|s| q.is_empty() || i18n::lower(&s.name).contains(&q) || i18n::lower(&s.description).contains(&q))
            .take(MAX_MATCHES)
            .cloned()
            .collect()
    }
}

/// The harness the shell runs as its agent, from its command line.
pub fn active_source(agent_cmd: &str) -> Option<Source> {
    let cmd = agent_cmd.to_lowercase();
    if cmd.contains("claude") {
        Some(Source::Claude)
    } else if cmd.contains("opencode") {
        Some(Source::OpenCode)
    } else if cmd.contains("codex") {
        Some(Source::Codex)
    } else {
        None
    }
}

/// Every skill under the known folders (missing folders are skipped), deduplicated by name.
/// `workspace` is the agent session's folder (its `.claude/skills` and `.opencode/skills`).
pub fn scan(home: &Path, workspace: &Path, active: Option<Source>) -> Vec<Skill> {
    let mut found = Vec::new();
    let roots = [
        (PathBuf::from("/etc/os/skills"), Source::Os),
        (home.join(".config/os/skills"), Source::Os),
        (home.join(".claude/skills"), Source::Claude),
        (workspace.join(".claude/skills"), Source::Claude),
        (home.join(".config/opencode/skills"), Source::OpenCode),
        (home.join(".config/opencode/skill"), Source::OpenCode),
        (workspace.join(".opencode/skills"), Source::OpenCode),
        (home.join(".codex/skills"), Source::Codex),
    ];
    for (dir, source) in &roots {
        collect(dir, *source, &mut found);
    }
    collect_plugins(&home.join(".claude/plugins"), 0, &mut found);
    dedupe(found, active)
}

/// `dir/*/SKILL.md`.
fn collect(dir: &Path, source: Source, out: &mut Vec<Skill>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    folders.sort();
    for folder in folders {
        let path = folder.join("SKILL.md");
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let fallback = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (name, description) = parse(&text, &fallback);
        out.push(Skill { name, description, path, source });
    }
}

/// `~/.claude/plugins/**/skills/*/SKILL.md`, at most `PLUGIN_DEPTH` folders deep.
fn collect_plugins(dir: &Path, depth: usize, out: &mut Vec<Skill>) {
    let skills = dir.join("skills");
    if skills.is_dir() {
        collect(&skills, Source::Claude, out);
    }
    if depth >= PLUGIN_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n != "skills" && n != "node_modules" && !n.to_string_lossy().starts_with('.')))
        .collect();
    folders.sort();
    for folder in folders {
        collect_plugins(&folder, depth + 1, out);
    }
}

/// `name` and `description` from the YAML frontmatter (the lines between the first two `---`);
/// the folder name when there is no name. Folded (`>`) and literal (`|`) values are joined into one line.
pub fn parse(text: &str, fallback: &str) -> (String, String) {
    let mut lines = text.lines();
    let (mut name, mut description) = (String::new(), String::new());
    if lines.next().map(str::trim) == Some("---") {
        let front: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
        let mut i = 0;
        while i < front.len() {
            let line = front[i];
            i += 1;
            let Some((key, value)) = line.split_once(':') else { continue };
            if line.starts_with(char::is_whitespace) {
                continue;
            }
            let mut value = value.trim().to_string();
            if matches!(value.as_str(), "" | ">" | "|" | ">-" | "|-") {
                let mut parts = Vec::new();
                while i < front.len() && front[i].starts_with(char::is_whitespace) {
                    parts.push(front[i].trim());
                    i += 1;
                }
                value = parts.join(" ");
            }
            let value = value.trim_matches(|c| c == '"' || c == '\'').to_string();
            match key.trim() {
                "name" => name = value,
                "description" => description = value,
                _ => {}
            }
        }
    }
    if name.is_empty() {
        name = fallback.to_string();
    }
    (name, description)
}

/// One skill per name: the OS's first, then the active harness's, then the rest (scan order within each).
fn dedupe(mut found: Vec<Skill>, active: Option<Source>) -> Vec<Skill> {
    let rank = |s: &Skill| match s.source {
        Source::Os => 0,
        source if Some(source) == active => 1,
        _ => 2,
    };
    found.sort_by_key(rank);
    let mut out: Vec<Skill> = Vec::new();
    for skill in found {
        if !out.iter().any(|s| s.name.eq_ignore_ascii_case(&skill.name)) {
            out.push(skill);
        }
    }
    out.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, source: Source) -> Skill {
        Skill { name: name.into(), description: String::new(), path: PathBuf::from(format!("/{name}/{}", source.tag())), source }
    }

    #[test]
    fn frontmatter_gives_name_and_description() {
        let text = "---\nname: pdf-tools\ndescription: \"Read and fill PDF forms\"\n---\n# Body\nname: not this";
        assert_eq!(parse(text, "folder"), ("pdf-tools".into(), "Read and fill PDF forms".into()));
    }

    #[test]
    fn folded_descriptions_join_into_one_line() {
        let text = "---\nname: review\ndescription: >\n  Reviews a diff\n  for bugs.\nlicense: MIT\n---\n";
        assert_eq!(parse(text, "x"), ("review".into(), "Reviews a diff for bugs.".into()));
    }

    #[test]
    fn missing_frontmatter_falls_back_to_the_folder_name() {
        assert_eq!(parse("# Just a body", "my-skill"), ("my-skill".into(), String::new()));
    }

    #[test]
    fn dedupe_prefers_the_os_then_the_active_harness() {
        let found = vec![skill("deploy", Source::Codex), skill("deploy", Source::Claude), skill("deploy", Source::Os), skill("lint", Source::Codex), skill("lint", Source::Claude)];
        let out = dedupe(found, Some(Source::Claude));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].source, Source::Os);
        assert_eq!((out[1].name.as_str(), out[1].source), ("lint", Source::Claude));
    }

    #[test]
    fn matches_filter_by_name_or_description_and_skip_chosen() {
        let mut lib = Library::new();
        let mut pdf = skill("pdf", Source::Os);
        pdf.description = "Fill PDF forms".into();
        lib.finish_scan(vec![pdf.clone(), skill("deploy", Source::Os)]);
        assert_eq!(lib.matches("FORM", &[]).len(), 1);
        assert_eq!(lib.matches("", &[]).len(), 2);
        assert_eq!(lib.matches("", &[pdf]).len(), 1);
    }

    #[test]
    fn harness_comes_from_the_agent_command() {
        assert_eq!(active_source("opencode acp"), Some(Source::OpenCode));
        assert_eq!(active_source("npx @zed-industries/claude-code-acp"), Some(Source::Claude));
        assert_eq!(active_source("gemini --acp"), None);
    }

    /// A name the Agent Skills spec accepts: 1-64 lowercase letters, digits and single hyphens, no
    /// hyphen at either end.
    fn spec_name(name: &str) -> bool {
        (1..=64).contains(&name.len())
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !name.starts_with('-')
            && !name.ends_with('-')
            && !name.contains("--")
    }

    /// Every skill the image ships (image/rootfs/etc/os/skills) has Agent Skills frontmatter: only the
    /// spec's top-level fields, a name equal to its folder, a description of 1-1024 characters that a
    /// strict YAML parser reads as one plain value, and relative links to files that exist.
    #[test]
    fn shipped_skills_follow_the_agent_skills_spec() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/etc/os/skills");
        let mut folders: Vec<PathBuf> = std::fs::read_dir(&root).expect("the image's skills folder").flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        folders.sort();
        assert!(folders.len() >= 3, "{folders:?}");
        for folder in folders {
            let dir = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let text = std::fs::read_to_string(folder.join("SKILL.md")).unwrap_or_else(|e| panic!("{dir}: {e}"));
            let mut lines = text.lines();
            assert_eq!(lines.next(), Some("---"), "{dir}: frontmatter first");
            let front: Vec<&str> = lines.by_ref().take_while(|l| *l != "---").collect();
            for line in front.iter().filter(|l| !l.starts_with(char::is_whitespace) && !l.starts_with('#')) {
                let key = line.split_once(':').map_or(*line, |(k, _)| k);
                assert!(["name", "description", "license", "compatibility", "metadata", "allowed-tools"].contains(&key), "{dir}: field {key}");
            }
            let raw = front.iter().find_map(|l| l.strip_prefix("description:")).map(str::trim).unwrap_or_default();
            assert!(raw.starts_with('"') || !(raw.contains(": ") || raw.contains(" #")), "{dir}: quote a description with \": \" or \" #\"");
            let (name, description) = parse(&text, "");
            assert!(spec_name(&name) && name == dir, "{dir}: name \"{name}\"");
            assert!((1..=1024).contains(&description.chars().count()), "{dir}: description length {}", description.chars().count());
            let body = lines.collect::<Vec<_>>().join("\n");
            for link in body.split("](").skip(1).filter_map(|s| s.split(')').next()).filter(|l| !l.contains("://")) {
                assert!(folder.join(link).is_file(), "{dir}: link {link}");
            }
        }
    }

    #[test]
    fn skill_names_follow_the_spec() {
        assert!(spec_name("tile-builder") && spec_name("system") && spec_name("a1"));
        assert!(!spec_name("") && !spec_name("Tile") && !spec_name("-x") && !spec_name("x-") && !spec_name("a--b") && !spec_name(&"a".repeat(65)));
    }
}
