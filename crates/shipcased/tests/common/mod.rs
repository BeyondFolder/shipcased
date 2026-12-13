//! Test harness: runs the built `shipcased` binary on the fixture traces.
//!
//! The fixtures in `tests/fixtures/demo-results/` are real Playwright 1.66 traces of the
//! demo app's two tests (`examples/demo-app`), copied from its `test-results/`. They were
//! recorded from a copy of the demo app in a neutral temp folder, so the absolute paths
//! inside them name no developer machine. Regenerate them the same way when the demo app
//! changes, then review the snapshots.

// Each test file uses a different subset of these helpers.
#![allow(dead_code)]

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The built binary. Cargo sets this variable for integration tests.
const BINARY: &str = env!("CARGO_BIN_EXE_shipcased");

/// The result of running the binary.
#[derive(Debug)]
pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// A Playwright `test-results/` directory with two traces.
pub fn demo_results() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/demo-results")
}

/// The trace of the first demo test: create an invoice and mark it as paid.
pub fn create_invoice_trace() -> PathBuf {
    demo_results().join("invoices-create-an-invoice-and-mark-it-as-paid-chromium/trace.zip")
}

/// What shipcased reads from the environment: cleared, so a developer's key or a CI
/// event never reaches a test.
const ENV: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "ANTHROPIC_BASE_URL",
    "SHIPCASED_MODEL",
    "GITHUB_EVENT_PATH",
];

/// Runs `shipcased` with `args`.
pub fn shipcased(args: &[&str]) -> Run {
    shipcased_with(args, &[])
}

/// Runs `shipcased` with `args` and the environment variables `env`.
pub fn shipcased_with(args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut command = Command::new(BINARY);
    // Outside any git repository, so the code changes shipcased looks for with a model are
    // never this repository's.
    command.args(args).current_dir(std::env::temp_dir());
    for name in ENV {
        command.env_remove(name);
    }
    command.envs(env.iter().copied());
    let output = command.output().expect("run shipcased");
    Run {
        code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// Runs `shipcased guide --no-model --trace <trace> --out <out>` and checks it succeeded.
pub fn guide(trace: &Path, out: &Path) -> Run {
    let run = shipcased(&[
        "guide",
        "--no-model",
        "--trace",
        trace.to_str().expect("utf-8 path"),
        "--out",
        out.to_str().expect("utf-8 path"),
    ]);
    assert_eq!(run.code, 0, "shipcased failed: {run:#?}");
    run
}

pub fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// Copies the trace zip at `from` to `to`, leaving out the entries `drop` matches: a way to
/// get a trace without screenshots or without the test runner's events.
pub fn copy_trace_without(from: &Path, to: &Path, drop: impl Fn(&str) -> bool) {
    edit_trace(from, to, |name, bytes| (!drop(name)).then_some(bytes));
}

/// Copies the trace zip at `from` to `to`, each entry through `edit` (`None` leaves it out).
pub fn edit_trace(from: &Path, to: &Path, edit: impl Fn(&str, Vec<u8>) -> Option<Vec<u8>>) {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).expect("create the copy's folder");
    }
    let mut source = zip::ZipArchive::new(File::open(from).expect("open fixture")).expect("zip");
    let mut target = zip::ZipWriter::new(File::create(to).expect("create trace copy"));
    let options = zip::write::SimpleFileOptions::default();
    for i in 0..source.len() {
        let mut entry = source.by_index(i).expect("zip entry");
        let name = entry.name().expect("utf-8 entry name").into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).expect("read zip entry");
        let Some(bytes) = edit(&name, bytes) else {
            continue;
        };
        target.start_file(name, options).expect("start entry");
        target.write_all(&bytes).expect("write entry");
    }
    target.finish().expect("finish zip");
}

/// Replaces `from` with `to` in an entry of the library's events (`1-trace.trace`), and
/// checks it was there.
pub fn in_events(name: &str, bytes: Vec<u8>, from: &str, to: &str) -> Vec<u8> {
    if name != "1-trace.trace" {
        return bytes;
    }
    let text = String::from_utf8(bytes).expect("utf-8 events");
    assert!(text.contains(from), "{from} isn't in the events");
    text.replace(from, to).into_bytes()
}

/// Replaces `from` with `to` in the test runner's events (`test.trace`), and checks it was
/// there.
pub fn in_runner_events(name: &str, bytes: Vec<u8>, from: &str, to: &str) -> Vec<u8> {
    if name != "test.trace" {
        return bytes;
    }
    let text = String::from_utf8(bytes).expect("utf-8 events");
    assert!(text.contains(from), "{from} isn't in the runner's events");
    text.replace(from, to).into_bytes()
}

/// Adds the test's own error to the test runner's events (`test.trace`), as Playwright does
/// for every way a test fails (`testInfo._failWithError`).
pub fn with_test_error(name: &str, mut bytes: Vec<u8>, message: &str) -> Vec<u8> {
    if name == "test.trace" {
        let event = serde_json::json!({ "type": "error", "message": message });
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        bytes.extend_from_slice(format!("{event}\n").as_bytes());
    }
    bytes
}
