//! The guide as data: what `steps.json` holds, and what the Markdown and HTML are rendered
//! from (`docs/architecture.md`, "steps.json").

use serde::Serialize;
use shipcased_trace::{Step, TestTitle};

/// Bumped when a field changes meaning or goes away. Adding a field doesn't bump it.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize)]
pub struct Guide {
    pub schema_version: u32,
    pub title: String,
    pub tests: Vec<GuideTest>,
    /// Things the reader of the output should know: a trace that couldn't be read, a test
    /// with no screenshots.
    pub warnings: Vec<String>,
}

/// One test: one trace zip.
#[derive(Debug, Serialize)]
pub struct GuideTest {
    /// The heading shown for the test, e.g. `Billing › Create an invoice`.
    pub heading: String,
    pub test: Option<TestTitle>,
    /// The trace zip, relative to the `--trace` path (its file name for a single zip).
    pub trace: String,
    pub playwright_version: Option<String>,
    pub browser: Option<String>,
    /// False when the trace has no screencast frames: the guide is text only.
    pub has_screenshots: bool,
    pub steps: Vec<GuideStep>,
    /// The page as the test left it, when that differs from the last step's screenshot.
    pub result_screenshot: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct GuideStep {
    /// 1-based, counted across the whole guide.
    pub number: usize,
    /// The annotated screenshot, relative to the output directory.
    pub screenshot: Option<String>,
    #[serde(flatten)]
    pub step: Step,
}

impl GuideTest {
    /// Consecutive steps that share their `test.step` titles, with the shared title
    /// (`None` for steps outside any `test.step`).
    pub fn sections(&self) -> Vec<(Option<String>, &[GuideStep])> {
        let mut sections: Vec<(Option<String>, &[GuideStep])> = Vec::new();
        let mut start = 0;
        for i in 1..=self.steps.len() {
            if i == self.steps.len() || self.steps[i].step.group != self.steps[start].step.group {
                let group = &self.steps[start].step.group;
                let title = (!group.is_empty()).then(|| group.join(" › "));
                sections.push((title, &self.steps[start..i]));
                start = i;
            }
        }
        sections
    }
}

/// `create an invoice` → `Create an invoice`, with its `describe` names in front.
pub fn heading(test: Option<&TestTitle>, fallback: &str) -> String {
    let Some(test) = test else {
        return capitalize(fallback);
    };
    let mut parts: Vec<String> = test.suites.iter().map(|s| capitalize(s)).collect();
    parts.push(capitalize(&test.name));
    parts.join(" › ")
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
