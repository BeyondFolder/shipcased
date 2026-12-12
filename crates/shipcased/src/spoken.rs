//! A model writes a brisk video's narration: one spoken line per section (`docs/video.md`).
//! The video checks the answer ([`shipcased_video::Writer`]): keyed by section, it can't
//! add one, and a line that fails falls back to the section's title.
//!
//! Answers are cached next to the narration clips, by a hash of the model, the instructions
//! and the sections as recorded (not the guide's wording, which the guide's model writes anew
//! on each run), so a rerun of the same tests says the same words and their clips come from
//! the cache. The video's title is the guide's, model-written: its clip may be bought again.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::PathBuf;

use assertrust_judge::{Ask, Usage};
use serde_json::{Value, json};
use shipcased_video::{Section, Writer, write_cached};

/// What the model is told about its job.
pub const SYSTEM: &str = "\
You write the narration of a short product video for customers, support and sales people \
learning what shipped and how to use it. The video replays a recorded run of a web app, \
section by section. On screen, a caption names each click and field, and the picture shows \
it, so the narration doesn't have to.

For each section listed, write one spoken line, said over its steps:
- Conversational and plain, like a colleague showing the feature: say what the viewer gets \
or can do here, not which field, button or menu is used.
- One sentence, at most the number of words given for the section (never more than 15).
- Only what the steps and their checks show: don't name anything they don't, and don't \
promise results they don't show.
- The lines follow each other: don't repeat the video's title, the test's name or the line \
before. No filler openers (\"Now\", \"Let's\", \"Here\", \"Next\"), no greeting, no \
preamble, no closing call to action. A section that only opens a page needs only a few words.
- No test or code words (test, step, assertion, locator, selector), links, addresses, \
markup, @mentions or emoji.

Write in the language of the steps. Reply with JSON matching the schema: one entry per \
section listed, keyed by the number of its first step.";

/// The JSON schema of an answer.
pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "lines": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "section": { "type": "integer" },
                        "line": { "type": "string" },
                    },
                    "required": ["section", "line"],
                    "additionalProperties": false,
                },
            },
        },
        "required": ["lines"],
        "additionalProperties": false,
    })
}

/// What the model is shown: the video's title, then each test's sections with their steps.
pub fn prompt(title: &str, sections: &[Section]) -> String {
    let mut out = format!("# Video: {title}\n");
    let mut test = None;
    for section in sections {
        if test != Some(&section.test) {
            let _ = writeln!(out, "\n## {}", section.test);
            test = Some(&section.test);
        }
        let _ = writeln!(
            out,
            "\n### Section starting at step {}: {} (at most {} words)",
            section.key,
            section.heading.as_deref().unwrap_or("no title"),
            section.words
        );
        for step in &section.steps {
            let _ = writeln!(out, "- {step}");
        }
        for check in &section.checks {
            let _ = writeln!(out, "  You should see: {check}");
        }
    }
    let keys: Vec<String> = sections.iter().map(|s| s.key.to_string()).collect();
    let _ = writeln!(out, "\nAnswer with sections {}.", keys.join(", "));
    out
}

/// The `(section, line)` pairs of an answer.
fn parse(value: &Value) -> Result<Vec<(usize, String)>, String> {
    value["lines"]
        .as_array()
        .ok_or("the answer has no lines")?
        .iter()
        .map(|item| {
            let section = item["section"]
                .as_u64()
                .ok_or("a line has no section number")?;
            let line = item["line"].as_str().ok_or("a line has no text")?;
            Ok((section as usize, line.to_owned()))
        })
        .collect()
}

/// The model as a [`Writer`], with a cache of its answers.
pub struct ModelWriter<'a> {
    pub model: &'a dyn Ask,
    /// A directory for answers; `None` caches nothing.
    pub cache: Option<PathBuf>,
    /// What the answer cost, when the model was asked (not on a cache hit).
    pub usage: RefCell<Option<Usage>>,
}

impl ModelWriter<'_> {
    /// Where the answer for `sections` is cached: keyed on what was recorded, so a guide
    /// reworded by its model on a rerun still finds it.
    fn file(&self, sections: &[Section]) -> Option<PathBuf> {
        let dir = self.cache.as_ref()?;
        let mut hash = sha1_smol::Sha1::new();
        for part in [self.model.model(), SYSTEM] {
            hash.update(part.as_bytes());
            hash.update(&[0]);
        }
        for section in sections {
            let key = format!("{} {}\n{}", section.key, section.words, section.recorded);
            hash.update(key.as_bytes());
            hash.update(&[0]);
        }
        Some(dir.join(format!("{}.lines.json", hash.digest())))
    }
}

impl Writer for ModelWriter<'_> {
    fn lines(&self, title: &str, sections: &[Section]) -> Result<Vec<(usize, String)>, String> {
        let user = prompt(title, sections);
        let file = self.file(sections);
        if let Some(cached) = file
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|value| parse(&value).ok())
        {
            return Ok(cached);
        }
        let reply = self.model.ask(SYSTEM, &user, &schema())?;
        // Paid for, even when the answer can't be read.
        *self.usage.borrow_mut() = Some(reply.usage);
        let lines = parse(&reply.json)?;
        if let Some(file) = file {
            // An answer that can't be cached is still used.
            let _ = write_cached(&file, reply.json.to_string().as_bytes());
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use assertrust_judge::Reply;

    use super::*;

    struct Canned {
        answer: Value,
        asked: Cell<usize>,
    }

    impl Ask for Canned {
        fn model(&self) -> &str {
            "anthropic/canned"
        }

        fn ask(&self, system: &str, user: &str, schema: &Value) -> Result<Reply, String> {
            assert_eq!(system, SYSTEM);
            assert_eq!(schema, &super::schema());
            assert!(user.contains("Answer with sections 1, 3."), "{user}");
            self.asked.set(self.asked.get() + 1);
            Ok(Reply {
                json: self.answer.clone(),
                usage: Usage {
                    input_tokens: 400,
                    output_tokens: 60,
                    cost: Some(0.002),
                },
            })
        }
    }

    fn sections() -> Vec<Section> {
        vec![
            Section {
                key: 1,
                test: "Create an invoice".to_owned(),
                heading: Some("Start a new invoice".to_owned()),
                steps: vec!["Click the + New invoice button.".to_owned()],
                checks: vec!["The dialog is visible.".to_owned()],
                words: 6,
                recorded:
                    "Create an invoice\nStart a new invoice\nClick the **+ New invoice** button."
                        .to_owned(),
            },
            Section {
                key: 3,
                test: "Create an invoice".to_owned(),
                heading: None,
                steps: vec![
                    "Type “980” in the Amount field.".to_owned(),
                    "Click the Create invoice button.".to_owned(),
                ],
                checks: Vec::new(),
                words: 8,
                recorded: "Create an invoice\n\nType “980” in the **Amount** field.\nClick the \
                           **Create invoice** button."
                    .to_owned(),
            },
        ]
    }

    #[test]
    fn the_prompt_lists_each_section_with_its_steps_and_word_budget() {
        let prompt = prompt("Invoices", &sections());
        insta::assert_snapshot!(prompt);
    }

    #[test]
    fn the_answer_is_read_by_section_and_cached() {
        let dir = tempfile::tempdir().expect("temp dir");
        let model = Canned {
            answer: json!({ "lines": [
                { "section": 1, "line": "Start a fresh invoice." },
                { "section": 3, "line": "Add the amount and create it." },
            ]}),
            asked: Cell::new(0),
        };
        let writer = ModelWriter {
            model: &model,
            cache: Some(dir.path().to_owned()),
            usage: RefCell::default(),
        };
        let want = vec![
            (1, "Start a fresh invoice.".to_owned()),
            (3, "Add the amount and create it.".to_owned()),
        ];
        assert_eq!(writer.lines("Invoices", &sections()), Ok(want.clone()));
        assert!(writer.usage.borrow().is_some());
        let again = ModelWriter {
            model: &model,
            cache: Some(dir.path().to_owned()),
            usage: RefCell::default(),
        };
        assert_eq!(again.lines("Invoices", &sections()), Ok(want));
        assert_eq!(
            model.asked.get(),
            1,
            "the second answer came from the cache"
        );
        assert!(again.usage.borrow().is_none());
    }

    /// The guide's model rewords the title, headings and steps on every run; the lines are
    /// keyed on the recording, so the next run of unchanged tests buys nothing.
    #[test]
    fn a_reworded_guide_of_the_same_recording_reuses_the_lines() {
        let dir = tempfile::tempdir().expect("temp dir");
        let model = Canned {
            answer: json!({ "lines": [
                { "section": 1, "line": "Start a fresh invoice." },
                { "section": 3, "line": "Add the amount and create it." },
            ]}),
            asked: Cell::new(0),
        };
        let writer = |model| ModelWriter {
            model,
            cache: Some(dir.path().to_owned()),
            usage: RefCell::default(),
        };
        writer(&model).lines("Invoices", &sections()).unwrap();
        let mut reworded = sections();
        reworded[0].heading = Some("Begin an invoice".to_owned());
        reworded[1].steps[0] = "Enter “980” as the amount.".to_owned();
        writer(&model)
            .lines("Bill your customers", &reworded)
            .unwrap();
        assert_eq!(
            model.asked.get(),
            1,
            "the second answer came from the cache"
        );

        // A test that changed is asked again.
        let mut changed = sections();
        changed[1].recorded.push_str("\nPress **Enter**.");
        writer(&model).lines("Invoices", &changed).unwrap();
        assert_eq!(model.asked.get(), 2);
    }

    #[test]
    fn an_answer_without_lines_is_an_error() {
        let model = Canned {
            answer: json!({ "text": "Hello" }),
            asked: Cell::new(0),
        };
        let writer = ModelWriter {
            model: &model,
            cache: None,
            usage: RefCell::default(),
        };
        assert!(writer.lines("Invoices", &sections()).is_err());
    }
}
