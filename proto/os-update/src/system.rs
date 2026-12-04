//! System packages (pacman), kept safe: checking never takes the database lock (`checkupdates` syncs a
//! private copy), Arch news since the last upgrade is shown first and "manual intervention" items need
//! an explicit yes, the keyring is upgraded before everything else, a snapshot is taken first when the
//! root is btrfs with snapper (snap-pac does it on this image), and only full upgrades exist: no verb
//! here takes package names, so a partial upgrade cannot be asked for.
use crate::util::{days_from_civil, Res};
use serde::Serialize;
use std::path::Path;
use std::process::{Command, Stdio};

pub const NEWS_URL: &str = "https://archlinux.org/feeds/news/";
const DB_LOCK: &str = "/var/lib/pacman/db.lck";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pkg {
    pub name: String,
    pub old: String,
    pub new: String,
}

/// `checkupdates` lines: `name old -> new`.
pub fn parse_checkupdates(out: &str) -> Vec<Pkg> {
    out.lines()
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            (w.len() >= 4 && w[2] == "->").then(|| Pkg { name: w[0].into(), old: w[1].into(), new: w[3].into() })
        })
        .collect()
}

pub fn pending() -> Res<Vec<Pkg>> {
    let out = Command::new("checkupdates").stdin(Stdio::null()).output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "checkupdates is missing (package pacman-contrib)".to_string()
        } else {
            format!("checkupdates: {e}")
        }
    })?;
    match out.status.code() {
        Some(0) => Ok(parse_checkupdates(&String::from_utf8_lossy(&out.stdout))),
        Some(2) => Ok(Vec::new()),
        _ => Err(format!("checkupdates failed: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").trim())),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct News {
    pub title: String,
    pub link: String,
    /// Unix time.
    pub date: i64,
    pub manual: bool,
}

fn tag<'a>(item: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let s = item.find(&open)? + open.len();
    let e = item[s..].find(&close)? + s;
    Some(item[s..e].trim())
}

fn unescape(s: &str) -> String {
    s.replace("<![CDATA[", "").replace("]]>", "").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

/// RFC 2822 dates as in the feed: `Sat, 28 Nov 2026 12:34:56 +0000`.
pub fn parse_rfc2822(s: &str) -> Option<i64> {
    let w: Vec<&str> = s.split_whitespace().collect();
    let w = if w.first()?.ends_with(',') { &w[1..] } else { &w[..] };
    let day: u32 = w.first()?.parse().ok()?;
    let mon = *w.get(1)?;
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == mon)? as u32 + 1;
    let year: i64 = w.get(2)?.parse().ok()?;
    let t: Vec<i64> = w.get(3)?.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let off = match w.get(4).copied() {
        Some(z) if (z.starts_with('+') || z.starts_with('-')) && z.len() == 5 => {
            let v: i64 = z[1..3].parse::<i64>().ok()? * 3600 + z[3..5].parse::<i64>().ok()? * 60;
            if z.starts_with('-') {
                -v
            } else {
                v
            }
        }
        _ => 0,
    };
    Some(days_from_civil(year, month, day) * 86400 + t.first()? * 3600 + t.get(1)? * 60 + t.get(2).copied().unwrap_or(0) - off)
}

pub fn parse_news(rss: &str) -> Vec<News> {
    rss.split("<item>")
        .skip(1)
        .filter_map(|item| {
            let title = unescape(tag(item, "title")?);
            let desc = unescape(tag(item, "description").unwrap_or("")).to_lowercase();
            let manual = title.to_lowercase().contains("manual intervention") || desc.contains("manual intervention");
            Some(News { link: unescape(tag(item, "link").unwrap_or("")), date: parse_rfc2822(tag(item, "pubDate")?)?, manual, title })
        })
        .collect()
}

/// When the last full upgrade started, from pacman.log (`[2026-11-30T10:00:00+0300] [PACMAN] starting
/// full system upgrade`).
pub fn last_upgrade(log: &str) -> Option<i64> {
    let line = log.lines().rev().find(|l| l.contains("starting full system upgrade"))?;
    let ts = line.strip_prefix('[')?.split(']').next()?;
    let (date, rest) = ts.split_once('T')?;
    let d: Vec<i64> = date.split('-').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let (time, off) = rest.split_at(rest.find(['+', '-']).unwrap_or(rest.len()));
    let t: Vec<i64> = time.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let off = if off.len() == 5 {
        let v = off[1..3].parse::<i64>().ok()? * 3600 + off[3..5].parse::<i64>().ok()? * 60;
        if off.starts_with('-') {
            -v
        } else {
            v
        }
    } else {
        0
    };
    Some(days_from_civil(*d.first()?, *d.get(1)? as u32, *d.get(2)? as u32) * 86400 + t.first()? * 3600 + t.get(1)? * 60 + t.get(2).copied().unwrap_or(0) - off)
}

/// News published since the last full upgrade (all of the feed if the log says nothing).
pub fn news_since_upgrade() -> Res<Vec<News>> {
    let body = ureq::get(NEWS_URL).timeout(std::time::Duration::from_secs(20)).call().map_err(|e| format!("Arch news: {e}"))?.into_string().map_err(|e| format!("Arch news: {e}"))?;
    let since = std::fs::read_to_string("/var/log/pacman.log").ok().and_then(|l| last_upgrade(&l)).unwrap_or(0);
    Ok(parse_news(&body).into_iter().filter(|n| n.date > since).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Snapshots {
    /// snap-pac's pacman hooks take a pre/post pair on every transaction.
    SnapPac,
    /// btrfs + snapper without snap-pac: os-update takes the pair itself.
    Snapper,
    /// No snapshot possible: the user is warned before upgrading.
    None,
}

pub fn snapshots() -> Snapshots {
    if Path::new("/usr/share/libalpm/hooks/05-snap-pac-pre.hook").exists() {
        return Snapshots::SnapPac;
    }
    let btrfs = Command::new("findmnt").args(["-n", "-o", "FSTYPE", "/"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim() == "btrfs").unwrap_or(false);
    if btrfs && Path::new("/etc/snapper/configs/root").exists() && Path::new("/usr/bin/snapper").exists() {
        Snapshots::Snapper
    } else {
        Snapshots::None
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub packages: Vec<Pkg>,
    pub keyring_first: bool,
    pub news: Vec<News>,
    pub news_error: Option<String>,
    pub snapshots: Snapshots,
}

pub fn report() -> Res<Report> {
    let packages = pending()?;
    let (news, news_error) = match news_since_upgrade() {
        Ok(n) => (n, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    Ok(Report { keyring_first: packages.iter().any(|p| p.name == "archlinux-keyring"), packages, news, news_error, snapshots: snapshots() })
}

pub fn print_report(r: &Report) {
    for n in &r.news {
        println!("{} NEWS: {} ({})", if n.manual { "!!" } else { "  " }, n.title, n.link);
    }
    if let Some(e) = &r.news_error {
        println!("   (could not read Arch news: {e}; read {NEWS_URL} before upgrading)");
    }
    if r.packages.is_empty() {
        println!("System packages are up to date.");
        return;
    }
    println!("{} package(s) to upgrade:", r.packages.len());
    for p in &r.packages {
        println!("  {} {} -> {}", p.name, p.old, p.new);
    }
    if r.keyring_first {
        println!("archlinux-keyring is upgraded first.");
    }
    match r.snapshots {
        Snapshots::SnapPac => println!("A snapshot is taken before and after (snap-pac)."),
        Snapshots::Snapper => println!("A snapshot is taken before and after (snapper)."),
        Snapshots::None => println!("WARNING: no snapshots on this system (needs btrfs + snapper); there is no undo."),
    }
}

/// Root: the full upgrade, keyring first. Interactive pacman (the user sees and answers its prompts).
pub fn upgrade_as_root() -> Res<()> {
    if Path::new(DB_LOCK).exists() {
        return Err(format!("pacman is busy ({DB_LOCK} exists); try again when it finishes"));
    }
    let run = |args: &[&str]| -> Res<()> {
        let s = Command::new("pacman").args(args).status().map_err(|e| format!("pacman: {e}"))?;
        if s.success() {
            Ok(())
        } else {
            Err(format!("pacman {} failed", args.join(" ")))
        }
    };
    let snap = snapshots();
    let pre = if snap == Snapshots::Snapper {
        let out = Command::new("snapper").args(["-c", "root", "create", "-t", "pre", "-p", "-c", "number", "-d", "os-update system"]).output().map_err(|e| format!("snapper: {e}"))?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|n| out.status.success() && !n.is_empty())
    } else {
        None
    };
    // Sync once, upgrade the keyring alone (new packager keys), then the whole system against the
    // same databases: the documented way, never a partial upgrade of anything else.
    run(&["-Sy", "--needed", "--noconfirm", "archlinux-keyring"])?;
    let r = run(&["-Su"]);
    if let Some(n) = pre {
        let _ = Command::new("snapper").args(["-c", "root", "create", "-t", "post", "--pre-number", &n, "-c", "number", "-d", "os-update system"]).status();
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkupdates_lines() {
        let p = parse_checkupdates("linux 6.12.1.arch1-1 -> 6.12.2.arch1-1\narchlinux-keyring 20261101-1 -> 20261201-1\n\ngarbage\n");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0], Pkg { name: "linux".into(), old: "6.12.1.arch1-1".into(), new: "6.12.2.arch1-1".into() });
    }

    #[test]
    fn news_feed() {
        let rss = r#"<rss><channel><title>Arch Linux: Recent news updates</title>
            <item><title>Foo &amp;gt;= 2.0 update requires manual intervention</title><link>https://archlinux.org/news/foo/</link>
              <description>&lt;p&gt;Run this.&lt;/p&gt;</description><pubDate>Sat, 28 Nov 2026 12:00:00 +0000</pubDate></item>
            <item><title>Plain news</title><link>https://archlinux.org/news/plain/</link><description>Nothing to do.</description>
              <pubDate>Mon, 02 Nov 2026 08:30:00 +0100</pubDate></item>
            <item><title>No date</title></item></channel></rss>"#;
        let n = parse_news(rss);
        assert_eq!(n.len(), 2);
        assert!(n[0].manual && !n[1].manual);
        assert_eq!(n[0].title, "Foo &gt;= 2.0 update requires manual intervention");
        assert_eq!(n[0].date, days_from_civil(2026, 11, 28) * 86400 + 12 * 3600);
        assert_eq!(n[1].date, days_from_civil(2026, 11, 2) * 86400 + 7 * 3600 + 30 * 60);
    }

    #[test]
    fn last_upgrade_from_log() {
        let log = "[2026-11-01T09:00:00+0300] [PACMAN] starting full system upgrade\n[2026-11-01T09:01:00+0300] [ALPM] upgraded x\n[2026-11-30T10:00:00+0300] [PACMAN] starting full system upgrade\n[2026-11-30T10:05:00+0300] [PACMAN] Running 'pacman -S btop'\n";
        assert_eq!(last_upgrade(log), Some(days_from_civil(2026, 11, 30) * 86400 + 7 * 3600));
        assert_eq!(last_upgrade("nothing"), None);
    }
}
