//! Turns of the OS agent's session as the shell and the Agents app show them: which user turns the shell
//! wrote itself, what of a user turn the user typed, and the agent's reply in the OS's plain style.

/// A turn the shell wrote itself ([OS] briefing, [OS event], [OS heartbeat]), not the user.
pub fn by_shell(text: &str) -> bool {
    text.trim_start().starts_with("[OS")
}

/// What the user typed: the shell appends references and the [OS context] block after a blank line.
pub fn typed(text: &str) -> &str {
    text.split("\n\n[").next().unwrap_or(text)
}

/// The agent's reply as shown: dash and middle-dot separators between words become commas.
pub fn plain(text: &str) -> String {
    text.replace(" — ", ", ").replace(" – ", ", ").replace(" · ", ", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_turns_and_typed_text() {
        assert!(by_shell("[OS heartbeat] Review the desktop"));
        assert!(by_shell("  [OS] You are the agent"));
        assert!(!by_shell("what is [OS context]?"));
        let turn = "got any ideas for tiles?\n\n[OS context] Local time Thu 3 Dec 2026 18:40. Desktop: hava \"Hava\" 3x2.";
        assert_eq!(typed(turn), "got any ideas for tiles?");
        assert_eq!(typed("just this"), "just this");
    }

    #[test]
    fn replies_lose_dash_chains() {
        assert_eq!(plain("Saat güzel gider — bir de hava ekleyelim"), "Saat güzel gider, bir de hava ekleyelim");
        assert_eq!(plain("CPU 12% · RAM 40% · Disk 70%"), "CPU 12%, RAM 40%, Disk 70%");
        assert_eq!(plain("a well-known x–y range"), "a well-known x–y range");
    }
}
