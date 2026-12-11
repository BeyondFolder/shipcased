//! Reading a trace zip: the test runner's events, each browser context's events, and the
//! screencast frames (`docs/architecture.md`, "The trace format").

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use serde_json::Value;
use zip::ZipArchive;

use crate::{Action, Frame, Point, Rect, Run, TraceError, title};

pub(crate) type Zip = ZipArchive<BufReader<File>>;

pub(crate) fn open(path: &Path) -> Result<Zip, TraceError> {
    let file = File::open(path).map_err(|err| TraceError::Io(path.to_owned(), err))?;
    ZipArchive::new(BufReader::new(file))
        .map_err(|err| TraceError::NotATrace(path.to_owned(), err.to_string()))
}

/// The most an entry may hold. A real trace's largest entry, its event file, is a few MB;
/// a crafted zip can declare or inflate to gigabytes.
const MAX_ENTRY: u64 = 256 * 1024 * 1024;

/// An entry's bytes, or `None` when it is missing, unreadable or larger than [`MAX_ENTRY`].
pub(crate) fn entry(zip: &mut Zip, name: &str) -> Option<Vec<u8>> {
    let file = zip.by_name(name).ok()?;
    if file.size() > MAX_ENTRY {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(file.size()).unwrap_or(0));
    file.take(MAX_ENTRY + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_ENTRY).then_some(bytes)
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = Value> + '_ {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
        .filter_map(|line| serde_json::from_slice(line).ok())
}

/// One call in the test runner's own trace (`test.trace`): a `test.step`, a hook, a
/// fixture, an API call or an `expect`. Library calls share its `callId`.
struct RunnerCall {
    parent: Option<String>,
    method: String,
    title: String,
    params: Value,
}

pub(crate) fn read(path: &Path) -> Result<Run, TraceError> {
    let mut zip = open(path)?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .map(std::borrow::Cow::into_owned)
        .collect();

    let mut context_files: Vec<&String> = names
        .iter()
        .filter(|name| !name.contains('/') && name.ends_with(".trace") && *name != "test.trace")
        .collect();
    if context_files.is_empty() {
        return Err(TraceError::NotATrace(
            path.to_owned(),
            "no `*.trace` event files inside".to_owned(),
        ));
    }
    context_files.sort();

    let runner_bytes = entry(&mut zip, "test.trace");
    let runner = runner_bytes.as_deref().map(runner_calls);
    let mut run = Run {
        source: path.to_owned(),
        has_runner_events: runner.is_some(),
        failure: runner_bytes.as_deref().and_then(runner_failure),
        ..Run::default()
    };
    let mut stack_files = Vec::new();

    for (context, name) in context_files.into_iter().enumerate() {
        let Some(bytes) = entry(&mut zip, name) else {
            continue;
        };
        read_context(&bytes, context, runner.as_ref(), &mut run);
        let stacks = name.trim_end_matches(".trace").to_owned() + ".stacks";
        if let Some(bytes) = entry(&mut zip, &stacks)
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
        {
            for file in value["files"].as_array().into_iter().flatten() {
                if let Some(file) = file.as_str() {
                    stack_files.push(file.to_owned());
                }
            }
        }
    }
    run.actions.sort_by(|a, b| a.start.total_cmp(&b.start));
    if run.failure.is_none() {
        run.failure = run.actions.iter().find_map(|action| action.error.clone());
    }

    let sources: Vec<String> = names
        .iter()
        .filter(|name| name.starts_with("src/"))
        .cloned()
        .collect();
    run.test = run.title.as_deref().map(|raw| {
        title::resolve(raw, &stack_files, &sources, |name| {
            entry(&mut zip, name).and_then(|bytes| String::from_utf8(bytes).ok())
        })
    });
    Ok(run)
}

/// The first error the test runner recorded: a failed call or step, or the test's own error.
fn runner_failure(bytes: &[u8]) -> Option<String> {
    lines(bytes).find_map(|event| match event["type"].as_str() {
        Some("error") => error_message(&event),
        Some("after") => error_message(&event["error"]),
        _ => None,
    })
}

fn runner_calls(bytes: &[u8]) -> HashMap<String, RunnerCall> {
    let mut calls = HashMap::new();
    for event in lines(bytes) {
        if event["type"] != "before" {
            continue;
        }
        let Some(id) = event["callId"].as_str() else {
            continue;
        };
        calls.insert(
            id.to_owned(),
            RunnerCall {
                parent: event["parentId"].as_str().map(str::to_owned),
                method: event["method"].as_str().unwrap_or_default().to_owned(),
                title: event["title"].as_str().unwrap_or_default().to_owned(),
                params: event["params"].clone(),
            },
        );
    }
    calls
}

/// The `test.step` titles around a call, outermost first. A call in a hook gets the hook's
/// title ("Before Hooks") when no step is closer. The walk stops after [`MAX_DEPTH`]
/// parents, so a `parentId` cycle in a broken trace can't loop forever.
fn group(id: &str, runner: &HashMap<String, RunnerCall>) -> Vec<String> {
    const MAX_DEPTH: usize = 64;
    let mut path = Vec::new();
    let mut hook = None;
    let mut current = runner.get(id).and_then(|call| call.parent.as_deref());
    for _ in 0..MAX_DEPTH {
        let Some(parent_id) = current else { break };
        let Some(parent) = runner.get(parent_id) else {
            break;
        };
        match parent.method.as_str() {
            "test.step" => path.push(parent.title.clone()),
            "hook" if hook.is_none() => hook = Some(parent.title.clone()),
            _ => {}
        }
        current = parent.parent.as_deref();
    }
    if path.is_empty()
        && let Some(hook) = hook
    {
        path.push(hook);
    }
    path.reverse();
    path
}

fn read_context(
    bytes: &[u8],
    context: usize,
    runner: Option<&HashMap<String, RunnerCall>>,
    run: &mut Run,
) {
    let mut index: HashMap<String, usize> = HashMap::new();
    for (pos, event) in lines(bytes).enumerate() {
        match event["type"].as_str().unwrap_or_default() {
            "context-options" => {
                run.playwright_version = run
                    .playwright_version
                    .take()
                    .or_else(|| event["playwrightVersion"].as_str().map(str::to_owned));
                run.browser = run.browser.take().or_else(|| {
                    event["browserName"]
                        .as_str()
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                });
                run.title = run
                    .title
                    .take()
                    .or_else(|| event["title"].as_str().map(str::to_owned));
                let options = &event["options"];
                run.base_url = run
                    .base_url
                    .take()
                    .or_else(|| options["baseURL"].as_str().map(str::to_owned));
            }
            "before" => {
                let Some(id) = event["callId"].as_str() else {
                    continue;
                };
                let action = Action {
                    call_id: id.to_owned(),
                    method: event["method"].as_str().unwrap_or_default().to_owned(),
                    params: event["params"].clone(),
                    start: event["startTime"].as_f64().unwrap_or_default(),
                    end: None,
                    point: None,
                    bbox: None,
                    error: None,
                    group: runner.map(|calls| group(id, calls)).unwrap_or_default(),
                    runner_params: runner
                        .and_then(|calls| calls.get(id))
                        .map(|call| call.params.clone()),
                    context,
                    input_pos: pos,
                    has_input: false,
                };
                index.insert(id.to_owned(), run.actions.len());
                run.actions.push(action);
            }
            "input" => {
                let Some(&i) = event["callId"].as_str().and_then(|id| index.get(id)) else {
                    continue;
                };
                let action = &mut run.actions[i];
                action.point = point(&event["point"]);
                action.bbox = rect(&event["box"]);
                action.input_pos = pos;
                action.has_input = true;
            }
            "after" => {
                let Some(&i) = event["callId"].as_str().and_then(|id| index.get(id)) else {
                    continue;
                };
                let action = &mut run.actions[i];
                action.end = event["endTime"].as_f64();
                action.error = error_message(&event["error"]);
                // Older versions put the point on `after`.
                if action.point.is_none() {
                    action.point = point(&event["point"]);
                }
            }
            "screencast-frame" => {
                // Recent versions store frames under `screencast/` and name them in `file`;
                // older ones keep them in `resources/` by sha1.
                let entry = event["file"].as_str().map(str::to_owned).or_else(|| {
                    event["sha1"]
                        .as_str()
                        .map(|sha1| format!("resources/{sha1}"))
                });
                let Some(entry) = entry else { continue };
                run.frames.push(Frame {
                    entry,
                    timestamp: event["timestamp"].as_f64().unwrap_or_default(),
                    width: event["width"].as_f64().unwrap_or_default(),
                    context,
                    pos,
                });
            }
            _ => {}
        }
    }
}

fn point(value: &Value) -> Option<Point> {
    Some(Point {
        x: value["x"].as_f64()?,
        y: value["y"].as_f64()?,
    })
}

fn rect(value: &Value) -> Option<Rect> {
    Some(Rect {
        x: value["x"].as_f64()?,
        y: value["y"].as_f64()?,
        width: value["width"].as_f64()?,
        height: value["height"].as_f64()?,
    })
}

fn error_message(value: &Value) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let message = value["message"]
        .as_str()
        .or_else(|| value["error"]["message"].as_str())
        .or_else(|| value.as_str())
        .unwrap_or("failed");
    Some(message.lines().next().unwrap_or(message).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parent_cycle_ends() {
        let call = |parent: &str| RunnerCall {
            parent: Some(parent.to_owned()),
            method: "test.step".to_owned(),
            title: "Step".to_owned(),
            params: Value::Null,
        };
        let runner = HashMap::from([("a".to_owned(), call("b")), ("b".to_owned(), call("a"))]);
        assert_eq!(group("a", &runner).len(), 64);
    }

    #[test]
    fn a_failed_call_or_test_error_in_the_runner_events_is_the_failure() {
        let ok = b"{\"type\":\"after\",\"callId\":\"1\"}\n";
        assert_eq!(runner_failure(ok), None);
        let failed =
            b"{\"type\":\"after\",\"callId\":\"1\",\"error\":{\"message\":\"Timed out\\nmore\"}}\n";
        assert_eq!(runner_failure(failed).as_deref(), Some("Timed out"));
        let error = b"{\"type\":\"error\",\"message\":\"Test timeout of 30000ms exceeded.\"}\n";
        assert_eq!(
            runner_failure(error).as_deref(),
            Some("Test timeout of 30000ms exceeded.")
        );
    }
}
