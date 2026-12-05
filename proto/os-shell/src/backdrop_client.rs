//! Client of the os-backdrop light field (design §3.7): NDJSON messages over
//! `$XDG_RUNTIME_DIR/os/backdrop.sock`. A writer thread owns the socket, so the UI thread never
//! blocks on it: it connects lazily, reconnects with a backoff from 250 ms to 5 s, and drops
//! messages while the backdrop is absent. The latest state, grid and focus are replayed on every
//! connect, so a restarted backdrop picks up where the old one was.
//!
//! The backdrop also draws the desktop's `+` crop marks (lit by the field, brightest around the
//! tile the agent works on), so the shell sends it the tile grid's geometry and the focus: the tile
//! or window the agent's running tool call works on (presence.rs), which the field leans toward.
//!
//! The field's edge light takes its tone from the state and flashes for a reply or an error (fx.rs);
//! its parallax follows the pointer over the desktop (`Backdrop::pointer`).
use crate::presence::Target;
use crate::{AgentState, Shell};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::Instant;

/// Field state, derived from the agent.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Idle,
    Thinking,
    Tool,
    Alert,
    Offline,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Idle => "idle",
            Mode::Thinking => "thinking",
            Mode::Tool => "tool",
            Mode::Alert => "alert",
            Mode::Offline => "offline",
        }
    }
}

/// The desktop's tile grid in surface px: the crop mark of column `c`, row `r` sits at
/// `(x + c·dx, y + r·dy)` (rounded) for `c` in `0..=cols`, `r ≥ 0`, where that y is at least `top`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Grid {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub cols: u32,
    pub top: f32,
    pub edit: bool,
}

/// What the agent works on (a tile or a window): centre and size as fractions of the screen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Focus {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub enum Msg {
    State(Mode),
    /// Reply ring origin, in 0..1 screen coordinates.
    Ring { x: f32, y: f32 },
    /// `{preset, intensity, ttl_s}` as given by the agent's set_light.
    Light(Value),
    Grid(Grid),
    Focus(Option<Focus>),
    /// A moment on the edge light: `done` or `error`.
    Edge(&'static str),
    /// The pointer over the desktop, in 0..1 screen coordinates.
    Pointer { x: f32, y: f32 },
    /// Nobody sees the field (the screen is locked, or the ambient face covers it): no frames.
    Lock(bool),
}

impl Msg {
    /// The NDJSON line for this message.
    pub fn to_line(&self) -> String {
        let v = match self {
            Msg::State(mode) => json!({ "t": "state", "mode": mode.as_str() }),
            Msg::Ring { x, y } => json!({ "t": "ring", "x": x, "y": y }),
            Msg::Light(args) => {
                let mut v = json!({ "t": "light" });
                if let (Some(obj), Some(args)) = (v.as_object_mut(), args.as_object()) {
                    obj.extend(args.clone());
                }
                v
            }
            Msg::Grid(g) => json!({
                "t": "grid", "x": g.x, "y": g.y, "dx": g.dx, "dy": g.dy, "cols": g.cols, "top": g.top, "edit": g.edit,
            }),
            Msg::Focus(Some(f)) => json!({ "t": "focus", "x": f.x, "y": f.y, "w": f.w, "h": f.h }),
            Msg::Focus(None) => json!({ "t": "focus", "x": null, "y": null }),
            Msg::Edge(flash) => json!({ "t": "edge", "flash": flash }),
            Msg::Pointer { x, y } => json!({ "t": "pointer", "x": x, "y": y }),
            Msg::Lock(locked) => json!({ "t": "lock", "locked": locked }),
        };
        v.to_string()
    }

    /// Messages whose latest value is replayed on connect (rings and lights are moments, not state).
    fn sticky_slot(&self) -> Option<usize> {
        match self {
            Msg::State(_) => Some(0),
            Msg::Grid(_) => Some(1),
            Msg::Focus(_) => Some(2),
            Msg::Lock(_) => Some(3),
            Msg::Ring { .. } | Msg::Light(_) | Msg::Edge(_) | Msg::Pointer { .. } => None,
        }
    }
}

/// What the writer thread receives.
enum Out {
    Line { line: String, sticky: Option<usize> },
    /// The connection with this generation hit end of file.
    Lost(u64),
}

/// The UI side: dedups what it sends and hands lines to the writer thread.
pub struct Backdrop {
    tx: Sender<Out>,
    connected: Arc<AtomicBool>,
    /// `connected` as the UI last acted on it (the desktop is see-through only over the field).
    seen_connected: bool,
    last: Option<Mode>,
    grid: Option<Grid>,
    focus: Option<Focus>,
    /// The shell's `tool_until` when the last tool state was sent: a new value is a new tool call.
    tool_call: Option<Instant>,
    /// The last pointer position sent (surface px) and when.
    pointer: Option<(f32, f32, Instant)>,
}

/// Pointer moves reach the backdrop at most this often, and only past `POINTER_STEP` px.
const POINTER_GAP: std::time::Duration = std::time::Duration::from_millis(50);
const POINTER_STEP: f32 = 4.0;

impl Backdrop {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let connected = Arc::new(AtomicBool::new(false));
        // Without unix sockets (the Windows dev build) there is no backdrop: every send is dropped.
        #[cfg(unix)]
        transport::spawn(rx, tx.clone(), connected.clone());
        #[cfg(not(unix))]
        drop(rx);
        Self { tx, connected, seen_connected: false, last: None, grid: None, focus: None, tool_call: None, pointer: None }
    }

    pub fn send(&mut self, msg: Msg) {
        let sticky = msg.sticky_slot();
        let line = msg.to_line();
        match msg {
            Msg::Grid(_) | Msg::Pointer { .. } => log::debug!("backdrop: {line}"),
            _ => log::info!("backdrop: {line}"),
        }
        let _ = self.tx.send(Out::Line { line, sticky });
    }

    /// The light field is drawing under the desktop.
    pub fn connected(&self) -> bool {
        self.seen_connected
    }

    /// Sends a state change; `again` repeats an unchanged one (every tool call sends `tool`, and the
    /// backdrop answers each with one ring, at most one per second).
    fn state(&mut self, mode: Mode, again: bool) {
        if self.last != Some(mode) || again {
            self.last = Some(mode);
            self.send(Msg::State(mode));
            if !matches!(mode, Mode::Thinking | Mode::Tool) {
                self.focus(None);
            }
        }
    }

    /// The pointer moved over the desktop (`screen`: the surface size): the field's parallax follows,
    /// at most every `POINTER_GAP` and `POINTER_STEP` px, never with reduce motion. The backdrop
    /// settles back to the centre by itself once the pointer rests.
    pub fn pointer(&mut self, x: f32, y: f32, screen: (f32, f32)) {
        if !self.seen_connected || os_ui::look::look().reduce_motion {
            return;
        }
        let due = self.pointer.is_none_or(|(px, py, at)| at.elapsed() >= POINTER_GAP && (x - px).hypot(y - py) >= POINTER_STEP);
        if due {
            self.pointer = Some((x, y, Instant::now()));
            let frac = |v: f32, of: f32| ((v / of.max(1.0)).clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
            self.send(Msg::Pointer { x: frac(x, screen.0), y: frac(y, screen.1) });
        }
    }

    pub fn grid(&mut self, grid: Grid) {
        if self.grid != Some(grid) {
            self.grid = Some(grid);
            self.send(Msg::Grid(grid));
        }
    }

    fn focus(&mut self, focus: Option<Focus>) {
        if self.focus != focus {
            self.focus = focus;
            self.send(Msg::Focus(focus));
        }
    }
}

/// The writer thread and the socket (unix only).
#[cfg(unix)]
mod transport {
    use super::Out;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const BACKOFF_MIN: Duration = Duration::from_millis(250);
    const BACKOFF_MAX: Duration = Duration::from_secs(5);
    /// A backdrop that stops reading for this long is treated as gone.
    const WRITE_TIMEOUT: Duration = Duration::from_secs(1);

    pub(super) fn spawn(rx: Receiver<Out>, tx: Sender<Out>, connected: Arc<AtomicBool>) {
        let writer = Writer { rx, tx, connected, generation: Arc::new(AtomicU64::new(0)) };
        if let Err(e) = std::thread::Builder::new().name("backdrop".into()).spawn(move || writer.run()) {
            log::warn!("backdrop: writer thread: {e}");
        }
    }

    fn socket_path() -> PathBuf {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        runtime.join("os").join("backdrop.sock")
    }

    struct Writer {
        rx: Receiver<Out>,
        tx: Sender<Out>,
        connected: Arc<AtomicBool>,
        generation: Arc<AtomicU64>,
    }

    impl Writer {
        fn run(self) {
            let path = socket_path();
            let mut sticky: [Option<String>; 4] = Default::default();
            let mut stream: Option<UnixStream> = None;
            let mut backoff = BACKOFF_MIN;
            let mut retry_at = Instant::now();
            loop {
                if stream.is_none() && Instant::now() >= retry_at {
                    match self.connect(&path, &sticky) {
                        Some(s) => {
                            log::info!("backdrop: connected");
                            stream = Some(s);
                            backoff = BACKOFF_MIN;
                            self.connected.store(true, Ordering::Relaxed);
                            crate::wake::poke();
                        }
                        None => {
                            retry_at = Instant::now() + backoff;
                            backoff = (backoff * 2).min(BACKOFF_MAX);
                        }
                    }
                }
                let next = if stream.is_some() {
                    self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    self.rx.recv_timeout(retry_at.saturating_duration_since(Instant::now()))
                };
                let lost = match next {
                    Ok(Out::Line { line, sticky: slot }) => {
                        let failed = stream.as_mut().is_some_and(|s| write_line(s, &line).is_err());
                        if let Some(i) = slot {
                            sticky[i] = Some(line);
                        }
                        failed
                    }
                    Ok(Out::Lost(generation)) => stream.is_some() && generation == self.generation.load(Ordering::Relaxed),
                    Err(RecvTimeoutError::Timeout) => false,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                if lost {
                    log::info!("backdrop: disconnected");
                    stream = None;
                    self.connected.store(false, Ordering::Relaxed);
                    crate::wake::poke();
                    retry_at = Instant::now() + BACKOFF_MIN;
                }
            }
        }

        /// Connects, starts the reader that notices the backdrop going away, and replays the sticky
        /// lines. None when the backdrop is absent.
        fn connect(&self, path: &Path, sticky: &[Option<String>]) -> Option<UnixStream> {
            let mut stream = UnixStream::connect(path).ok()?;
            stream.set_write_timeout(Some(WRITE_TIMEOUT)).ok()?;
            let reader = stream.try_clone().ok()?;
            let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
            let tx = self.tx.clone();
            std::thread::Builder::new()
                .name("backdrop-read".into())
                .spawn(move || {
                    // `hello` (and `pong`) arrive here; end of file means the backdrop is gone.
                    for line in BufReader::new(reader).lines() {
                        let Ok(line) = line else { break };
                        log::debug!("backdrop: < {line}");
                    }
                    let _ = tx.send(Out::Lost(generation));
                })
                .ok()?;
            for line in sticky.iter().flatten() {
                write_line(&mut stream, line).ok()?;
            }
            Some(stream)
        }
    }

    fn write_line(stream: &mut UnixStream, line: &str) -> std::io::Result<()> {
        stream.write_all(line.as_bytes())?;
        stream.write_all(b"\n")
    }
}

impl Shell {
    /// Keeps the field's state in step with the agent. Called by the shared ticker; returns true
    /// when the backdrop came or went (the desktop then redraws, see-through or opaque).
    pub(crate) fn sync_backdrop(&mut self) -> bool {
        let tool = self.tool_until.map_or(false, |u| Instant::now() < u);
        let mode = match self.shown_state() {
            AgentState::Idle => Mode::Idle,
            AgentState::Thinking if tool => Mode::Tool,
            AgentState::Thinking | AgentState::Connecting => Mode::Thinking,
            AgentState::Permission => Mode::Alert,
            AgentState::Offline => Mode::Offline,
        };
        // The agent rests: whatever it was working on stops glowing (presence.rs).
        if matches!(mode, Mode::Idle | Mode::Offline) && self.presence_rest() {
            self.desk.busy = true;
        }
        let new_call = mode == Mode::Tool && self.backdrop.tool_call != self.tool_until;
        if mode == Mode::Tool {
            self.backdrop.tool_call = self.tool_until;
        }
        self.backdrop.state(mode, new_call);
        let connected = self.backdrop.connected.load(Ordering::Relaxed);
        let changed = connected != self.backdrop.seen_connected;
        self.backdrop.seen_connected = connected;
        changed
    }

    /// Sends the focus while the agent works: the tile it is building (the ghost, `ghost` in surface
    /// px), else what its running tool call works on, a tile or a window (presence.rs). `screen` is the
    /// surface size.
    pub(crate) fn send_focus(&mut self, ghost: Option<(f32, f32, f32, f32)>, screen: (f32, f32)) {
        let working = matches!(self.backdrop.last, Some(Mode::Thinking | Mode::Tool));
        let target = || match self.desk.agent.first()? {
            Target::Tile(id) => self.desk.rects.iter().find(|r| &r.0 == id).map(|r| (r.1, r.2, r.3, r.4)),
            Target::Window(addr) => self.running.window_rect(addr),
        };
        let rect = if working { ghost.or_else(target) } else { None };
        // Fractions to 1/1000 (1-2 px), so sub-px scroll settling never sends a new focus.
        let frac = |v: f32, of: f32| (v / of.max(1.0) * 1000.0).round() / 1000.0;
        let (sw, sh) = screen;
        let focus = rect.map(|(x, y, w, h)| Focus { x: frac(x + w / 2.0, sw), y: frac(y + h / 2.0, sh), w: frac(w, sw), h: frac(h, sh) });
        self.backdrop.focus(focus);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_match_the_backdrop_protocol() {
        let grid = Grid { x: 93.0, y: 69.0, dx: 222.5, dy: 182.0, cols: 6, top: 60.0, edit: false };
        let v: Value = serde_json::from_str(&Msg::Grid(grid).to_line()).unwrap();
        assert_eq!(v, json!({"t":"grid","x":93.0,"y":69.0,"dx":222.5,"dy":182.0,"cols":6,"top":60.0,"edit":false}));
        let v: Value = serde_json::from_str(&Msg::Focus(None).to_line()).unwrap();
        assert_eq!(v, json!({"t":"focus","x":null,"y":null}));
        let v: Value = serde_json::from_str(&Msg::State(Mode::Tool).to_line()).unwrap();
        assert_eq!(v, json!({"t":"state","mode":"tool"}));
        let v: Value = serde_json::from_str(&Msg::Edge("done").to_line()).unwrap();
        assert_eq!(v, json!({"t":"edge","flash":"done"}));
        let v: Value = serde_json::from_str(&Msg::Pointer { x: 0.25, y: 0.5 }.to_line()).unwrap();
        assert_eq!(v, json!({"t":"pointer","x":0.25,"y":0.5}));
    }
}
