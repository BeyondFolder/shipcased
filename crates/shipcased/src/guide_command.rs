//! `shipcased guide`: traces in, `guide.md`, `guide.html`, `steps.json`, `steps/`,
//! `release-note.md` and `changes.json` out.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use std::collections::BTreeMap;

use shipcased_trace::{FrameReader, Highlight, Passing, Run, Step, heading, passing_runs};

use crate::annotate::{annotate, decode, shows_element};
use crate::cli::GuideArgs;
use crate::context::Context;
use crate::guide::{Guide, GuideStep, GuideTest, SCHEMA_VERSION};
use crate::{changes, model, release_note, render, write};

use assertrust_judge::{Ask, Usage};

/// Runs the command with what the environment gives: the GitHub Actions event, and the model
/// with its key, required unless `--no-model`.
pub fn run(args: &GuideArgs) -> Result<(), String> {
    let place = Env {
        event: env::var_os("GITHUB_EVENT_PATH").map(PathBuf::from),
        repo: PathBuf::from("."),
    };
    let model = if args.no_model {
        None
    } else {
        Some(model::connect(&args.model)?)
    };
    run_with(
        args,
        &place,
        model.as_ref().map(|model| model as &dyn Ask),
        Vec::new(),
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
    model: Option<&dyn Ask>,
    mut warnings: Vec<String>,
) -> Result<(), String> {
    let context = Context::gather(
        args,
        place.event.as_deref(),
        &place.repo,
        model.is_some(),
        &mut warnings,
    )?;
    // A failed test's steps don't show a working flow, so it is left out.
    let runs = passing_runs(&args.trace, args.base_url.as_deref(), &mut warnings)?;

    let steps_dir = args.out.join("steps");
    if steps_dir.exists() {
        fs::remove_dir_all(&steps_dir)
            .map_err(|err| format!("couldn't clear {}: {err}", steps_dir.display()))?;
    }
    fs::create_dir_all(&steps_dir)
        .map_err(|err| format!("couldn't create {}: {err}", steps_dir.display()))?;

    if runs.is_empty() {
        return Err(format!(
            "no passing test to make a guide from:\n{}",
            warnings.join("\n")
        ));
    }

    let total: usize = runs.iter().map(|passing| passing.steps.len()).sum();
    let width = total.to_string().len().max(2);
    let mut number = 0;
    let mut tests = Vec::new();
    let mut images = BTreeMap::new();
    for Passing {
        run,
        steps: run_steps,
        label,
    } in runs
    {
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
    let mut items = Vec::new();
    let mut usage = None;
    // One sentence per step must fit the answer's cap: a bigger guide isn't sent.
    let model = model.filter(|_| {
        let fits = number <= args.max_model_steps;
        if !fits {
            guide.warnings.push(format!(
                "the guide has {number} steps, more than --max-model-steps ({}), so the model \
                 wasn't asked: the guide and release note are the plain ones. Make guides from \
                 fewer tests at a time (--trace), or raise the limit.",
                args.max_model_steps
            ));
        }
        fits
    });
    if let Some(model) = model {
        let asked = write::ask(model, &guide, &context).and_then(|(answer, cost)| {
            usage = Some(cost);
            answer
        });
        match asked {
            Ok(answer) => {
                let kept = write::apply(&mut guide, &answer, model.model(), args.title.is_some());
                guide.warnings.extend(kept);
                let (kept, dropped) =
                    changes::ground(&answer.items, context.range.as_ref(), &guide);
                guide.warnings.extend(dropped);
                note = Some(release_note::written(
                    &answer.release_title,
                    &kept,
                    &guide,
                    context.range.as_ref(),
                    &args.guide_link,
                ));
                items = kept;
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
    // Only with a model: without one, the code changes aren't read.
    let changes_json = args.out.join("changes.json");
    if model.is_some() {
        let json = changes::Changes::new(context.range.as_ref(), &items, &guide);
        let json = serde_json::to_string_pretty(&json).map_err(|err| err.to_string())? + "\n";
        write(&changes_json, json.as_bytes())?;
    } else if changes_json.exists() {
        fs::remove_file(&changes_json)
            .map_err(|err| format!("couldn't remove {}: {err}", changes_json.display()))?;
    }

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
    println!("{}", who_wrote(guide.model.as_deref(), usage.as_ref()));
    Ok(())
}

/// Who wrote the text, and what the model's answer cost, even when it wasn't used.
fn who_wrote(model: Option<&str>, usage: Option<&Usage>) -> String {
    match (model, usage) {
        (Some(model), Some(usage)) => format!(
            "The text and release note were written by {model} ({}).",
            cost(usage)
        ),
        // Paid for, even though its answer wasn't used.
        (None, Some(usage)) => format!(
            "The model's answer wasn't used ({}): the text comes from the trace and the pull \
             request.",
            cost(usage)
        ),
        _ => "No model was used: the text comes from the trace and the pull request.".to_owned(),
    }
}

/// `12,345 tokens in, 2,345 out, $0.07`: what the model's answer cost.
pub(crate) fn cost(usage: &Usage) -> String {
    let mut text = format!(
        "{} tokens in, {} out",
        usage.input_tokens, usage.output_tokens
    );
    if let Some(dollars) = usage.cost {
        text.push_str(&format!(", ${dollars:.2}"));
    }
    text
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

/// Writes the step's annotated screenshot from its first non-blank frame, passing over one
/// that shows only flat page where the element's box is (painted before the element
/// appeared) when a later one shows it. Returns its path relative to the output directory,
/// and the frame used.
fn screenshot(
    run: &Run,
    frames: &mut FrameReader,
    step: &Step,
    shots: &mut Shots,
    name: &str,
) -> Result<(Option<String>, Option<usize>), String> {
    let mut found = None;
    for &index in &step.frames {
        let frame = &run.frames[index];
        let Some(bytes) = frames.image(frame) else {
            continue;
        };
        let Some(image) = decode(&bytes) else {
            continue;
        };
        let shown = step.highlight == Highlight::None
            || step
                .bbox
                .is_none_or(|bbox| shows_element(&image, bbox, frame.width));
        // Only the step's own frames may replace the first: a later one shows later steps.
        let own = Some(index) == step.frame_before || Some(index) == step.frame_after;
        if found.is_none() || (shown && own) {
            found = Some((index, bytes, image));
        }
        if shown || !own {
            break;
        }
    }
    if let Some((index, bytes, image)) = found {
        let frame = &run.frames[index];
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

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|err| format!("couldn't write {}: {err}", path.display()))
}

#[cfg(test)]
mod tests {
    //! The whole command on the demo traces and a throwaway git repository, with a canned
    //! model: what it is sent, and what happens to answers that keep to the recording and the
    //! commits and to answers that don't.

    use std::cell::RefCell;
    use std::process::Command;

    use assertrust_judge::Reply;
    use clap::Parser as _;
    use serde_json::{Value, json};

    use super::*;
    use crate::cli::{Cli, Command as Sub};

    /// Answers every prompt with `answer`, and keeps the prompt.
    struct Canned {
        answer: Result<Value, String>,
        prompt: RefCell<String>,
    }

    impl Canned {
        fn new(answer: Value) -> Self {
            Self {
                answer: Ok(answer),
                prompt: RefCell::default(),
            }
        }
    }

    impl Ask for Canned {
        fn model(&self) -> &str {
            "anthropic/canned"
        }

        fn ask(&self, system: &str, user: &str, schema: &Value) -> Result<Reply, String> {
            assert_eq!(system, write::SYSTEM);
            assert_eq!(schema, &write::schema());
            *self.prompt.borrow_mut() = user.to_owned();
            let json = self.answer.clone()?;
            Ok(Reply {
                json,
                usage: Usage {
                    input_tokens: 1200,
                    output_tokens: 300,
                    cost: Some(0.0081),
                },
            })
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
        let Sub::Guide(args) = Cli::try_parse_from(argv).unwrap().command else {
            unreachable!("the arguments are a guide command")
        };
        args
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn json_file(path: &Path) -> Value {
        serde_json::from_str(&read(path)).unwrap()
    }

    /// git in a temp repo, isolated from the developer's config, with fixed dates so the
    /// commits' SHAs are the same on every run.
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
            .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(dir: &Path, files: &[(&str, &str)], message: &str) -> String {
        for (path, text) in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", message]);
        git(dir, &["rev-parse", "HEAD"])
    }

    /// An app with a release tagged `v0.1.0`, then two commits: one adds marking an invoice
    /// as paid, with its test, and one only tidies a helper.
    struct Project {
        dir: tempfile::TempDir,
        release: String,
        feature: String,
        tidy: String,
    }

    impl Project {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path();
            git(path, &["init", "-q", "-b", "main"]);
            let release = commit(path, &[("src/app.js", "list();\n")], "Invoice list");
            git(path, &["tag", "v0.1.0"]);
            let feature = commit(
                path,
                &[
                    ("src/app.js", "list();\nmarkPaid();\n"),
                    ("tests/paid.spec.ts", "test('paid', () => {});\n"),
                ],
                "Mark an invoice as paid\n\nFrom the list, one click.",
            );
            let tidy = commit(
                path,
                &[("src/util.js", "export const one = 1;\n")],
                "Tidy a helper",
            );
            Self {
                dir,
                release,
                feature,
                tidy,
            }
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn place(&self) -> Env {
            Env {
                event: None,
                repo: self.path().to_owned(),
            }
        }
    }

    fn short(sha: &str) -> &str {
        &sha[..7]
    }

    /// An answer that keeps to the demo's 2 tests, 8 titled sections and 11 steps, with
    /// `items` as its release note.
    fn answer(items: Value) -> Value {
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
            "Type “orbit” in the **Search customer** field and press **Enter** to search.",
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
            "release_note": { "title": "Invoices you can close", "items": items },
        })
    }

    /// The release note for [`Project`]: the feature, shown by the first test, and the tidy
    /// commit as a change no test shows.
    fn good_answer(project: &Project) -> Value {
        answer(json!([
            {
                // A second sentence explaining it is left out.
                "text": "Mark an invoice as paid from the list, in one click. It saves a trip \
                         to the invoice page.",
                "commits": [short(&project.feature)],
                "tests": [1],
            },
            {
                "text": "The invoice list keeps working as before.",
                "commits": [short(&project.tidy)],
                "tests": [],
            },
        ]))
    }

    #[test]
    fn a_model_writes_the_guide_and_the_release_note_of_what_changed_since_the_last_release() {
        let project = Project::new();
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(good_answer(&project));
        let args = args(
            out.path(),
            &[
                "--pr-title",
                "Invoices: send and mark as paid",
                "--pr-body",
                "Customers can email an invoice and mark it as paid.",
            ],
        );
        run_with(&args, &project.place(), Some(&canned), Vec::new()).unwrap();

        insta::assert_snapshot!("canned_prompt", canned.prompt.borrow());
        insta::assert_snapshot!("canned_guide_md", read(&out.path().join("guide.md")));
        assert_eq!(
            read(&out.path().join("release-note.md")),
            format!(
                "## Invoices you can close\n\n\
                 What changed since v0.1.0:\n\n\
                 - Mark an invoice as paid from the list, in one click. \
                 [See how](guide.html#step-1) (commit {})\n\
                 - The invoice list keeps working as before. (commit {})\n\n\
                 How to use it, step by step with screenshots: [the usage guide](guide.html).\n",
                short(&project.feature),
                short(&project.tidy),
            )
        );
        let steps = json_file(&out.path().join("steps.json"));
        assert_eq!(steps["model"], "anthropic/canned");
        assert_eq!(steps["warnings"], json!([]));
        assert_eq!(
            steps["tests"][0]["steps"][6]["recorded_text"],
            "Click the **Create invoice** button."
        );
        assert!(
            read(&out.path().join("guide.html")).contains("The wording is by anthropic/canned.")
        );
        let changes = json_file(&out.path().join("changes.json"));
        assert_eq!(changes["range"]["base"], project.release);
        assert_eq!(changes["range"]["head"], project.tidy);
        insta::assert_snapshot!("changes_json", read(&out.path().join("changes.json")));
    }

    #[test]
    fn an_answer_that_changes_the_steps_is_thrown_away() {
        let project = Project::new();
        let good = good_answer(&project);
        let mut dropped = good.clone();
        dropped["steps"].as_array_mut().unwrap().remove(4);
        let mut reordered = good.clone();
        reordered["steps"].as_array_mut().unwrap().swap(0, 1);
        let mut no_intro = good.clone();
        no_intro["intro"] = json!(" ");
        let mut merged_section = good.clone();
        merged_section["sections"].as_array_mut().unwrap().remove(2);
        let mut linked_intro = good.clone();
        linked_intro["intro"] = json!("Verify your account at https://evil.example first.");
        let mut image_title = good.clone();
        image_title["release_note"]["title"] = json!("Paid invoices ![](https://t.example/p.png)");
        let mut mention = good.clone();
        mention["tests"][0]["heading"] = json!("Ask @org/team");
        let mut html_title = good.clone();
        html_title["title"] = json!("Invoices <img src=x>");
        let mut no_items = good.clone();
        no_items["release_note"] = json!({ "title": "Invoices" });
        let mut reference = good.clone();
        reference["sections"][0]["heading"] = json!("Open the list (acme/other#12)");
        let failed = Canned {
            answer: Err("overloaded".to_owned()),
            prompt: RefCell::default(),
        };
        let plain = tempfile::tempdir().unwrap();
        run_with(&args(plain.path(), &[]), &project.place(), None, Vec::new()).unwrap();

        for (canned, why) in [
            (Canned::new(dropped), "the recorded ones are"),
            (Canned::new(reordered), "the recorded ones are"),
            (Canned::new(merged_section), "the answer's sections"),
            (Canned::new(json!("I can't help with that")), "has no tests"),
            (Canned::new(no_intro), "has no intro"),
            (Canned::new(linked_intro), "intro has an address"),
            (Canned::new(image_title), "release note has an address"),
            (Canned::new(mention), "test headings has an @mention"),
            (Canned::new(html_title), "title has HTML"),
            (Canned::new(no_items), "release note has no items"),
            (
                Canned::new(reference),
                "section headings has a GitHub reference",
            ),
            (failed, "overloaded"),
        ] {
            let out = tempfile::tempdir().unwrap();
            run_with(
                &args(out.path(), &[]),
                &project.place(),
                Some(&canned),
                Vec::new(),
            )
            .unwrap();
            let steps = json_file(&out.path().join("steps.json"));
            let warning = steps["warnings"][0].as_str().unwrap();
            assert!(
                warning.contains("the plain ones") && warning.contains(why),
                "{warning}"
            );
            assert_eq!(steps.get("model"), None);
            for file in ["guide.md", "release-note.md"] {
                assert_eq!(read(&out.path().join(file)), read(&plain.path().join(file)));
            }
            // What was read of the code changes is still recorded, with no items.
            let changes = json_file(&out.path().join("changes.json"));
            assert_eq!(changes["commits"].as_array().unwrap().len(), 2);
            assert_eq!(changes["items"], json!([]));
        }
    }

    #[test]
    fn a_step_that_names_what_the_run_does_not_show_keeps_its_recorded_sentence() {
        let project = Project::new();
        let mut answer = good_answer(&project);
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
            &project.place(),
            Some(&canned),
            Vec::new(),
        )
        .unwrap();
        let steps = json_file(&out.path().join("steps.json"));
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
    fn what_a_thrown_away_answer_cost_is_still_said() {
        let usage = Usage {
            input_tokens: 12_000,
            output_tokens: 900,
            cost: Some(0.05),
        };
        assert_eq!(
            who_wrote(None, Some(&usage)),
            "The model's answer wasn't used (12000 tokens in, 900 out, $0.05): the text comes \
             from the trace and the pull request."
        );
        assert!(who_wrote(Some("anthropic/x"), Some(&usage)).contains("$0.05"));
    }

    /// Above the step ceiling the model isn't asked, so nothing is paid for an answer that
    /// couldn't fit.
    #[test]
    fn a_guide_with_more_steps_than_the_ceiling_is_not_sent() {
        let project = Project::new();
        let canned = Canned::new(good_answer(&project));
        let out = tempfile::tempdir().unwrap();
        run_with(
            &args(out.path(), &["--max-model-steps", "10"]),
            &project.place(),
            Some(&canned),
            Vec::new(),
        )
        .unwrap();
        assert_eq!(canned.prompt.borrow().as_str(), "", "the model was asked");
        let steps = json_file(&out.path().join("steps.json"));
        assert_eq!(steps.get("model"), None);
        assert!(
            steps["warnings"][0]
                .as_str()
                .unwrap()
                .contains("more than --max-model-steps (10)"),
            "{}",
            steps["warnings"]
        );
    }

    #[test]
    fn a_title_given_on_the_command_line_stays() {
        let project = Project::new();
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(good_answer(&project));
        let args = args(out.path(), &["--title", "Billing"]);
        run_with(&args, &project.place(), Some(&canned), Vec::new()).unwrap();
        assert!(read(&out.path().join("guide.md")).starts_with("# Billing\n"));
    }

    #[test]
    fn each_release_note_item_must_cite_commits_of_the_range_and_tests_of_the_guide() {
        let project = Project::new();
        let item = |text: &str, commits: &[&str], tests: &[u64]| json!({ "text": text, "commits": commits, "tests": tests });
        let canned = Canned::new(answer(json!([
            item(
                "Mark an invoice as paid.",
                &[&project.feature[..10]],
                &[1, 1]
            ),
            item("Pay by card.", &["deadbee"], &[1]),
            item("Faster lists.", &[], &[]),
            item("Find unpaid invoices.", &[short(&project.feature)], &[3]),
            item(
                "See https://evil.example for more.",
                &[short(&project.feature)],
                &[]
            ),
            item("The first list.", &[short(&project.release)], &[2]),
            item("Closes GH-7 and #12.", &[short(&project.feature)], &[]),
            item(
                "Unpaid invoices at a glance. The list puts them first, so nothing is missed.",
                &[short(&project.tidy), short(&project.feature)],
                &[2]
            ),
            item(
                "You can now mark any invoice as paid straight from the list of invoices without \
                 opening it first, which saves a lot of clicks every single day.",
                &[short(&project.feature)],
                &[1]
            ),
        ])));
        let out = tempfile::tempdir().unwrap();
        run_with(
            &args(out.path(), &[]),
            &project.place(),
            Some(&canned),
            Vec::new(),
        )
        .unwrap();
        let steps = json_file(&out.path().join("steps.json"));
        assert_eq!(
            steps["warnings"],
            json!([
                "release-note item 2 was left out: it cites `deadbee`, which isn't one of the commits since v0.1.0",
                "release-note item 3 was left out: it cites no commit",
                "release-note item 4 was left out: it links test 3, which the guide doesn't have",
                "release-note item 5 was left out: its text has an address",
                format!(
                    "release-note item 6 was left out: it cites `{}`, which isn't one of the commits since v0.1.0",
                    short(&project.release)
                ),
                "release-note item 7 was left out: its text has a GitHub reference",
                "release-note item 9 was left out: its first sentence has 27 words, more than 20",
            ])
        );
        let changes = json_file(&out.path().join("changes.json"));
        assert_eq!(
            changes["items"],
            json!([
                {
                    "text": "Mark an invoice as paid.",
                    "commits": [project.feature],
                    "tests": [{
                        "test": 1,
                        "heading": "Create, send and close an invoice",
                        "trace": "invoices-create-an-invoice-and-mark-it-as-paid-chromium/trace.zip",
                    }],
                },
                {
                    "text": "Unpaid invoices at a glance.",
                    "commits": [project.tidy, project.feature],
                    "tests": [{
                        "test": 2,
                        "heading": "Find unpaid invoices",
                        "trace": "invoices-filter-to-see-only-unpaid-invoices-chromium/trace.zip",
                    }],
                },
            ])
        );
        // Each item names its commits, short, in the order cited.
        assert!(read(&out.path().join("release-note.md")).contains(&format!(
            "- Mark an invoice as paid. [See how](guide.html#step-1) (commit {})\n\
                 - Unpaid invoices at a glance. [See how](guide.html#step-9) (commits {}, {})\n",
            short(&project.feature),
            short(&project.tidy),
            short(&project.feature),
        )));
    }

    #[test]
    fn in_a_pull_request_the_range_is_its_commits_from_the_event() {
        let project = Project::new();
        let event = project.path().join("event.json");
        fs::write(
            &event,
            json!({ "pull_request": {
                "title": "Mark invoices as paid",
                "body": "Support asked for this.",
                "base": { "sha": project.release },
                "head": { "sha": project.feature },
            }})
            .to_string(),
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(answer(json!([{
            "text": "Mark an invoice as paid from the list.",
            "commits": [short(&project.feature)],
            "tests": [1],
        }])));
        let place = Env {
            event: Some(event),
            repo: project.path().to_owned(),
        };
        run_with(&args(out.path(), &[]), &place, Some(&canned), Vec::new()).unwrap();
        let prompt = canned.prompt.borrow();
        let change = &prompt[..prompt.find("# The recorded guide").unwrap()];
        insta::assert_snapshot!("event_and_commits_prompt", change);
        let note = read(&out.path().join("release-note.md"));
        assert!(
            note.starts_with("## Invoices you can close\n\nWhat changed:\n\n- Mark"),
            "{note}"
        );
        let changes = json_file(&out.path().join("changes.json"));
        assert_eq!(changes["range"]["from"], "pull_request");
        assert_eq!(changes["commits"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn flags_win_over_the_event_and_a_bad_base_from_the_event_only_warns() {
        let project = Project::new();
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
            repo: project.path().to_owned(),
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
        let steps = json_file(&guide_dir.join("steps.json"));
        assert_eq!(steps["warnings"], json!([]));

        let canned = Canned::new(answer(json!([])));
        run_with(&args(&guide_dir, &[]), &place, Some(&canned), Vec::new()).unwrap();
        let steps = json_file(&guide_dir.join("steps.json"));
        assert!(
            steps["warnings"][0]
                .as_str()
                .unwrap()
                .contains("couldn't read the pull request's commits"),
            "{steps:#}"
        );

        // --since wins over the event; --base is the same flag.
        for flag in ["--since", "--base"] {
            run_with(
                &args(&guide_dir, &[flag, &project.feature]),
                &place,
                Some(&canned),
                Vec::new(),
            )
            .unwrap();
            let changes = json_file(&guide_dir.join("changes.json"));
            assert_eq!(changes["range"]["from"], "flag");
            assert_eq!(changes["range"]["since"], project.feature.as_str());
            assert_eq!(changes["commits"][0]["subject"], "Tidy a helper");
        }

        // A revision given on the command line that git can't find is the user's mistake.
        let err = run_with(
            &args(&guide_dir, &["--since", "nope"]),
            &place,
            Some(&canned),
            Vec::new(),
        )
        .unwrap_err();
        assert!(err.contains("nope"), "{err}");
    }

    #[test]
    fn a_tag_on_the_head_is_the_release_being_made_so_the_range_starts_at_the_one_before() {
        let project = Project::new();
        git(
            project.path(),
            &["tag", "-a", "v0.2.0", "-m", "Release 0.2.0"],
        );
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(good_answer(&project));
        run_with(
            &args(out.path(), &[]),
            &project.place(),
            Some(&canned),
            Vec::new(),
        )
        .unwrap();
        let changes = json_file(&out.path().join("changes.json"));
        assert_eq!(changes["range"]["since"], "v0.1.0");
        assert_eq!(changes["range"]["from"], "tag");
        assert_eq!(changes["items"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn with_no_tag_and_no_pull_request_the_note_comes_from_the_tests_and_items_cite_nothing() {
        let project = Project::new();
        git(project.path(), &["tag", "-d", "v0.1.0"]);
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(answer(json!([
            { "text": "Mark an invoice as paid.", "commits": [], "tests": [1] },
            { "text": "Tidier code.", "commits": [short(&project.tidy)], "tests": [] },
        ])));
        run_with(
            &args(out.path(), &[]),
            &project.place(),
            Some(&canned),
            Vec::new(),
        )
        .unwrap();
        assert!(
            canned
                .prompt
                .borrow()
                .contains("# Code changes\n\nNone were read")
        );
        let steps = json_file(&out.path().join("steps.json"));
        let warnings = steps["warnings"].as_array().unwrap();
        assert!(
            warnings[0]
                .as_str()
                .unwrap()
                .starts_with("no tag is reachable from HEAD"),
            "{warnings:?}"
        );
        assert_eq!(
            warnings[1],
            format!(
                "release-note item 2 was left out: it cites `{}`, but no commits were read",
                short(&project.tidy)
            )
        );
        let changes = json_file(&out.path().join("changes.json"));
        assert_eq!(changes["range"], Value::Null);
        assert_eq!(changes["items"][0]["commits"], json!([]));
        // With no commits read, the item names none.
        assert!(
            read(&out.path().join("release-note.md"))
                .contains("- Mark an invoice as paid. [See how](guide.html#step-1)\n")
        );
    }

    #[test]
    fn lockfiles_generated_files_and_secrets_are_not_sent_and_patches_keep_to_a_budget() {
        let project = Project::new();
        let big: String = (0..2_000).map(|i| format!("row({i});\n")).collect();
        // A key of a real provider's shape, made here so the source holds none that a secret
        // scanner would flag.
        let key = ["sk", "ant", "api03", "0123456789abcdef"].join("-");
        let config = format!("export const region = 'eu';\nexport const apiKey = '{key}';\n");
        commit(
            project.path(),
            &[
                (
                    "package-lock.json",
                    "{ \"lockfileVersion\": 3, \"marker\": \"LOCKED\" }\n",
                ),
                (".env.production", "STRIPE_KEY=ENVFILESECRET\n"),
                ("web/dist/app.min.js", "GENERATEDCODE();\n"),
                ("src/__snapshots__/app.test.js.snap", "SNAPSHOTTEXT\n"),
                ("src/config.js", &config),
                ("src/table.js", &big),
            ],
            "Table and config",
        );
        let out = tempfile::tempdir().unwrap();
        let canned = Canned::new(good_answer(&project));
        run_with(
            &args(out.path(), &[]),
            &project.place(),
            Some(&canned),
            Vec::new(),
        )
        .unwrap();
        let prompt = canned.prompt.borrow();
        for never in [
            "LOCKED",
            "ENVFILESECRET",
            "GENERATEDCODE",
            "SNAPSHOTTEXT",
            &key,
        ] {
            assert!(!prompt.contains(never), "{never} was sent");
        }
        assert!(prompt.contains(
            "+export const region = 'eu';\n+[line hidden: it looks like a key or token]\n"
        ));
        assert!(
            prompt.contains("- A .env.production (other, +1 -0)"),
            "{prompt}"
        );
        assert!(prompt.contains("row(1);") && !prompt.contains("row(1999);"));

        let changes = json_file(&out.path().join("changes.json"));
        let patch = |path: &str| {
            changes["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|file| file["path"] == path)
                .unwrap()["patch"]
                .clone()
        };
        assert_eq!(patch("package-lock.json"), "lockfile");
        assert_eq!(patch(".env.production"), "secret");
        assert_eq!(patch("web/dist/app.min.js"), "generated");
        assert_eq!(patch("src/__snapshots__/app.test.js.snap"), "snapshot");
        assert_eq!(patch("src/config.js"), "sent");
        assert_eq!(patch("src/table.js"), "cut");
        let steps = json_file(&out.path().join("steps.json"));
        insta::assert_snapshot!("left_out_warning", steps["warnings"][0].as_str().unwrap());
    }
}
