//! `shipcased guide`: traces in, `guide.md`, `guide.html`, `steps.json` and `steps/` out.

use std::fs;
use std::path::Path;

use shipcased_trace::{Run, Step, find_traces, read_trace, steps};

use crate::annotate::{annotate, is_blank};
use crate::cli::GuideArgs;
use crate::guide::{Guide, GuideStep, GuideTest, SCHEMA_VERSION, heading};
use crate::render;

pub fn run(args: &GuideArgs) -> Result<(), String> {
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

    let mut warnings = Vec::new();
    let mut runs = Vec::new();
    for path in &traces {
        match read_trace(path) {
            Ok(run) => runs.push(run),
            Err(err) => warnings.push(format!("skipped a trace: {err}")),
        }
    }
    if runs.is_empty() {
        return Err(warnings.join("\n"));
    }

    let total: usize = runs.iter().map(|run| steps(run).len()).sum();
    let width = total.to_string().len().max(2);
    let mut number = 0;
    let mut tests = Vec::new();
    for run in &runs {
        let label = label(&args.trace, &run.source);
        let test = build_test(run, label, &steps_dir, width, &mut number, &mut warnings)?;
        tests.push(test);
    }

    let title = args
        .title
        .clone()
        .unwrap_or_else(|| match tests.as_slice() {
            [only] => only.heading.clone(),
            _ => "Usage guide".to_owned(),
        });
    let guide = Guide {
        schema_version: SCHEMA_VERSION,
        title,
        tests,
        warnings,
    };

    let json = serde_json::to_string_pretty(&guide).map_err(|err| err.to_string())? + "\n";
    write(&args.out.join("steps.json"), json.as_bytes())?;
    write(
        &args.out.join("guide.md"),
        render::markdown(&guide).as_bytes(),
    )?;
    write(
        &args.out.join("guide.html"),
        render::html(&guide, &args.out)?.as_bytes(),
    )?;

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
    Ok(())
}

fn build_test(
    run: &Run,
    label: String,
    steps_dir: &Path,
    width: usize,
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

    let mut guide_steps = Vec::new();
    let mut last_frame = None;
    for step in steps(run) {
        *number += 1;
        let name = format!("{:0width$}", *number);
        let (screenshot, frame) = screenshot(run, &step, steps_dir, &name)?;
        last_frame = frame.or(last_frame);
        guide_steps.push(GuideStep {
            number: *number,
            screenshot,
            step,
        });
    }

    // The page as the test left it, when the last step's picture doesn't already show it.
    let mut result_screenshot = None;
    if let Some(last) = last_frame {
        let context_last = run
            .frames
            .iter()
            .enumerate()
            .rev()
            .map(|(i, _)| i)
            .find(|&i| i >= last && frame_bytes(run, i).is_some_and(|b| !is_blank(&b)));
        if let Some(i) = context_last.filter(|&i| i != last)
            && let Some(bytes) = frame_bytes(run, i)
        {
            let encoded = annotate(&bytes, shipcased_trace::Highlight::None, None, None, None)?;
            let name = format!("{:0width$}-result.{}", *number, encoded.extension);
            write(&steps_dir.join(&name), &encoded.bytes)?;
            result_screenshot = Some(format!("steps/{name}"));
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
    })
}

fn frame_bytes(run: &Run, index: usize) -> Option<Vec<u8>> {
    run.frame_image(&run.frames[index]).ok()
}

/// Writes the step's annotated screenshot from its first non-blank frame. Returns its path
/// relative to the output directory, and the frame used.
fn screenshot(
    run: &Run,
    step: &Step,
    steps_dir: &Path,
    name: &str,
) -> Result<(Option<String>, Option<usize>), String> {
    for &index in &step.frames {
        let Some(bytes) = frame_bytes(run, index) else {
            continue;
        };
        if is_blank(&bytes) {
            continue;
        }
        let encoded = annotate(&bytes, step.highlight, step.point, step.bbox, run.viewport)?;
        let file = format!("{name}.{}", encoded.extension);
        write(&steps_dir.join(&file), &encoded.bytes)?;
        return Ok((Some(format!("steps/{file}")), Some(index)));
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
