//! Ollama's server settings: its environment, set by one systemd drop-in this app owns
//! (`ollama.service.d/os-models.conf`). Only an allow-list of keys with strict value shapes is ever
//! written; the same list is checked again, as root, by the helper that writes the system unit's
//! drop-in (image/rootfs/usr/lib/os/bin/os-ollama-config, through pkexec and polkit's org.os.ollama),
//! and the tests run that helper's `render` against this file so the two never drift apart. The user
//! unit's drop-in (an Ollama the user runs as their own service) is written here directly.
//!
//! What the settings mean (Ollama's own environment variables):
//!   OLLAMA_HOST              where the API listens: 127.0.0.1 (this computer) or 0.0.0.0 (the network)
//!   OLLAMA_ORIGINS           browser origins allowed to call it
//!   OLLAMA_KEEP_ALIVE        how long an idle model stays in memory (-1 forever, 0 not at all)
//!   OLLAMA_NUM_PARALLEL      requests one model answers at once
//!   OLLAMA_MAX_LOADED_MODELS models in memory at once
//!   OLLAMA_CONTEXT_LENGTH    the context a model gets when a request does not say
//!   OLLAMA_FLASH_ATTENTION   flash attention (less memory for long contexts)
//!   OLLAMA_KV_CACHE_TYPE     the context cache's precision (q8_0, q4_0 need flash attention)
//!   OLLAMA_NOPRUNE           keep partial downloads when the server restarts (so they resume)
//!   OLLAMA_MODELS            the models folder (an existing folder the ollama user owns)
//!   OLLAMA_VULKAN            use the Vulkan backend (ollama-vulkan)
//!   *_VISIBLE_DEVICES=-1     hide every GPU of that kind: CPU only
use std::path::Path;

/// The keys that may be written, in the order the drop-in lists them.
pub const KEYS: [&str; 15] = [
    "OLLAMA_HOST",
    "OLLAMA_ORIGINS",
    "OLLAMA_KEEP_ALIVE",
    "OLLAMA_NUM_PARALLEL",
    "OLLAMA_MAX_LOADED_MODELS",
    "OLLAMA_CONTEXT_LENGTH",
    "OLLAMA_FLASH_ATTENTION",
    "OLLAMA_KV_CACHE_TYPE",
    "OLLAMA_NOPRUNE",
    "OLLAMA_MODELS",
    "OLLAMA_VULKAN",
    "CUDA_VISIBLE_DEVICES",
    "HIP_VISIBLE_DEVICES",
    "ROCR_VISIBLE_DEVICES",
    "GGML_VK_VISIBLE_DEVICES",
];

/// The GPU-hiding keys that make "CPU only".
pub const HIDE_GPUS: [&str; 4] = ["CUDA_VISIBLE_DEVICES", "HIP_VISIBLE_DEVICES", "ROCR_VISIBLE_DEVICES", "GGML_VK_VISIBLE_DEVICES"];

pub const DROPIN: &str = "os-models.conf";
pub const SYSTEM_DROPIN: &str = "/etc/systemd/system/ollama.service.d/os-models.conf";

/// Top folders a models folder may not be in (or be): the system's own, the home folders (the unit
/// protects them), and the volatile ones.
const DENIED_TOPS: [&str; 14] = ["/proc", "/sys", "/dev", "/run", "/etc", "/usr", "/boot", "/efi", "/bin", "/sbin", "/lib", "/lib64", "/root", "/home"];

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A models folder's shape: absolute, plain characters, no `.`/`..` parts, not a system folder.
pub fn models_path_ok(v: &str) -> bool {
    if v.len() > 200 || !v.starts_with('/') || v.ends_with('/') || v.contains("//") {
        return false;
    }
    if !v.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b)) {
        return false;
    }
    if v[1..].split('/').any(|p| p == "." || p == ".." || p.starts_with('-')) {
        return false;
    }
    let top = format!("/{}", v[1..].split('/').next().unwrap_or(""));
    !DENIED_TOPS.contains(&top.as_str()) && top != "/tmp" && v != "/var/tmp" && !v.starts_with("/var/tmp/")
}

/// Whether `KEY=value` may be written (the helper's `valid`, the same rules).
pub fn check_pair(k: &str, v: &str) -> Result<(), String> {
    let ok = match k {
        "OLLAMA_HOST" => match v.split_once(':') {
            Some((h, p)) => (h == "127.0.0.1" || h == "0.0.0.0") && (4..=5).contains(&p.len()) && digits(p) && p.parse::<u32>().is_ok_and(|p| (1024..=65535).contains(&p)),
            None => false,
        },
        "OLLAMA_ORIGINS" => v.len() <= 400 && !v.is_empty() && v.split(',').all(|o| !o.is_empty() && o.bytes().all(|b| b.is_ascii_alphanumeric() || b":/._*-".contains(&b))),
        "OLLAMA_KEEP_ALIVE" => {
            v == "-1" || v == "0" || (v.len() >= 2 && v.len() <= 5 && v.ends_with(['s', 'm', 'h']) && digits(&v[..v.len() - 1]) && !v.starts_with('0'))
        }
        "OLLAMA_NUM_PARALLEL" | "OLLAMA_MAX_LOADED_MODELS" => digits(v) && !v.starts_with('0') && v.parse::<u32>().is_ok_and(|n| (1..=16).contains(&n)),
        "OLLAMA_CONTEXT_LENGTH" => digits(v) && !v.starts_with('0') && v.len() <= 7 && v.parse::<u32>().is_ok_and(|n| (512..=1_048_576).contains(&n)),
        "OLLAMA_FLASH_ATTENTION" | "OLLAMA_VULKAN" | "OLLAMA_NOPRUNE" => v == "0" || v == "1",
        "OLLAMA_KV_CACHE_TYPE" => ["f16", "q8_0", "q4_0"].contains(&v),
        "OLLAMA_MODELS" => models_path_ok(v),
        k if HIDE_GPUS.contains(&k) => v == "-1",
        _ => return Err(format!("{k}: not a setting this app writes")),
    };
    if ok {
        Ok(())
    } else {
        Err(format!("{k}: {v:?} is not an allowed value"))
    }
}

/// The drop-in for these settings (checked; each key at most once; listed in KEYS order).
pub fn render(pairs: &[(String, String)]) -> Result<String, String> {
    let mut out = String::from("# Written by os-ollama-config for the Local AI app (os-models). Delete this file to go back to Ollama's defaults.\n[Service]\n");
    for (k, v) in pairs {
        check_pair(k, v)?;
        if pairs.iter().filter(|(x, _)| x == k).count() > 1 {
            return Err(format!("{k}: given twice"));
        }
    }
    let mut models = None;
    for key in KEYS {
        if let Some((_, v)) = pairs.iter().find(|(k, _)| k == key) {
            out.push_str(&format!("Environment=\"{key}={v}\"\n"));
            if key == "OLLAMA_MODELS" {
                models = Some(v.clone());
            }
        }
    }
    // A models folder outside the unit's own state folder must be writable for it ("-": the unit
    // still starts if the folder is missing).
    if let Some(m) = models {
        out.push_str(&format!("ReadWritePaths=-{m}\n"));
    }
    Ok(out)
}

/// The settings in a drop-in this app wrote (only the allowed keys are read back).
pub fn parse_dropin(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in text.lines().map(str::trim) {
        let Some(rest) = l.strip_prefix("Environment=") else { continue };
        let rest = rest.trim_matches('"');
        if let Some((k, v)) = rest.split_once('=') {
            if KEYS.contains(&k) && check_pair(k, v).is_ok() {
                out.retain(|(x, _)| x != k);
                out.push((k.to_string(), v.to_string()));
            }
        }
    }
    out
}

/// Which GPU backend Ollama is told to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    /// Ollama picks (CUDA or ROCm when their package is installed).
    #[default]
    Auto,
    /// OLLAMA_VULKAN=1 (the ollama-vulkan package).
    Vulkan,
    /// Every GPU hidden.
    Cpu,
}

/// The settings form: empty strings and `None` leave Ollama's default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerCfg {
    /// Listen on the network (0.0.0.0) instead of this computer only.
    pub lan: bool,
    pub port: u16,
    pub origins: String,
    pub keep_alive: String,
    pub num_parallel: Option<u32>,
    pub max_loaded: Option<u32>,
    pub context_length: Option<u32>,
    pub flash_attention: Option<bool>,
    pub kv_cache: String,
    pub noprune: bool,
    pub models: String,
    pub backend: Backend,
}

impl ServerCfg {
    /// The form from a drop-in's settings.
    pub fn from_pairs(pairs: &[(String, String)]) -> ServerCfg {
        let get = |k: &str| pairs.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
        let host = get("OLLAMA_HOST");
        let backend = if HIDE_GPUS.iter().any(|k| get(k).is_some()) {
            Backend::Cpu
        } else if get("OLLAMA_VULKAN").as_deref() == Some("1") {
            Backend::Vulkan
        } else {
            Backend::Auto
        };
        ServerCfg {
            lan: host.as_deref().is_some_and(|h| h.starts_with("0.0.0.0")),
            port: host.as_deref().and_then(|h| h.rsplit_once(':')).and_then(|(_, p)| p.parse().ok()).unwrap_or(11434),
            origins: get("OLLAMA_ORIGINS").unwrap_or_default(),
            keep_alive: get("OLLAMA_KEEP_ALIVE").unwrap_or_default(),
            num_parallel: get("OLLAMA_NUM_PARALLEL").and_then(|v| v.parse().ok()),
            max_loaded: get("OLLAMA_MAX_LOADED_MODELS").and_then(|v| v.parse().ok()),
            context_length: get("OLLAMA_CONTEXT_LENGTH").and_then(|v| v.parse().ok()),
            flash_attention: get("OLLAMA_FLASH_ATTENTION").map(|v| v == "1"),
            kv_cache: get("OLLAMA_KV_CACHE_TYPE").unwrap_or_default(),
            noprune: get("OLLAMA_NOPRUNE").as_deref() == Some("1"),
            models: get("OLLAMA_MODELS").unwrap_or_default(),
            backend,
        }
    }

    /// The settings to write: only what differs from Ollama's defaults.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut put = |k: &str, v: String| out.push((k.to_string(), v));
        let port = if self.port == 0 { 11434 } else { self.port };
        if self.lan || port != 11434 {
            put("OLLAMA_HOST", format!("{}:{port}", if self.lan { "0.0.0.0" } else { "127.0.0.1" }));
        }
        let origins: Vec<&str> = self.origins.split(',').map(str::trim).filter(|o| !o.is_empty()).collect();
        if !origins.is_empty() {
            put("OLLAMA_ORIGINS", origins.join(","));
        }
        if !self.keep_alive.is_empty() {
            put("OLLAMA_KEEP_ALIVE", self.keep_alive.clone());
        }
        if let Some(n) = self.num_parallel {
            put("OLLAMA_NUM_PARALLEL", n.to_string());
        }
        if let Some(n) = self.max_loaded {
            put("OLLAMA_MAX_LOADED_MODELS", n.to_string());
        }
        if let Some(n) = self.context_length {
            put("OLLAMA_CONTEXT_LENGTH", n.to_string());
        }
        if let Some(f) = self.flash_attention {
            put("OLLAMA_FLASH_ATTENTION", if f { "1" } else { "0" }.into());
        }
        if !self.kv_cache.is_empty() {
            put("OLLAMA_KV_CACHE_TYPE", self.kv_cache.clone());
        }
        if self.noprune {
            put("OLLAMA_NOPRUNE", "1".into());
        }
        if !self.models.trim().is_empty() {
            put("OLLAMA_MODELS", self.models.trim().to_string());
        }
        match self.backend {
            Backend::Auto => {}
            Backend::Vulkan => put("OLLAMA_VULKAN", "1".into()),
            Backend::Cpu => HIDE_GPUS.iter().for_each(|k| put(k, "-1".into())),
        }
        out
    }

    /// Checks the form; the error names what is wrong (an i18n key).
    pub fn check(&self) -> Result<(), &'static str> {
        if self.port != 0 && self.port < 1024 {
            return Err("bad_port");
        }
        for (k, v) in self.pairs() {
            if check_pair(&k, &v).is_err() {
                return Err(match k.as_str() {
                    "OLLAMA_ORIGINS" => "bad_origins",
                    "OLLAMA_MODELS" => "bad_models_dir",
                    "OLLAMA_HOST" => "bad_port",
                    _ => "bad_setting",
                });
            }
        }
        if (self.kv_cache == "q8_0" || self.kv_cache == "q4_0") && self.flash_attention == Some(false) {
            return Err("kv_needs_fa");
        }
        Ok(())
    }

    /// The helper's arguments: `KEY=value` each.
    pub fn args(&self) -> Vec<String> {
        self.pairs().into_iter().map(|(k, v)| format!("{k}={v}")).collect()
    }
}

/// The ollama packages installed (from pacman's local database: `<name>-<version>-<rel>` folders).
pub fn packages(pacman_local: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(pacman_local) else { return Vec::new() };
    let mut out: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let mut parts = n.rsplitn(3, '-');
            let (_rel, _ver, name) = (parts.next()?, parts.next()?, parts.next()?);
            (name == "ollama" || name.starts_with("ollama-")).then(|| name.to_string())
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// One compute device Ollama found at start (its `msg="inference compute"` log line).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compute {
    /// "CUDA", "ROCm", "Vulkan", "cpu" (as Ollama writes it).
    pub library: String,
    /// The device's name ("NVIDIA GeForce RTX 4070"), when given.
    pub name: String,
    pub total: String,
    pub available: String,
}

/// A `key=value` or `key="a b"` field of a log line.
fn field(line: &str, key: &str) -> Option<String> {
    let pat = format!(" {key}=");
    let i = line.find(&pat)? + pat.len();
    let rest = &line[i..];
    if let Some(q) = rest.strip_prefix('"') {
        Some(q[..q.find('"')?].to_string())
    } else {
        Some(rest.split_whitespace().next()?.to_string())
    }
}

pub fn parse_compute(line: &str) -> Option<Compute> {
    if !line.contains("msg=\"inference compute\"") {
        return None;
    }
    let library = field(line, "library")?;
    let name = field(line, "description").or_else(|| field(line, "name")).filter(|n| n != "cpu").unwrap_or_default();
    Some(Compute { library, name, total: field(line, "total").unwrap_or_default(), available: field(line, "available").unwrap_or_default() })
}

/// The devices of the server's last start, from its log (the lines after the last start).
pub fn last_compute(log: &str) -> Vec<Compute> {
    let lines: Vec<&str> = log.lines().collect();
    let start = lines.iter().rposition(|l| l.contains("Listening on") || l.contains("server config")).unwrap_or(0);
    let mut out: Vec<Compute> = Vec::new();
    for c in lines[start..].iter().filter_map(|l| parse_compute(l)) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(k: &str, v: &str) -> (String, String) {
        (k.to_string(), v.to_string())
    }

    #[test]
    fn the_allow_list() {
        for (k, v) in [
            ("OLLAMA_HOST", "127.0.0.1:11434"),
            ("OLLAMA_HOST", "0.0.0.0:8080"),
            ("OLLAMA_ORIGINS", "http://pi.local:3000,app://obsidian.md"),
            ("OLLAMA_ORIGINS", "*"),
            ("OLLAMA_KEEP_ALIVE", "-1"),
            ("OLLAMA_KEEP_ALIVE", "0"),
            ("OLLAMA_KEEP_ALIVE", "30m"),
            ("OLLAMA_KEEP_ALIVE", "24h"),
            ("OLLAMA_NUM_PARALLEL", "4"),
            ("OLLAMA_MAX_LOADED_MODELS", "16"),
            ("OLLAMA_CONTEXT_LENGTH", "8192"),
            ("OLLAMA_CONTEXT_LENGTH", "1048576"),
            ("OLLAMA_FLASH_ATTENTION", "1"),
            ("OLLAMA_KV_CACHE_TYPE", "q8_0"),
            ("OLLAMA_NOPRUNE", "1"),
            ("OLLAMA_MODELS", "/srv/ollama/models"),
            ("OLLAMA_MODELS", "/mnt/data/ollama"),
            ("OLLAMA_VULKAN", "0"),
            ("CUDA_VISIBLE_DEVICES", "-1"),
            ("GGML_VK_VISIBLE_DEVICES", "-1"),
        ] {
            assert!(check_pair(k, v).is_ok(), "{k}={v}");
        }
        for (k, v) in [
            ("OLLAMA_HOST", "192.168.1.2:11434"),
            ("OLLAMA_HOST", "0.0.0.0:80"),
            ("OLLAMA_HOST", "0.0.0.0:99999"),
            ("OLLAMA_HOST", "0.0.0.0"),
            ("OLLAMA_HOST", "127.0.0.1:11434\nExecStart=/bin/sh"),
            ("OLLAMA_ORIGINS", ""),
            ("OLLAMA_ORIGINS", "a,,b"),
            ("OLLAMA_ORIGINS", "x y"),
            ("OLLAMA_ORIGINS", "a\"b"),
            ("OLLAMA_ORIGINS", "%h"),
            ("OLLAMA_KEEP_ALIVE", "5"),
            ("OLLAMA_KEEP_ALIVE", "05m"),
            ("OLLAMA_KEEP_ALIVE", "99999m"),
            ("OLLAMA_KEEP_ALIVE", "-5m"),
            ("OLLAMA_NUM_PARALLEL", "0"),
            ("OLLAMA_NUM_PARALLEL", "17"),
            ("OLLAMA_NUM_PARALLEL", "04"),
            ("OLLAMA_CONTEXT_LENGTH", "100"),
            ("OLLAMA_CONTEXT_LENGTH", "2000000"),
            ("OLLAMA_FLASH_ATTENTION", "true"),
            ("OLLAMA_KV_CACHE_TYPE", "q5_1"),
            ("OLLAMA_MODELS", "relative/path"),
            ("OLLAMA_MODELS", "/"),
            ("OLLAMA_MODELS", "/etc/ollama"),
            ("OLLAMA_MODELS", "/home/cnr/models"),
            ("OLLAMA_MODELS", "/srv/../etc"),
            ("OLLAMA_MODELS", "/srv/./x"),
            ("OLLAMA_MODELS", "/srv//x"),
            ("OLLAMA_MODELS", "/srv/x/"),
            ("OLLAMA_MODELS", "/srv/a b"),
            ("OLLAMA_MODELS", "/tmp/x"),
            ("OLLAMA_MODELS", "/var/tmp/x"),
            ("OLLAMA_MODELS", "/srv/-x"),
            ("CUDA_VISIBLE_DEVICES", "0"),
            ("LD_PRELOAD", "/x.so"),
            ("PATH", "/tmp"),
            ("OLLAMA_DEBUG", "1"),
        ] {
            assert!(check_pair(k, v).is_err(), "{k}={v:?}");
        }
    }

    #[test]
    fn the_dropin_round_trip() {
        let pairs = vec![p("OLLAMA_KEEP_ALIVE", "30m"), p("OLLAMA_HOST", "0.0.0.0:11434"), p("OLLAMA_MODELS", "/srv/models")];
        let text = render(&pairs).unwrap();
        assert_eq!(
            text,
            "# Written by os-ollama-config for the Local AI app (os-models). Delete this file to go back to Ollama's defaults.\n[Service]\nEnvironment=\"OLLAMA_HOST=0.0.0.0:11434\"\nEnvironment=\"OLLAMA_KEEP_ALIVE=30m\"\nEnvironment=\"OLLAMA_MODELS=/srv/models\"\nReadWritePaths=-/srv/models\n"
        );
        let mut back = parse_dropin(&text);
        back.sort();
        let mut want = pairs.clone();
        want.sort();
        assert_eq!(back, want);
        assert!(render(&[p("OLLAMA_NUM_PARALLEL", "2"), p("OLLAMA_NUM_PARALLEL", "3")]).is_err());
        assert!(render(&[p("EVIL", "1")]).is_err());
        assert_eq!(render(&[]).unwrap().lines().count(), 2);
        // The previous app version's drop-in (bind and origins) reads back too; unknown lines are ignored.
        let old = "[Service]\nEnvironment=\"OLLAMA_HOST=127.0.0.1:11434\"\nEnvironment=\"OLLAMA_ORIGINS=http://a.local\"\nEnvironment=\"LD_PRELOAD=/x\"\nExecStart=/bin/sh\n";
        assert_eq!(parse_dropin(old), vec![p("OLLAMA_HOST", "127.0.0.1:11434"), p("OLLAMA_ORIGINS", "http://a.local")]);
    }

    #[test]
    fn the_form() {
        let d = ServerCfg::from_pairs(&[]);
        assert_eq!((d.lan, d.port, d.backend), (false, 11434, Backend::Auto));
        assert!(d.pairs().is_empty(), "the defaults write nothing");
        let f = ServerCfg {
            lan: true,
            port: 11434,
            origins: " http://a.local , app://b ".into(),
            keep_alive: "-1".into(),
            num_parallel: Some(2),
            max_loaded: Some(1),
            context_length: Some(16384),
            flash_attention: Some(true),
            kv_cache: "q8_0".into(),
            noprune: true,
            models: "/srv/models".into(),
            backend: Backend::Cpu,
        };
        assert!(f.check().is_ok());
        let pairs = f.pairs();
        assert!(pairs.contains(&p("OLLAMA_ORIGINS", "http://a.local,app://b")));
        assert_eq!(pairs.iter().filter(|(_, v)| v == "-1").count(), 5, "keep alive and the four GPU keys");
        let back = ServerCfg::from_pairs(&pairs);
        assert_eq!(back, ServerCfg { origins: "http://a.local,app://b".into(), ..f.clone() });
        assert_eq!(ServerCfg { backend: Backend::Vulkan, ..Default::default() }.args(), vec!["OLLAMA_VULKAN=1"]);
        assert_eq!(ServerCfg { port: 8081, ..Default::default() }.args(), vec!["OLLAMA_HOST=127.0.0.1:8081"]);
        assert_eq!(ServerCfg { port: 80, ..Default::default() }.check(), Err("bad_port"));
        assert_eq!(ServerCfg { models: "/home/me/m".into(), ..Default::default() }.check(), Err("bad_models_dir"));
        assert_eq!(ServerCfg { origins: "a b".into(), ..Default::default() }.check(), Err("bad_origins"));
        assert_eq!(ServerCfg { kv_cache: "q4_0".into(), flash_attention: Some(false), ..Default::default() }.check(), Err("kv_needs_fa"));
    }

    /// The root helper, as shipped.
    fn helper() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../image/rootfs/usr/lib/os/bin/os-ollama-config")
    }

    fn run_helper(args: &[&str]) -> (i32, String) {
        let out = std::process::Command::new("bash").arg(helper()).args(args).output().expect("bash");
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
    }

    #[test]
    fn the_root_helper_agrees() {
        // Every value either both accept (with the same drop-in) or both refuse.
        let cases: Vec<(&str, &str)> = vec![
            ("OLLAMA_HOST", "127.0.0.1:11434"),
            ("OLLAMA_HOST", "0.0.0.0:8080"),
            ("OLLAMA_HOST", "0.0.0.0:01024"),
            ("OLLAMA_HOST", "192.168.1.2:11434"),
            ("OLLAMA_HOST", "0.0.0.0:80"),
            ("OLLAMA_HOST", "0.0.0.0:70000"),
            ("OLLAMA_HOST", "127.0.0.1:11434\nExecStart=/bin/sh"),
            ("OLLAMA_ORIGINS", "http://pi.local:3000,app://obsidian.md"),
            ("OLLAMA_ORIGINS", "*"),
            ("OLLAMA_ORIGINS", ""),
            ("OLLAMA_ORIGINS", "a,,b"),
            ("OLLAMA_ORIGINS", "a\"b"),
            ("OLLAMA_ORIGINS", "%h"),
            ("OLLAMA_ORIGINS", "$(id)"),
            ("OLLAMA_KEEP_ALIVE", "-1"),
            ("OLLAMA_KEEP_ALIVE", "0"),
            ("OLLAMA_KEEP_ALIVE", "9999h"),
            ("OLLAMA_KEEP_ALIVE", "10000h"),
            ("OLLAMA_KEEP_ALIVE", "05m"),
            ("OLLAMA_KEEP_ALIVE", "5"),
            ("OLLAMA_NUM_PARALLEL", "1"),
            ("OLLAMA_NUM_PARALLEL", "16"),
            ("OLLAMA_NUM_PARALLEL", "17"),
            ("OLLAMA_NUM_PARALLEL", "0"),
            ("OLLAMA_MAX_LOADED_MODELS", "3"),
            ("OLLAMA_CONTEXT_LENGTH", "512"),
            ("OLLAMA_CONTEXT_LENGTH", "511"),
            ("OLLAMA_CONTEXT_LENGTH", "1048576"),
            ("OLLAMA_CONTEXT_LENGTH", "1048577"),
            ("OLLAMA_FLASH_ATTENTION", "1"),
            ("OLLAMA_FLASH_ATTENTION", "yes"),
            ("OLLAMA_KV_CACHE_TYPE", "q4_0"),
            ("OLLAMA_KV_CACHE_TYPE", "f32"),
            ("OLLAMA_NOPRUNE", "1"),
            ("OLLAMA_VULKAN", "1"),
            ("OLLAMA_MODELS", "/srv/ollama/models"),
            ("OLLAMA_MODELS", "/var/tmp"),
            ("OLLAMA_MODELS", "/var/tmpx/m"),
            ("OLLAMA_MODELS", "/etc/x"),
            ("OLLAMA_MODELS", "/home/u/m"),
            ("OLLAMA_MODELS", "/srv/../etc"),
            ("OLLAMA_MODELS", "/srv/x/"),
            ("OLLAMA_MODELS", "/srv/-x"),
            ("OLLAMA_MODELS", "/"),
            ("CUDA_VISIBLE_DEVICES", "-1"),
            ("CUDA_VISIBLE_DEVICES", "0"),
            ("ROCR_VISIBLE_DEVICES", "-1"),
            ("LD_PRELOAD", "/x.so"),
            ("SET[$(id)]", "1"),
            ("OLLAMA_DEBUG", "1"),
        ];
        for (k, v) in cases {
            let arg = format!("{k}={v}");
            let (code, out) = run_helper(&["render", &arg]);
            match render(&[p(k, v)]) {
                Ok(text) => assert_eq!((code, out), (0, text), "{arg:?}"),
                Err(_) => assert_eq!((code, out.as_str()), (2, ""), "{arg:?} should be refused"),
            }
        }
        // A whole form, in another order: the same file.
        let form = ServerCfg { lan: true, port: 11434, keep_alive: "30m".into(), context_length: Some(16384), flash_attention: Some(true), kv_cache: "q8_0".into(), models: "/srv/m".into(), backend: Backend::Cpu, ..Default::default() };
        let mut args = form.args();
        args.reverse();
        let argv: Vec<&str> = std::iter::once("render").chain(args.iter().map(String::as_str)).collect();
        assert_eq!(run_helper(&argv), (0, render(&form.pairs()).unwrap()));
        // Twice the same key, no '=', a bad verb, and the root-only verbs from a user.
        assert_eq!(run_helper(&["render", "OLLAMA_NOPRUNE=1", "OLLAMA_NOPRUNE=0"]).0, 2);
        assert_eq!(run_helper(&["render", "OLLAMA_NOPRUNE"]).0, 2);
        assert_eq!(run_helper(&["service", "mask"]).0, if unsafe { libc::getuid() } == 0 { 2 } else { 1 });
        assert_eq!(run_helper(&["bogus"]).0, 2);
        if unsafe { libc::getuid() } != 0 {
            assert_eq!(run_helper(&["apply", "OLLAMA_NOPRUNE=1"]).0, 1);
            assert_eq!(run_helper(&["reset"]).0, 1);
        }
    }

    #[test]
    fn installed_packages() {
        let d = std::env::temp_dir().join(format!("os-models-pacman-{}", std::process::id()));
        for n in ["ollama-0.13.1-1", "ollama-vulkan-0.13.1-1", "ollama-cuda-0.13.1-2", "ollamax-1-1", "linux-6.12-1", "ollama-docs-0.1-1"] {
            std::fs::create_dir_all(d.join(n)).unwrap();
        }
        assert_eq!(packages(&d), vec!["ollama", "ollama-cuda", "ollama-docs", "ollama-vulkan"]);
        assert!(packages(&d.join("missing")).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_compute_lines() {
        let log = "time=2026-12-05T09:00:00 level=INFO source=routes.go:1 msg=\"server config\" env=\"map[]\"
time=2026-12-05T09:00:01 level=INFO source=types.go:131 msg=\"inference compute\" id=cpu library=cpu compute=\"\" name=cpu description=cpu total=\"31.2 GiB\" available=\"20.1 GiB\"
time=2026-12-05T10:00:00 level=INFO source=routes.go:1 msg=\"server config\" env=\"map[]\"
time=2026-12-05T10:00:00 level=INFO source=routes.go:2 msg=\"Listening on 127.0.0.1:11434 (version 0.13.1)\"
time=2026-12-05T10:00:01 level=INFO source=types.go:131 msg=\"inference compute\" id=GPU-1 library=CUDA compute=8.9 name=CUDA0 description=\"NVIDIA GeForce RTX 4070\" libdirs=ollama,cuda_v12 driver=12.8 type=discrete total=\"12.0 GiB\" available=\"11.1 GiB\"
[GIN] 2026/12/05 - 10:00:05 | 200 | 1ms | 127.0.0.1 | GET \"/api/version\"";
        let c = last_compute(log);
        assert_eq!(c, vec![Compute { library: "CUDA".into(), name: "NVIDIA GeForce RTX 4070".into(), total: "12.0 GiB".into(), available: "11.1 GiB".into() }]);
        let cpu = parse_compute("msg=\"inference compute\" id=cpu library=cpu compute=\"\" name=cpu description=cpu total=\"31.2 GiB\" available=\"20.1 GiB\"").unwrap();
        assert_eq!((cpu.library.as_str(), cpu.name.as_str()), ("cpu", ""));
        // Older servers: library=cuda variant=v12, no description.
        let old = parse_compute("level=INFO msg=\"inference compute\" id=GPU-x library=cuda variant=v12 compute=8.6 driver=12.4 name=\"NVIDIA GeForce RTX 3060\" total=\"11.8 GiB\" available=\"11.0 GiB\"").unwrap();
        assert_eq!((old.library.as_str(), old.name.as_str()), ("cuda", "NVIDIA GeForce RTX 3060"));
        assert!(last_compute("nothing here").is_empty());
    }
}
