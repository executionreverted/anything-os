//! GitHub Releases: the release list (cached with its ETag, so an unchanged list costs no rate limit),
//! rate-limit backoff, and asset downloads (resumable, size-capped). Transport security is HTTPS, but
//! nothing downloaded is trusted until the manifest signature checks out (manifest.rs).
//!
//! A private repository needs a read-only token: `secret-tool lookup service os-update account github`
//! (the session keyring), else ~/.config/os/update-token (must be mode 0600). The token is only ever
//! sent to the API host; redirects to the download CDN go without it.
use crate::manifest::Channel;
use crate::util::{cache_dir, config_dir, now, write_atomic, Res};
use crate::version::Version;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    /// The API URL of the asset (works for private repositories with a token).
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Release {
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

impl Release {
    pub fn version(&self) -> Option<Version> {
        Version::parse(&self.tag_name)
    }

    pub fn asset(&self, name: &str) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|a| a.name == name)
    }
}

pub fn parse_releases(json: &[u8]) -> Res<Vec<Release>> {
    serde_json::from_slice(json).map_err(|e| format!("GitHub releases: {e}"))
}

/// The newest published release the channel takes: never drafts; stable skips pre-releases (GitHub's
/// flag and a pre-release tag both count). The signed manifest decides in the end (check_offer).
pub fn pick(releases: &[Release], channel: Channel) -> Option<&Release> {
    releases
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| r.version().map(|v| (v, r)))
        .filter(|(v, r)| channel == Channel::Beta || (!r.prerelease && !v.is_prerelease()))
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r)
}

fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://")?.1;
    Some(rest.split(['/', '?', '#']).next().unwrap_or(rest))
}

/// HTTPS anywhere; plain HTTP only to this machine (local tests).
pub fn url_allowed(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    url.starts_with("http://") && host_of(url).is_some_and(|h| h.starts_with("127.0.0.1:") || h == "127.0.0.1" || h.starts_with("localhost:") || h == "localhost")
}

fn resolve(base: &str, location: &str) -> String {
    if location.contains("://") {
        return location.to_string();
    }
    let scheme_host = match base.split_once("://") {
        Some((s, rest)) => format!("{s}://{}", rest.split('/').next().unwrap_or("")),
        None => base.to_string(),
    };
    format!("{scheme_host}/{}", location.trim_start_matches('/'))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ListCache {
    url: String,
    etag: Option<String>,
    body: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RateLimit {
    /// Unix time before which the API is not asked again.
    until: u64,
}

pub struct Client {
    agent: ureq::Agent,
    api: String,
    token: Option<String>,
}

pub struct Got {
    pub status: u16,
    pub resp: ureq::Response,
}

impl Client {
    pub fn new(api: &str, token: Option<String>) -> Res<Client> {
        if !url_allowed(api) {
            return Err(format!("{api}: only https (or http to 127.0.0.1) is allowed"));
        }
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(15))
            .timeout_read(Duration::from_secs(60))
            .user_agent(concat!("os-update/", env!("CARGO_PKG_VERSION")))
            .build();
        Ok(Client { agent, api: api.to_string(), token })
    }

    /// GET with redirects followed by hand: the token goes only to the API host.
    pub fn get(&self, url: &str, headers: &[(&str, String)]) -> Res<Got> {
        let api_host = host_of(&self.api).unwrap_or("").to_string();
        let mut url = url.to_string();
        for _ in 0..6 {
            if !url_allowed(&url) {
                return Err(format!("refused URL {url}"));
            }
            let mut req = self.agent.get(&url);
            for (k, v) in headers {
                req = req.set(k, v);
            }
            if let (Some(t), true) = (&self.token, host_of(&url) == Some(api_host.as_str())) {
                req = req.set("Authorization", &format!("Bearer {t}"));
            }
            let resp = match req.call() {
                Ok(r) => r,
                Err(ureq::Error::Status(_, r)) => r,
                Err(e) => return Err(format!("network: {e}")),
            };
            let status = resp.status();
            if (300..400).contains(&status) && status != 304 {
                let loc = resp.header("location").ok_or("redirect without a location")?.to_string();
                url = resolve(&url, &loc);
                continue;
            }
            return Ok(Got { status, resp });
        }
        Err("too many redirects".into())
    }

    fn rate_path() -> std::path::PathBuf {
        cache_dir().join("ratelimit.json")
    }

    /// Records a rate-limit answer (403/429 with no requests left) so checks wait until the reset.
    fn note_rate(resp: &ureq::Response) -> Option<u64> {
        let remaining = resp.header("x-ratelimit-remaining").and_then(|v| v.parse::<u64>().ok());
        let reset = resp.header("x-ratelimit-reset").and_then(|v| v.parse::<u64>().ok());
        let retry = resp.header("retry-after").and_then(|v| v.parse::<u64>().ok()).map(|s| now() + s);
        let until = match (remaining, reset, retry) {
            (_, _, Some(r)) => r,
            (Some(0), Some(r), _) => r,
            _ => return None,
        };
        let _ = write_atomic(&Self::rate_path(), &serde_json::to_vec(&RateLimit { until }).unwrap(), 0o600);
        Some(until)
    }

    pub fn rate_limited_until() -> Option<u64> {
        let r: RateLimit = serde_json::from_slice(&fs::read(Self::rate_path()).ok()?).ok()?;
        (r.until > now()).then_some(r.until)
    }

    /// The release list; an unchanged list (304) comes from the cache.
    pub fn releases(&self, repo: &str) -> Res<Vec<Release>> {
        if let Some(until) = Self::rate_limited_until() {
            return Err(format!("GitHub rate limit reached; next check after {}", crate::util::clock(until)));
        }
        let url = format!("{}/repos/{repo}/releases?per_page=30", self.api);
        let cache_path = cache_dir().join("releases.json");
        let cached: Option<ListCache> = fs::read(&cache_path).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(|c: &ListCache| c.url == url);
        let mut headers = vec![("Accept", "application/vnd.github+json".to_string()), ("X-GitHub-Api-Version", "2022-11-28".to_string())];
        if let Some(e) = cached.as_ref().and_then(|c| c.etag.clone()) {
            headers.push(("If-None-Match", e));
        }
        let got = self.get(&url, &headers)?;
        match got.status {
            304 => parse_releases(cached.expect("etag implies cache").body.as_bytes()),
            200 => {
                let etag = got.resp.header("etag").map(str::to_string);
                let mut body = String::new();
                got.resp.into_reader().take(8 << 20).read_to_string(&mut body).map_err(|e| format!("network: {e}"))?;
                let list = parse_releases(body.as_bytes())?;
                let _ = write_atomic(&cache_path, &serde_json::to_vec(&ListCache { url, etag, body }).unwrap(), 0o600);
                Ok(list)
            }
            403 | 429 => match Self::note_rate(&got.resp) {
                Some(until) => Err(format!("GitHub rate limit reached; next check after {}", crate::util::clock(until))),
                None => Err("GitHub refused the request (403): a private repository needs a token (see os-update help)".into()),
            },
            404 => Err(format!("no releases found for {repo} (a private repository needs a token)")),
            s => Err(format!("GitHub answered {s}")),
        }
    }

    /// Small assets (manifest, signature) into memory, at most `max` bytes.
    pub fn fetch(&self, asset: &ReleaseAsset, max: u64) -> Res<Vec<u8>> {
        if asset.size > max {
            return Err(format!("{} is too large ({} bytes)", asset.name, asset.size));
        }
        let got = self.get(&asset.url, &[("Accept", "application/octet-stream".to_string())])?;
        if got.status != 200 {
            return Err(format!("{}: HTTP {}", asset.name, got.status));
        }
        let mut out = Vec::new();
        got.resp.into_reader().take(max + 1).read_to_end(&mut out).map_err(|e| format!("network: {e}"))?;
        if out.len() as u64 > max {
            return Err(format!("{} is larger than announced", asset.name));
        }
        Ok(out)
    }

    /// Downloads into `part`, continuing a previous partial download (HTTP Range), never past `size`.
    /// Returns when `part` holds exactly `size` bytes; the caller checks the hash.
    pub fn download(&self, asset: &ReleaseAsset, size: u64, part: &Path) -> Res<()> {
        for _ in 0..2 {
            let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
            if have > size {
                fs::remove_file(part).map_err(|e| e.to_string())?;
                continue;
            }
            if have == size {
                return Ok(());
            }
            let mut headers = vec![("Accept", "application/octet-stream".to_string())];
            if have > 0 {
                headers.push(("Range", format!("bytes={have}-")));
            }
            let got = self.get(&asset.url, &headers)?;
            let mut f = match got.status {
                206 if have > 0 => OpenOptions::new().append(true).open(part),
                200 => OpenOptions::new().create(true).write(true).truncate(true).open(part),
                416 => {
                    fs::remove_file(part).map_err(|e| e.to_string())?;
                    continue;
                }
                s => return Err(format!("{}: HTTP {s}", asset.name)),
            }
            .map_err(|e| format!("{}: {e}", part.display()))?;
            let start = if got.status == 206 { have } else { 0 };
            let mut reader = got.resp.into_reader().take(size - start + 1);
            let mut buf = vec![0u8; 64 * 1024];
            let mut n = start;
            loop {
                let r = reader.read(&mut buf).map_err(|e| format!("network (the download resumes next time): {e}"))?;
                if r == 0 {
                    break;
                }
                n += r as u64;
                if n > size {
                    drop(f);
                    let _ = fs::remove_file(part);
                    return Err(format!("{} is larger than the signed size", asset.name));
                }
                f.write_all(&buf[..r]).map_err(|e| e.to_string())?;
            }
            f.sync_all().map_err(|e| e.to_string())?;
            if n == size {
                return Ok(());
            }
            return Err(format!("{}: download incomplete ({n} of {size} bytes; it resumes next time)", asset.name));
        }
        Err(format!("{}: the server does not resume downloads", asset.name))
    }
}

/// The read-only token for a private release repository, if one is set up. `keyring`: also ask the
/// session keyring (not in dry runs, which must not touch the session).
pub fn token(keyring: bool) -> Option<String> {
    if keyring {
        let out = std::process::Command::new("secret-tool").args(["lookup", "service", "os-update", "account", "github"]).stderr(std::process::Stdio::null()).output();
        if let Some(t) = out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|t| !t.is_empty()) {
            return Some(t);
        }
    }
    let path = config_dir().join("update-token");
    let md = fs::metadata(&path).ok()?;
    if md.permissions().mode() & 0o077 != 0 {
        eprintln!("os-update: ignoring {} (readable by others; chmod 600 it)", path.display());
        return None;
    }
    fs::read_to_string(&path).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = r#"[
        {"tag_name":"v1.3.0-beta.1","prerelease":true,"assets":[]},
        {"tag_name":"v1.2.0","assets":[{"name":"manifest.json","url":"https://api.github.com/repos/o/r/releases/assets/1","size":10}]},
        {"tag_name":"v9.0.0","draft":true,"assets":[]},
        {"tag_name":"nightly","assets":[]},
        {"tag_name":"v1.10.0-rc.1","prerelease":false,"assets":[]},
        {"tag_name":"v1.1.0","assets":[]}
    ]"#;

    #[test]
    fn channel_selection() {
        let list = parse_releases(LIST.as_bytes()).unwrap();
        assert_eq!(pick(&list, Channel::Stable).unwrap().tag_name, "v1.2.0");
        assert_eq!(pick(&list, Channel::Beta).unwrap().tag_name, "v1.10.0-rc.1", "beta takes the highest, drafts never");
        assert_eq!(pick(&list, Channel::Stable).unwrap().asset("manifest.json").unwrap().size, 10);
        assert!(pick(&[], Channel::Beta).is_none());
        assert!(parse_releases(b"{\"message\":\"Not Found\"}").is_err());
    }

    #[test]
    fn urls() {
        assert!(url_allowed("https://api.github.com/x"));
        assert!(url_allowed("http://127.0.0.1:8080/x") && url_allowed("http://localhost/x"));
        assert!(!url_allowed("http://example.com/x") && !url_allowed("http://127.0.0.1.evil.com/x") && !url_allowed("file:///etc/passwd"));
        assert_eq!(host_of("https://api.github.com/repos"), Some("api.github.com"));
        assert_eq!(resolve("http://127.0.0.1:9/a/b", "/files/x"), "http://127.0.0.1:9/files/x");
        assert_eq!(resolve("https://a/b", "https://cdn/x"), "https://cdn/x");
    }
}
