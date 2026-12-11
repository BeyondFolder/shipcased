//! Reads a Playwright trace (`trace.zip`) into the ordered user steps of the test it
//! recorded (`docs/architecture.md`, steps 1 and 2).
//!
//! [`read_trace`] returns a [`Run`]: every library call with its timing, click point and
//! element box, the `test.step` titles around it, and the screencast frames. [`steps`] picks
//! the calls a user would do by hand (navigate, click, fill, …), writes a sentence for each,
//! attaches the checks that follow as "what you should see" lines, and picks the frame to
//! show for each.

mod locator;
mod read;
mod steps;
mod title;

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

pub use crate::locator::{By, Target};
pub use crate::steps::{ActionKind, Highlight, Step, steps};
pub use crate::title::TestTitle;

/// Reads one trace zip.
pub fn read_trace(path: &Path) -> Result<Run, TraceError> {
    read::read(path)
}

/// Finds the trace zips under `path`: the file itself, or every `trace*.zip` in a
/// Playwright `test-results/` directory, sorted by path.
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
    found.sort();
    Ok(found)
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
    pub viewport: Option<Size>,
    /// True when the zip holds the test runner's events (`test.trace`), which carry the
    /// `test.step` titles.
    pub has_runner_events: bool,
    /// Every library call, by start time.
    pub actions: Vec<Action>,
    /// Screencast frames, in the order they were recorded.
    pub frames: Vec<Frame>,
}

impl Run {
    /// The bytes of a frame's image (JPEG).
    pub fn frame_image(&self, frame: &Frame) -> Result<Vec<u8>, TraceError> {
        let mut zip = read::open(&self.source)?;
        read::entry(&mut zip, &frame.entry).ok_or_else(|| {
            TraceError::NotATrace(self.source.clone(), format!("missing {}", frame.entry))
        })
    }
}

/// One library call (`page.click`, `locator.fill`, an `expect`, …).
#[derive(Debug, Clone)]
pub struct Action {
    pub call_id: String,
    /// `Frame`, `Page`, `BrowserContext`, …
    pub class: String,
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
    /// The test runner's title for the call, e.g. `Click`, `Expect "toBeVisible"`.
    pub runner_title: Option<String>,
    /// The test runner's params, e.g. `{ "locator": "getByRole('button')", "expected": … }`.
    pub runner_params: Option<Value>,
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
    pub timestamp: f64,
    pub width: f64,
    pub height: f64,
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}
