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
        let kind = match action.method.as_str() {
            "goto" => Self::Navigate,
            "goBack" => Self::GoBack,
            "click" | "mouseClick" => Self::Click,
            "dblclick" => Self::DoubleClick,
            "tap" => Self::Tap,
            "hover" => Self::Hover,
            "fill" => Self::Fill,
            "type" | "pressSequentially" | "keyboardType" | "keyboardInsertText" => Self::Type,
            "press" | "keyboardPress" => Self::Press,
            "selectOption" => Self::Select,
            "check" => Self::Check,
            "uncheck" => Self::Uncheck,
            "setChecked" if action.params["checked"] == false => Self::Uncheck,
            "setChecked" => Self::Check,
            "setInputFiles" => Self::Upload,
            _ => return None,
        };
        Some(kind)
    }

    /// Whether the step is best shown as the page looked just before it (a click: the
    /// target is still there) or after it settled (a fill: the value is visible).
    fn shown_before(self) -> bool {
        matches!(self, Self::Click | Self::DoubleClick | Self::Tap)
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
    /// What was typed, chosen, pressed or uploaded. `None` for text typed into a field
    /// that looks secret (a password, token, card number, …): it is never written out.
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
    /// The last frame recorded before the step's input: the page as the user acts.
    #[serde(skip)]
    pub frame_before: Option<usize>,
    /// The last frame recorded after the step's input and before the user's next step
    /// starts: the page as this step left it. `None` when no frame falls in between.
    #[serde(skip)]
    pub frame_after: Option<usize>,
}

/// The user's steps in a run, in order. `base_url` replaces the origin of the addresses
/// opened in the sentences (`steps.json`'s `value` keeps the recorded one).
pub fn steps(run: &Run, base_url: Option<&str>) -> Vec<Step> {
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
        let next = user[n + 1..]
            .iter()
            .map(|&(j, _)| &run.actions[j])
            .find(|next| next.context == action.context);
        steps.push(step(run, action, kind, origin, next, base_url));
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

/// `next` is the user's next step in the same context, if any.
fn step(
    run: &Run,
    action: &Action,
    kind: ActionKind,
    origin: f64,
    next: Option<&Action>,
    base_url: Option<&str>,
) -> Step {
    let selector = action.params["selector"].as_str().map(str::to_owned);
    let target = selector.as_deref().map(Target::parse);
    let value = value(run, action, kind)
        .filter(|_| !matches!(kind, ActionKind::Fill | ActionKind::Type) || !looks_secret(action));
    let noun = target
        .as_ref()
        .map(|target| target.describe(kind.field_noun()));
    let text = match (kind, &value) {
        (ActionKind::Navigate, Some(url)) => open_sentence(url, base_url),
        _ => sentence(
            kind,
            noun.as_deref(),
            value.as_deref().map(escape_markdown).as_deref(),
            action.point.is_some(),
        ),
    };

    let (frame_before, frame_after) = around(run, action, next);
    let frames = pick_frames(run, action, kind.shown_before(), frame_before, frame_after);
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
        frame_before,
        frame_after,
    }
}

/// The frames around a step's input: the last one recorded before it, and the last one
/// recorded after it and before the user's next step (any kind, same context) starts.
fn around(run: &Run, action: &Action, next: Option<&Action>) -> (Option<usize>, Option<usize>) {
    let in_context = |frame: &crate::Frame| frame.context == action.context;
    let before = run
        .frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| in_context(frame) && frame.pos < action.input_pos)
        .map(|(i, _)| i)
        .next_back();
    let after = run
        .frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| {
            in_context(frame)
                && frame.pos > action.input_pos
                && next.is_none_or(|next| frame.timestamp < next.start)
        })
        .map(|(i, _)| i)
        .next_back();
    (before, after)
}

/// The frames that show a step, best first (`docs/architecture.md`, "Which frame shows a
/// step"). `before` is the last frame recorded before the step's input. `after` is the
/// last one recorded after it and before the user's next step starts: the page as this
/// step left it, before the next one touched it. Not the first frame after the step: that
/// one often shows only part of it (the field focused, still empty). When there is no
/// frame in between, the step falls back to `before`, never to a later frame that already
/// shows the next steps.
fn pick_frames(
    run: &Run,
    action: &Action,
    shown_before: bool,
    before: Option<usize>,
    after: Option<usize>,
) -> Vec<usize> {
    let in_context = |frame: &crate::Frame| frame.context == action.context;
    let after = after.or(before);
    let mut frames: Vec<usize> = if shown_before {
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
    frames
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

/// Whether a call's target looks like it takes a secret: its selector or locator mentions a
/// password, token, API key, one-time code, PIN, card number or the like (`type=password`
/// included). What is typed there is left out of every output and the model's prompt.
fn looks_secret(action: &Action) -> bool {
    let mut text = action.params["selector"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    if let Some(locator) = action
        .runner_params
        .as_ref()
        .and_then(|params| params["locator"].as_str())
    {
        text.push(' ');
        text.push_str(locator);
    }
    // Words, split at punctuation and camelCase: `apiKey` → `api`, `key`.
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    for c in text.chars() {
        if (!c.is_alphanumeric() || (c.is_uppercase() && previous_lower)) && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        previous_lower = c.is_lowercase();
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
    }
    words.push(word);
    let joined = words.concat();
    const IN_WORDS: [&str; 8] = ["otp", "pin", "cvv", "cvc", "ssn", "iban", "mfa", "2fa"];
    const IN_TEXT: [&str; 12] = [
        "password",
        "passwd",
        "passcode",
        "passphrase",
        "secret",
        "token",
        "apikey",
        "cardnumber",
        "creditcard",
        "securitycode",
        "onetimecode",
        "privatekey",
    ];
    words.iter().any(|word| IN_WORDS.contains(&word.as_str()))
        || IN_TEXT.iter().any(|needle| joined.contains(needle))
}

/// Escapes the characters Markdown or HTML would read as markup, so a recorded name or
/// value shows as typed: `a*b <i>` → `a\*b \<i\>`.
pub fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '&') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The sentence for opening `url`. With `base_url`, its origin replaces the recorded one.
/// Without, a local address (`localhost`, `127.0.0.1`, `[::1]`) isn't shown: "Open the
/// app." for `/`, "Open the **/invoices** page." otherwise.
fn open_sentence(url: &str, base_url: Option<&str>) -> String {
    let (host, path) = match url.split_once("://") {
        Some((_, rest)) => {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            (Some(&rest[..end]), &rest[end..])
        }
        None => (None, url),
    };
    if let Some(base) = base_url {
        let path = if host.is_some() || path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        let joined = format!("{}{path}", base.trim_end_matches('/'));
        return format!("Open **{}**.", escape_markdown(&joined));
    }
    let local = host.is_some_and(|host| {
        let host = host.rsplit('@').next().unwrap_or(host);
        let name = match host.strip_prefix('[') {
            Some(rest) => rest.split(']').next().unwrap_or(rest),
            None => host.split(':').next().unwrap_or(host),
        };
        matches!(name, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0")
    });
    match (local, path) {
        (true, "" | "/") => "Open the app.".to_owned(),
        (true, path) => format!("Open the **{}** page.", escape_markdown(path)),
        (false, _) => format!("Open **{}**.", escape_markdown(url)),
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
    let typed = value;
    let value = value.unwrap_or_default();
    match kind {
        ActionKind::Navigate => "Open the app.".to_owned(),
        ActionKind::GoBack => "Go back to the previous page.".to_owned(),
        ActionKind::Click => format!("Click {target}."),
        ActionKind::DoubleClick => format!("Double-click {target}."),
        ActionKind::Tap => format!("Tap {target}."),
        ActionKind::Hover => format!("Point at {target}."),
        // Left out: a secret.
        ActionKind::Fill | ActionKind::Type if typed.is_none() => format!("Fill in {target}."),
        ActionKind::Fill if value.is_empty() => match noun {
            Some(target) => format!("Clear {target}."),
            None => "Clear the field.".to_owned(),
        },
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
    let secret = looks_secret(action);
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
        })
        // A secret field's value isn't repeated; the check then has no line.
        .filter(|_| !secret)
        .map(|text| escape_markdown(&text));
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

pub(crate) fn capitalize(text: &str) -> String {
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

    fn fill(selector: &str, locator: Option<&str>) -> Action {
        Action {
            call_id: "1".to_owned(),
            method: "fill".to_owned(),
            params: serde_json::json!({ "selector": selector, "value": "hunter2" }),
            start: 0.0,
            end: None,
            point: None,
            bbox: None,
            error: None,
            group: Vec::new(),
            runner_params: locator.map(|locator| serde_json::json!({ "locator": locator })),
            context: 0,
            input_pos: 0,
            has_input: false,
        }
    }

    #[test]
    fn fields_that_look_secret_are_found() {
        for (selector, locator) in [
            ("internal:label=\"Password\"i", None),
            ("input[type=password]", None),
            ("#apiKey", None),
            ("internal:testid=[data-testid=\"card-number\"s]", None),
            ("internal:label=\"PIN\"i", None),
            ("#field", Some("page.locator('#otp-code')")),
            ("internal:attr=[placeholder=\"Access token\"i]", None),
        ] {
            assert!(looks_secret(&fill(selector, locator)), "{selector}");
        }
        for selector in [
            "internal:label=\"Customer\"s",
            "internal:label=\"Shipping address\"i",
            "internal:role=spinbutton[name=\"Amount\"i]",
            "internal:label=\"Passenger name\"i",
        ] {
            assert!(!looks_secret(&fill(selector, None)), "{selector}");
        }
    }

    #[test]
    fn addresses_opened_hide_localhost_or_take_the_base_url() {
        assert_eq!(
            open_sentence("http://localhost:4173/", None),
            "Open the app."
        );
        assert_eq!(
            open_sentence("http://127.0.0.1:3000/invoices?tab=unpaid", None),
            "Open the **/invoices?tab=unpaid** page."
        );
        assert_eq!(
            open_sentence("http://[::1]:3000/settings", None),
            "Open the **/settings** page."
        );
        assert_eq!(
            open_sentence("https://example.com/a_b", None),
            "Open **https://example.com/a\\_b**."
        );
        assert_eq!(
            open_sentence(
                "http://localhost:4173/invoices",
                Some("https://app.example.com/")
            ),
            "Open **https://app.example.com/invoices**."
        );
    }

    /// The demo's create-invoice run (Playwright 1.66, `slowMo: 100`), as recorded: each
    /// call's start and the event position of its input, each frame's position and
    /// `timestamp`. The fills, the select and the tick don't change the page much, so a
    /// rule that only stops at the next click showed all four fields filled on every one.
    #[test]
    fn each_step_shows_the_frame_before_the_next_step_starts() {
        let call = |method: &str, start: f64, input_pos: usize| Action {
            call_id: String::new(),
            method: method.to_owned(),
            params: serde_json::json!({}),
            start,
            end: None,
            point: None,
            bbox: None,
            error: None,
            group: Vec::new(),
            runner_params: None,
            context: 0,
            input_pos,
            has_input: true,
        };
        let frame = |pos: usize, timestamp: f64| crate::Frame {
            entry: String::new(),
            timestamp,
            width: 1280.0,
            context: 0,
            pos,
        };
        let run = Run {
            actions: vec![
                call("goto", 1008.929, 5),
                call("click", 1192.382, 27),        // + New invoice
                call("fill", 1339.042, 48),         // Customer
                call("fill", 1450.205, 60),         // Amount
                call("selectOption", 1561.448, 72), // Due in
                call("check", 1671.018, 88),        // Email it
                call("click", 1788.309, 106),       // Create invoice
                call("click", 1925.533, 136),       // Mark as paid
            ],
            frames: vec![
                frame(10, 1068.361),  // 0: the list
                frame(23, 1206.574),  // 1: the list (the click has started)
                frame(35, 1250.32),   // 2: the empty form
                frame(53, 1366.259),  // 3: Customer filled
                frame(65, 1474.562),  // 4: Amount focused, still empty
                frame(66, 1485.011),  // 5: Amount 980
                frame(78, 1585.196),  // 6: 30 days
                frame(96, 1714.195),  // 7: ticked
                frame(114, 1835.374), // 8: the new row
                frame(144, 1983.234), // 9: paid
            ],
            ..Run::default()
        };
        let shown: Vec<usize> = steps(&run, None)
            .iter()
            .map(|step| step.frames[0])
            .collect();
        assert_eq!(shown, [0, 1, 3, 5, 6, 7, 7, 8]);
    }

    #[test]
    fn markdown_is_escaped() {
        assert_eq!(escape_markdown("a*b <i>[x]"), "a\\*b \\<i\\>\\[x\\]");
    }
}
