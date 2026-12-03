//! The sound thread. `Sound` is the handle the shell keeps: every call is a non-blocking send to
//! a dedicated thread that owns the gate, the bank and the device, so the GPUI thread never
//! waits on audio. The stream opens on the first cue and closes after 20 s of silence.
use crate::bank::{Bank, Cue};
use crate::gate::{Context, Gate};
use crate::output::{Device, Output};
use crate::player::Voice;
use crate::settings::Settings;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// How long the first device search may take (the sound server can start after the shell).
const DEVICE_WAIT: Duration = Duration::from_secs(10);
const IDLE_CLOSE: Duration = Duration::from_secs(20);
const FALLBACK_RATE: u32 = 48_000;

enum Cmd {
    Play { cue: Cue, pan: f32, ctx: Context, at: Instant },
    Preview(Cue),
    Settings(Settings),
    WaitIdle(Sender<()>),
}

/// The handle. Dropping it ends the thread once its queue is empty.
pub struct Sound {
    tx: Sender<Cmd>,
}

impl Sound {
    /// Spawns the sound thread with these settings.
    pub fn start(settings: Settings) -> Sound {
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("os-sound".into())
            .spawn(move || Engine::start(settings).run(rx));
        if let Err(e) = spawned {
            log::warn!("sound: cannot start the sound thread: {e}");
        }
        Sound { tx }
    }

    /// Asks for `cue`; the gate decides whether it sounds. `pan` is −1 (left) .. 1 (right), for
    /// example a tile's x across the output; None is centre.
    pub fn play(&self, cue: Cue, pan: Option<f32>, ctx: Context) {
        self.send(Cmd::Play { cue, pan: pan.unwrap_or(0.0), ctx, at: Instant::now() });
    }

    /// Plays `cue` past the gate and the mode (settings PREVIEW, `os-sound play`).
    pub fn preview(&self, cue: Cue) {
        self.send(Cmd::Preview(cue));
    }

    pub fn set_settings(&self, settings: Settings) {
        self.send(Cmd::Settings(settings));
    }

    /// Blocks until everything queued so far has finished playing.
    pub fn wait_idle(&self) {
        let (tx, rx) = channel();
        self.send(Cmd::WaitIdle(tx));
        let _ = rx.recv();
    }

    fn send(&self, cmd: Cmd) {
        // A dead thread has already logged why; sounds are never worth a panic.
        let _ = self.tx.send(cmd);
    }
}

/// How late a cue may still sound. Cues queued while the device was coming up go stale, except
/// the boot sound, which is expected to wait for the device.
fn max_delay(cue: Cue) -> Duration {
    match cue {
        Cue::Birth => DEVICE_WAIT + Duration::from_secs(1),
        _ => Duration::from_millis(300),
    }
}

struct Engine {
    gate: Gate,
    level: f32,
    device: Option<Device>,
    bank: Bank,
    output: Option<Output>,
    /// When the last started voice ends (device latency not included).
    busy_until: Instant,
}

impl Engine {
    fn start(settings: Settings) -> Engine {
        let device = Device::find_within(DEVICE_WAIT);
        match &device {
            Some(d) => log::info!("sound: output {}", d.describe()),
            None => log::info!("sound: no output device; using the null sink"),
        }
        let bank = render_bank(device.as_ref().map_or(FALLBACK_RATE, Device::sample_rate));
        Engine {
            gate: Gate::new(settings, Gate::runtime_birth_marker()),
            level: settings.level,
            device,
            bank,
            output: None,
            busy_until: Instant::now(),
        }
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        loop {
            let cmd = match &self.output {
                Some(_) => {
                    let close_at = self.busy_until + IDLE_CLOSE;
                    match rx.recv_timeout(close_at.saturating_duration_since(Instant::now())) {
                        Ok(cmd) => cmd,
                        Err(RecvTimeoutError::Timeout) => {
                            log::debug!("sound: idle, closing the stream");
                            self.output = None;
                            continue;
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                None => match rx.recv() {
                    Ok(cmd) => cmd,
                    Err(_) => return,
                },
            };
            match cmd {
                Cmd::Play { cue, pan, ctx, at } => {
                    // The gate sees every event, stale or not, so turns and batches stay right.
                    if self.gate.admit(cue, &ctx, at) {
                        if at.elapsed() <= max_delay(cue) {
                            self.sound(cue, pan);
                        } else {
                            log::debug!("sound: {} dropped, {:?} late", cue.name(), at.elapsed());
                        }
                    }
                }
                Cmd::Preview(cue) => self.sound(cue, 0.0),
                Cmd::Settings(s) => {
                    self.level = s.level;
                    self.gate.set_settings(s);
                }
                Cmd::WaitIdle(done) => {
                    std::thread::sleep(self.busy_until.saturating_duration_since(Instant::now()) + Duration::from_millis(150));
                    let _ = done.send(());
                }
            }
        }
    }

    fn sound(&mut self, cue: Cue, pan: f32) {
        let Some(voices) = self.voices() else {
            log::info!("sound: null sink: {}", cue.name());
            return;
        };
        let pcm = self.bank.get(cue).clone();
        let ends = Instant::now() + Duration::from_secs_f32(pcm.len() as f32 / self.bank.sr as f32);
        if voices.send(Voice::new(pcm, cue.class(), pan, self.level)).is_ok() {
            self.busy_until = self.busy_until.max(ends);
            log::debug!("sound: {}", cue.name());
        }
    }

    /// The voice queue of the open stream, opening it first if needed. If the device has gone,
    /// looks for another one once and re-renders the bank when the rate changed.
    fn voices(&mut self) -> Option<Sender<Voice>> {
        if self.output.is_none() {
            let opened = self.device.as_ref()?.open().or_else(|e| {
                log::warn!("sound: cannot open {}: {e}", self.device.as_ref().map_or(String::new(), Device::describe));
                self.device = Device::find();
                let d = self.device.as_ref().ok_or_else(|| "no output device".to_string())?;
                if d.sample_rate() != self.bank.sr {
                    self.bank = render_bank(d.sample_rate());
                }
                d.open()
            });
            match opened {
                Ok(o) => self.output = Some(o),
                Err(e) => {
                    log::warn!("sound: {e}");
                    return None;
                }
            }
        }
        self.output.as_ref().map(|o| o.voices.clone())
    }
}

fn render_bank(sr: u32) -> Bank {
    let t = Instant::now();
    let bank = Bank::render(sr);
    log::info!("sound: bank rendered at {sr} Hz in {:.1} ms", t.elapsed().as_secs_f32() * 1000.0);
    bank
}
