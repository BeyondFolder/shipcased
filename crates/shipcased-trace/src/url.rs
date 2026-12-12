//! Addresses and names as the guide prints them. A recorded address can carry a secret: an
//! email-verification token, an invite or password-reset hash, a session id in the query
//! string. A guide is meant to be shared and its text is sent to the model, so an address is
//! shown by its shape: the query string and fragment dropped, an id or token in the path
//! replaced by `…`, and so is everything after a segment such as `invite`, `verify`, `reset`
//! or `token`. `http://localhost:3000/verify-email/0f1e…3c?next=/` → `/verify-email/…`.
//!
//! The same id test keeps seeded ids out of names: "Region 1765432109876" reads "Region".

/// The scheme and host (`https://app.example.com`, without a user or password), and the
/// rest, for an absolute address; `None` and the whole text otherwise.
pub(crate) fn split(url: &str) -> (Option<String>, &str) {
    let Some((scheme, rest)) = url
        .split_once("://")
        .filter(|(scheme, _)| is_scheme(scheme))
    else {
        return (None, url);
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..end];
    let host = host.rsplit('@').next().unwrap_or(host);
    (Some(format!("{scheme}://{host}")), &rest[end..])
}

/// Whether an address starts with a scheme (`https://`, `myapp+x://`), not just holds `://`
/// somewhere (`/login?next=https://…`).
pub(crate) fn has_scheme(url: &str) -> bool {
    split(url).0.is_some()
}

/// A letter, then letters, digits, `+`, `-` or `.`.
fn is_scheme(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The host of an origin from [`split`], without the port: `acme.localhost`, `::1`.
pub(crate) fn host(origin: &str) -> &str {
    let host = origin.split_once("://").map_or(origin, |(_, host)| host);
    match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(rest),
        None => host.split(':').next().unwrap_or(host),
    }
}

/// Whether a host is this machine or a private network: `localhost`, `*.localhost`,
/// `*.local`, loopback, and the private and link-local IPv4 ranges.
pub(crate) fn is_local(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host == "::1"
        || host == "0.0.0.0"
    {
        return true;
    }
    let octets: Vec<u8> = host
        .split('.')
        .filter_map(|part| part.parse().ok())
        .collect();
    match octets.as_slice() {
        [a, b, _, _] if host.split('.').count() == 4 => {
            *a == 127
                || *a == 10
                || (*a == 192 && *b == 168)
                || (*a == 172 && (16..=31).contains(b))
                || (*a == 169 && *b == 254)
        }
        _ => false,
    }
}

/// A path's shape: no query string, fragment or `;param=` path parameters, ids and tokens as
/// `…` (percent-encoded ones too), and everything after a segment that names a secret link
/// (`/invite/…`, `/verify-email/…`, `/reset-password/…`).
pub(crate) fn path_shape(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let mut out = Vec::new();
    let mut secret = false;
    for segment in path.split('/') {
        // `/api;jsessionid=…`: a path parameter is often a session id.
        let segment = segment.split(';').next().unwrap_or(segment);
        if secret && !segment.is_empty() {
            out.push("…");
            continue;
        }
        let decoded = percent_decode(segment);
        if decoded.split(['-', '_', '.', '~', '+']).any(looks_like_id) || looks_like_id(&decoded) {
            out.push("…");
        } else {
            out.push(segment);
        }
        secret = names_a_secret_link(&decoded);
    }
    let mut shape = out.join("/");
    // `/…/…` reads as `/…`.
    while shape.contains("…/…") {
        shape = shape.replace("…/…", "…");
    }
    shape
}

/// An address as it may be printed: its origin, then its path's shape.
pub(crate) fn clean(url: &str) -> String {
    let (origin, path) = split(url);
    format!("{}{}", origin.unwrap_or_default(), path_shape(path))
}

/// Every `http://` or `https://` address in a text, cleaned.
pub(crate) fn clean_in_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = ["http://", "https://"]
        .iter()
        .filter_map(|scheme| rest.find(scheme))
        .min()
    {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '”' | ')'))
            .unwrap_or(tail.len());
        out.push_str(&clean(&tail[..end]));
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// `%2B` → `+`; a `%` not followed by two hex digits stays. Bytes that aren't UTF-8 are
/// replaced, which is enough to test the shape.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(high), Some(low)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((high * 16 + low) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A segment after which the rest of the path is a secret.
fn names_a_secret_link(segment: &str) -> bool {
    let segment = segment.to_ascii_lowercase();
    [
        "invit",
        "verif",
        "confirm",
        "reset",
        "token",
        "magic",
        "activat",
        "unsubscribe",
        "recover",
        "passwordless",
    ]
    .iter()
    .any(|word| segment.contains(word))
        || segment.split(['-', '_']).any(|word| word == "otp")
}

/// Whether a token is an id or a key rather than a word: a long number, a UUID, hex with
/// digits in it, a long mix of letters and digits, a prefixed random id (`org_qwhzrtplkmvnbxcd`)
/// or a long token with digits (base64, JWT).
pub(crate) fn looks_like_id(token: &str) -> bool {
    let len = token.chars().count();
    let digits = token.chars().filter(char::is_ascii_digit).count();
    let letters = token.chars().filter(char::is_ascii_alphabetic).count();
    let alnum = digits + letters == len;
    if len == 0 {
        return false;
    }
    if digits == len {
        return len >= 6;
    }
    let hex = token.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    if hex && len >= 8 && digits > 0 && letters > 0 {
        return true;
    }
    if alnum && len >= 12 && digits >= 2 && letters >= 2 {
        return true;
    }
    if let Some((prefix, id)) = token.split_once('_')
        && !prefix.is_empty()
        && prefix.chars().all(|c| c.is_ascii_lowercase())
        && id.chars().count() >= 14
        && id.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return true;
    }
    len >= 20
        && digits > 0
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '='))
}

/// A name without the ids in it: "Region 1765432109876" → "Region". `None` when it is
/// only ids ("9a8b7c6d5e").
pub(crate) fn without_ids(name: &str) -> Option<String> {
    let kept: Vec<&str> = name
        .split_whitespace()
        .filter(|word| !looks_like_id(word.trim_matches(|c: char| !c.is_alphanumeric())))
        .collect();
    (!kept.is_empty()).then(|| {
        if kept.len() == name.split_whitespace().count() {
            name.to_owned()
        } else {
            kept.join(" ")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_ids_and_queries_are_left_out_of_addresses() {
        for (url, shape) in [
            (
                "http://localhost:3000/verify-email/0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c",
                "http://localhost:3000/verify-email/…",
            ),
            (
                "http://acme.localhost:3000/invite/acme.test-team-code",
                "http://acme.localhost:3000/invite/…",
            ),
            (
                "https://app.example.com/reset-password?token=abc&email=a@b.c",
                "https://app.example.com/reset-password",
            ),
            (
                "http://localhost:3000/w/team_qwhzrtplkmvnbxcd/files/file_zzkqpwmrtyvbnhgf/edit",
                "http://localhost:3000/w/…/files/…/edit",
            ),
            (
                "https://user:secret@example.com/orders/7f3e2a10-1b2c-4d5e-8f90-123456789abc#x",
                "https://example.com/orders/…",
            ),
            (
                "http://localhost:4173/invoices",
                "http://localhost:4173/invoices",
            ),
            ("/settings/organisations", "/settings/organisations"),
            // `://` inside the query is not a scheme.
            (
                "/login?next=https://app.example.com/dashboard&code=SECRETabc123",
                "/login",
            ),
            ("/share/k3Jd9sL2mQ8xZ%2Bp4Rt7Vw%3D%3D", "/share/…"),
            ("/api;jsessionid=A1B2C3D4E5F6G7H8", "/api"),
            ("/files/My%20Report", "/files/My%20Report"),
        ] {
            assert_eq!(clean(url), shape, "{url}");
        }
        assert_eq!(
            clean_in_text("Open “https://x.io/invite/abc?ref=1” now"),
            "Open “https://x.io/invite/…” now"
        );
    }

    #[test]
    fn local_hosts() {
        for host in [
            "localhost",
            "acme.localhost",
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.10",
            "172.20.0.2",
            "::1",
            "printer.local",
        ] {
            assert!(is_local(host), "{host}");
        }
        for host in [
            "example.com",
            "172.32.0.1",
            "8.8.8.8",
            "localhost.example.com",
        ] {
            assert!(!is_local(host), "{host}");
        }
    }

    #[test]
    fn seeded_ids_are_left_out_of_names() {
        assert_eq!(
            without_ids("Region 1765432109876").as_deref(),
            Some("Region")
        );
        assert_eq!(without_ids("9a8b7c6d5e"), None);
        assert_eq!(without_ids("Invoice 42").as_deref(), Some("Invoice 42"));
        assert_eq!(
            without_ids("a1b2c3d4e5@example.com").as_deref(),
            Some("a1b2c3d4e5@example.com")
        );
        for word in ["Settings", "members", "deadbeef", "2024", "notifications"] {
            assert!(!looks_like_id(word), "{word}");
        }
    }
}
