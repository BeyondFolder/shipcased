//! What a brisk video says: one line per section (`docs/video.md`). A section is a
//! `test.step` of a test, or, in a test without them, a run of up to three steps. A
//! [`Writer`] (a model, in `shipcased video`) may write the lines; they are checked like
//! the guide's text: keyed by section, an answer naming a section the video doesn't have is
//! thrown away whole, and a line that is missing, too long or not plain prose falls back to
//! the section's title (or, for an untitled run, its steps' sentences).

use std::collections::BTreeSet;

/// A section of the video, as a writer sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    /// The guide's number of the section's first step: 1 for the video's first step,
    /// counted across tests.
    pub key: usize,
    /// The test's heading.
    pub test: String,
    /// The section's heading, when the test titled it (`test.step`).
    pub heading: Option<String>,
    /// Its steps' sentences, plain text.
    pub steps: Vec<String>,
    /// What the test checked on the page after them ("you should see" lines).
    pub checks: Vec<String>,
    /// The most words its line should have, to be said over its steps.
    pub words: usize,
    /// The section as recorded: its test's name, `test.step` title, step sentences and
    /// checks from the trace, not the guide's rewording (which a model writes anew on each
    /// run). A writer that caches its lines keys them on this, so an unchanged test says the
    /// same words, and its clips come from the cache.
    pub recorded: String,
}

/// Writes one spoken line per section: `(key, line)` pairs.
pub trait Writer {
    fn lines(&self, title: &str, sections: &[Section]) -> Result<Vec<(usize, String)>, String>;
}

/// A line with more words than this is not used, whatever the section's budget.
pub const MAX_WORDS: usize = 20;

/// How many words a section of `steps` steps can say over them at a brisk pace (about two
/// and a half words a second, at most 15).
pub fn budget(steps: usize) -> usize {
    (4 + 2 * steps).min(15)
}

/// The checked lines, one per section in order (`None`: fall back), with warnings.
pub fn check(
    sections: &[Section],
    answer: Vec<(usize, String)>,
    warnings: &mut Vec<String>,
) -> Vec<Option<String>> {
    let keys: BTreeSet<usize> = sections.iter().map(|section| section.key).collect();
    let mut seen = BTreeSet::new();
    if let Some((key, _)) = answer
        .iter()
        .find(|(key, _)| !keys.contains(key) || !seen.insert(*key))
    {
        warnings.push(format!(
            "the model's spoken lines were not used: it wrote a line for a section that isn't \
             in the video, or two for one (step {key}), so the section titles are said"
        ));
        return vec![None; sections.len()];
    }
    let mut dropped = Vec::new();
    let lines = sections
        .iter()
        .map(|section| {
            let line = answer
                .iter()
                .find(|(key, _)| *key == section.key)
                .map(|(_, line)| line.split_whitespace().collect::<Vec<_>>().join(" "))?;
            if plain_line(&line) {
                Some(line)
            } else {
                dropped.push(section.key.to_string());
                None
            }
        })
        .collect::<Vec<_>>();
    if !dropped.is_empty() {
        warnings.push(format!(
            "the model's spoken line for the section at step {} was empty, too long or not \
             plain prose, so its title is said",
            dropped.join(", ")
        ));
    }
    lines
}

/// Whether a line is a short sentence of plain prose, at most [`MAX_WORDS`] words: the
/// guide's check ([`shipcased_trace::markup`]: no address, link, HTML, @mention or GitHub
/// reference), and, as it is said aloud, no Markdown or symbols a voice would read out.
fn plain_line(line: &str) -> bool {
    let words = line.split_whitespace().count();
    let marks = ["**", "`", ">", "[", "]", "#", "|"];
    words > 0
        && words <= MAX_WORDS
        && shipcased_trace::markup(line).is_none()
        && !marks.iter().any(|mark| line.contains(mark))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sections() -> Vec<Section> {
        [
            (1, Some("Open the invoices page")),
            (2, None),
            (5, Some("Pay")),
        ]
        .into_iter()
        .map(|(key, heading)| Section {
            key,
            test: "Invoices".to_owned(),
            heading: heading.map(str::to_owned),
            steps: vec!["Open the app.".to_owned()],
            checks: Vec::new(),
            words: budget(1),
            recorded: String::new(),
        })
        .collect()
    }

    fn answer(lines: &[(usize, &str)]) -> Vec<(usize, String)> {
        lines
            .iter()
            .map(|(key, line)| (*key, (*line).to_owned()))
            .collect()
    }

    #[test]
    fn lines_are_taken_by_section_and_missing_ones_fall_back() {
        let mut warnings = Vec::new();
        let lines = check(
            &sections(),
            answer(&[
                (5, "Then mark it paid."),
                (1, "Start on the  invoices page."),
            ]),
            &mut warnings,
        );
        assert_eq!(
            lines,
            [
                Some("Start on the invoices page.".to_owned()),
                None,
                Some("Then mark it paid.".to_owned())
            ]
        );
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn an_answer_with_a_section_the_video_does_not_have_is_thrown_away() {
        for extra in [
            &[(1, "One."), (3, "A section that isn't there.")][..],
            &[(1, "One."), (1, "Twice.")][..],
        ] {
            let mut warnings = Vec::new();
            let lines = check(&sections(), answer(extra), &mut warnings);
            assert_eq!(lines, [None, None, None]);
            assert!(warnings[0].contains("isn't in the video"), "{warnings:?}");
        }
    }

    #[test]
    fn a_line_that_is_long_or_not_plain_prose_falls_back() {
        let long = "word ".repeat(MAX_WORDS + 1);
        for bad in [
            long.as_str(),
            "See https://example.com for more.",
            "Click **Save**.",
            "Ask @support.",
            "<b>Bold</b>",
            "Fixed in acme/other#12.",
            " ",
        ] {
            let mut warnings = Vec::new();
            let lines = check(
                &sections(),
                answer(&[(1, bad), (2, "Fine.")]),
                &mut warnings,
            );
            assert_eq!(lines, [None, Some("Fine.".to_owned()), None], "{bad}");
            assert!(warnings[0].contains("step 1"), "{warnings:?}");
        }
    }

    #[test]
    fn the_word_budget_grows_with_the_steps_up_to_fifteen() {
        assert_eq!(budget(1), 6);
        assert_eq!(budget(3), 10);
        assert_eq!(budget(9), 15);
    }
}
