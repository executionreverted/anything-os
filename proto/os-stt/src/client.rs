//! Using os-stt from another program (the shell): ask the server; when none runs, start one and ask
//! again; when that fails too, run os-stt once for this recording. `prep` adjusts each command before
//! it starts (the shell gives children its app environment).
use crate::{args, wire};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long a transcription may take (three minutes of speech with the large model on a slow CPU).
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(300);
/// How long a freshly started server gets to open its socket.
const START_WAIT: Duration = Duration::from_secs(3);

/// Sends one request and reads the reply. An Err is the transport (no server, a dropped connection);
/// the inner Result is what the server answered.
pub fn ask(sock: &Path, req: &wire::Request, timeout: Duration) -> std::io::Result<Result<String, String>> {
    let line = req.line().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "path not representable"))?;
    let mut s = UnixStream::connect(sock)?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    s.set_read_timeout(Some(timeout))?;
    s.write_all(line.as_bytes())?;
    let mut reply = String::new();
    BufReader::new(s).read_line(&mut reply)?;
    if reply.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "os-stt closed the connection"));
    }
    Ok(wire::parse_reply(&reply))
}

/// A server answers on the socket.
pub fn running(sock: &Path) -> bool {
    UnixStream::connect(sock).is_ok()
}

/// Starts `os-stt --serve` with `model` in its own process group, detached; a thread reaps it.
pub fn start_server(bin: &Path, model: &Path, prep: &dyn Fn(&mut Command)) -> std::io::Result<()> {
    let mut cmd = Command::new(bin);
    prep(&mut cmd);
    cmd.args(args::serve_args(model)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Makes sure a server runs and starts loading `model` (call it when recording starts, so the model
/// loads while the user speaks).
pub fn warm(bin: &Path, model: &Path, prep: &dyn Fn(&mut Command)) {
    if !running(&wire::socket()) {
        let _ = start_server(bin, model, prep);
    }
}

/// Transcribes `req.wav` through the server, starting it if needed, else with a one-shot run.
pub fn transcribe(bin: &Path, req: &wire::Request, prep: &dyn Fn(&mut Command)) -> Result<String, String> {
    let sock = wire::socket();
    if let Ok(r) = ask(&sock, req, REPLY_TIMEOUT) {
        return r;
    }
    if start_server(bin, &req.model, prep).is_ok() {
        let until = Instant::now() + START_WAIT;
        while Instant::now() < until {
            if running(&sock) {
                if let Ok(r) = ask(&sock, req, REPLY_TIMEOUT) {
                    return r;
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    once(bin, req, prep)
}

/// One run of `os-stt --model … --lang … <wav>`: the transcript is its stdout.
pub fn once(bin: &Path, req: &wire::Request, prep: &dyn Fn(&mut Command)) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    prep(&mut cmd);
    cmd.args(args::once_args(&req.model, &req.lang, &req.wav)).stdin(Stdio::null());
    let out = cmd.output().map_err(|e| format!("{}: {e}", bin.display()))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("os-stt exited with {}: {}", out.status, err.lines().last().unwrap_or("").trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
