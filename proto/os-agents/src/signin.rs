//! Signing in to a harness from inside the app. Claude Code (`claude auth login`) and Codex (`codex login`)
//! sign in through the browser: their login command runs here as a child on a pseudo-terminal (they ask
//! for a terminal), its output is read for the sign-in link and for a code prompt, and the sign-in sheet
//! shows the step the user is on. OpenCode's sign-in is a provider picker in its own TUI, so it (and the
//! fallback of a failed in-app sign-in) runs in a floating terminal instead (actions::sign_in).
//!
//! The link is caught two ways: the login command's BROWSER is this app's own binary (with SHIM_ENV
//! set), which writes the URL to the command's terminal instead of opening anything, and the output
//! itself is searched for the link (ANSI escapes stripped, OSC 8 links read, wrapped lines joined).
//! The app then opens the link once, with xdg-open.
//!
//! Captured output can hold secrets (an echoed code, a token in an error): nothing of it is logged, and
//! the one line shown on failure goes through `redact` first.
use crate::model::{home, Harness};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Set on the login command: this app started as its BROWSER hands the URL back instead of opening it.
pub const SHIM_ENV: &str = "OS_AGENTS_BROWSER";
/// The line the browser shim writes to the login command's terminal.
const MARK: &str = "os-agents-open-url ";
/// The pseudo-terminal is this wide so the CLI does not wrap its link (the parser joins wrapped lines anyway).
const COLS: u16 = 1000;
const ROWS: u16 = 40;
/// Output quiet this long commits a link that ended a line (no continuation came).
const QUIET: Duration = Duration::from_millis(300);
const MAX_URL: usize = 4096;
const MAX_LINE: usize = 160;

/// Whether `h` signs in inside the app (a browser step, maybe a pasted code). OpenCode's picker needs a terminal.
pub fn in_app(h: Harness) -> bool {
    matches!(h, Harness::Claude | Harness::Codex)
}

static TOK: AtomicU64 = AtomicU64::new(1);

/// A fresh token for one sign-in (stale events of an earlier one are ignored).
pub fn next_tok() -> u64 {
    TOK.fetch_add(1, Ordering::Relaxed)
}

/// A link that may be opened or shown: https, printable ASCII without spaces, bounded.
pub fn safe_url(u: &str) -> bool {
    u.starts_with("https://") && u.len() > "https://".len() && u.len() <= MAX_URL && u.bytes().all(|b| b.is_ascii_graphic())
}

/// A pasted code that may be written to the login command: one line of printable text, bounded.
pub fn safe_code(c: &str) -> bool {
    !c.is_empty() && c.len() <= 1024 && !c.chars().any(|ch| ch.is_control())
}

/// Run as the login command's BROWSER (SHIM_ENV set): writes the URL to the controlling terminal (the
/// app's pseudo-terminal) and returns true, so main exits without opening a window.
pub fn browser_shim() -> bool {
    if std::env::var_os(SHIM_ENV).is_none() {
        return false;
    }
    if let Some(url) = std::env::args().skip(1).filter(|a| safe_url(a)).last() {
        if let Ok(mut tty) = std::fs::OpenOptions::new().write(true).open("/dev/tty") {
            let _ = write!(tty, "\r\n{MARK}{url}\r\n");
        }
    }
    true
}

// ---------- output parsing ----------

/// What the login command's output said.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    Url(String),
    AsksCode,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Esc {
    #[default]
    None,
    /// After ESC.
    Esc,
    /// ESC ( or ESC ): one charset byte follows.
    Charset,
    Csi,
    Osc,
    /// ESC inside an OSC (the start of its ST terminator).
    OscEsc,
}

/// Reads a login command's terminal output: strips escapes, splits lines, finds the sign-in link (also
/// from OSC 8 hyperlinks and from the browser shim's line, joining a link the CLI wrapped over lines)
/// and a prompt for a pasted code. Pure: bytes in, findings out.
#[derive(Default)]
pub struct Parser {
    /// An incomplete UTF-8 sequence at the end of the last chunk.
    tail: Vec<u8>,
    esc: Esc,
    osc: String,
    cur: String,
    /// A bare CR was seen: the next printable text starts the line over.
    cr: bool,
    /// The newest complete lines (cleaned), for the failure line.
    lines: Vec<String>,
    /// A link that ended its line and may continue on the next (a wrap).
    pending: Option<String>,
    url: Option<String>,
    asked: bool,
}

fn url_char(c: char) -> bool {
    c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"' | '\'' | '`' | '{' | '}' | '|' | '\\' | '^')
}

/// Whether a link is the sign-in page (not a docs or status link printed beside it).
fn auth_like(u: &str) -> bool {
    let l = u.to_ascii_lowercase();
    l.contains("auth") || l.contains("login") || l.contains("signin") || l.contains("sign-in")
}

/// The first https link in a line: (link, whether it runs to the end of the line).
fn find_url(line: &str) -> Option<(String, bool)> {
    let at = line.find("https://")?;
    let rest = &line[at..];
    let end = rest.find(|c: char| !url_char(c)).unwrap_or(rest.len());
    let raw = &rest[..end];
    let url = raw.trim_end_matches(['.', ',', ';', ')', ']']);
    let to_end = end == rest.len() && rest[end..].trim().is_empty() && url.len() == raw.len();
    Some((url.to_string(), to_end))
}

/// A line that looks like the rest of a wrapped link: one word of link characters with something only
/// links have, not a sentence ("Waiting..." is not one).
fn continuation(line: &str) -> bool {
    !line.is_empty()
        && line.chars().all(url_char)
        && !line.starts_with("https://")
        && !line.ends_with("...")
        && line.chars().any(|c| c.is_ascii_digit() || "%=&_-/".contains(c))
}

/// A prompt asking the user to paste a code from the browser (not a device code to type there).
pub fn asks_code(line: &str) -> bool {
    let l = line.to_lowercase();
    if l.contains("one-time") || l.contains("device") || l.contains("http") {
        return false;
    }
    (l.contains("paste") && l.contains("code"))
        || l.contains("authorization code")
        || (l.contains("enter") && l.contains("code") && l.trim_end().ends_with([':', '>', '?']))
}

/// A line saying a pasted code was not accepted.
fn rejects(line: &str) -> bool {
    let l = line.to_lowercase();
    ["invalid", "error", "incorrect", "expired", "try again", "failed"].iter().any(|w| l.contains(w))
}

impl Parser {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Out> {
        let mut data = std::mem::take(&mut self.tail);
        data.extend_from_slice(bytes);
        let text = match std::str::from_utf8(&data) {
            Ok(s) => s.to_string(),
            Err(e) if e.error_len().is_none() => {
                let (ok, rest) = data.split_at(e.valid_up_to());
                self.tail = rest.to_vec();
                String::from_utf8_lossy(ok).into_owned()
            }
            Err(_) => String::from_utf8_lossy(&data).into_owned(),
        };
        let mut out = Vec::new();
        for c in text.chars() {
            self.char(c, &mut out);
        }
        // A prompt waits on its line without a newline.
        if !self.asked && asks_code(&self.cur) {
            self.asked = true;
            out.push(Out::AsksCode);
        }
        out
    }

    /// The output went quiet (or ended): a link that ended its line is complete.
    pub fn flush(&mut self) -> Vec<Out> {
        let mut out = Vec::new();
        if !self.cur.trim().is_empty() && self.pending.is_none() {
            // The command waits on a line that holds the link itself (no newline after it).
            if let Some((u, _)) = find_url(self.cur.trim()) {
                self.offer(u, &mut out);
            }
        }
        self.commit(&mut out);
        out
    }

    fn char(&mut self, c: char, out: &mut Vec<Out>) {
        match self.esc {
            Esc::Esc => {
                self.esc = match c {
                    '[' => Esc::Csi,
                    ']' => {
                        self.osc.clear();
                        Esc::Osc
                    }
                    '(' | ')' => Esc::Charset,
                    _ => Esc::None,
                };
                return;
            }
            Esc::Charset => {
                self.esc = Esc::None;
                return;
            }
            Esc::Csi => {
                if ('@'..='~').contains(&c) {
                    self.esc = Esc::None;
                    // Cursor forward stands for spaces.
                    if c == 'C' {
                        self.cur.push(' ');
                    }
                }
                return;
            }
            Esc::Osc => {
                match c {
                    '\u{7}' => self.osc_end(out),
                    '\u{1b}' => self.esc = Esc::OscEsc,
                    _ if self.osc.len() < MAX_URL + 16 => self.osc.push(c),
                    _ => {}
                }
                return;
            }
            Esc::OscEsc => {
                self.osc_end(out);
                return;
            }
            Esc::None => {}
        }
        match c {
            '\u{1b}' => self.esc = Esc::Esc,
            '\r' => self.cr = true,
            '\n' => {
                self.cr = false;
                let line = std::mem::take(&mut self.cur);
                self.line(line, out);
            }
            '\t' => self.cur.push(' '),
            c if c.is_control() => {}
            c => {
                if self.cr {
                    self.cr = false;
                    self.cur.clear();
                }
                if self.cur.len() < MAX_URL * 2 {
                    self.cur.push(c);
                }
            }
        }
    }

    /// OSC 8 (a hyperlink: "8;params;URI") may carry the link while the visible text is shorter.
    fn osc_end(&mut self, out: &mut Vec<Out>) {
        self.esc = Esc::None;
        let osc = std::mem::take(&mut self.osc);
        if let Some(rest) = osc.strip_prefix("8;") {
            if let Some((_, uri)) = rest.split_once(';') {
                if safe_url(uri) && auth_like(uri) {
                    self.commit(out);
                    self.set_url(uri.to_string(), out);
                }
            }
        }
    }

    fn line(&mut self, line: String, out: &mut Vec<Out>) {
        let trimmed = line.trim();
        if let Some(u) = trimmed.strip_prefix(MARK) {
            // The browser shim: the exact link, never wrapped.
            self.pending = None;
            if safe_url(u.trim()) {
                self.set_url(u.trim().to_string(), out);
            }
            return;
        }
        if let Some(p) = self.pending.as_mut() {
            if continuation(trimmed) && p.len() + trimmed.len() <= MAX_URL {
                p.push_str(trimmed);
                return;
            }
            self.commit(out);
        }
        if let Some((u, to_end)) = find_url(trimmed) {
            if to_end {
                if safe_url(&u) && auth_like(&u) {
                    self.pending = Some(u);
                }
            } else {
                self.offer(u, out);
            }
        }
        if !self.asked && asks_code(trimmed) {
            self.asked = true;
            out.push(Out::AsksCode);
        } else if self.asked && rejects(trimmed) {
            // The code was refused: the next prompt is a new ask.
            self.asked = false;
        }
        if !trimmed.is_empty() {
            self.lines.push(trimmed.to_string());
            if self.lines.len() > 40 {
                self.lines.remove(0);
            }
        }
    }

    fn offer(&mut self, u: String, out: &mut Vec<Out>) {
        if safe_url(&u) && auth_like(&u) {
            self.set_url(u, out);
        }
    }

    fn commit(&mut self, out: &mut Vec<Out>) {
        if let Some(u) = self.pending.take() {
            self.offer(u, out);
        }
    }

    /// A link found: the first one wins, unless a later one is the same link more complete (a redraw
    /// that had cut it short before).
    fn set_url(&mut self, u: String, out: &mut Vec<Out>) {
        let better = match &self.url {
            None => true,
            Some(old) => u.len() > old.len() && u.starts_with(old.as_str()),
        };
        if better {
            self.url = Some(u.clone());
            out.push(Out::Url(u));
        }
    }

    /// The newest line worth showing when the command fails: has words, is not a link or a prompt,
    /// redacted and cut short.
    pub fn last_line(&self) -> Option<String> {
        self.lines
            .iter()
            .rev()
            .filter(|l| l.chars().filter(|c| c.is_alphabetic()).count() >= 3)
            .find(|l| !l.contains("https://") && !l.starts_with(MARK) && !asks_code(l))
            .map(|l| {
                let r = redact(l);
                if r.chars().count() > MAX_LINE {
                    format!("{}…", r.chars().take(MAX_LINE).collect::<String>())
                } else {
                    r
                }
            })
    }
}

// ---------- redaction ----------

const SECRET_PREFIXES: [&str; 9] = ["sk-", "sk_", "eyJ", "ghp_", "gho_", "github_pat_", "xox", "AKIA", "rk_"];
const SECRET_KEYS: [&str; 9] = ["token", "secret", "password", "passwd", "apikey", "api_key", "api-key", "code", "key"];

/// Whether one word looks like a credential: a known key prefix, or a long run of key characters
/// that mixes letters and digits (an API key, an OAuth code, a JWT).
fn secret_word(w: &str) -> bool {
    let w = w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && !"-_".contains(c));
    if w.is_empty() {
        return false;
    }
    let keyish = w.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~+/=#".contains(c));
    if !keyish {
        return false;
    }
    if SECRET_PREFIXES.iter().any(|p| w.starts_with(p)) && w.len() >= 12 {
        return true;
    }
    w.len() >= 24 && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic())
}

/// Removes anything that looks like a secret from a line of CLI output: credential-like words, the
/// value after a secret-named key (`token=…`, `api_key: …`, `Bearer …`), and the query of any link.
pub fn redact(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut hide_next = false;
    for word in line.split(' ') {
        if hide_next && !word.is_empty() {
            hide_next = false;
            out.push("[redacted]".into());
            continue;
        }
        let lower = word.to_ascii_lowercase();
        if lower == "bearer" || SECRET_KEYS.iter().any(|k| lower.trim_end_matches(':') == *k && lower.ends_with(':')) {
            hide_next = true;
            out.push(word.to_string());
            continue;
        }
        if let Some(i) = word.find("://") {
            // A link keeps where it goes, not what it carries.
            let cut = word[i..].find(['?', '#']).map(|q| i + q);
            out.push(match cut {
                Some(q) => format!("{}?[redacted]", &word[..q]),
                None => word.to_string(),
            });
            continue;
        }
        if let Some((k, v)) = word.split_once(['=', ':']) {
            let kl = k.to_ascii_lowercase();
            let kl = kl.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
            if !v.is_empty() && SECRET_KEYS.iter().any(|s| kl.ends_with(s)) {
                let sep = &word[k.len()..k.len() + 1];
                out.push(format!("{k}{sep}[redacted]"));
                continue;
            }
        }
        if secret_word(word) {
            out.push("[redacted]".into());
        } else {
            out.push(word.to_string());
        }
    }
    out.join(" ")
}

// ---------- the sheet's state ----------

/// What the login process reports to the sheet.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Url(String),
    AsksCode,
    /// The command ended: exit 0 or not, and its last meaningful line (redacted).
    Exited { ok: bool, last: Option<String> },
    /// It could not be started (the CLI missing, no pseudo-terminal).
    NoStart,
}

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    Ok,
    Failed(Option<String>),
    NoStart,
}

/// What the sheet does on an event.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    None,
    /// The first link: open it in the browser.
    Open(String),
    /// The code field appeared: give it the keyboard.
    FocusCode,
    /// Signed in: re-read the accounts and close the sheet.
    SignedIn,
}

/// The step a sheet shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// Started, no link yet.
    Starting,
    /// Waiting on the browser (and maybe a pasted code).
    Browser,
    /// A code was sent; waiting for the command's answer.
    Checking,
    Done,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flow {
    pub url: Option<String>,
    /// The command asked for a code: the code field shows.
    pub code: bool,
    /// A code was sent and not answered yet.
    pub sent: bool,
    /// The command asked again after a code was sent (it was not accepted).
    pub retry: bool,
    pub end: Option<End>,
}

impl Flow {
    pub fn apply(&mut self, ev: Ev) -> Effect {
        if self.end.is_some() {
            return Effect::None;
        }
        match ev {
            Ev::Url(u) => {
                let first = self.url.is_none();
                self.url = Some(u.clone());
                if first {
                    Effect::Open(u)
                } else {
                    Effect::None
                }
            }
            Ev::AsksCode => {
                let first = !self.code;
                if self.sent {
                    self.sent = false;
                    self.retry = true;
                }
                self.code = true;
                if first || self.retry {
                    Effect::FocusCode
                } else {
                    Effect::None
                }
            }
            Ev::Exited { ok: true, .. } => {
                self.end = Some(End::Ok);
                Effect::SignedIn
            }
            Ev::Exited { ok: false, last } => {
                self.end = Some(End::Failed(last));
                Effect::None
            }
            Ev::NoStart => {
                self.end = Some(End::NoStart);
                Effect::None
            }
        }
    }

    pub fn code_sent(&mut self) {
        if self.code && self.end.is_none() {
            self.sent = true;
            self.retry = false;
        }
    }

    pub fn stage(&self) -> Stage {
        match &self.end {
            Some(End::Ok) => Stage::Done,
            Some(_) => Stage::Failed,
            None if self.sent => Stage::Checking,
            None if self.url.is_some() || self.code => Stage::Browser,
            None => Stage::Starting,
        }
    }
}

// ---------- the login process ----------

/// A pseudo-terminal: (master, slave), the master sized wide so links are not wrapped.
fn open_pty() -> std::io::Result<(File, File)> {
    // SAFETY: plain libc calls on a descriptor we own; the name buffer is sized and NUL-terminated by ptsname_r.
    unsafe {
        let m = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if m < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let master = File::from_raw_fd(m);
        if libc::grantpt(m) != 0 || libc::unlockpt(m) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut name = [0 as libc::c_char; 128];
        if libc::ptsname_r(m, name.as_mut_ptr(), name.len()) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let ws = libc::winsize { ws_row: ROWS, ws_col: COLS, ws_xpixel: 0, ws_ypixel: 0 };
        libc::ioctl(m, libc::TIOCSWINSZ, &ws);
        let s = libc::open(name.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if s < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok((master, File::from_raw_fd(s)))
    }
}

/// A running login command. Dropping it ends the command (and anything it started) if still running.
pub struct Login {
    pid: i32,
    writer: Mutex<File>,
    done: Arc<AtomicBool>,
}

impl Login {
    /// Starts `h`'s login command on a pseudo-terminal; its findings and its end arrive on `tx`.
    /// Touches the file system (PATH lookup): call it off the UI thread.
    pub fn start(h: Harness, tx: async_channel::Sender<Ev>) -> std::io::Result<Login> {
        let bin = crate::worker::which(crate::actions::program(h)).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "program not found"))?;
        log::info!("[sign in] {} started", h.slug());
        Self::spawn(crate::actions::login_argv(h, bin.to_string_lossy().into_owned()), tx)
    }

    /// Runs `argv` on a pseudo-terminal with this app as its BROWSER.
    fn spawn(argv: Vec<String>, tx: async_channel::Sender<Ev>) -> std::io::Result<Login> {
        let shim = std::env::current_exe()?;
        let (master, slave) = open_pty()?;
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .current_dir(home())
            .env("BROWSER", &shim)
            .env(SHIM_ENV, "1")
            .env("TERM", "xterm-256color")
            .env("NO_COLOR", "1")
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        // SAFETY: only async-signal-safe calls between fork and exec: a new session whose controlling
        // terminal is the pseudo-terminal on stdin.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        // The slave ends are the child's now; ours close with the Command.
        drop(cmd);
        let pid = child.id() as i32;
        let done = Arc::new(AtomicBool::new(false));
        let writer = Mutex::new(master.try_clone()?);
        let flag = done.clone();
        std::thread::Builder::new().name("signin".into()).spawn(move || {
            let mut master = master;
            let mut p = Parser::default();
            let mut buf = [0u8; 4096];
            let send = |o: Vec<Out>| {
                for o in o {
                    let _ = tx.send_blocking(match o {
                        Out::Url(u) => Ev::Url(u),
                        Out::AsksCode => Ev::AsksCode,
                    });
                }
            };
            let mut exited = None;
            loop {
                let mut pfd = libc::pollfd { fd: master.as_raw_fd(), events: libc::POLLIN, revents: 0 };
                // SAFETY: one pollfd on a descriptor this thread owns.
                let n = unsafe { libc::poll(&mut pfd, 1, QUIET.as_millis() as i32) };
                if n == 0 {
                    send(p.flush());
                    // The command ended but something it started still holds the terminal open.
                    if let Ok(Some(st)) = child.try_wait() {
                        exited = Some(st);
                        break;
                    }
                    if tx.is_closed() {
                        break;
                    }
                    continue;
                }
                if n < 0 {
                    if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
                match master.read(&mut buf) {
                    Ok(0) => break,
                    Ok(k) => send(p.feed(&buf[..k])),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    // EIO: every slave end closed (the command exited).
                    Err(_) => break,
                }
            }
            send(p.flush());
            let status = match exited {
                Some(s) => Some(s),
                None => child.wait().ok(),
            };
            flag.store(true, Ordering::SeqCst);
            let ok = status.map_or(false, |s| s.success());
            log::info!("[sign in] ended, {}", if ok { "signed in" } else { "not signed in" });
            let _ = tx.send_blocking(Ev::Exited { ok, last: p.last_line() });
        })?;
        Ok(Login { pid, writer, done })
    }

    /// Writes a pasted code (and Enter) to the command. The code is never logged.
    pub fn send_code(&self, code: &str) -> std::io::Result<()> {
        if !safe_code(code) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad code"));
        }
        let mut w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        w.write_all(code.as_bytes())?;
        w.write_all(b"\r")?;
        w.flush()
    }

    /// Ends the command and everything in its session (it is a session leader).
    pub fn cancel(&self) {
        if self.pid > 1 && !self.done.swap(true, Ordering::SeqCst) {
            log::info!("[sign in] cancelled");
            // SAFETY: kill only sends a signal, to the process group the login command leads.
            unsafe {
                libc::kill(-self.pid, libc::SIGTERM);
            }
        }
    }
}

impl Drop for Login {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE_URL: &str = "https://claude.ai/oauth/authorize?code=true&client_id=9d1c250a-e61b-44d9-88ed-5944d1962f5e&response_type=code&redirect_uri=https%3A%2F%2Fconsole.anthropic.com%2Foauth%2Fcode%2Fcallback&scope=org%3Acreate_api_key+user%3Aprofile+user%3Ainference&code_challenge=Xh3k9QpL2mN8vB4cR7tY1wZ6sD0fG5jH8kL3nM2pQ9r&code_challenge_method=S256&state=aB3dE5fG7hJ9kL1mN3pQ5rS7tU9vW1xY3zA5bC7dE9f";
    const CODEX_URL: &str = "https://auth.openai.com/oauth/authorize?response_type=code&client_id=app_EMoamEEZ73f0CkXaXp7hrann&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback&scope=openid%20profile%20email%20offline_access&code_challenge=Q2xHb3dfT2RlX0NoYWxsZW5nZV9TYW1wbGVfVmFsdWU&code_challenge_method=S256&id_token_add_organizations=true&codex_cli_simplified_flow=true&state=c3RhdGVfc2FtcGxlX3ZhbHVlX2Zvcl90ZXN0cw";

    fn run(chunks: &[&[u8]]) -> (Parser, Vec<Out>) {
        let mut p = Parser::default();
        let mut out = Vec::new();
        for c in chunks {
            out.extend(p.feed(c));
        }
        out.extend(p.flush());
        (p, out)
    }

    #[test]
    fn claude_output_with_escapes_and_a_code_prompt() {
        let text = format!(
            "\x1b[?25l\x1b[2K\x1b[1G\x1b[38;5;174m✻\x1b[39m Opening browser to sign in…\r\n\r\n\x1b[2mBrowser didn't open? Use the url below to sign in:\x1b[22m\r\n\r\n\x1b[36m{CLAUDE_URL}\x1b[39m\r\n\r\n\x1b[1mPaste code here if prompted >\x1b[22m "
        );
        let (_, out) = run(&[text.as_bytes()]);
        assert_eq!(out, vec![Out::Url(CLAUDE_URL.into()), Out::AsksCode]);
    }

    #[test]
    fn codex_output_split_across_reads() {
        let text = format!("Starting local login server on http://localhost:1455.\nIf your browser did not open, navigate to this URL to authenticate:\n\n{CODEX_URL}\n\n");
        let b = text.as_bytes();
        let (_, out) = run(&[&b[..40], &b[40..150], &b[150..]]);
        assert_eq!(out, vec![Out::Url(CODEX_URL.into())]);
    }

    #[test]
    fn a_link_wrapped_over_lines_is_joined() {
        let (a, rest) = CLAUDE_URL.split_at(80);
        let (b, c) = rest.split_at(120);
        let text = format!("Use the url below to sign in:\r\n  {a}\r\n  {b}\r\n  {c}\r\n\r\nWaiting...\r\n");
        let (_, out) = run(&[text.as_bytes()]);
        assert_eq!(out, vec![Out::Url(CLAUDE_URL.into())]);
        // A word after the link is not part of it.
        let (_, out) = run(&[format!("{CODEX_URL}\nWaiting...\n").as_bytes()]);
        assert_eq!(out, vec![Out::Url(CODEX_URL.into())]);
    }

    #[test]
    fn a_link_at_the_end_without_newline_commits_when_quiet() {
        let mut p = Parser::default();
        assert!(p.feed(format!("visit:\r\n{CLAUDE_URL}\r\n").as_bytes()).is_empty());
        assert_eq!(p.flush(), vec![Out::Url(CLAUDE_URL.into())]);
        let mut p = Parser::default();
        assert!(p.feed(format!("visit: {CODEX_URL}").as_bytes()).is_empty());
        assert_eq!(p.flush(), vec![Out::Url(CODEX_URL.into())]);
    }

    #[test]
    fn osc8_and_the_browser_shim_give_the_link() {
        let text = format!("\x1b]8;;{CLAUDE_URL}\x1b\\Sign in\x1b]8;;\x1b\\\r\n");
        assert_eq!(run(&[text.as_bytes()]).1, vec![Out::Url(CLAUDE_URL.into())]);
        let text = format!("\x1b]8;;{CODEX_URL}\x07here\x1b]8;;\x07\n");
        assert_eq!(run(&[text.as_bytes()]).1, vec![Out::Url(CODEX_URL.into())]);
        let text = format!("Opening browser…\r\n\r\n{MARK}{CLAUDE_URL}\r\n");
        assert_eq!(run(&[text.as_bytes()]).1, vec![Out::Url(CLAUDE_URL.into())]);
    }

    #[test]
    fn unrelated_links_are_ignored_and_the_first_link_wins() {
        let (_, out) = run(&[&b"See https://docs.anthropic.com/en/docs/claude-code for help.\nStatus: https://status.anthropic.com\n"[..]]);
        assert!(out.is_empty());
        let text = format!("{CLAUDE_URL}\n\x1b[1A\x1b[2K{CLAUDE_URL}\n{CODEX_URL}\n");
        assert_eq!(run(&[text.as_bytes()]).1, vec![Out::Url(CLAUDE_URL.into())]);
        // A redraw that first cut the link short, then printed it whole, gives the whole link.
        let text = format!("{} more\r\n{CLAUDE_URL}\r\n", &CLAUDE_URL[..100]);
        assert_eq!(run(&[text.as_bytes()]).1, vec![Out::Url(CLAUDE_URL[..100].into()), Out::Url(CLAUDE_URL.into())]);
        // http links (the local callback server) are never the sign-in page.
        assert!(run(&[&b"http://localhost:1455/auth/callback\n"[..]]).1.is_empty());
    }

    #[test]
    fn utf8_split_between_reads_survives() {
        let text = "Opening browser to sign in… ✻ done\n".as_bytes();
        let cut = text.iter().position(|&b| b == 0xe2).unwrap() + 1;
        let (p, _) = run(&[&text[..cut], &text[cut..]]);
        assert_eq!(p.last_line().as_deref(), Some("Opening browser to sign in… ✻ done"));
    }

    #[test]
    fn code_prompt_detection() {
        assert!(asks_code("Paste code here if prompted >"));
        assert!(asks_code("Enter the authorization code"));
        assert!(asks_code("Enter code:"));
        assert!(!asks_code("Enter this one-time code in your browser: ABCD-1234"));
        assert!(!asks_code("Use device code flow"));
        assert!(!asks_code("Opening browser to sign in…"));
        assert!(!asks_code(CLAUDE_URL));
        // A prompt without a newline is seen as soon as it arrives; it is reported once.
        let mut p = Parser::default();
        assert_eq!(p.feed(b"Paste code here if prompted > "), vec![Out::AsksCode]);
        assert!(p.feed(b"\r\nPaste code here if prompted > ").is_empty());
        // After a refusal the prompt asks again.
        assert_eq!(p.feed(b"\r\nOAuth error: Invalid code\r\nPaste code here if prompted > "), vec![Out::AsksCode]);
    }

    #[test]
    fn redaction() {
        assert_eq!(redact("Error: invalid token sk-ant-oat01-AbCdEf123456GhIjKl"), "Error: invalid token [redacted]");
        assert_eq!(redact("got access_token=abc123 back"), "got access_token=[redacted] back");
        assert_eq!(redact("Authorization: Bearer abcdef"), "Authorization: Bearer [redacted]");
        assert_eq!(redact("api_key: hunter2"), "api_key: [redacted]");
        assert_eq!(redact("code=XyZ"), "code=[redacted]");
        assert_eq!(redact("JWT eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig"), "JWT [redacted]");
        assert_eq!(redact("echoed 4f9Kx2LmQ8rT7vB3nW5yZ1aC6dE0gH#Ab12Cd34Ef56Gh78"), "echoed [redacted]");
        assert_eq!(redact(&format!("open {CLAUDE_URL} now")), "open https://claude.ai/oauth/authorize?[redacted] now");
        // Ordinary words, short ids and paths stay.
        assert_eq!(redact("OAuth error: Request failed with status code 400"), "OAuth error: Request failed with status code 400");
        assert_eq!(redact("Login cancelled by user (exit 1) at /home/u/.claude"), "Login cancelled by user (exit 1) at /home/u/.claude");
        assert_eq!(redact("a key: value pair"), "a key: [redacted] pair");
    }

    #[test]
    fn the_failure_line_is_meaningful_and_redacted() {
        let text = "Opening browser to sign in…\r\nPaste code here if prompted > 4f9Kx2LmQ8rT7vB3nW5yZ1aC6dE0gH#Ab12Cd34\r\nOAuth error: invalid code 4f9Kx2LmQ8rT7vB3nW5yZ1aC6dE0gH#Ab12Cd34\r\n────────\r\n\r\n";
        let (p, _) = run(&[text.as_bytes()]);
        assert_eq!(p.last_line().as_deref(), Some("OAuth error: invalid code [redacted]"));
        assert_eq!(run(&[&b"\n\n"[..]]).0.last_line(), None);
        let long = format!("Error {}\n", "word ".repeat(80));
        assert!(run(&[long.as_bytes()]).0.last_line().unwrap().ends_with('…'));
    }

    #[test]
    fn urls_and_codes_are_checked() {
        assert!(safe_url(CLAUDE_URL));
        assert!(!safe_url("http://x"));
        assert!(!safe_url("https://a b"));
        assert!(!safe_url("https://a\n-rf"));
        assert!(!safe_url("https://"));
        assert!(safe_code("abc#def"));
        assert!(!safe_code(""));
        assert!(!safe_code("abc\ndef"));
        assert!(!safe_code("abc\u{3}"));
    }

    #[test]
    fn sheet_states() {
        let mut f = Flow::default();
        assert_eq!(f.stage(), Stage::Starting);
        assert_eq!(f.apply(Ev::Url("https://x/auth".into())), Effect::Open("https://x/auth".into()));
        assert_eq!(f.stage(), Stage::Browser);
        assert!(!f.code);
        // A second link (a redraw) does not open the browser again.
        assert_eq!(f.apply(Ev::Url("https://x/auth2".into())), Effect::None);
        assert_eq!(f.apply(Ev::AsksCode), Effect::FocusCode);
        assert!(f.code);
        f.code_sent();
        assert_eq!(f.stage(), Stage::Checking);
        // Asked again after a code: it was not accepted.
        assert_eq!(f.apply(Ev::AsksCode), Effect::FocusCode);
        assert!(f.retry && !f.sent);
        assert_eq!(f.stage(), Stage::Browser);
        assert_eq!(f.apply(Ev::Exited { ok: true, last: None }), Effect::SignedIn);
        assert_eq!(f.stage(), Stage::Done);
        // Nothing moves a finished sheet.
        assert_eq!(f.apply(Ev::Url("https://y/auth".into())), Effect::None);

        let mut f = Flow::default();
        f.code_sent();
        assert_eq!(f.stage(), Stage::Starting, "no code field, nothing to send");
        assert_eq!(f.apply(Ev::Exited { ok: false, last: Some("OAuth error".into()) }), Effect::None);
        assert_eq!(f.stage(), Stage::Failed);
        assert_eq!(f.end, Some(End::Failed(Some("OAuth error".into()))));

        let mut f = Flow::default();
        f.apply(Ev::NoStart);
        assert_eq!((f.stage(), f.end.clone()), (Stage::Failed, Some(End::NoStart)));
    }

    /// A stand-in login command on a real pseudo-terminal: it needs a terminal, prints a link, asks for
    /// a code, and exits 0 only when the code arrives on its stdin.
    fn fake_login(code_ok: bool) -> Vec<Ev> {
        let script = format!(
            "[ -t 0 ] && [ -t 1 ] || exit 7; printf 'Opening browser to sign in\\r\\n\\r\\n%s\\r\\n\\r\\nPaste code here if prompted > ' '{CLAUDE_URL}'; read -r c; [ \"$c\" = secret-code-1234567890abcdefXYZ ] || {{ echo 'OAuth error: invalid code'; exit 1; }}; echo 'Login successful.'"
        );
        let (tx, rx) = async_channel::unbounded();
        let login = Login::spawn(vec!["/bin/sh".into(), "-c".into(), script], tx).expect("spawn");
        let mut evs = Vec::new();
        while let Ok(ev) = rx.recv_blocking() {
            if ev == Ev::AsksCode {
                login.send_code(if code_ok { "secret-code-1234567890abcdefXYZ" } else { "wrong" }).unwrap();
            }
            let end = matches!(ev, Ev::Exited { .. });
            evs.push(ev);
            if end {
                break;
            }
        }
        evs
    }

    #[test]
    fn a_login_command_on_a_pseudo_terminal() {
        let evs = fake_login(true);
        assert_eq!(evs[0], Ev::Url(CLAUDE_URL.into()));
        assert_eq!(evs[1], Ev::AsksCode);
        // The echoed code never shows in the failure line (here: success, the last line is the CLI's).
        assert_eq!(evs.last(), Some(&Ev::Exited { ok: true, last: Some("Login successful.".into()) }));
        let evs = fake_login(false);
        assert_eq!(evs.last(), Some(&Ev::Exited { ok: false, last: Some("OAuth error: invalid code".into()) }));
    }

    #[test]
    fn cancel_ends_the_login_command() {
        let (tx, rx) = async_channel::unbounded();
        let login = Login::spawn(vec!["/bin/sh".into(), "-c".into(), "sleep 30".into()], tx).expect("spawn");
        let t0 = std::time::Instant::now();
        drop(login);
        let ev = rx.recv_blocking().unwrap();
        assert!(matches!(ev, Ev::Exited { ok: false, .. }));
        assert!(t0.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn harnesses_sign_in_where_their_cli_allows() {
        assert!(in_app(Harness::Claude));
        assert!(in_app(Harness::Codex));
        assert!(!in_app(Harness::OpenCode));
        assert!(!in_app(Harness::Os));
    }
}
