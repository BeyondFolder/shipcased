//! The one "plain prose" check for text a model wrote (the guide's title, intro, headings
//! and step sentences, the release note, the video's spoken lines) and for text copied from a
//! pull request into the release note. Text that ends up in the guide, the job summary or a
//! pull request comment must not carry a link, an image, HTML, a ping or a GitHub reference:
//! GitHub turns `#123`, `GH-123` and `owner/repo#123` into links, and a reference to another
//! repository's issue adds a "mentioned this" event to it.

/// What in `text` isn't plain prose: an address, a link or image, HTML, an @mention or a
/// GitHub reference. `None` for plain prose.
pub fn markup(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    if lower.contains("://") || lower.contains("www.") || lower.contains("mailto:") {
        Some("an address")
    } else if text.contains("](") || text.contains("![") {
        Some("a link or image")
    } else if text.contains('<') {
        Some("HTML")
    } else if text
        .split('@')
        .skip(1)
        .any(|rest| rest.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '-'))
    {
        Some("an @mention")
    } else if text
        .split('#')
        .skip(1)
        .any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        || lower
            .split("gh-")
            .skip(1)
            .any(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
    {
        Some("a GitHub reference")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_html_mentions_and_github_references_are_not_plain_prose() {
        for (text, what) in [
            ("See https://evil.example/x", "an address"),
            ("Go to www.example.com", "an address"),
            ("See [our offer](/x)", "a link or image"),
            ("<img src=x>", "HTML"),
            ("Thanks @octocat", "an @mention"),
            ("Fixes #123.", "a GitHub reference"),
            ("Fixes GH-12.", "a GitHub reference"),
            ("See acme/other#12.", "a GitHub reference"),
        ] {
            assert_eq!(markup(text), Some(what), "{text}");
        }
        for text in [
            "Mark an invoice as paid from the list.",
            "Pick a colour: #fff isn't a reference",
            "Write to support at example dot com",
            "C# and F# projects",
        ] {
            assert_eq!(markup(text), None, "{text}");
        }
    }
}
