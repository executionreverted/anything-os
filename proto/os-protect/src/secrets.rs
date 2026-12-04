//! `${NAME}` references in a tile's url source. The shell fills them from its environment (secrets.env)
//! when it fetches, so a reference is a key leaving the machine: it may go only to a host the user
//! allowed for that very name (os-shell secretgate.rs keeps the pairs; os-mcp's import plan lists them).
//! This module reads a source's references and the host they would go to, from the text alone, and
//! refuses the shapes where that host would be unclear:
//! - a reference in the scheme or the authority (`https://${HOST}/`, `https://${KEY}@x.com/`): the host
//!   would come from a value, or the value would sit where it is sent to any host the url names;
//! - a url with whitespace, control characters or a backslash (url parsers drop or reinterpret them, so
//!   the host read here could differ from the one connected to);
//! - plain http to anything but this machine (the value would cross the network in clear text).

/// One reference: the secret's name and the host it is sent to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SecretRef {
    pub name: String,
    pub host: String,
}

/// A name a reference may use: letters, digits and `_`, not starting with a digit, at most 64.
pub fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit())
}

/// The names of the `${NAME}` references in `s`, in order (an unclosed `${` is text, as the shell
/// leaves it). Err when a reference is not a plain name.
pub fn names(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else { break };
        let name = &after[..end];
        if !name_ok(name) {
            return Err(format!("\"${{{}}}\" is not a secret name (letters, digits and _)", name.chars().take(40).collect::<String>()));
        }
        if !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
        rest = &after[end + 1..];
    }
    Ok(out)
}

/// The scheme and the lowercase host of a url (no userinfo, no port), when it is http(s).
pub fn url_host(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return None;
    }
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    let host = if let Some(v6) = hostport.strip_prefix('[') {
        format!("[{}]", v6.split(']').next()?)
    } else {
        hostport.split(':').next().unwrap_or("").to_string()
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some((scheme, host))
}

/// This machine: http to it does not cross the network.
fn local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// Every reference of a url source (its url and its header values) with the host it goes to, sorted.
/// Empty when it uses none; Err when it uses one in a shape this policy refuses (see the module docs).
pub fn refs(url: &str, header_values: &[&str]) -> Result<Vec<SecretRef>, String> {
    let mut found = names(url)?;
    for v in header_values {
        for n in names(v)? {
            if !found.contains(&n) {
                found.push(n);
            }
        }
    }
    if found.is_empty() {
        return Ok(Vec::new());
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return Err("a url that sends a secret may not hold spaces, control characters or backslashes".into());
    }
    let after_scheme = url.split_once("://").map(|(s, r)| (s, r.split(['/', '?', '#']).next().unwrap_or("")));
    match after_scheme {
        Some((scheme, authority)) if !scheme.contains("${") && !authority.contains("${") => {}
        _ => return Err("a ${NAME} may stand only in the url's path or query, or in a header".into()),
    }
    let (scheme, host) = url_host(url).ok_or("the url's host cannot be read")?;
    if scheme != "https" && !local(&host) {
        return Err(format!("a secret goes only over https (the url is http://{host})"));
    }
    let mut out: Vec<SecretRef> = found.into_iter().map(|name| SecretRef { name, host: host.clone() }).collect();
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(name: &str, host: &str) -> SecretRef {
        SecretRef { name: name.into(), host: host.into() }
    }

    #[test]
    fn references_name_their_host() {
        assert_eq!(refs("https://api.open-meteo.com/v1/forecast?x=1", &[]), Ok(vec![]));
        assert_eq!(
            refs("https://API.Example.com:8443/v1?key=${MY_KEY}", &["Bearer ${TOKEN}", "plain", "${MY_KEY}"]),
            Ok(vec![r("MY_KEY", "api.example.com"), r("TOKEN", "api.example.com")])
        );
        assert_eq!(refs("http://localhost:8080/x?k=${K}", &[]), Ok(vec![r("K", "localhost")]));
        assert_eq!(refs("https://[2001:db8::1]:443/x", &["${K}"]), Ok(vec![r("K", "[2001:db8::1]")]));
        // An unclosed reference is text, as the shell leaves it.
        assert_eq!(refs("https://x.example/a${b", &[]), Ok(vec![]));
    }

    #[test]
    fn unclear_hosts_are_refused() {
        for url in [
            "https://${HOST}/x",
            "https://${KEY}@evil.example/x",
            "https://api.example.com:${PORT}/x",
            "${SCHEME}://api.example.com/x",
            "https://evil.example\\@api.example.com/?k=${K}",
            "https://evil.example\t.com/?k=${K}",
            "http://api.example.com/?k=${K}",
            "ftp://api.example.com/?k=${K}",
            "api.example.com/?k=${K}",
        ] {
            assert!(refs(url, &[]).is_err(), "{url}");
        }
        assert!(refs("https://api.example.com/", &["${not a name}"]).is_err());
        assert!(refs("https://api.example.com/?k=${1X}", &[]).is_err());
        // The userinfo trick without a reference in it still names the real host.
        assert_eq!(refs("https://api.example.com@evil.example/?k=${K}", &[]), Ok(vec![r("K", "evil.example")]));
    }

    #[test]
    fn hosts_are_read_like_a_browser_would() {
        assert_eq!(url_host("https://a.example.com./x"), Some(("https".into(), "a.example.com".into())));
        assert_eq!(url_host("HTTPS://user:pw@A.example.com:1/x"), Some(("https".into(), "a.example.com".into())));
        assert_eq!(url_host("https://a.example.com?x=@b.example"), Some(("https".into(), "a.example.com".into())));
        assert_eq!(url_host("https:///x"), None);
        assert_eq!(url_host("file:///etc/passwd"), None);
    }
}
