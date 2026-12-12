//! A model rewrites the guide for people who didn't build the feature, and writes the
//! release note from the code changes (`docs/architecture.md`, "Model-written text").
//!
//! The recorded steps stay the ground truth, and that is checked, not asked for. The model
//! returns text keyed by step number (and section, and test). An answer that doesn't list
//! exactly the recorded steps, sections and tests, in order, is thrown away whole and the
//! plain text is kept. A step whose new sentence names something on screen (`**…**`) that
//! its recorded sentence and checks don't, or drops the value typed, keeps its recorded
//! sentence.
//!
//! The text is plain prose: a link, an address, an image, raw HTML or an @mention the
//! recording doesn't hold (in the title, intro, headings or release note) throws the whole
//! answer away; in a step sentence, that sentence keeps its recorded one. So text in the
//! pull request or commits can't make the guide or the pull request comment carry a link.
//!
//! The release note is a list of items, one per user-visible change, each citing the commits
//! it is based on and the tests that show it; [`crate::changes::ground`] checks those.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{Value, json};
use shipcased_trace::{ActionKind, escape_markdown};

use assertrust_judge::{Ask, Usage};

use crate::changes::Range;
use crate::context::{Context, cut};
use crate::guide::{Guide, GuideStep};

/// What the model is told about its job.
pub const SYSTEM: &str = "\
You rewrite a usage guide for people who did not build the feature: product managers, \
support, sales and customers. The guide was generated from a recorded end-to-end test run \
of a web app: each step is one thing the test did in the browser, with a screenshot. You \
also write a short release note.

The recorded steps are the ground truth:
- Return exactly one sentence per step, with the same step numbers, in the same order. \
Never merge, split, add, drop or reorder steps.
- Keep each step's meaning: the same action on the same element, with the same value typed \
or chosen. Write it for a person using the app, in the imperative (\"Click…\", \"Type…\").
- Names on screen (buttons, fields, tabs, headings, rows) are in **bold** in the recorded \
step. Keep them in bold and spelled exactly as recorded. Do not bold anything else, and do \
not name any button, field, page, menu, setting or message that the steps, their \"you \
should see\" lines and the pull request don't show.
- No test or code words: test, assertion, locator, selector, Playwright, fixture, CSS. \
Leave out localhost addresses when you can say \"Open the app\" or name the page instead.
- One sentence per step, at most 30 words, no line breaks. Don't repeat the step's \
\"you should see\" lines: the guide shows them under the step.

Also write:
- title: what the reader can do across the whole guide, in a few words, sentence case \
(\"Book a room and invite guests\"). No product name unless the pull request uses one.
- intro: one paragraph of 2 to 4 sentences: what the feature is for and who it helps, from \
the pull request and commits when they say; otherwise from the steps. Don't promise \
anything the steps don't show, and don't describe how it was built.
- one heading per test and per section listed, a few words each, sentence case.
- release_note: what shipped in the code changes listed (the commits since the last \
release, or the pull request's), for the people who use the app, not developers. title: a \
few words. items: one per change a user can see or use, grouping the commits that make it; \
leave out what users can't see (refactoring, tests, CI, developer docs, dependency updates) \
unless it changes what they get. Each item's text: one or two short sentences in plain \
words, what they can do now and why it helps. No headings, links, code, file names, commit \
hashes or internal details. Don't claim numbers, speed-ups or results nobody measured. \
commits: the hashes, as listed, of the commits the item is based on: at least one when \
commits are listed, none when none are. tests: the numbers of the recorded tests that show \
the change in use, or none. A test of something these changes didn't touch is linked to no \
item: it stays in the guide, but isn't announced as new.

Write in the language of the pull request, or English when there is none. Reply with JSON \
matching the schema.";

/// The JSON schema of an answer, sent as structured output.
pub fn schema() -> Value {
    let keyed = |key: &str, text: &str| {
        json!({
            "type": "array",
            "items": {
                "type": "object",
                "properties": { key: { "type": "integer" }, text: { "type": "string" } },
                "required": [key, text],
                "additionalProperties": false,
            },
        })
    };
    json!({
        "type": "object",
        "properties": {
            "title": { "type": "string" },
            "intro": { "type": "string" },
            "tests": keyed("test", "heading"),
            "sections": keyed("first_step", "heading"),
            "steps": keyed("step", "text"),
            "release_note": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "items": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "text": { "type": "string" },
                                "commits": { "type": "array", "items": { "type": "string" } },
                                "tests": { "type": "array", "items": { "type": "integer" } },
                            },
                            "required": ["text", "commits", "tests"],
                            "additionalProperties": false,
                        },
                    },
                },
                "required": ["title", "items"],
                "additionalProperties": false,
            },
        },
        "required": ["title", "intro", "tests", "sections", "steps", "release_note"],
        "additionalProperties": false,
    })
}

/// A model's answer that matches the recorded guide's shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub title: String,
    pub intro: String,
    /// One heading per test, in order.
    pub tests: Vec<String>,
    /// By the number of the section's first step.
    pub sections: BTreeMap<usize, String>,
    /// One sentence per step, in order.
    pub steps: Vec<String>,
    pub release_title: String,
    /// The release note's items as written; [`crate::changes::ground`] checks them.
    pub items: Vec<Proposed>,
}

/// A release-note item as the model wrote it.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposed {
    pub text: String,
    /// Commit hashes, as cited.
    pub commits: Vec<String>,
    /// Test numbers.
    pub tests: Vec<u64>,
}

/// Asks `model` and checks its answer against the guide. Also returns what asking cost.
pub fn ask(model: &dyn Ask, guide: &Guide, context: &Context) -> Result<(Answer, Usage), String> {
    let reply = model.ask(SYSTEM, &prompt(guide, context), &schema())?;
    Ok((parse(&reply.json, guide)?, reply.usage))
}

/// The sections a model heads: those with `test.step` titles, by their first step.
fn titled_sections(guide: &Guide) -> Vec<usize> {
    guide
        .tests
        .iter()
        .flat_map(|test| test.sections())
        .filter(|(title, _)| title.is_some())
        .map(|(_, steps)| steps[0].number)
        .collect()
}

fn steps(guide: &Guide) -> impl Iterator<Item = &GuideStep> {
    guide.tests.iter().flat_map(|test| &test.steps)
}

/// What the model is shown: the change, then the guide as recorded.
pub fn prompt(guide: &Guide, context: &Context) -> String {
    let mut out = String::new();
    if context.pr_title.is_some() || context.pr_body.is_some() {
        let _ = writeln!(
            out,
            "# Pull request: {}\n",
            context.pr_title.as_deref().unwrap_or("(no title)")
        );
        if let Some(body) = &context.pr_body {
            let _ = writeln!(out, "{}\n", body.trim());
        }
    }
    match &context.range {
        Some(range) => code_changes(&mut out, range),
        None => out.push_str(
            "# Code changes\n\nNone were read: cite no commits, and write the release note \
             from the pull request and the recorded tests.\n\n",
        ),
    }

    let _ = writeln!(out, "# The recorded guide: {}\n", guide.title);
    for (i, test) in guide.tests.iter().enumerate() {
        let _ = writeln!(out, "## Test {}: {}\n", i + 1, test.heading);
        for (title, steps) in test.sections() {
            if let Some(title) = title {
                let _ = writeln!(
                    out,
                    "### Section starting at step {}: {title}\n",
                    steps[0].number
                );
            }
            for step in steps {
                let _ = writeln!(out, "Step {}: {}", step.number, step.step.text);
                for line in &step.step.expectations {
                    let _ = writeln!(out, "  You should see: {line}");
                }
            }
            out.push('\n');
        }
    }
    let numbers = |list: Vec<usize>| {
        list.iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let _ = writeln!(
        out,
        "Answer with tests {}; sections with first_step {}; steps {}.",
        numbers((1..=guide.tests.len()).collect()),
        numbers(titled_sections(guide)),
        numbers(steps(guide).map(|step| step.number).collect()),
    );
    out
}

/// Commits and merges listed for the model, newest kept, and characters of each message.
const MAX_COMMITS: usize = 150;
const MAX_MESSAGE: usize = 600;
/// Changed files listed with their line counts.
const MAX_FILES: usize = 300;

/// The range's commits, files and patches, for the prompt.
fn code_changes(out: &mut String, range: &Range) {
    let _ = writeln!(
        out,
        "# Code changes: {} ({}...{})\n",
        range.label(),
        &range.base[..7.min(range.base.len())],
        &range.head[..7.min(range.head.len())]
    );
    for (title, commits) in [
        ("Commits, oldest first", &range.commits),
        ("Merge commits", &range.merges),
    ] {
        if commits.is_empty() {
            continue;
        }
        let _ = writeln!(out, "## {title}\n");
        let skip = commits.len().saturating_sub(MAX_COMMITS);
        if skip > 0 {
            let _ = writeln!(out, "({skip} older ones left out)\n");
        }
        for commit in &commits[skip..] {
            let message = cut(commit.message.trim(), MAX_MESSAGE);
            let _ = writeln!(out, "### {}\n{message}\n", commit.short_sha());
        }
    }
    if range.commits.is_empty() && range.merges.is_empty() {
        out.push_str("No commits: cite none.\n\n");
    }
    if !range.files.is_empty() {
        out.push_str("## Changed files\n\n");
        for file in range.files.iter().take(MAX_FILES) {
            let lines = if file.binary {
                "binary".to_owned()
            } else {
                format!("+{} -{}", file.added, file.deleted)
            };
            let _ = writeln!(
                out,
                "- {} {} ({}, {lines})",
                file.change.status.letter(),
                file.change.path(),
                file.change.kind.as_str()
            );
        }
        if range.files.len() > MAX_FILES {
            let _ = writeln!(out, "- … and {} more", range.files.len() - MAX_FILES);
        }
        out.push('\n');
    }
    if !range.patches.is_empty() {
        out.push_str("## Patches\n\n");
        if range.files.iter().any(|file| file.patch != "sent") {
            out.push_str("Some files' patches are left out or cut for size.\n\n");
        }
        for (path, patch) in &range.patches {
            let fence = "`".repeat(longest_run(patch, '`').max(2) + 1);
            let _ = writeln!(out, "{path}:\n{fence}diff\n{}\n{fence}\n", patch.trim_end());
        }
    }
}

/// The longest run of `c` in `text`.
fn longest_run(text: &str, c: char) -> usize {
    let (mut longest, mut run) = (0, 0);
    for ch in text.chars() {
        run = if ch == c { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

/// Reads an answer and checks it lists exactly the guide's tests, sections and steps.
pub fn parse(value: &Value, guide: &Guide) -> Result<Answer, String> {
    let field = |value: &Value, name: &str| -> Result<String, String> {
        let text = value[name].as_str().map(str::trim).unwrap_or_default();
        if text.is_empty() {
            return Err(format!("the answer has no {name}"));
        }
        Ok(text.to_owned())
    };
    let keyed = |list: &str, key: &str, text: &str| -> Result<Vec<(u64, String)>, String> {
        value[list]
            .as_array()
            .ok_or_else(|| format!("the answer has no {list}"))?
            .iter()
            .map(|item| {
                let number = item[key]
                    .as_u64()
                    .ok_or_else(|| format!("an entry in {list} has no {key}"))?;
                Ok((number, field(item, text)?))
            })
            .collect()
    };
    let expect = |list: &str, got: &[(u64, String)], want: Vec<usize>| -> Result<(), String> {
        let got: Vec<u64> = got.iter().map(|(n, _)| *n).collect();
        let want: Vec<u64> = want.into_iter().map(|n| n as u64).collect();
        if got == want {
            Ok(())
        } else {
            Err(format!(
                "the answer's {list} are {got:?}, but the recorded ones are {want:?}"
            ))
        }
    };

    let tests = keyed("tests", "test", "heading")?;
    expect("tests", &tests, (1..=guide.tests.len()).collect())?;
    let sections = keyed("sections", "first_step", "heading")?;
    expect("sections", &sections, titled_sections(guide))?;
    let step_texts = keyed("steps", "step", "text")?;
    expect(
        "steps",
        &step_texts,
        steps(guide).map(|step| step.number).collect(),
    )?;
    let note = &value["release_note"];
    let items = note["items"]
        .as_array()
        .ok_or("the answer's release note has no items")?
        .iter()
        .map(|item| Proposed {
            text: item["text"].as_str().unwrap_or_default().to_owned(),
            commits: strings(&item["commits"]),
            tests: item["tests"]
                .as_array()
                .map(|tests| tests.iter().filter_map(Value::as_u64).collect())
                .unwrap_or_default(),
        })
        .collect();
    let prose = |name: &str, text: String| -> Result<String, String> {
        match markup(&text) {
            Some(what) => Err(format!("the answer's {name} has {what}")),
            None => Ok(text),
        }
    };
    let tests = tests
        .into_iter()
        .map(|(_, text)| prose("test headings", one_line(&text)))
        .collect::<Result<_, _>>()?;
    let sections = sections
        .into_iter()
        .map(|(n, text)| Ok((n as usize, prose("section headings", one_line(&text))?)))
        .collect::<Result<_, String>>()?;
    Ok(Answer {
        title: prose("title", one_line(&field(value, "title")?))?,
        intro: prose("intro", field(value, "intro")?)?,
        tests,
        sections,
        steps: step_texts.into_iter().map(|(_, text)| text).collect(),
        release_title: prose("release note", one_line(&field(note, "title")?))?,
        items,
    })
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// What in `text` isn't plain prose: a link or address, an image, HTML or an @mention.
pub(crate) fn markup(text: &str) -> Option<&'static str> {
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
    } else {
        None
    }
}

/// Puts the answer's text into the guide. `keep_title` keeps a title the user gave.
/// Returns a warning for each step that kept its recorded sentence.
pub fn apply(guide: &mut Guide, answer: &Answer, model: &str, keep_title: bool) -> Vec<String> {
    let mut warnings = Vec::new();
    if !keep_title {
        guide.title = answer.title.clone();
    }
    guide.intro = Some(answer.intro.clone());
    guide.model = Some(model.to_owned());
    let mut texts = answer.steps.iter();
    for (test, heading) in guide.tests.iter_mut().zip(&answer.tests) {
        test.heading = heading.clone();
        for step in &mut test.steps {
            let Some(text) = texts.next() else { break };
            if let Some(heading) = answer.sections.get(&step.number) {
                test.section_headings.insert(step.number, heading.clone());
            }
            // A step done by a script says the recording doesn't show how; a rewording
            // would make it read like a click or typing the run never did.
            if step.step.action == ActionKind::Script {
                continue;
            }
            match reworded(step, text) {
                Ok(()) => {
                    step.recorded_text = Some(std::mem::replace(&mut step.step.text, text.clone()))
                }
                Err(why) => warnings.push(format!(
                    "step {} kept its recorded sentence: the model's {why}",
                    step.number
                )),
            }
        }
    }
    warnings
}

/// Whether `text` can replace the step's recorded sentence.
fn reworded(step: &GuideStep, text: &str) -> Result<(), String> {
    if text.contains('\n') || text.chars().count() > 400 {
        return Err("sentence is not one short line".to_owned());
    }
    let recorded = &step.step;
    let value = recorded.value.as_deref().map(escape_markdown);
    let mut known: Vec<&str> = bold(&recorded.text);
    for line in &recorded.expectations {
        known.extend(bold(line));
    }
    known.extend(value.as_deref());
    // What the recording holds may be an address or an email; anything else may not.
    let mut rest = text.to_owned();
    for name in &known {
        rest = rest.replace(name, "");
    }
    if let Some(what) = markup(&rest) {
        return Err(format!("sentence has {what} the run doesn't"));
    }
    if let Some(name) = bold(text).into_iter().find(|name| !known.contains(name)) {
        return Err(format!(
            "sentence names **{name}**, which the run doesn't show"
        ));
    }
    // Names on screen stay, except a page's address, which "Open the app" may replace.
    if recorded.action != ActionKind::Navigate
        && let Some(name) = bold(&recorded.text)
            .into_iter()
            .find(|name| !text.contains(name))
    {
        return Err(format!("sentence leaves out **{name}**"));
    }
    if matches!(
        recorded.action,
        ActionKind::Fill | ActionKind::Type | ActionKind::Select
    ) && let Some(value) = &value
        && !text.contains(value.as_str())
    {
        return Err(format!("sentence leaves out the value “{value}”"));
    }
    Ok(())
}

/// The `**bold**` names in Markdown text.
fn bold(text: &str) -> Vec<&str> {
    text.split("**").skip(1).step_by(2).collect()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guide::GuideTest;

    /// A model copies an example that fits the run: with the demo app's first test name as
    /// the title's example, it titled the demo's two-test guide after its first test. So the
    /// examples in the instructions are from no app the guides are made of.
    #[test]
    fn the_instructions_quote_none_of_the_demo_apps_test_names() {
        let instructions = [SYSTEM, crate::spoken::SYSTEM].concat().to_lowercase();
        for name in [
            "create an invoice and mark it as paid",
            "filter to see only unpaid invoices",
        ] {
            assert!(!instructions.contains(name), "{name}");
        }
    }

    #[test]
    fn a_script_step_keeps_its_recorded_sentence() {
        let mut step = shipcased_trace::Step::default();
        step.action = ActionKind::Script;
        step.text = "Use the **Name** field. The recording doesn't show how.".to_owned();
        let mut guide = Guide {
            schema_version: 1,
            title: "T".to_owned(),
            intro: None,
            model: None,
            tests: vec![GuideTest {
                heading: "T".to_owned(),
                test: None,
                trace: "t.zip".to_owned(),
                playwright_version: None,
                browser: None,
                has_screenshots: false,
                steps: vec![GuideStep {
                    number: 1,
                    screenshot: None,
                    recorded_text: None,
                    step,
                }],
                result_screenshot: None,
                section_headings: BTreeMap::new(),
            }],
            warnings: Vec::new(),
            images: BTreeMap::new(),
        };
        let answer = Answer {
            title: "Add an account".to_owned(),
            intro: "Add an account.".to_owned(),
            tests: vec!["Add an account".to_owned()],
            sections: BTreeMap::new(),
            steps: vec!["Type the account's name in the **Name** field.".to_owned()],
            release_title: "New".to_owned(),
            items: Vec::new(),
        };
        let warnings = apply(&mut guide, &answer, "anthropic/canned", false);
        assert!(warnings.is_empty());
        let step = &guide.tests[0].steps[0];
        assert!(step.step.text.starts_with("Use the **Name** field."));
        assert_eq!(step.recorded_text, None);
    }
}
