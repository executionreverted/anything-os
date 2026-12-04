//! Automations. The agent compiles a sentence ("every weekday at 9 open my work workspace and show
//! today's agenda") into a rule (model.rs) through os-mcp's rule tools; the shell's engine thread runs
//! it with no model involved, unless an action is an agent prompt. Everything here is deterministic
//! and takes the time and the machine's state as arguments, so it is tested offline:
//! - model.rs: the schema, parsing and validation with errors that name their place;
//! - schedule.rs: times, day sets, cron-lite and DST-aware next instants;
//! - expr.rs: the `expr` condition language;
//! - ctx.rs: snapshots of the machine, the events between two of them, trigger and condition matching;
//! - engine.rs: which rules run for a step (timer wheel, loop guard);
//! - fileop.rs: file moves and copies inside the home folder, never overwriting;
//! - store.rs: the rule files, run state and history;
//! - describe.rs: plain words (en/tr) and the dry run;
//! - job.rs: scheduled jobs (an agent prompt on a schedule: model class, delivery, quiet hours) and
//!   the daily budget of agent runs.
pub mod ctx;
pub mod describe;
pub mod engine;
pub mod expr;
pub mod fileop;
pub mod job;
pub mod model;
pub mod schedule;
pub mod store;

pub use ctx::{Event, Snapshot, Vars, WsRef};
pub use engine::{Engine, Firing, Outcome};
pub use model::{Action, Condition, Rule, Trigger};
