//! Reads a Playwright trace (`trace.zip`) into the ordered user steps of the test it
//! recorded (`docs/architecture.md`, steps 1 and 2).
//!
//! [`read_trace`] returns a [`Run`]: every library call with its timing, click point and
//! element box, the `test.step` titles around it, and the screencast frames. [`steps`] picks
//! the calls a user would do by hand (navigate, click, fill, …), writes a sentence for each,
//! attaches the checks that follow as "what you should see" lines, and picks the frame to
//! show for each.

mod locator;
mod looks;
mod prose;
mod read;
mod snapshot;
mod steps;
mod title;
mod url;

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

pub use crate::locator::Target;
pub use crate::prose::markup;
pub use crate::snapshot::Element;
pub use crate::steps::{ActionKind, Highlight, Step, escape_markdown, key_label, steps};
pub use crate::title::{TestTitle, heading};

/// Reads one trace zip.
pub fn read_trace(path: &Path) -> Result<Run, TraceError> {
    read::read(path)
}

/// Finds the trace zips under `path`: the file itself, or every `trace*.zip` in a
/// Playwright `test-results/` directory, sorted by path. Of a test that was retried
/// (`<test>-retry1/`, `<test>-retry2/`, …), only the last attempt is kept.
pub fn find_traces(path: &Path) -> Result<Vec<PathBuf>, TraceError> {
    if path.is_file() {
        return Ok(vec![path.to_owned()]);
    }
    if !path.is_dir() {
        return Err(TraceError::Io(
            path.to_owned(),
            std::io::Error::new(std::io::ErrorKind::NotFound, "no such file or directory"),
        ));
    }
    let mut found = Vec::new();
    let mut pending = vec![path.to_owned()];
    while let Some(dir) = pending.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|err| TraceError::Io(dir.clone(), err))?;
        for entry in entries {
            let entry = entry.map_err(|err| TraceError::Io(dir.clone(), err))?;
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if path.is_dir() {
                pending.push(path);
            } else if name.starts_with("trace") && name.ends_with(".zip") {
                found.push(path);
            }
        }
    }
    // The last attempt of each test: the highest `-retryN` of the same folder name.
    let mut last: std::collections::BTreeMap<(PathBuf, String), (u32, PathBuf)> =
        Default::default();
    for path in found {
        let (key, retry) = attempt(&path);
        if last.get(&key).is_none_or(|(seen, _)| retry > *seen) {
            last.insert(key, (retry, path));
        }
    }
    let mut found: Vec<PathBuf> = last.into_values().map(|(_, path)| path).collect();
    found.sort();
    Ok(found)
}

/// A passing test with user steps, as the guide and the video use it.
pub struct Passing {
    pub run: Run,
    pub steps: Vec<Step>,
    /// The trace's path relative to the path searched, with `/` separators.
    pub label: String,
}

/// The passing tests under `path` (a trace zip or a `test-results/` directory), read the
/// same way for the guide and the video, so both have the same tests and steps. A trace
/// that can't be read, a failed test (its steps don't show a working flow) and a test with no
/// user steps (an API-only test) are left out, each with a warning. An error when there is no
/// trace at all.
pub fn passing_runs(
    path: &Path,
    base_url: Option<&str>,
    warnings: &mut Vec<String>,
) -> Result<Vec<Passing>, String> {
    let traces = find_traces(path).map_err(|err| err.to_string())?;
    if traces.is_empty() {
        return Err(format!(
            "no trace zips under {}. Run the tests with `trace: 'on'` in playwright.config.",
            path.display()
        ));
    }
    let mut runs = Vec::new();
    for source in &traces {
        let label = label(path, source);
        match read_trace(source) {
            Ok(run) => match &run.failure {
                Some(why) => warnings.push(format!(
                    "skipped {label}: the test failed ({why}), so its steps don't show a \
                     working flow"
                )),
                None => {
                    // The frames' pictures are looked at too, to pass over a page still
                    // changing (a dialog fading in) when a settled frame shows the step.
                    let steps = steps::steps_seen(&run, base_url, &mut looks::Looks::of(&run));
                    if steps.is_empty() {
                        warnings.push(format!("skipped {label}: it has no user steps"));
                    } else {
                        runs.push(Passing { run, steps, label });
                    }
                }
            },
            Err(err) => warnings.push(format!("skipped a trace: {err}")),
        }
    }
    Ok(runs)
}

/// The trace's path relative to `root`, with `/` separators, for stable output.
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

/// A trace's test, as its folder without `-retryN` and its file name, and the retry number.
fn attempt(path: &Path) -> ((PathBuf, String), u32) {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new(""));
    let folder = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some((test, n)) = folder.rsplit_once("-retry")
        && let Ok(n) = n.parse::<u32>()
    {
        return ((dir.with_file_name(test), name), n);
    }
    ((dir.to_owned(), name), 0)
}

/// Why a trace couldn't be read.
#[derive(Debug)]
pub enum TraceError {
    Io(PathBuf, std::io::Error),
    NotATrace(PathBuf, String),
}

impl fmt::Display for TraceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, err) => write!(f, "{}: {err}", path.display()),
            Self::NotATrace(path, why) => {
                write!(f, "{} is not a Playwright trace: {why}", path.display())
            }
        }
    }
}

impl std::error::Error for TraceError {}

/// Everything read from one trace zip.
#[derive(Debug, Default)]
pub struct Run {
    pub source: PathBuf,
    /// The trace's title, e.g. `invoices.spec.ts:3 › create an invoice`.
    pub title: Option<String>,
    /// The test, resolved from the title (see [`TestTitle`]).
    pub test: Option<TestTitle>,
    pub playwright_version: Option<String>,
    pub browser: Option<String>,
    pub base_url: Option<String>,
    /// Why the test failed: the test's own error in the test runner's events (`test.trace`),
    /// or, in a trace without them, a call's (an `expect` included). A call that threw inside
    /// a test that passed (the test caught it) is not a failure. A failed test's steps don't
    /// show a working flow.
    pub failure: Option<String>,
    /// True when the zip holds the test runner's events (`test.trace`), which carry the
    /// `test.step` titles.
    pub has_runner_events: bool,
    /// Every library call, by start time.
    pub actions: Vec<Action>,
    /// Screencast frames, in the order they were recorded.
    pub frames: Vec<Frame>,
}

impl Run {
    /// Opens the trace once to read its frames' images.
    pub fn frame_reader(&self) -> Result<FrameReader, TraceError> {
        Ok(FrameReader(read::open(&self.source)?))
    }
}

/// Reads frame images from an open trace zip.
pub struct FrameReader(read::Zip);

impl FrameReader {
    /// The bytes of a frame's image (JPEG or PNG), or `None` when the entry is missing.
    pub fn image(&mut self, frame: &Frame) -> Option<Vec<u8>> {
        read::entry(&mut self.0, &frame.entry)
    }
}

/// One library call (`page.click`, `locator.fill`, an `expect`, …).
#[derive(Debug, Clone)]
pub struct Action {
    pub call_id: String,
    /// `goto`, `click`, `fill`, `expect`, …
    pub method: String,
    pub params: Value,
    /// Monotonic milliseconds, the same clock as frame timestamps.
    pub start: f64,
    pub end: Option<f64>,
    /// Where a click landed, in CSS pixels of the viewport.
    pub point: Option<Point>,
    /// The element's box when the input happened, in CSS pixels.
    pub bbox: Option<Rect>,
    pub error: Option<String>,
    /// The `test.step` titles around the call, outermost first.
    pub group: Vec<String>,
    /// The test runner's params, e.g. `{ "locator": "getByRole('button')", "expected": … }`.
    pub runner_params: Option<Value>,
    /// The call's title, when the trace gives one: `Evaluate` for the element lookup of a
    /// `locator.evaluate`.
    pub title: Option<String>,
    /// The element the call acted on, from its DOM snapshot.
    pub element: Option<Element>,
    pub(crate) context: usize,
    /// Position in its context's event file of the input event (or of `before` when there
    /// is none): frames recorded before it show the page as the user acts.
    pub(crate) input_pos: usize,
    pub(crate) has_input: bool,
}

/// One screencast frame.
#[derive(Debug, Clone)]
pub struct Frame {
    /// The zip entry holding the JPEG.
    pub entry: String,
    /// When the tracer received the frame, in monotonic milliseconds (the clock of
    /// [`Action::start`]). The page was painted a few milliseconds earlier.
    pub timestamp: f64,
    /// The viewport's width when it was recorded, in CSS pixels (the image is often
    /// smaller): points and boxes are scaled by image width ÷ this.
    pub width: f64,
    pub(crate) context: usize,
    pub(crate) pos: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
