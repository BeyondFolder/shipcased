//! A model rewrites the guide for people who didn't build the feature, and writes the
//! release note (`docs/architecture.md`, "Model-written text").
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

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::{Value, json};
use shipcased_trace::{ActionKind, escape_markdown};

use crate::context::Context;
use crate::guide::{Guide, GuideStep};
use crate::model::Writer;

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
- title: what the reader can do, in a few words, sentence case (\"Create an invoice and \
mark it as paid\"). No product name unless the pull request uses one.
- intro: one paragraph of 2 to 4 sentences: what the feature is for and who it helps, from \
the pull request and commits when they say; otherwise from the steps. Don't promise \
anything the steps don't show, and don't describe how it was built.
- one heading per test and per section listed, a few words each, sentence case.
- release_note: for the people who use the app, not developers. title: a few words. body: \
2 to 4 short sentences or a short bullet list in Markdown, plain words, what changed and \
why it helps. No headings, links, code, file names, commit hashes or internal details. \
Don't claim numbers, speed-ups or results nobody measured.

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
                "properties": { "title": { "type": "string" }, "body": { "type": "string" } },
                "required": ["title", "body"],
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
    pub release_body: String,
}

/// Asks `writer` and checks its answer against the guide.
pub fn ask(writer: &dyn Writer, guide: &Guide, context: &Context) -> Result<Answer, String> {
    let text = writer.write(SYSTEM, &prompt(guide, context), &schema())?;
    parse(&text, guide)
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
    if !context.commits.is_empty() {
        let range = context.range.as_deref().unwrap_or_default();
        let _ = writeln!(out, "# Commits ({range}), oldest first\n");
        for (sha, message) in &context.commits {
            let _ = writeln!(out, "## {sha}\n{message}\n");
        }
    }
    if !context.files.is_empty() {
        out.push_str("# Changed files\n\n");
        for file in &context.files {
            let _ = writeln!(out, "- {file}");
        }
        out.push('\n');
    }
    for line in &context.cut {
        let _ = writeln!(out, "({line})");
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

/// Reads an answer and checks it lists exactly the guide's tests, sections and steps.
pub fn parse(text: &str, guide: &Guide) -> Result<Answer, String> {
    let text = text.trim();
    // A model without structured outputs may wrap the JSON in a code fence.
    let json = match (text.find('{'), text.rfind('}')) {
        (Some(start), Some(end)) if start < end => &text[start..=end],
        _ => text,
    };
    let value: Value =
        serde_json::from_str(json).map_err(|_| "the answer isn't the JSON asked for".to_owned())?;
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
        title: prose("title", one_line(&field(&value, "title")?))?,
        intro: prose("intro", field(&value, "intro")?)?,
        tests,
        sections,
        steps: step_texts.into_iter().map(|(_, text)| text).collect(),
        release_title: prose("release note", one_line(&field(note, "title")?))?,
        release_body: prose("release note", field(note, "body")?)?,
    })
}

/// What in `text` isn't plain prose: a link or address, an image, HTML or an @mention.
fn markup(text: &str) -> Option<&'static str> {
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
