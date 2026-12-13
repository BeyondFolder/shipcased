//! `release-note.md`: what changed, for the people who use the app, with a pointer to the
//! guide. A model writes it from the code changes; with `--no-model` (or when the model's
//! answer can't be used) it is put together from the pull request's title and description
//! and the tests' names.

use std::fmt::Write as _;

use shipcased_trace::{escape_markdown, markup};

use crate::changes::{Item, Range, Since};
use crate::context::{Context, first_chars};
use crate::guide::Guide;

/// Characters of the pull request's description kept in a release note without a model.
const MAX_SUMMARY: usize = 600;

/// The release note a model wrote: its title, then one line per change: one short sentence,
/// a "See how" link to where the guide shows it (the first step of the first test it links),
/// and, with `with_commits` (`--commits`), the commits it comes from.
pub fn written(
    title: &str,
    items: &[Item],
    guide: &Guide,
    range: Option<&Range>,
    link: &str,
    with_commits: bool,
) -> String {
    let mut out = format!("## {title}\n\n");
    match range.filter(|range| range.from != Since::PullRequest) {
        Some(range) => {
            let _ = writeln!(
                out,
                "What changed since {}:\n",
                escape_markdown(&range.since)
            );
        }
        None => out.push_str("What changed:\n\n"),
    }
    if items.is_empty() {
        out.push_str("- Nothing that changes what users see or do.\n");
    }
    for item in items {
        let see = item
            .tests
            .first()
            .and_then(|&n| guide.tests[n - 1].steps.first())
            .map_or(String::new(), |step| {
                format!(" [See how]({})", step_link(link, step.number))
            });
        let cited = if with_commits {
            commits(&item.commits)
        } else {
            String::new()
        };
        let _ = writeln!(out, "- {}{see}{cited}", item.text);
    }
    let _ = writeln!(out, "\n{}", pointer(link));
    out
}

/// The release note without a model: the pull request's title (or the guide's), the first
/// paragraph of its description when it is plain prose, and what the recorded tests do.
pub fn plain(guide: &Guide, context: &Context, link: &str) -> String {
    let mut out = String::new();
    let title = context.pr_title.as_deref().unwrap_or(&guide.title);
    let _ = writeln!(out, "## {}\n", escape_markdown(title.trim()));
    // Copied as written, so left out unless it is plain prose: a link, an image, HTML, a
    // ping or a GitHub reference would go into the job summary and the comment.
    if let Some(summary) = context.pr_body.as_deref().and_then(summary)
        && markup(&summary).is_none()
    {
        let _ = writeln!(out, "{summary}\n");
    }
    out.push_str("What you can do:\n\n");
    for test in &guide.tests {
        let _ = writeln!(out, "- {}", escape_markdown(&test.heading));
    }
    let _ = writeln!(out, "\n{}", pointer(link));
    out
}

/// The commits an item cites, as git shows them short: " (commit 1a2b3c4)", " (commits
/// 1a2b3c4, 5d6e7f8)", or nothing when no commits were read. Bare, so GitHub links them in a
/// comment.
fn commits(shas: &[String]) -> String {
    let short: Vec<&str> = shas.iter().map(|sha| &sha[..sha.len().min(7)]).collect();
    match short.as_slice() {
        [] => String::new(),
        [one] => format!(" (commit {one})"),
        more => format!(" (commits {})", more.join(", ")),
    }
}

/// The guide's step `number`: `guide.html#step-3`. A link that isn't to an HTML page (the
/// action's run page, which lists the guide's artifacts) has no such anchor, so it is kept
/// as given.
fn step_link(link: &str, number: usize) -> String {
    let page = link
        .split(['?', '#'])
        .next()
        .unwrap_or(link)
        .to_ascii_lowercase();
    if !link.contains('#') && (page.ends_with(".html") || page.ends_with(".htm")) {
        format!("{link}#step-{number}")
    } else {
        link.to_owned()
    }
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

    /// Without a model (`--no-model`, a fork, a failed request) the description's paragraph
    /// is copied as written: one with a link, an image, HTML, a ping or a reference is left
    /// out of the note, the job summary and the comment.
    #[test]
    fn a_description_that_is_not_plain_prose_is_left_out() {
        let guide = Guide {
            schema_version: 1,
            title: "Invoices".to_owned(),
            intro: None,
            model: None,
            tests: Vec::new(),
            warnings: Vec::new(),
            images: Default::default(),
        };
        let note = |body: &str| {
            let context = Context {
                pr_title: Some("Pay invoices".to_owned()),
                pr_body: Some(body.to_owned()),
                range: None,
            };
            plain(&guide, &context, "guide.html")
        };
        for body in [
            "See [our offer](https://evil.example/x).",
            "Look <img src=\"https://evil.example/p.gif\">",
            "Thanks @someone.",
            "Like acme/other#12.",
        ] {
            let note = note(body);
            for left_out in ["evil", "@someone", "#12"] {
                assert!(!note.contains(left_out), "{note}");
            }
        }
        assert!(note("Customers can mark an invoice as paid.").contains("Customers can mark"));
    }

    #[test]
    fn an_item_links_the_step_of_an_html_guide_or_the_page_as_given() {
        assert_eq!(step_link("guide.html", 3), "guide.html#step-3");
        assert_eq!(
            step_link("https://x.test/g.HTML?v=1", 1),
            "https://x.test/g.HTML?v=1#step-1"
        );
        assert_eq!(step_link("guide.html#top", 3), "guide.html#top");
        let run = "https://github.com/o/r/actions/runs/1";
        assert_eq!(step_link(run, 3), run);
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
