//! `release-note.md`: what changed, for the people who use the app, with a pointer to the
//! guide. A model writes it when there is one; otherwise it is put together from the pull
//! request's title and description and the tests' names.

use std::fmt::Write as _;

use shipcased_trace::escape_markdown;

use crate::context::{Context, first_chars};
use crate::guide::Guide;
use crate::write::Answer;

/// Characters of the pull request's description kept in a release note without a model.
const MAX_SUMMARY: usize = 600;

/// The release note a model wrote.
pub fn written(answer: &Answer, link: &str) -> String {
    format!(
        "## {}\n\n{}\n\n{}\n",
        answer.release_title,
        answer.release_body.trim(),
        pointer(link)
    )
}

/// The release note without a model: the pull request's title (or the guide's), the first
/// paragraph of its description, and what the recorded tests do.
pub fn plain(guide: &Guide, context: &Context, link: &str) -> String {
    let mut out = String::new();
    let title = context.pr_title.as_deref().unwrap_or(&guide.title);
    let _ = writeln!(out, "## {}\n", escape_markdown(title.trim()));
    if let Some(summary) = context.pr_body.as_deref().and_then(summary) {
        let _ = writeln!(out, "{summary}\n");
    }
    out.push_str("What you can do:\n\n");
    for test in &guide.tests {
        let _ = writeln!(out, "- {}", escape_markdown(&test.heading));
    }
    let _ = writeln!(out, "\n{}", pointer(link));
    out
}

fn pointer(link: &str) -> String {
    format!("How to use it, step by step with screenshots: [the usage guide]({link}).")
}

/// The first paragraph of a pull request description that reads as prose: HTML comments
/// (template hints), headings and checklists are skipped.
fn summary(body: &str) -> Option<String> {
    let mut text = body.replace("\r\n", "\n");
    while let Some(start) = text.find("<!--") {
        let end = text[start..]
            .find("-->")
            .map_or(text.len(), |end| start + end + 3);
        text.replace_range(start..end, "");
    }
    let paragraph = text
        .split("\n\n")
        .map(|block| {
            block
                .lines()
                .map(str::trim)
                .filter(|line| !line.starts_with('#'))
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_owned()
        })
        .find(|block| {
            !block.is_empty()
                && !block.starts_with("- [")
                && !block.starts_with("* [")
                && !block.starts_with("```")
        })?;
    Some(match first_chars(&paragraph, MAX_SUMMARY) {
        Some(kept) => format!("{}…", kept.trim_end()),
        None => paragraph,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_skips_template_hints_headings_and_checklists() {
        let body = "<!-- Describe your change -->\r\n## Summary\r\n\r\nCustomers can now \
                    mark an invoice as paid.\r\nIt shows in the list.\r\n\r\n- [x] Tests";
        assert_eq!(
            summary(body).unwrap(),
            "Customers can now mark an invoice as paid.\nIt shows in the list."
        );
        assert_eq!(summary("<!-- only a hint -->\n## Summary\n"), None);
    }

    #[test]
    fn a_long_summary_is_cut_at_600_characters() {
        let long = format!("{} tail", "é".repeat(MAX_SUMMARY));
        assert_eq!(
            summary(&long).unwrap(),
            format!("{}…", "é".repeat(MAX_SUMMARY))
        );
    }
}
