//! Client of the os-backdrop light field (design §3.7): NDJSON messages over
//! `$XDG_RUNTIME_DIR/os/backdrop.sock`. The transport is not wired yet, so `send` drops every
//! message (exactly what the client does while the backdrop is absent).
use crate::{AgentState, Shell};
use serde_json::{json, Value};
use std::time::Instant;

/// Field state, derived from the agent.
#[derive(Clone, Copy, PartialEq)]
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

pub enum Msg {
    State(Mode),
    /// Reply ring origin, in 0..1 screen coordinates.
    Ring { x: f32, y: f32 },
    /// `{preset, intensity, ttl_s}` as given by the agent's set_light.
    Light(Value),
}

impl Msg {
    /// The NDJSON line for this message.
    pub fn to_line(&self) -> String {
        let v = match self {
            Msg::State(mode) => json!({ "v": 1, "t": "state", "mode": mode.as_str() }),
            Msg::Ring { x, y } => json!({ "v": 1, "t": "ring", "x": x, "y": y }),
            Msg::Light(args) => {
                let mut v = json!({ "v": 1, "t": "light" });
                if let (Some(obj), Some(args)) = (v.as_object_mut(), args.as_object()) {
                    obj.extend(args.clone());
                }
                v
            }
        };
        v.to_string()
    }
}

/// Connection state; remembers the last field state so only changes are sent.
pub struct Backdrop {
    last: Option<Mode>,
}

impl Backdrop {
    pub fn new() -> Self {
        Self { last: None }
    }

    pub fn send(&mut self, msg: Msg) {
        log::trace!("backdrop (not connected): {}", msg.to_line());
    }

    fn state(&mut self, mode: Mode) {
        if self.last != Some(mode) {
            self.last = Some(mode);
            self.send(Msg::State(mode));
        }
    }
}

impl Shell {
    /// Keeps the field's state in step with the agent. Called by the shared ticker.
    pub(crate) fn sync_backdrop(&mut self) {
        let tool = self.tool_until.map_or(false, |u| Instant::now() < u);
        let mode = match self.state {
            AgentState::Idle => Mode::Idle,
            AgentState::Thinking if tool => Mode::Tool,
            AgentState::Thinking | AgentState::Connecting => Mode::Thinking,
            AgentState::Permission => Mode::Alert,
            AgentState::Offline => Mode::Offline,
        };
        self.backdrop.state(mode);
    }
}
