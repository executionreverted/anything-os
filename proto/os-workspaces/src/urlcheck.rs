//! URL rules for `browser.urls` and tile links (docs/workspaces.md section 4.5).

fn has_encoded_run(s: &str) -> bool {
    // A run of 32+ chars from [A-Za-z0-9+/=_-] looks like encoded data (this also covers hex runs).
    let mut run = 0;
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"+/=_-".contains(&b) {
            run += 1;
            if run >= 32 {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Returns the URL unchanged if it is acceptable, else the reason.
pub fn validate(url: &str) -> Result<String, String> {
    if url.len() > 300 {
        return Err("longer than 300 chars".into());
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("contains whitespace or control characters".into());
    }
    let rest = url.strip_prefix("https://").ok_or("scheme must be https")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let tail = &rest[end..];
    if authority.contains('@') {
        return Err("user info is not allowed".into());
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.len() <= 5 => h,
        Some(_) => return Err("invalid port".into()),
        None => authority,
    };
    let host_l = host.to_ascii_lowercase();
    if host_l.is_empty() || host_l.starts_with('[') {
        return Err("host must be a DNS name".into());
    }
    if !host_l.is_ascii() {
        return Err("non-ASCII host: write it as punycode (xn--...)".into());
    }
    if host_l.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err("IP addresses are not allowed".into());
    }
    if host_l == "localhost"
        || host_l.ends_with(".local")
        || host_l.ends_with(".localhost")
        || host_l.ends_with(".internal")
        || !host_l.contains('.')
    {
        return Err("local or internal hosts are not allowed".into());
    }
    if !host_l
        .split('.')
        .all(|l| !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    {
        return Err("invalid host name".into());
    }
    let (before_frag, frag) = match tail.split_once('#') {
        Some((a, f)) => (a, f),
        None => (tail, ""),
    };
    let (path, query) = match before_frag.split_once('?') {
        Some((p, q)) => (p, q),
        None => (before_frag, ""),
    };
    if query.len() > 128 {
        return Err("query string longer than 128 chars".into());
    }
    if path.split('/').any(has_encoded_run) {
        return Err("a path segment looks like encoded data".into());
    }
    if query.split('&').any(|kv| kv.split('=').any(has_encoded_run)) {
        return Err("a query value looks like encoded data".into());
    }
    if has_encoded_run(frag) {
        return Err("the fragment looks like encoded data".into());
    }
    Ok(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::validate;

    #[test]
    fn rules() {
        assert!(validate("https://news.ycombinator.com/").is_ok());
        assert!(validate("https://www.youtube.com/feed/subscriptions?x=1").is_ok());
        assert!(validate("http://example.com").is_err());
        assert!(validate("https://user:pw@example.com").is_err());
        assert!(validate("https://127.0.0.1/").is_err());
        assert!(validate("https://localhost:8080/").is_err());
        assert!(validate("https://printer.local/").is_err());
        assert!(validate("https://[::1]/").is_err());
        let hex = "0123456789abcdef".repeat(4);
        assert!(validate(&format!("https://evil.example/?d={hex}")).is_err());
        assert!(validate(&format!("https://evil.example/{hex}/x")).is_err());
        assert!(validate("https://exämple.com/").is_err());
        assert!(validate(&format!("https://a.com/?q={}", "a&".repeat(70))).is_err());
    }
}
