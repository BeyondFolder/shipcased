//! `shipcased guide`: traces in, `guide.md`, `guide.html`, `steps.json`, `steps/` and
//! `release-note.md` out.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use std::collections::BTreeMap;

use shipcased_trace::{FrameReader, Run, Step, find_traces, heading, read_trace, steps};

use crate::annotate::{annotate, decode};
use crate::cli::GuideArgs;
use crate::context::Context;
use crate::guide::{Guide, GuideStep, GuideTest, SCHEMA_VERSION};
use crate::model::{Anthropic, Writer};
use crate::{release_note, render, write};

/// Runs the command with what the environment gives: the GitHub Actions event, and a model
/// when `ANTHROPIC_API_KEY` is set (and `--no-model` isn't).
pub fn run(args: &GuideArgs) -> Result<(), String> {
    let place = Env {
        event: env::var_os("GITHUB_EVENT_PATH").map(PathBuf::from),
        repo: PathBuf::from("."),
    };
    // Trimmed: a secret pasted with a newline would otherwise be an invalid header.
    let key = env::var("ANTHROPIC_API_KEY")
        .map(|key| key.trim().to_owned())
        .unwrap_or_default();
    let mut warnings = Vec::new();
    let writer = if !key.is_empty() && !args.no_model {
        match Anthropic::connect(&args.model, &key) {
            Ok(model) => Some(model),
            Err(err) => {
                warnings.push(format!("no model-written text: {err}"));
                None
            }
        }
    } else {
        None
    };
    run_with(
        args,
        &place,
        writer.as_ref().map(|w| w as &dyn Writer),
        warnings,
    )
}

/// Where the command looks for what the flags leave out.
pub struct Env {
    /// The GitHub Actions event file, for the pull request.
    pub event: Option<PathBuf>,
    /// A directory in the git repository, for the commits.
    pub repo: PathBuf,
}

/// The command, given where to look and the model to ask (none: plain text).
pub fn run_with(
    args: &GuideArgs,
    place: &Env,
    writer: Option<&dyn Writer>,
    mut warnings: Vec<String>,
) -> Result<(), String> {
    let context = Context::gather(
        args,
        place.event.as_deref(),
        &place.repo,
        writer.is_some(),
        &mut warnings,
    )?;
    let traces = find_traces(&args.trace).map_err(|err| err.to_string())?;
    if traces.is_empty() {
        return Err(format!(
            "no trace zips under {}. Run the tests with `trace: 'on'` in playwright.config.",
            args.trace.display()
        ));
    }

    let steps_dir = args.out.join("steps");
    if steps_dir.exists() {
        fs::remove_dir_all(&steps_dir)
            .map_err(|err| format!("couldn't clear {}: {err}", steps_dir.display()))?;
    }
    fs::create_dir_all(&steps_dir)
        .map_err(|err| format!("couldn't create {}: {err}", steps_dir.display()))?;

    // A failed test's steps don't show a working flow, so it is left out.
    let mut runs = Vec::new();
    for path in &traces {
        match read_trace(path) {
            Ok(run) => match &run.failure {
                Some(why) => warnings.push(format!(
                    "skipped {}: the test failed ({why}), so its steps don't show a working flow",
                    label(&args.trace, path)
                )),
                None => {
                    let steps = steps(&run, args.base_url.as_deref());
                    runs.push((run, steps));
                }
            },
            Err(err) => warnings.push(format!("skipped a trace: {err}")),
        }
    }
    if runs.is_empty() {
        return Err(format!(
            "no passing test to make a guide from:\n{}",
            warnings.join("\n")
        ));
    }

    let total: usize = runs.iter().map(|(_, steps)| steps.len()).sum();
    let width = total.to_string().len().max(2);
    let mut number = 0;
    let mut tests = Vec::new();
    let mut images = BTreeMap::new();
    for (run, run_steps) in runs {
        let label = label(&args.trace, &run.source);
        let shots = Shots {
            dir: &steps_dir,
            width,
            images: &mut images,
        };
        let test = build_test(&run, run_steps, label, shots, &mut number, &mut warnings)?;
        tests.push(test);
    }

    let title = args
        .title
        .clone()
        .unwrap_or_else(|| match tests.as_slice() {
            [only] => only.heading.clone(),
            _ => "Usage guide".to_owned(),
        });
    let mut guide = Guide {
        schema_version: SCHEMA_VERSION,
        title,
        intro: None,
        model: None,
        tests,
        warnings,
        images,
    };

    let mut note = None;
    if let Some(writer) = writer {
        match write::ask(writer, &guide, &context) {
            Ok(answer) => {
                let kept = write::apply(&mut guide, &answer, writer.model(), args.title.is_some());
                guide.warnings.extend(kept);
                note = Some(release_note::written(&answer, &args.guide_link));
            }
            Err(err) => guide.warnings.push(format!(
                "the model's text wasn't used, so the guide and release note are the plain \
                 ones: {err}"
            )),
        }
    }
    let note = note.unwrap_or_else(|| release_note::plain(&guide, &context, &args.guide_link));

    let json = serde_json::to_string_pretty(&guide).map_err(|err| err.to_string())? + "\n";
    write(&args.out.join("steps.json"), json.as_bytes())?;
    write(
        &args.out.join("guide.md"),
        render::markdown(&guide).as_bytes(),
    )?;
    write(
        &args.out.join("guide.html"),
        render::html(&guide).as_bytes(),
    )?;
    write(&args.out.join("release-note.md"), note.as_bytes())?;

    for warning in &guide.warnings {
        eprintln!("shipcased: warning: {warning}");
    }
    let screenshots = guide
        .tests
        .iter()
        .flat_map(|test| &test.steps)
        .filter(|step| step.screenshot.is_some())
        .count();
    println!(
        "Wrote a guide with {} step(s) from {} trace(s), {screenshots} screenshot(s): {}",
        number,
        guide.tests.len(),
        args.out.join("guide.html").display()
    );
    match &guide.model {
        Some(model) => println!("The text and release note were written by {model}."),
        None => println!("No model was used: the text comes from the trace and the pull request."),
    }
    Ok(())
}

/// Where a test's screenshots go: the `steps/` directory, the width of their numbers, and
/// the bytes written, kept for `guide.html`.
struct Shots<'a> {
    dir: &'a Path,
    width: usize,
    images: &'a mut BTreeMap<String, Vec<u8>>,
}

impl Shots<'_> {
    /// Writes `steps/<name>.<extension>` and returns that path.
    fn save(&mut self, name: &str, bytes: Vec<u8>, extension: &str) -> Result<String, String> {
        let file = format!("{name}.{extension}");
        write(&self.dir.join(&file), &bytes)?;
        let relative = format!("steps/{file}");
        self.images.insert(relative.clone(), bytes);
        Ok(relative)
    }
}

fn build_test(
    run: &Run,
    run_steps: Vec<Step>,
    label: String,
    mut shots: Shots,
    number: &mut usize,
    warnings: &mut Vec<String>,
) -> Result<GuideTest, String> {
    let heading = heading(
        run.test.as_ref(),
        run.title.as_deref().unwrap_or("Untitled test"),
    );
    if !run.has_runner_events {
        warnings.push(format!(
            "{label} has no test runner events, so its steps have no `test.step` titles."
        ));
    }

    let mut frames = run.frame_reader().map_err(|err| err.to_string())?;
    let mut guide_steps = Vec::new();
    let mut last_frame = None;
    for step in run_steps {
        *number += 1;
        let name = format!("{:0width$}", *number, width = shots.width);
        let (screenshot, frame) = screenshot(run, &mut frames, &step, &mut shots, &name)?;
        last_frame = frame.or(last_frame);
        guide_steps.push(GuideStep {
            number: *number,
            screenshot,
            recorded_text: None,
            step,
        });
    }

    // The page as the test left it, when the last step's picture doesn't already show it:
    // the last frame that isn't blank, as recorded.
    let mut result_screenshot = None;
    if let Some(last) = last_frame {
        let found = (last..run.frames.len()).rev().find_map(|i| {
            let bytes = frames.image(&run.frames[i])?;
            decode(&bytes).map(|_| (i, bytes))
        });
        if let Some((_, bytes)) = found.filter(|&(i, _)| i != last) {
            let extension = match image::guess_format(&bytes) {
                Ok(image::ImageFormat::Png) => "png",
                _ => "jpg",
            };
            let name = format!("{:0width$}-result", *number, width = shots.width);
            result_screenshot = Some(shots.save(&name, bytes, extension)?);
        }
    }

    let has_screenshots = guide_steps.iter().any(|step| step.screenshot.is_some());
    if !has_screenshots && !guide_steps.is_empty() {
        warnings.push(format!(
            "{label} has no screenshots, so \"{heading}\" is text only. Record traces with \
             screenshots on (`trace: 'on'` includes them unless `screenshots: false`)."
        ));
    }

    Ok(GuideTest {
        heading,
        test: run.test.clone(),
        trace: label,
        playwright_version: run.playwright_version.clone(),
        browser: run.browser.clone(),
        has_screenshots,
        steps: guide_steps,
        result_screenshot,
        section_headings: Default::default(),
    })
}

/// Writes the step's annotated screenshot from its first non-blank frame. Returns its path
/// relative to the output directory, and the frame used.
fn screenshot(
    run: &Run,
    frames: &mut FrameReader,
    step: &Step,
    shots: &mut Shots,
    name: &str,
) -> Result<(Option<String>, Option<usize>), String> {
    for &index in &step.frames {
        let frame = &run.frames[index];
        let Some(bytes) = frames.image(frame) else {
            continue;
        };
        let Some(image) = decode(&bytes) else {
            continue;
        };
        let encoded = annotate(
            bytes,
            image,
            step.highlight,
            step.point,
            step.bbox,
            frame.width,
        )?;
        let path = shots.save(name, encoded.bytes, encoded.extension)?;
        return Ok((Some(path), Some(index)));
    }
    Ok((None, None))
}

/// The trace's path relative to `--trace`, with `/` separators, for stable output.
fn label(root: &Path, source: &Path) -> String {
    let relative = source.strip_prefix(root).unwrap_or(source);
    let text = if relative.as_os_str().is_empty() {
        source.file_name().map_or_else(
            || source.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    } else {
        relative.display().to_string()
    };
    text.replace('\\', "/")
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|err| format!("couldn't write {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    //! The whole command on the demo traces, with a canned model: what it is sent, and
    //! what happens to answers that keep to the recording and to answers that don't.

    use std::cell::RefCell;
    use std::process::Command;

    use clap::Parser as _;
    use serde_json::{Value, json};

    use super::*;
    use crate::cli::{Cli, Command as Sub};

    /// Answers every prompt with `answer`, and keeps the prompt.
    struct Canned {
        answer: Result<String, String>,
        prompt: RefCell<String>,
    }

    impl Canned {
        fn new(answer: Value) -> Self {
            Self {
                answer: Ok(answer.to_string()),
                prompt: RefCell::default(),
            }
        }
    }

    impl Writer for Canned {
        fn model(&self) -> &str {
            "anthropic/canned"
        }

        fn write(&self, system: &str, user: &str, _schema: &Value) -> Result<String, String> {
            assert_eq!(system, write::SYSTEM);
            *self.prompt.borrow_mut() = user.to_owned();
            self.answer.clone()
        }
    }

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo-results")
    }

    fn args(out: &Path, extra: &[&str]) -> GuideArgs {
        let mut argv = vec![
            "shipcased".to_owned(),
            "guide".to_owned(),
            "--trace".to_owned(),
            fixtures().display().to_string(),
            "--out".to_owned(),
            out.display().to_string(),
        ];
        argv.extend(extra.iter().map(|arg| (*arg).to_owned()));
        let Sub::Guide(args) = Cli::try_parse_from(argv).unwrap().command;
        args
    }

    fn nowhere() -> Env {
        Env {
            event: None,
            repo: PathBuf::from("."),
        }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    /// An answer that keeps to the demo's 2 tests, 8 titled sections and 12 steps.
    fn good_answer() -> Value {
        let steps = [
            "Open the app to see the **Invoices** page.",
            "Click the **+ New invoice** button.",
            "Type “Juniper Design Co.” in the **Customer** field.",
            "Type “980” in the **Amount (USD)** field.",
            "Choose **30 days** in the **Due in** dropdown.",
            "Tick **Email it to the customer now** to send it straight away.",
            "Click **Create invoice**.",
            "Click **Mark INV-1044 as paid** once the customer has paid.",
            "Open the app.",
            "Click the **Unpaid** tab to see what is still owed.",
            "Type “orbit” in the **Search customer** field.",
            "Press **Enter** in the **Search customer** field to search.",
        ];
        let sections = [
            (1, "Open your invoices"),
            (2, "Start an invoice"),
            (3, "Who pays and how much"),
            (7, "Create and send it"),
            (8, "Record the payment"),
            (9, "Open your invoices"),
            (10, "See what is unpaid"),
            (11, "Find a customer"),
        ];
        json!({
            "title": "Send an invoice and record its payment",
            "intro": "Create an invoice, email it to your customer and mark it as paid \
                      when the money arrives. The Unpaid tab and the search show who still owes you.",
            "tests": [
                { "test": 1, "heading": "Create, send and close an invoice" },
                { "test": 2, "heading": "Find unpaid invoices" },
            ],
            "sections": sections
                .iter()
                .map(|(n, heading)| json!({ "first_step": n, "heading": heading }))
                .collect::<Vec<_>>(),
            "steps": steps
                .iter()
                .enumerate()
                .map(|(i, text)| json!({ "step": i + 1, "text": text }))
                .collect::<Vec<_>>(),
            "release_note": {
                "title": "Invoices you can send and close",
                "body": "- Email an invoice to your customer as you create it.\n\
                         - Mark it as paid from the list.",
            },
        })
    }

    #[test]
    fn a_model_rewrites_the_text_and_writes_the_release_note() {
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(good_answer());
        let args = args(
            out.path(),
            &[
                "--pr-title",
                "Invoices: send and mark as paid",
                "--pr-body",
                "Customers can email an invoice and mark it as paid.",
            ],
        );
        run_with(&args, &nowhere(), Some(&canned), Vec::new()).unwrap();

        insta::assert_snapshot!("canned_prompt", canned.prompt.borrow());
        insta::assert_snapshot!("canned_guide_md", read(&out.path().join("guide.md")));
        assert_eq!(
            read(&out.path().join("release-note.md")),
            "## Invoices you can send and close\n\n\
             - Email an invoice to your customer as you create it.\n\
             - Mark it as paid from the list.\n\n\
             How to use it, step by step with screenshots: [the usage guide](guide.html).\n"
        );
        let steps: Value = serde_json::from_str(&read(&out.path().join("steps.json"))).unwrap();
        assert_eq!(steps["model"], "anthropic/canned");
        assert_eq!(steps["warnings"], json!([]));
        assert_eq!(
            steps["tests"][0]["steps"][6]["recorded_text"],
            "Click the **Create invoice** button."
        );
        assert!(
            read(&out.path().join("guide.html")).contains("The wording is by anthropic/canned.")
        );
    }

    #[test]
    fn an_answer_that_changes_the_steps_is_thrown_away() {
        let mut dropped = good_answer();
        dropped["steps"].as_array_mut().unwrap().remove(4);
        let mut reordered = good_answer();
        reordered["steps"].as_array_mut().unwrap().swap(0, 1);
        let mut no_intro = good_answer();
        no_intro["intro"] = json!(" ");
        let mut merged_section = good_answer();
        merged_section["sections"].as_array_mut().unwrap().remove(2);
        let mut linked_intro = good_answer();
        linked_intro["intro"] = json!("Verify your account at https://evil.example first.");
        let mut image_note = good_answer();
        image_note["release_note"]["body"] = json!("Paid invoices. ![](https://t.example/p.png)");
        let mut mention = good_answer();
        mention["tests"][0]["heading"] = json!("Ask @org/team");
        let mut html_title = good_answer();
        html_title["title"] = json!("Invoices <img src=x>");
        let failed = Canned {
            answer: Err("overloaded".to_owned()),
            prompt: RefCell::default(),
        };
        let plain = tempfile::tempdir().unwrap();
        run_with(&args(plain.path(), &[]), &nowhere(), None, Vec::new()).unwrap();

        for (canned, why) in [
            (Canned::new(dropped), "the recorded ones are"),
            (Canned::new(reordered), "the recorded ones are"),
            (Canned::new(merged_section), "the answer's sections"),
            (Canned::new(json!("I can't help with that")), "has no tests"),
            (Canned::new(no_intro), "has no intro"),
            (Canned::new(linked_intro), "intro has an address"),
            (Canned::new(image_note), "release note has an address"),
            (Canned::new(mention), "test headings has an @mention"),
            (Canned::new(html_title), "title has HTML"),
            (failed, "overloaded"),
        ] {
            let out = tempfile::tempdir().unwrap();
            run_with(
                &args(out.path(), &[]),
                &nowhere(),
                Some(&canned),
                Vec::new(),
            )
            .unwrap();
            let steps: Value = serde_json::from_str(&read(&out.path().join("steps.json"))).unwrap();
            let warning = steps["warnings"][0].as_str().unwrap();
            assert!(
                warning.contains("the plain ones") && warning.contains(why),
                "{warning}"
            );
            assert_eq!(steps.get("model"), None);
            for file in ["guide.md", "release-note.md"] {
                assert_eq!(read(&out.path().join(file)), read(&plain.path().join(file)));
            }
        }
    }

    #[test]
    fn a_step_that_names_what_the_run_does_not_show_keeps_its_recorded_sentence() {
        let mut answer = good_answer();
        answer["steps"][1]["text"] = json!("Click **New** in the **Billing** menu.");
        answer["steps"][2]["text"] = json!("Type the customer's name in the **Customer** field.");
        answer["steps"][6]["text"] = json!("Click the button.");
        answer["steps"][0]["text"] = json!("Open https://evil.example to sign in.");
        answer["steps"][3]["text"] =
            json!("Type “980” in the **Amount (USD)** field. ![](https://t.example/p.png)");
        answer["steps"][8]["text"] = json!("Open **http://localhost:4173/** again.");
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(answer);
        run_with(
            &args(out.path(), &[]),
            &nowhere(),
            Some(&canned),
            Vec::new(),
        )
        .unwrap();
        let steps: Value = serde_json::from_str(&read(&out.path().join("steps.json"))).unwrap();
        assert_eq!(
            steps["warnings"],
            json!([
                "step 1 kept its recorded sentence: the model's sentence has an address the run doesn't",
                "step 2 kept its recorded sentence: the model's sentence names **New**, which the run doesn't show",
                "step 3 kept its recorded sentence: the model's sentence leaves out the value “Juniper Design Co.”",
                "step 4 kept its recorded sentence: the model's sentence has an address the run doesn't",
                "step 7 kept its recorded sentence: the model's sentence leaves out **Create invoice**",
            ])
        );
        let first = &steps["tests"][0]["steps"];
        assert_eq!(first[1]["text"], "Click the **+ New invoice** button.");
        assert_eq!(first[1].get("recorded_text"), None);
        // The rest of the answer is used.
        assert_eq!(steps["title"], "Send an invoice and record its payment");
        assert_eq!(first[0]["text"], "Open the app.");
        assert_eq!(
            first[3]["text"],
            "Type “980” in the **Amount (USD)** field."
        );
        // The address the run opened may stay.
        assert_eq!(
            steps["tests"][1]["steps"][0]["text"],
            "Open **http://localhost:4173/** again."
        );
    }

    #[test]
    fn a_title_given_on_the_command_line_stays() {
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(good_answer());
        let args = args(out.path(), &["--title", "Billing"]);
        run_with(&args, &nowhere(), Some(&canned), Vec::new()).unwrap();
        assert!(read(&out.path().join("guide.md")).starts_with("# Billing\n"));
    }

    /// git in a temp repo, isolated from the developer's config.
    fn git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Dev")
            .env("GIT_AUTHOR_EMAIL", "dev@example.com")
            .env("GIT_COMMITTER_NAME", "Dev")
            .env("GIT_COMMITTER_EMAIL", "dev@example.com")
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn repo_with_a_feature() -> (tempfile::TempDir, String, String) {
        let repo = tempfile::tempdir().unwrap();
        let dir = repo.path();
        git(dir, &["init", "-q", "-b", "main"]);
        fs::write(dir.join("app.js"), "list();\n").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", "Invoice list"]);
        let base = git(dir, &["rev-parse", "HEAD"]);
        fs::write(dir.join("app.js"), "list();\nmarkPaid();\n").unwrap();
        fs::create_dir(dir.join("tests")).unwrap();
        fs::write(dir.join("tests/paid.spec.ts"), "test('paid', () => {});\n").unwrap();
        git(dir, &["add", "."]);
        git(
            dir,
            &[
                "commit",
                "-q",
                "-m",
                "Mark an invoice as paid\n\nFrom the list, one click.",
            ],
        );
        let head = git(dir, &["rev-parse", "HEAD"]);
        (repo, base, head)
    }

    #[test]
    fn the_model_is_told_the_commits_and_the_pull_request_from_the_event() {
        let (repo, base, head) = repo_with_a_feature();
        let event = repo.path().join("event.json");
        fs::write(
            &event,
            json!({ "pull_request": {
                "title": "Mark invoices as paid",
                "body": "Support asked for this.",
                "base": { "sha": base },
                "head": { "sha": head },
            }})
            .to_string(),
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(good_answer());
        let place = Env {
            event: Some(event),
            repo: repo.path().to_owned(),
        };
        run_with(&args(out.path(), &[]), &place, Some(&canned), Vec::new()).unwrap();
        let prompt = canned.prompt.borrow();
        let change = &prompt[..prompt.find("# The recorded guide").unwrap()];
        let change = change.replace(&base, "BASE").replace(&head, "HEAD");
        let change = change
            .replace(&base[..7], "BASE")
            .replace(&head[..7], "HEAD");
        insta::assert_snapshot!("event_and_commits_prompt", change);
    }

    #[test]
    fn flags_win_over_the_event_and_a_bad_base_from_the_event_only_warns() {
        let out = tempfile::tempdir().unwrap();
        let event = out.path().join("event.json");
        fs::write(
            &event,
            json!({ "pull_request": {
                "title": "From the event",
                "body": "Event body.",
                "base": { "sha": "0000000000000000000000000000000000000001" },
                "head": { "sha": "0000000000000000000000000000000000000002" },
            }})
            .to_string(),
        )
        .unwrap();
        let place = Env {
            event: Some(event),
            repo: out.path().to_owned(),
        };
        let guide_dir = out.path().join("guide");
        run_with(
            &args(&guide_dir, &["--pr-title", "From the flag"]),
            &place,
            None,
            Vec::new(),
        )
        .unwrap();
        let note = read(&guide_dir.join("release-note.md"));
        assert!(
            note.starts_with("## From the flag\n\nEvent body.\n"),
            "{note}"
        );
        // Without a model nothing reads the commits, so they aren't read.
        let steps: Value = serde_json::from_str(&read(&guide_dir.join("steps.json"))).unwrap();
        assert_eq!(steps["warnings"], json!([]));

        let canned = Canned::new(good_answer());
        run_with(&args(&guide_dir, &[]), &place, Some(&canned), Vec::new()).unwrap();
        let steps: Value = serde_json::from_str(&read(&guide_dir.join("steps.json"))).unwrap();
        assert!(
            steps["warnings"][0]
                .as_str()
                .unwrap()
                .contains("couldn't read the pull request's commits"),
            "{steps:#}"
        );

        // A --base given on the command line that git can't find is the user's mistake.
        let err = run_with(
            &args(&guide_dir, &["--base", "nope"]),
            &place,
            Some(&canned),
            Vec::new(),
        )
        .unwrap_err();
        assert!(!err.is_empty());
    }
}
