//! Bay names: `[a-z0-9-]{1,48}`, never starting with a dash (a name is also a branch, a unit and a folder
//! name, and an argument to git and systemctl, where a leading dash would read as an option).

pub const MAX: usize = 48;

pub fn validate(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > MAX {
        return Err(format!("a bay name has 1 to {MAX} characters"));
    }
    if !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        return Err(format!("bay name {name:?}: only a-z, 0-9 and '-' are allowed"));
    }
    if name.starts_with('-') {
        return Err(format!("bay name {name:?} may not start with '-'"));
    }
    Ok(())
}

/// Any text as a name stem: lower case, other characters folded to single dashes, at most `max` long.
pub fn slug(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let mut out: String = out.chars().take(max).collect();
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// A free name from `stem`: the stem itself when free, else `stem-2`, `stem-3`, ... (`bay` for an empty stem).
pub fn unique(stem: &str, taken: impl Fn(&str) -> bool) -> String {
    let stem = slug(stem, MAX - 4);
    let stem = if stem.is_empty() { "bay".to_string() } else { stem };
    if !taken(&stem) {
        return stem;
    }
    (2..1000).map(|n| format!("{stem}-{n}")).find(|n| !taken(n)).unwrap_or_else(|| format!("{stem}-{}", std::process::id() % 1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_names() {
        for n in ["a", "fix-login", "bay-2", "0", &"x".repeat(48)] {
            assert!(validate(n).is_ok(), "{n}");
        }
    }

    #[test]
    fn invalid_names() {
        for n in ["", "-x", "Fix", "a_b", "a b", "a/b", "..", ".", "ä", "a.b", &"x".repeat(49), "a\nb"] {
            assert!(validate(n).is_err(), "{n:?}");
        }
    }

    #[test]
    fn slug_folds_and_trims() {
        assert_eq!(slug("My Repo_v2!", 48), "my-repo-v2");
        assert_eq!(slug("--x--", 48), "x");
        assert_eq!(slug("ab-cd", 3), "ab");
        assert_eq!(slug("ÜBER", 48), "ber");
    }

    #[test]
    fn unique_picks_a_free_name() {
        assert_eq!(unique("Feature Auth", |_| false), "feature-auth");
        assert_eq!(unique("x", |n| n == "x" || n == "x-2"), "x-3");
        assert_eq!(unique("!!", |_| false), "bay");
        assert!(validate(&unique(&"y".repeat(80), |_| true)).is_ok());
    }
}
