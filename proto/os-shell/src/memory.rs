//! The agent's memory in the prompts (os-memory, written by os-mcp's memory tools): the [Memory] block
//! after each turn's [OS context], the boot prompt's lines about it and the new-day review's due list.
//! While the user has memory off (Settings > Memory) none of them say anything.
use crate::PromptKind;
use os_memory::{Memory, Store};

/// The [Memory] block for a prompt ("" when off or empty): what is due, the pinned memories, and for a
/// user's turn the ones that share words with the message.
pub(crate) fn context(kind: PromptKind, message: &str) -> String {
    if !os_memory::enabled() {
        return String::new();
    }
    block(&Store::open().load(), kind, message, os_memory::today(), os_memory::now_secs())
}

fn block(list: &[Memory], kind: PromptKind, message: &str, today: chrono::NaiveDate, now: u64) -> String {
    let message = (kind == PromptKind::User).then_some(message);
    os_memory::context_block(list, message, today, now).map(|b| format!("\n\n{b}")).unwrap_or_default()
}

/// The boot prompt's lines about memory.
pub(crate) fn boot_lines() -> &'static str {
    if !os_memory::enabled() {
        return "";
    }
    " Memory: a [Memory] block after [OS context] lists what you remembered that matters now (due, pinned, \
     related). When the user states a lasting fact or preference, a plan or reminder with a date, or a decision \
     about the OS, keep it with memory_save (never secrets, never what is on screen); memory_search finds the \
     rest, memory_update and memory_forget keep it right."
}

/// Most characters of the due list in the new-day prompt.
const DUE_CAP: usize = 1500;

/// The new-day review's list of memories due today or overdue ("" when off).
pub(crate) fn due_list() -> String {
    if !os_memory::enabled() {
        return String::new();
    }
    due_text(&Store::open().load(), os_memory::today())
}

fn due_text(list: &[Memory], today: chrono::NaiveDate) -> String {
    let due = os_memory::due_by(list, today);
    if due.is_empty() {
        return "\n\nMemories due today or overdue: none.".into();
    }
    let mut out = String::from("\n\nMemories due today or overdue (show today's; for overdue ones ask or move them with memory_update):");
    for m in due {
        let line = format!("\n- {}", os_memory::short(&m.line(), 200));
        if out.chars().count() + line.chars().count() > DUE_CAP {
            out.push_str("\n- (more: memory_search with due_before)");
            break;
        }
        out.push_str(&line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use os_memory::{Kind, Source};

    fn mem(id: &str, text: &str, due: Option<&str>, pinned: bool) -> Memory {
        Memory { id: id.into(), kind: Kind::Plan, text: text.into(), tags: Vec::new(), created: 1, updated: 1, due: due.map(str::to_string), source: Source::User, pinned }
    }

    #[test]
    fn related_memories_only_for_user_turns() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let list = vec![mem("m1", "Dinner with Ayşe at the harbour.", None, false), mem("m2", "Call the bank.", Some("2026-12-04"), false)];
        let user = block(&list, PromptKind::User, "where is dinner tonight?", today, 10);
        assert!(user.starts_with("\n\n[Memory]") && user.contains("m1 plan: Dinner") && user.contains("m2 plan, due 2026-12-04"), "{user}");
        let beat = block(&list, PromptKind::Heartbeat, "dinner", today, 10);
        assert!(!beat.contains("m1") && beat.contains("m2"), "{beat}");
        assert_eq!(block(&list[..1], PromptKind::Heartbeat, "", today, 10), "");
    }

    #[test]
    fn block_stays_under_the_cap() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let long = "Pinned preference about the desktop layout that is long enough to fill a good part of the block.";
        let list: Vec<Memory> = (0..20).map(|i| mem(&format!("m{i}"), long, None, true)).collect();
        let b = block(&list, PromptKind::User, "layout", today, 10);
        assert!(b.trim_start().chars().count() <= os_memory::CONTEXT_CAP, "{}", b.len());
    }

    #[test]
    fn due_list_for_the_new_day() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        assert!(due_text(&[], today).ends_with("none."));
        let list = vec![mem("m1", "Pay rent.", Some("2026-12-01"), false), mem("m2", "Trip.", Some("2026-12-24"), false), mem("m3", "Dentist.", Some("2026-12-04 10:30"), false)];
        let t = due_text(&list, today);
        assert!(t.contains("- m1 plan, due 2026-12-01: Pay rent.\n- m3 plan, due 2026-12-04 10:30: Dentist."), "{t}");
        assert!(!t.contains("Trip"));
    }
}
