//! Picking the user's steps out of a run, writing a sentence for each, and choosing the
//! frame that shows it (`docs/architecture.md`, step 2).

use serde::Serialize;
use serde_json::Value;

use crate::{Action, Point, Rect, Run, Target};

/// What the user does in a step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Navigate,
    GoBack,
    Click,
    DoubleClick,
    Tap,
    Hover,
    Fill,
    Type,
    Press,
    Select,
    Check,
    Uncheck,
    Upload,
}

impl ActionKind {
    fn of(action: &Action) -> Option<Self> {
        let kind = match (action.class.as_str(), action.method.as_str()) {
            (_, "goto") => Self::Navigate,
            (_, "goBack") => Self::GoBack,
            (_, "click" | "mouseClick") => Self::Click,
            (_, "dblclick") => Self::DoubleClick,
            (_, "tap") => Self::Tap,
            (_, "hover") => Self::Hover,
            (_, "fill") => Self::Fill,
            (_, "type" | "pressSequentially" | "keyboardType" | "keyboardInsertText") => Self::Type,
            (_, "press" | "keyboardPress") => Self::Press,
            (_, "selectOption") => Self::Select,
            (_, "check") => Self::Check,
            (_, "uncheck") => Self::Uncheck,
            (_, "setChecked") if action.params["checked"] == false => Self::Uncheck,
            (_, "setChecked") => Self::Check,
            (_, "setInputFiles") => Self::Upload,
            _ => return None,
        };
        Some(kind)
    }

    /// Whether the step is best shown as the page looked just before it (a click: the
    /// target is still there) or after it settled (a fill: the value is visible).
    fn shown_before(self) -> bool {
        matches!(self, Self::Click | Self::DoubleClick | Self::Tap)
    }

    /// Whether the step usually changes what is on screen (a click, Enter, a navigation),
    /// so a picture of an earlier step must be taken before it.
    fn changes_page(self) -> bool {
        matches!(
            self,
            Self::Navigate
                | Self::GoBack
                | Self::Click
                | Self::DoubleClick
                | Self::Tap
                | Self::Press
        )
    }

    /// The noun for a target found by its label or placeholder.
    fn field_noun(self) -> Option<&'static str> {
        match self {
            Self::Fill | Self::Type | Self::Press => Some("field"),
            Self::Select => Some("dropdown"),
            Self::Check | Self::Uncheck => Some("checkbox"),
            Self::Upload => Some("file picker"),
            _ => None,
        }
    }
}

/// How a step's screenshot marks its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Highlight {
    None,
    /// A box around the element.
    Box,
    /// A click: the point is known. The image shows the box around the element, or a ring
    /// at the point when there is no box (a ring on a button would hide its label).
    Click,
}

/// One step of a guide: one thing the user does.
#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub action: ActionKind,
    /// The `test.step` titles around it, outermost first.
    pub group: Vec<String>,
    /// The instruction, in Markdown (`**…**` marks names on screen).
    pub text: String,
    /// The locator as written in the test, e.g. `getByRole('button', { name: 'Save' })`.
    /// Only traces with the test runner's events carry it.
    pub locator: Option<String>,
    /// Playwright's internal selector, e.g. `internal:role=button[name="Save"i]`.
    pub selector: Option<String>,
    /// What was typed, chosen, pressed or uploaded.
    pub value: Option<String>,
    /// Milliseconds since the run's first call.
    pub start_ms: f64,
    pub duration_ms: Option<f64>,
    /// Where a click landed, in CSS pixels.
    pub point: Option<Point>,
    /// The target's box, in CSS pixels.
    #[serde(rename = "box")]
    pub bbox: Option<Rect>,
    pub highlight: Highlight,
    /// "What you should see" lines, from the `expect` calls that follow the step.
    pub expectations: Vec<String>,
    /// The error, when the step failed.
    pub error: Option<String>,
    /// Frames that show the step, best first (indexes into [`Run::frames`]). A caller that
    /// finds the first one blank tries the next.
    #[serde(skip)]
    pub frames: Vec<usize>,
}

/// The user's steps in a run, in order.
pub fn steps(run: &Run) -> Vec<Step> {
    let origin = run.actions.first().map_or(0.0, |action| action.start);
    let user: Vec<(usize, ActionKind)> = run
        .actions
        .iter()
        .enumerate()
        .filter_map(|(i, action)| ActionKind::of(action).map(|kind| (i, kind)))
        .collect();

    let mut steps: Vec<Step> = Vec::with_capacity(user.len());
    for (n, &(i, kind)) in user.iter().enumerate() {
        let action = &run.actions[i];
        let next_change = user[n + 1..]
            .iter()
            .filter(|&&(_, kind)| kind.changes_page())
            .map(|&(j, _)| &run.actions[j])
            .find(|next| next.context == action.context);
        steps.push(step(run, action, kind, origin, next_change));
    }

    // Each `expect` belongs to the step before it (or the first step, if it comes first).
    let mut current: Option<usize> = None;
    let mut early = Vec::new();
    let mut user_iter = user.iter().peekable();
    for (i, action) in run.actions.iter().enumerate() {
        if user_iter.peek().is_some_and(|&&(j, _)| j == i) {
            user_iter.next();
            current = Some(current.map_or(0, |c| c + 1));
            continue;
        }
        if action.method != "expect" || action.error.is_some() {
            continue;
        }
        let Some(line) = expectation(action) else {
            continue;
        };
        match current {
            Some(c) => steps[c].expectations.push(line),
            None => early.push(line),
        }
    }
    if let Some(first) = steps.first_mut() {
        early.append(&mut first.expectations);
        first.expectations = early;
    }
    steps
}

/// How far a screencast frame can lag behind the page, in milliseconds: about one frame at
/// 60 fps. A frame that arrives within this long after a call started cannot show its
/// effect yet. (Seen in a Playwright 1.66 trace: a frame recorded 0.5 ms after a `fill`
/// ended still showed the empty field; the next one, 16 ms later, showed the value.)
const FRAME_LAG_MS: f64 = 16.0;

fn step(
    run: &Run,
    action: &Action,
    kind: ActionKind,
    origin: f64,
    next_change: Option<&Action>,
) -> Step {
    let selector = action.params["selector"].as_str().map(str::to_owned);
    let target = selector.as_deref().map(Target::parse);
    let value = value(run, action, kind);
    let noun = target
        .as_ref()
        .map(|target| target.describe(kind.field_noun()));
    let text = sentence(
        kind,
        noun.as_deref(),
        value.as_deref(),
        action.point.is_some(),
    );

    let in_context = |frame: &crate::Frame| frame.context == action.context;
    // The page as the user acts: the last frame recorded before the input.
    let before = run
        .frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| in_context(frame) && frame.pos < action.input_pos)
        .map(|(i, _)| i)
        .next_back();
    // The page once the step settled: the last frame before the next step that changes
    // the page. Frames lag, so one that arrives just as that step starts still counts.
    let after = run
        .frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| {
            in_context(frame)
                && frame.pos > action.input_pos
                && next_change.is_none_or(|next| {
                    frame.pos < next.input_pos || frame.timestamp < next.start + FRAME_LAG_MS
                })
        })
        .map(|(i, _)| i)
        .next_back()
        .or(before);
    let mut frames: Vec<usize> = if kind.shown_before() {
        [before, after]
    } else {
        [after, before]
    }
    .into_iter()
    .flatten()
    .collect();
    // Then any later frame, so a blank first one still has a fallback.
    if let Some(&last) = frames.iter().max() {
        frames.extend(
            run.frames
                .iter()
                .enumerate()
                .skip(last + 1)
                .filter(|(_, frame)| in_context(frame))
                .map(|(i, _)| i)
                .take(3),
        );
    }
    frames.dedup();

    let highlight = match (kind, action.point, action.bbox) {
        (ActionKind::Navigate | ActionKind::GoBack, _, _) => Highlight::None,
        (_, Some(_), _) if kind.shown_before() => Highlight::Click,
        (_, _, Some(_)) => Highlight::Box,
        (_, Some(_), None) => Highlight::Click,
        (_, None, None) => Highlight::None,
    };

    Step {
        action: kind,
        group: action.group.clone(),
        text,
        locator: action
            .runner_params
            .as_ref()
            .and_then(|params| params["locator"].as_str())
            .map(str::to_owned),
        selector,
        value,
        start_ms: round(action.start - origin),
        duration_ms: action.end.map(|end| round(end - action.start)),
        point: action.point,
        bbox: action.bbox,
        highlight,
        expectations: Vec::new(),
        error: action.error.clone(),
        frames,
    }
}

fn round(ms: f64) -> f64 {
    (ms * 10.0).round() / 10.0
}

fn value(run: &Run, action: &Action, kind: ActionKind) -> Option<String> {
    let params = &action.params;
    match kind {
        ActionKind::Navigate => params["url"]
            .as_str()
            .map(|url| absolute_url(run.base_url.as_deref(), url)),
        ActionKind::Fill => params["value"].as_str().map(str::to_owned),
        ActionKind::Type => params["text"].as_str().map(str::to_owned),
        ActionKind::Press => params["key"].as_str().map(str::to_owned),
        ActionKind::Select => {
            let options: Vec<String> = params["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|option| {
                    ["valueOrLabel", "label", "value"]
                        .iter()
                        .find_map(|key| option[key].as_str())
                        .map(str::to_owned)
                })
                .collect();
            (!options.is_empty()).then(|| options.join(", "))
        }
        ActionKind::Upload => {
            let names: Vec<String> = params["payloads"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|payload| payload["name"].as_str().map(str::to_owned))
                .chain(
                    params["localPaths"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|path| path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()),
                )
                .collect();
            (!names.is_empty()).then(|| names.join(", "))
        }
        _ => None,
    }
}

/// `/settings` with base `http://localhost:3000/app` → `http://localhost:3000/settings`.
fn absolute_url(base: Option<&str>, url: &str) -> String {
    let Some(base) = base else {
        return url.to_owned();
    };
    if url.contains("://") {
        return url.to_owned();
    }
    let origin_end = base
        .find("://")
        .and_then(|scheme| base[scheme + 3..].find('/').map(|i| scheme + 3 + i))
        .unwrap_or(base.len());
    if url.starts_with('/') {
        format!("{}{url}", &base[..origin_end])
    } else {
        format!("{}/{url}", base.trim_end_matches('/'))
    }
}

fn sentence(kind: ActionKind, noun: Option<&str>, value: Option<&str>, has_point: bool) -> String {
    let target = noun.unwrap_or(if has_point {
        "the highlighted spot"
    } else {
        "the page"
    });
    let value = value.unwrap_or_default();
    match kind {
        ActionKind::Navigate => format!("Open **{value}**."),
        ActionKind::GoBack => "Go back to the previous page.".to_owned(),
        ActionKind::Click => format!("Click {target}."),
        ActionKind::DoubleClick => format!("Double-click {target}."),
        ActionKind::Tap => format!("Tap {target}."),
        ActionKind::Hover => format!("Point at {target}."),
        ActionKind::Fill | ActionKind::Type if noun.is_some() => {
            format!("Type “{value}” in {target}.")
        }
        ActionKind::Fill | ActionKind::Type => format!("Type “{value}”."),
        ActionKind::Press if noun.is_some() => format!("Press **{value}** in {target}."),
        ActionKind::Press => format!("Press **{value}**."),
        ActionKind::Select => format!("Choose **{value}** in {target}."),
        ActionKind::Check => format!("Tick {target}."),
        ActionKind::Uncheck => format!("Untick {target}."),
        ActionKind::Upload if value.is_empty() => format!("Upload a file with {target}."),
        ActionKind::Upload => format!("Upload **{value}** with {target}."),
    }
}

/// A "what you should see" line for an `expect` call, or `None` for a check that doesn't
/// read as something on screen.
fn expectation(action: &Action) -> Option<String> {
    let params = &action.params;
    let selector = params["selector"].as_str()?;
    let target = Target::parse(selector).describe(None);
    let target = capitalize(&target);
    let negated = params["isNot"] == true;
    let expected = params["expectedText"][0]["string"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            action
                .runner_params
                .as_ref()
                .and_then(|params| params["expected"].as_str())
                .map(str::to_owned)
        });
    let substring = params["expectedText"][0]["matchSubstring"] == true;
    let not = if negated { " not" } else { "" };
    let line = match params["expression"].as_str()? {
        "to.be.visible" if negated => format!("{target} is not shown."),
        "to.be.visible" => format!("{target} is shown."),
        "to.be.hidden" if negated => format!("{target} is shown."),
        "to.be.hidden" => format!("{target} is no longer shown."),
        "to.have.text" | "to.contain.text" => {
            let expected = expected?;
            let verb = if substring { "includes" } else { "reads" };
            if negated {
                format!(
                    "{target} does not {} “{expected}”.",
                    verb.trim_end_matches('s')
                )
            } else {
                format!("{target} {verb} “{expected}”.")
            }
        }
        "to.have.count" => {
            let count = params["expectedNumber"].as_f64()?;
            let parsed = Target::parse(selector);
            match (&parsed.role, &parsed.name, negated) {
                (Some(role), None, false) => {
                    format!(
                        "There are {count} {}s on screen.",
                        crate::locator::role_noun(role)
                    )
                }
                (_, _, false) => format!("{target} appears {count} times."),
                (_, _, true) => format!("{target} does not appear {count} times."),
            }
        }
        "to.have.value" => format!("{target} does{not} hold “{}”.", expected?),
        "to.be.checked" => format!("{target} is{not} ticked."),
        "to.be.enabled" => format!("{target} can{} be used.", if negated { "not" } else { "" }),
        "to.be.disabled" => format!("{target} is{not} greyed out."),
        _ => return None,
    };
    Some(line)
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_urls_join_the_base() {
        assert_eq!(
            absolute_url(Some("http://localhost:4173"), "/"),
            "http://localhost:4173/"
        );
        assert_eq!(
            absolute_url(Some("http://localhost:3000/app/"), "/settings"),
            "http://localhost:3000/settings"
        );
        assert_eq!(
            absolute_url(Some("http://localhost:3000/app"), "settings"),
            "http://localhost:3000/app/settings"
        );
        assert_eq!(absolute_url(None, "/x"), "/x");
    }
}
