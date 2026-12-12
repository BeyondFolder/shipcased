//! Reusing a guide's text: the title, intro, test and section headings and step sentences
//! a `shipcased guide` run wrote to `steps.json` (the model's, when it had a key), so the
//! guide and the video say the same thing.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use shipcased_trace::Step;

#[derive(Deserialize)]
struct File {
    title: String,
    #[serde(default)]
    intro: Option<String>,
    tests: Vec<TestFile>,
}

#[derive(Deserialize)]
struct TestFile {
    heading: String,
    #[serde(default)]
    section_headings: BTreeMap<usize, String>,
    steps: Vec<StepFile>,
}

#[derive(Deserialize)]
struct StepFile {
    number: usize,
    text: String,
    action: String,
    #[serde(default)]
    selector: Option<String>,
}

/// The guide's text for the tests being rendered, in plain text.
#[derive(Debug, PartialEq)]
pub struct Written {
    pub title: String,
    pub intro: Option<String>,
    pub tests: Vec<WrittenTest>,
}

#[derive(Debug, PartialEq)]
pub struct WrittenTest {
    pub heading: String,
    /// Section headings by the index of the section's first step in the test.
    pub sections: BTreeMap<usize, String>,
    pub steps: Vec<String>,
}

/// Reads `steps.json` in a guide's folder and matches it to the tests: the same tests,
/// with the same steps (action and selector), in the same order. A guide made from other
/// traces is an error that says so.
pub fn read(dir: &Path, tests: &[&[Step]]) -> Result<Written, String> {
    let path = dir.join("steps.json");
    let bytes =
        std::fs::read(&path).map_err(|err| format!("couldn't read {}: {err}", path.display()))?;
    let file: File = serde_json::from_slice(&bytes)
        .map_err(|err| format!("{} isn't a shipcased steps.json: {err}", path.display()))?;
    let mismatch = || {
        format!(
            "{} was made from other traces (its tests or steps differ), so its text isn't used",
            path.display()
        )
    };
    if file.tests.len() != tests.len() {
        return Err(mismatch());
    }
    let mut written = Vec::new();
    for (test, steps) in file.tests.into_iter().zip(tests) {
        if test.steps.len() != steps.len() {
            return Err(mismatch());
        }
        for (written, step) in test.steps.iter().zip(steps.iter()) {
            let action = serde_json::to_value(step.action).unwrap_or_default();
            if action != written.action.as_str() || step.selector != written.selector {
                return Err(mismatch());
            }
        }
        let first = test.steps.first().map_or(0, |step| step.number);
        written.push(WrittenTest {
            heading: plain(&test.heading),
            sections: test
                .section_headings
                .into_iter()
                .filter_map(|(number, heading)| {
                    number.checked_sub(first).map(|i| (i, plain(&heading)))
                })
                .collect(),
            steps: test.steps.iter().map(|step| plain(&step.text)).collect(),
        });
    }
    Ok(Written {
        title: plain(&file.title),
        intro: file
            .intro
            .as_deref()
            .map(plain)
            .filter(|intro| !intro.is_empty()),
        tests: written,
    })
}

/// The guide's Markdown as plain text: `**bold**` and code marks dropped, escapes read
/// back (`\*` → `*`).
pub fn plain(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut chars = markdown.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
            }
            '`' => {}
            _ => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The demo's filter test, as the guide's tests read it.
    fn filter_steps() -> Vec<Step> {
        let trace = Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../shipcased/tests/fixtures/demo-results/\
             invoices-filter-to-see-only-unpaid-invoices-chromium/trace.zip",
        );
        let run = shipcased_trace::read_trace(&trace).expect("the fixture trace");
        shipcased_trace::steps(&run, None)
    }

    fn steps_json(steps: &[Step], texts: &[&str]) -> serde_json::Value {
        let steps: Vec<_> = steps
            .iter()
            .zip(texts)
            .enumerate()
            .map(|(i, (step, text))| {
                serde_json::json!({
                    "number": i + 5,
                    "text": text,
                    "action": step.action,
                    "selector": step.selector,
                })
            })
            .collect();
        serde_json::json!({
            "schema_version": 1,
            "title": "Find **unpaid** invoices",
            "intro": "Shows only what is still owed.",
            "tests": [{
                "heading": "Filter the list",
                "section_headings": { "6": "Only the unpaid ones" },
                "steps": steps,
            }],
            "warnings": [],
        })
    }

    #[test]
    fn a_guide_of_the_same_steps_gives_its_text() {
        let steps = filter_steps();
        let dir = tempfile::tempdir().expect("temp dir");
        let texts = [
            "Open Ledgerly.",
            "Pick **Unpaid**.",
            "Search for “orbit”.",
            "Press **Enter**.",
        ];
        let json = steps_json(&steps, &texts);
        std::fs::write(dir.path().join("steps.json"), json.to_string()).expect("write");
        let written = read(dir.path(), &[&steps]).expect("matching");
        assert_eq!(written.title, "Find unpaid invoices");
        assert_eq!(
            written.intro.as_deref(),
            Some("Shows only what is still owed.")
        );
        assert_eq!(written.tests[0].heading, "Filter the list");
        assert_eq!(
            written.tests[0].sections,
            BTreeMap::from([(1, "Only the unpaid ones".to_owned())])
        );
        assert_eq!(written.tests[0].steps[1], "Pick Unpaid.");
    }

    #[test]
    fn a_guide_of_other_steps_is_not_used() {
        let steps = filter_steps();
        let dir = tempfile::tempdir().expect("temp dir");
        let mut json = steps_json(&steps, &["a", "b", "c", "d"]);
        json["tests"][0]["steps"][2]["selector"] = "#other".into();
        std::fs::write(dir.path().join("steps.json"), json.to_string()).expect("write");
        let err = read(dir.path(), &[&steps]).expect_err("other steps");
        assert!(err.contains("made from other traces"), "{err}");
        let fewer = &steps[..3];
        let json = steps_json(&steps, &["a", "b", "c", "d"]);
        std::fs::write(dir.path().join("steps.json"), json.to_string()).expect("write");
        assert!(read(dir.path(), &[fewer]).is_err());
    }

    #[test]
    fn markdown_becomes_plain_text() {
        assert_eq!(
            plain("Click the **+ New invoice** button."),
            "Click the + New invoice button."
        );
        assert_eq!(
            plain("Type “a\\*b \\<i\\>” in `#q`."),
            "Type “a*b <i>” in #q."
        );
    }
}
