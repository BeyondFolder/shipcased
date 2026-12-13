//! Picking the user's steps out of a run, writing a sentence for each, and choosing the
//! frame that shows it (`docs/architecture.md`, step 2).

use std::collections::HashSet;

use serde::Serialize;
use serde_json::Value;

use crate::locator::{Naming, Use};
use crate::looks::{Looks, SWAP};
use crate::{Action, Point, Rect, Run, Target, url};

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
    /// Done with a script on the page (`locator.evaluate`), not by clicking or typing: the
    /// trace has the elements it used, not what it did to them.
    Script,
}

impl ActionKind {
    fn of(action: &Action) -> Option<Self> {
        let kind = match action.method.as_str() {
            "goto" => Self::Navigate,
            "goBack" => Self::GoBack,
            "click" | "mouseClick" => Self::Click,
            "dispatchEvent" if action.params["type"] == "click" => Self::Click,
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
            // `locator.evaluate` first finds the element (a `waitForSelector` titled
            // "Evaluate"), then runs the script on it, which the trace doesn't record.
            "waitForSelector"
                if action
                    .title
                    .as_deref()
                    .is_some_and(|title| title == "Evaluate" || title.starts_with("Evaluate ")) =>
            {
                Self::Script
            }
            "evalOnSelector" | "evalOnSelectorAll" => Self::Script,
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

    fn typing(self) -> bool {
        matches!(self, Self::Fill | Self::Type)
    }
}

/// How a step's screenshot marks its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Highlight {
    None,
    /// A box around the element.
    Box,
    /// A click: the point is known. The image shows the box around the element, or an
    /// arrow pointing at the point when there is no box (a mark on the point would hide the
    /// element's label).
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
    /// What was typed, chosen, pressed or uploaded, or the address opened (its shape: see
    /// `url.rs`). `None` for text typed into a field that looks secret (a password, token,
    /// card number, …): it is never written out.
    pub value: Option<String>,
    /// Milliseconds since the run's first call.
    pub start_ms: f64,
    pub duration_ms: Option<f64>,
    /// Where a click landed, in CSS pixels. For typing with no box recorded, the point of
    /// the click on the element that holds the field, when the step before was one.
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
    /// The browser context, and the keys pressed after the step was typed (folded into it).
    #[serde(skip)]
    context: usize,
    #[serde(skip)]
    keys: Vec<String>,
}

impl Default for Step {
    /// An empty step: opening the app, with nothing recorded.
    fn default() -> Self {
        Step {
            action: ActionKind::Navigate,
            group: Vec::new(),
            text: String::new(),
            locator: None,
            selector: None,
            value: None,
            start_ms: 0.0,
            duration_ms: None,
            point: None,
            bbox: None,
            highlight: Highlight::None,
            expectations: Vec::new(),
            error: None,
            frames: Vec::new(),
            frame_before: None,
            frame_after: None,
            context: 0,
            keys: Vec::new(),
        }
    }
}

/// The user's steps in a run, in order. `base_url` replaces the origin of the addresses
/// opened in the sentences. Frames are picked by their position alone; [`crate::passing_runs`]
/// also looks at them, to pass over frames of a page still changing.
pub fn steps(run: &Run, base_url: Option<&str>) -> Vec<Step> {
    steps_seen(run, base_url, &mut Looks::none(run))
}

/// [`steps`], with the frames judged by `looks`.
pub(crate) fn steps_seen(run: &Run, base_url: Option<&str>, looks: &mut Looks) -> Vec<Step> {
    let origin = run.actions.first().map_or(0.0, |action| action.start);
    let user = user_calls(run);

    // Each click's picture from just after it, when the screencast lagged behind the test.
    let caught: Vec<Option<usize>> = user
        .iter()
        .map(|(calls, kind)| {
            let action = &run.actions[*calls.last().unwrap_or(&0)];
            let next = user
                .iter()
                .map(|(calls, _)| &run.actions[calls[0]])
                .find(|next| next.context == action.context && next.input_pos > action.input_pos);
            kind.shown_before()
                .then(|| caught_up(run, action, next, looks))
                .flatten()
        })
        .collect();

    let mut steps: Vec<Step> = Vec::with_capacity(user.len());
    for (n, (calls, kind)) in user.iter().enumerate() {
        let action = &run.actions[*calls.last().unwrap_or(&0)];
        let next_index =
            (n + 1..user.len()).find(|&m| run.actions[user[m].0[0]].context == action.context);
        let next = next_index.map(|m| &run.actions[user[m].0[0]]);
        // For typing, the next step that changes more than a field's text: a page still
        // changing after it may be followed up to that step (see `around`).
        let limit = if kind.typing() {
            user[n + 1..]
                .iter()
                .find(|(calls, kind)| {
                    !kind.typing() && run.actions[calls[0]].context == action.context
                })
                .map(|(calls, _)| &run.actions[calls[0]])
        } else {
            next
        };
        let next = Next {
            next,
            limit,
            caught_up: next_index.and_then(|m| caught[m]),
        };
        let previous = n.checked_sub(1).map(|p| &user[p]);
        let mut step = match kind {
            ActionKind::Script => script_step(run, calls, origin, next, looks),
            _ => {
                let mut step = step(run, action, *kind, origin, next, base_url, looks);
                if let Some(frame) = caught[n] {
                    step.frame_before = Some(frame);
                    step.frames =
                        pick_frames(run, action, true, step.frame_before, step.frame_after);
                }
                step
            }
        };
        if let Some((previous, ActionKind::Click)) = previous {
            take_click_point(&mut step, &run.actions[previous[0]]);
        }
        // Typing with no target (`keyboard.type`) goes into the field the step before (a
        // click, a fill, a key pressed in it) or a `focus` since chose: a secret there is left
        // out like a `fill` into it.
        if kind.typing() && step.selector.is_none() && step.value.is_some() {
            let clicked = previous.map(|(calls, _)| &run.actions[calls[calls.len() - 1]]);
            let focus = focused(run, calls[0], previous.map(|(calls, _)| calls[0]));
            if clicked
                .into_iter()
                .chain(focus)
                .any(|field| field.context == action.context && looks_secret(field))
            {
                step.value = None;
                step.text = sentence(*kind, None, None, false);
            }
        }
        if step.selector.is_none()
            && *kind == ActionKind::Press
            && let Some(focus) = focused(run, calls[0], previous.map(|(calls, _)| calls[0]))
        {
            name_press(&mut step, focus);
        }
        steps.push(step);
    }
    expectations(run, &user, &mut steps);
    fold(steps)
}

/// The calls that are user steps, in order, each with its kind. The calls of a script
/// (several elements a `locator.evaluate` helper used one after another) make one step, kept
/// only when the page changed before the next step: a script that only reads the page is not
/// a step.
fn user_calls(run: &Run) -> Vec<(Vec<usize>, ActionKind)> {
    let mut user: Vec<(Vec<usize>, ActionKind)> = Vec::new();
    for (i, action) in run.actions.iter().enumerate() {
        // A call that threw in a test that passed was caught by the test (a click tried with
        // a short timeout): it did nothing the user would do.
        if action.error.is_some() {
            continue;
        }
        let Some(kind) = ActionKind::of(action) else {
            continue;
        };
        match user.last_mut() {
            Some((calls, ActionKind::Script))
                if kind == ActionKind::Script
                    && run.actions[calls[0]].context == action.context =>
            {
                calls.push(i);
            }
            _ => user.push((vec![i], kind)),
        }
    }
    let mut kept = Vec::with_capacity(user.len());
    for (n, (calls, kind)) in user.iter().enumerate() {
        if *kind == ActionKind::Script {
            let first = &run.actions[calls[0]];
            let until = user[n + 1..]
                .iter()
                .map(|(calls, _)| &run.actions[calls[0]])
                .find(|next| next.context == first.context)
                .map(|next| next.start);
            let changed = run.frames.iter().any(|frame| {
                frame.context == first.context
                    && frame.pos > first.input_pos
                    && until.is_none_or(|until| frame.timestamp < until)
            });
            if !changed {
                continue;
            }
        }
        kept.push((calls.clone(), *kind));
    }
    kept
}

/// The user's next step in the same context, and the next one there that isn't typing, if
/// any.
#[derive(Clone, Copy)]
struct Next<'a> {
    next: Option<&'a Action>,
    limit: Option<&'a Action>,
    /// The next step's picture from just after it, when the screencast lagged (see
    /// [`caught_up`]): the page as the test saw it when this step was done.
    caught_up: Option<usize>,
}

fn step(
    run: &Run,
    action: &Action,
    kind: ActionKind,
    origin: f64,
    next: Next,
    base_url: Option<&str>,
    looks: &mut Looks,
) -> Step {
    let selector = action.params["selector"].as_str().map(str::to_owned);
    let secret = kind.typing() && looks_secret(action);
    let value = value(run, action, kind).filter(|_| !secret);
    let marked = action.point.is_some() || action.bbox.is_some();
    let phrase = selector.as_deref().map(|selector| {
        let purpose = if kind.typing() { Use::Type } else { Use::Act };
        let mut naming = Naming::of(
            &Target::parse(selector),
            action.element.as_ref(),
            kind.field_noun(),
            purpose,
        );
        // A field whose placeholder is the very text to type ("type the email to confirm")
        // is named by that text: "Type “x” in the **x** field" says nothing.
        if kind.typing()
            && naming.name.is_some()
            && naming.name == value.as_deref().map(escape_markdown)
        {
            naming.name = None;
        }
        naming.phrase(marked)
    });
    let text = match (kind, &value) {
        (ActionKind::Navigate, Some(url)) => open_sentence(url, base_url),
        _ => sentence(
            kind,
            phrase.as_deref(),
            value.as_deref().map(escape_markdown).as_deref(),
            action.point.is_some(),
        ),
    };

    let (mut frame_before, frame_after, followed) = around(run, action, next, looks);
    // Typed while the page was still appearing (a dialog fading in): the page from before
    // doesn't show the field, so the step shows the settled page alone.
    if kind.typing()
        && frame_after.is_some()
        && (followed || frame_before.is_some_and(|before| looks.arriving(before)))
    {
        frame_before = frame_after;
    }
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
        context: action.context,
        keys: Vec::new(),
    }
}

/// A script's step: the elements it used, said as such, shown by the page it left.
fn script_step(run: &Run, calls: &[usize], origin: f64, next: Next, looks: &mut Looks) -> Step {
    let first = &run.actions[calls[0]];
    let last = &run.actions[*calls.last().unwrap_or(&calls[0])];
    let mut names: Vec<String> = Vec::new();
    for &i in calls {
        let action = &run.actions[i];
        let Some(selector) = action.params["selector"].as_str() else {
            continue;
        };
        let name = Naming::of(
            &Target::parse(selector),
            action.element.as_ref(),
            None,
            Use::Act,
        )
        .phrase(false);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let text = match names.as_slice() {
        [] => {
            "The page changes here through a script, so the recording doesn't show how.".to_owned()
        }
        names => format!(
            "Use {}. The recording doesn't show how: the test did this with a script.",
            join_and(names)
        ),
    };
    let (frame_before, frame_after, _) = around(run, last, next, looks);
    let frames = pick_frames(run, last, false, frame_before, frame_after);
    Step {
        action: ActionKind::Script,
        group: first.group.clone(),
        text,
        locator: first
            .runner_params
            .as_ref()
            .and_then(|params| params["locator"].as_str())
            .map(str::to_owned),
        selector: first.params["selector"].as_str().map(str::to_owned),
        value: None,
        start_ms: round(first.start - origin),
        duration_ms: last.end.map(|end| round(end - first.start)),
        point: None,
        bbox: None,
        highlight: Highlight::None,
        expectations: Vec::new(),
        error: None,
        frames,
        frame_before,
        frame_after,
        context: first.context,
        keys: Vec::new(),
    }
}

/// `a`, `a and b`, `a, b and c`.
fn join_and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Typing with no box recorded (older traces) into a field inside the element the step
/// before clicked (`cell >> internal:role=textbox` after a click on `cell`) is marked where
/// that click landed.
fn take_click_point(step: &mut Step, click: &Action) {
    if !step.action.typing()
        || step.bbox.is_some()
        || step.point.is_some()
        || click.context != step.context
    {
        return;
    }
    let (Some(selector), Some(clicked), Some(point)) = (
        step.selector.as_deref(),
        click.params["selector"].as_str(),
        click.point,
    ) else {
        return;
    };
    if selector == clicked || selector.starts_with(&format!("{clicked} >> ")) {
        step.point = Some(point);
        step.highlight = Highlight::Click;
    }
}

/// The element a `focus` call put the focus on, between the step before (`previous`, a call
/// index) and a key press with no target (`page.keyboard.press`) at `press`.
fn focused(run: &Run, press: usize, previous: Option<usize>) -> Option<&Action> {
    let context = run.actions[press].context;
    run.actions[previous.map_or(0, |p| p + 1)..press]
        .iter()
        .rev()
        .find(|action| {
            action.context == context
                && action.method == "focus"
                && action.params["selector"].is_string()
        })
}

/// A key pressed on the element a `focus` call chose: "Press **Enter** on the button".
fn name_press(step: &mut Step, focus: &Action) {
    let Some(selector) = focus.params["selector"].as_str() else {
        return;
    };
    let naming = Naming::of(
        &Target::parse(selector),
        focus.element.as_ref(),
        None,
        Use::Act,
    );
    let on = if naming.noun.as_deref() == Some("field") {
        "in"
    } else {
        "on"
    };
    if let Some(key) = &step.value {
        step.text = format!(
            "Press **{}** {on} {}.",
            escape_markdown(&key_label(key)),
            naming.phrase(false)
        );
    }
    step.selector = Some(selector.to_owned());
    step.locator = focus
        .runner_params
        .as_ref()
        .and_then(|params| params["locator"].as_str())
        .map(str::to_owned);
}

/// Attaches each `expect` to the step before it (or the first step, if it comes first).
/// Identical lines under one step are kept once.
fn expectations(run: &Run, user: &[(Vec<usize>, ActionKind)], steps: &mut [Step]) {
    let mut owner = vec![None; run.actions.len()];
    for (n, (calls, _)) in user.iter().enumerate() {
        for &i in calls {
            owner[i] = Some(n);
        }
    }
    // What the reader has seen so far: what was acted on or shown, by selector.
    let mut seen: HashSet<&str> = HashSet::new();
    let mut current: Option<usize> = None;
    let mut early = Vec::new();
    for (i, action) in run.actions.iter().enumerate() {
        if let Some(n) = owner[i] {
            current = Some(n);
            seen.extend(action.params["selector"].as_str());
            continue;
        }
        if action.method != "expect" || action.error.is_some() {
            continue;
        }
        let Some(line) = expectation(action, &seen) else {
            continue;
        };
        let gone =
            (action.params["isNot"] == true) == (action.params["expression"] != "to.be.hidden");
        if let Some(selector) = action.params["selector"].as_str()
            && !gone
        {
            seen.insert(selector);
        }
        match current {
            Some(c) => steps[c].expectations.push(line),
            None => early.push(line),
        }
    }
    if let Some(first) = steps.first_mut() {
        early.append(&mut first.expectations);
        first.expectations = early;
    }
    for step in steps {
        dedup(&mut step.expectations);
    }
}

fn dedup(lines: &mut Vec<String>) {
    let mut seen = HashSet::new();
    lines.retain(|line| seen.insert(line.clone()));
}

/// Steps that read as noise are folded into their neighbours, never dropped with what they
/// did:
/// - an address opened twice in a row is opened once;
/// - an action, then **Escape**, then the same action again (a test retrying a menu) is the
///   action once;
/// - the same click twice in a row is one step, "…, then click it again"; the same text
///   typed or option chosen twice is one step;
/// - a key pressed in a field just typed into (or on the page right after) is said in the
///   typing step: "Type “48.50” in the field, then press **Tab**.", so an Enter that submits
///   stays in the text; a key pressed in a field just before typing into it, the same way.
fn fold(steps: Vec<Step>) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::with_capacity(steps.len());
    let mut steps = steps.into_iter().peekable();
    while let Some(step) = steps.next() {
        // A key pressed in a field that is typed into next belongs to that typing.
        let before_typing = step.selector.is_some()
            && steps
                .peek()
                .is_some_and(|next| next.action.typing() && next.selector == step.selector);
        // Retry: X, Escape, X → X.
        if let [.., first, escape] = out.as_slice()
            && is_key(escape, "Escape")
            && same(first, &step)
        {
            let escape = out.pop().expect("two steps");
            let first = out.pop().expect("two steps");
            out.push(absorb(step, [first, escape]));
            continue;
        }
        let Some(last) = out.last_mut() else {
            out.push(step);
            continue;
        };
        // The same address opened twice, even from another page (a fixture's), is opened once.
        if last.action == ActionKind::Navigate
            && step.action == ActionKind::Navigate
            && last.value == step.value
        {
            let last = out.pop().expect("a step");
            out.push(absorb(step, [last]));
            continue;
        }
        if last.context != step.context {
            out.push(step);
            continue;
        }
        match (last.action, step.action) {
            // Text typed on the keyboard right after a click goes where the click put the
            // focus: "Click the **Name** field, then type “Sam”."
            (ActionKind::Click, ActionKind::Fill | ActionKind::Type)
                if step.selector.is_none() && step.value.is_some() =>
            {
                let click = out.pop().expect("a step");
                let text = format!(
                    "{}, then {}",
                    without_stop(&click.text),
                    lowercase_first(&step.text)
                );
                let mut merged = absorb(step, [click.clone()]);
                merged.text = text;
                merged.selector = click.selector;
                merged.locator = click.locator;
                merged.point = click.point;
                merged.bbox = click.bbox;
                merged.highlight = if click.bbox.is_some() {
                    Highlight::Box
                } else {
                    click.highlight
                };
                merged.frame_before = click.frame_before;
                out.push(merged);
            }
            _ if same(last, &step) => match step.action {
                ActionKind::Click
                | ActionKind::DoubleClick
                | ActionKind::Tap
                | ActionKind::Press => {
                    let verb = match step.action {
                        ActionKind::DoubleClick => "double-click",
                        ActionKind::Tap => "tap",
                        ActionKind::Press => "press",
                        _ => "click",
                    };
                    last.text = format!("{}, then {verb} it again.", without_stop(&last.text));
                    last.frame_after = step.frame_after.or(last.frame_after);
                    last.expectations.extend(step.expectations);
                    dedup(&mut last.expectations);
                }
                _ => {
                    last.expectations.extend(step.expectations);
                    dedup(&mut last.expectations);
                }
            },
            (ActionKind::Fill | ActionKind::Type, ActionKind::Press)
                if !before_typing
                    && (step.selector.is_none() || step.selector == last.selector) =>
            {
                if let Some(key) = &step.value {
                    last.keys.push(key.clone());
                }
                let keys: Vec<String> = last
                    .keys
                    .iter()
                    .map(|key| format!("**{}**", escape_markdown(&key_label(key))))
                    .collect();
                // The picture is the page as the whole step left it: after the key.
                if step.frame_after.is_some() {
                    last.frame_after = step.frame_after;
                    last.frames = step.frames.clone();
                }
                let base = last.text.split(", then press ").next().unwrap_or_default();
                last.text = format!(
                    "{}, then press {}.",
                    without_stop(base),
                    keys.join(", then ")
                );
                last.expectations.extend(step.expectations);
                dedup(&mut last.expectations);
            }
            (ActionKind::Press, ActionKind::Fill | ActionKind::Type)
                if last.selector.is_some() && step.selector == last.selector =>
            {
                let last = out.pop().expect("a step");
                let typed = lowercase_first(&step.text);
                // "Press **Ctrl+A** in the field, then type “x”." says the field once.
                let typed = match typed.rfind(" in ") {
                    Some(at) if last.text.contains(without_stop(&typed[at..])) => {
                        format!("{}.", &typed[..at])
                    }
                    _ => typed,
                };
                let text = format!("{}, then {typed}", without_stop(&last.text));
                let mut merged = absorb(step, [last]);
                merged.text = text;
                out.push(merged);
            }
            _ => out.push(step),
        }
    }
    out
}

/// `step` with the expectations of the steps folded into it before it.
fn absorb<const N: usize>(mut step: Step, before: [Step; N]) -> Step {
    let mut lines: Vec<String> = before.into_iter().flat_map(|s| s.expectations).collect();
    lines.append(&mut step.expectations);
    dedup(&mut lines);
    step.expectations = lines;
    step
}

/// The same action on the same element with the same value.
fn same(a: &Step, b: &Step) -> bool {
    a.action == b.action
        && a.selector == b.selector
        && a.value == b.value
        && a.context == b.context
        && a.action != ActionKind::Script
}

fn is_key(step: &Step, key: &str) -> bool {
    step.action == ActionKind::Press && step.value.as_deref() == Some(key)
}

fn without_stop(text: &str) -> &str {
    text.strip_suffix('.').unwrap_or(text)
}

fn lowercase_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A key as a reader presses it: `ControlOrMeta+a` → `Ctrl+A (Cmd+A on a Mac)`.
pub fn key_label(key: &str) -> String {
    let label = |mac: bool| {
        key.split('+')
            .map(|part| match part {
                "ControlOrMeta" if mac => "Cmd".to_owned(),
                "ControlOrMeta" | "Control" => "Ctrl".to_owned(),
                "Meta" => "Cmd".to_owned(),
                single if single.chars().count() == 1 => single.to_uppercase(),
                other => other.to_owned(),
            })
            .collect::<Vec<_>>()
            .join("+")
    };
    if key.contains("ControlOrMeta") {
        format!("{} ({} on a Mac)", label(false), label(true))
    } else {
        label(false)
    }
}

/// The frames around a step's input (`docs/architecture.md`, "Which frame shows a step"):
/// the last one recorded before it, and the one that shows the page as the step left it.
/// That is the last settled frame that isn't blank among those recorded after the input and
/// before the user's next step (any kind, same context) acts: until its input, as a click
/// waits there for its element while the page goes on loading. When the page is still
/// changing in the last of them (a dialog fading in as the test types into it), the change
/// is followed to where it settles: for typing, through later typing up to the next step that
/// isn't typing, else up to the next step; never past a page that scrolls (the box would no
/// longer fit) or a new page, nor for more than [`FOLLOW_MS`]. A click the screencast lagged
/// behind ([`caught_up`]) gives the step before it its frame instead. Also returns whether
/// the change was followed past the next step.
fn around(
    run: &Run,
    action: &Action,
    next: Next,
    looks: &mut Looks,
) -> (Option<usize>, Option<usize>, bool) {
    /// How long a change is followed: CSS transitions take 150 to 500 ms.
    const FOLLOW_MS: f64 = 1000.0;
    let in_context = |frame: &crate::Frame| frame.context == action.context;
    let before = run
        .frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| in_context(frame) && frame.pos < action.input_pos)
        .map(|(i, _)| i)
        .next_back();
    let next_input = next.next.map(|step| step.input_pos);
    let limit_input = next.limit.map(|step| step.input_pos);
    let window: Vec<usize> = run
        .frames
        .iter()
        .enumerate()
        .filter(|(_, frame)| {
            in_context(frame)
                && frame.pos > action.input_pos
                && next_input.is_none_or(|end| frame.pos < end)
        })
        .map(|(i, _)| i)
        .collect();
    if next.caught_up.is_some() {
        return (before, next.caught_up, false);
    }
    let Some(&last) = window.last() else {
        return (before, None, false);
    };
    let mut chosen = window
        .iter()
        .rev()
        .find(|&&i| !looks.blank(i))
        .copied()
        .unwrap_or(last);
    if looks.still(chosen) {
        return (before, Some(chosen), false);
    }
    let later: Vec<usize> = run
        .frames
        .iter()
        .enumerate()
        .skip(last + 1)
        .filter(|(_, frame)| {
            in_context(frame)
                && limit_input.is_none_or(|end| frame.pos < end)
                && frame.timestamp <= run.frames[last].timestamp + FOLLOW_MS
        })
        .map(|(i, _)| i)
        .collect();
    let mut previous = last;
    for i in later {
        if looks.diff(previous, i) >= SWAP || looks.scrolled(previous, i) {
            break;
        }
        previous = i;
        if looks.blank(i) {
            continue;
        }
        chosen = i;
        if looks.settled(i) {
            break;
        }
    }
    (before, Some(chosen), chosen > last)
}

/// A click's picture when the screencast lagged behind the test: the first frame after the
/// click, when the last one before it is stale and the click's own effect came later.
/// Stale: a check or wait passed after that frame and before the click, so the test saw more
/// than it shows, and the first frame after the click differs from it and came within
/// [`CATCH_UP_MS`] of the click's end (Cal.com's list painted only after the test, having
/// seen it, clicked "New"). The effect later: the page changes again within [`EFFECT_MS`] of
/// that frame (the dialog "New" opens fades in after it). A page that was only idle
/// sends no frame until the click changes it, and then usually nothing more.
fn caught_up(run: &Run, click: &Action, next: Option<&Action>, looks: &mut Looks) -> Option<usize> {
    const CATCH_UP_MS: f64 = 50.0;
    const EFFECT_MS: f64 = 1000.0;
    let in_context = |frame: &crate::Frame| frame.context == click.context;
    let before = run
        .frames
        .iter()
        .enumerate()
        .rfind(|(_, frame)| in_context(frame) && frame.pos < click.input_pos)?
        .0;
    let seen = run.frames[before].timestamp;
    let checked = run.actions.iter().any(|action| {
        action.context == click.context
            && action.error.is_none()
            && (action.method == "expect" || action.method.starts_with("waitFor"))
            && action
                .end
                .is_some_and(|end| end > seen && end <= click.start)
    });
    if !checked {
        return None;
    }
    let (first, frame) = run
        .frames
        .iter()
        .enumerate()
        .find(|(_, frame)| in_context(frame) && frame.pos > click.input_pos)?;
    if next.is_some_and(|next| frame.pos > next.input_pos)
        || frame.timestamp > click.end? + CATCH_UP_MS
        || looks.blank(first)
        || !looks.changed(before, first)
    {
        return None;
    }
    let later: Vec<usize> = run
        .frames
        .iter()
        .enumerate()
        .skip(first + 1)
        .filter(|(_, later)| in_context(later) && later.timestamp <= frame.timestamp + EFFECT_MS)
        .map(|(i, _)| i)
        .collect();
    later
        .into_iter()
        .any(|later| looks.changed(first, later))
        .then_some(first)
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
            .map(|url| url::clean(&absolute_url(run.base_url.as_deref(), url))),
        ActionKind::Fill => params["value"].as_str().map(url::clean_in_text),
        ActionKind::Type => params["text"].as_str().map(url::clean_in_text),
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
/// included), or the element recorded is a password field. What is typed there is left out
/// of every output and the model's prompt.
fn looks_secret(action: &Action) -> bool {
    if action
        .element
        .as_ref()
        .is_some_and(|element| element.input_type.as_deref() == Some("password"))
    {
        return true;
    }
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
    // The names the page gives the element (what the guide may call it): its label
    // (`aria-label` included), placeholder, title and text.
    if let Some(element) = &action.element {
        for name in [
            &element.label,
            &element.placeholder,
            &element.title,
            &element.text,
        ]
        .into_iter()
        .flatten()
        {
            text.push(' ');
            text.push_str(name);
        }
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

/// The sentence for opening `url` (already cleaned: no query string, ids and tokens as `…`).
/// With `base_url`, its origin replaces the recorded one. Without, a local address
/// (`localhost`, `*.localhost`, a private network's) isn't shown: "Open the app." for `/`,
/// "Open the **/invoices** page." otherwise.
fn open_sentence(url: &str, base_url: Option<&str>) -> String {
    let (origin, path) = url::split(url);
    let path = url::path_shape(path);
    if let Some(base) = base_url {
        let path = if origin.is_some() || path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
        let joined = format!("{}{path}", base.trim_end_matches('/'));
        return format!("Open **{}**.", escape_markdown(&joined));
    }
    let local = origin
        .as_deref()
        .is_some_and(|origin| url::is_local(url::host(origin)));
    match (local, path.as_str()) {
        (true, "" | "/") => "Open the app.".to_owned(),
        (true, path) => format!("Open the **{}** page.", escape_markdown(path)),
        (false, _) => format!(
            "Open **{}**.",
            escape_markdown(&format!("{}{path}", origin.unwrap_or_default()))
        ),
    }
}

/// `/settings` with base `http://localhost:3000/app` → `http://localhost:3000/settings`.
fn absolute_url(base: Option<&str>, url: &str) -> String {
    let Some(base) = base else {
        return url.to_owned();
    };
    if url::has_scheme(url) {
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

/// `target` is the phrase for the step's target (`the **Save** button`), when it has one.
fn sentence(
    kind: ActionKind,
    target: Option<&str>,
    value: Option<&str>,
    has_point: bool,
) -> String {
    let noun = target;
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
        ActionKind::Fill | ActionKind::Type if typed.is_none() => match noun {
            Some(target) => format!("Fill in {target}."),
            None => "Fill in the field.".to_owned(),
        },
        ActionKind::Fill if value.is_empty() => match noun {
            Some(target) => format!("Clear {target}."),
            None => "Clear the field.".to_owned(),
        },
        ActionKind::Fill | ActionKind::Type if noun.is_some() => {
            format!("Type “{value}” in {target}.")
        }
        ActionKind::Fill | ActionKind::Type => format!("Type “{value}”."),
        ActionKind::Press => {
            let key = escape_markdown(&key_label(&unescape(value)));
            match noun {
                Some(target) => format!("Press **{key}** in {target}."),
                None => format!("Press **{key}**."),
            }
        }
        ActionKind::Select => format!("Choose **{value}** in {target}."),
        ActionKind::Check => format!("Tick {target}."),
        ActionKind::Uncheck => format!("Untick {target}."),
        ActionKind::Upload => match (noun, value.is_empty()) {
            (Some(target), true) => format!("Upload a file with {target}."),
            (Some(target), false) => format!("Upload **{value}** with {target}."),
            (None, true) => "Upload a file.".to_owned(),
            (None, false) => format!("Upload **{value}**."),
        },
        ActionKind::Script => "The page changes here through a script.".to_owned(),
    }
}

/// Drops Markdown escapes: the key is escaped again once labelled.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            continue;
        }
        out.push(c);
    }
    out
}

/// A "what you should see" line for an `expect` call, or `None` for a check that doesn't
/// read as something on screen. `seen` holds the selectors acted on or shown before it: only
/// those are "no longer shown" when hidden.
fn expectation(action: &Action, seen: &HashSet<&str>) -> Option<String> {
    let params = &action.params;
    let selector = params["selector"].as_str()?;
    let secret = looks_secret(action);
    let parsed = Target::parse(selector);
    let expression = params["expression"].as_str()?;
    let purpose = match expression {
        "to.have.text" | "to.contain.text" | "to.have.value" => Use::CheckText,
        _ => Use::Act,
    };
    let naming = Naming::of(&parsed, action.element.as_ref(), None, purpose);
    let target = capitalize(&naming.phrase(false));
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
        .map(|text| escape_markdown(&url::clean_in_text(&text)));
    let substring = params["expectedText"][0]["matchSubstring"] == true;
    let not = if negated { " not" } else { "" };
    let filter: String = parsed
        .filters
        .iter()
        .map(|(has, text)| {
            let text = escape_markdown(&url::clean_in_text(text));
            if *has {
                format!(" with “{text}”")
            } else {
                format!(" without “{text}”")
            }
        })
        .collect();
    let line = match expression {
        "to.be.visible" if negated && seen.contains(selector) => {
            format!("{target}{filter} is no longer shown.")
        }
        "to.be.visible" if negated => format!("{target}{filter} is not shown."),
        "to.be.visible" => format!("{target}{filter} is shown."),
        "to.be.hidden" if negated => format!("{target}{filter} is shown."),
        "to.be.hidden" if seen.contains(selector) => {
            format!("{target}{filter} is no longer shown.")
        }
        "to.be.hidden" => format!("{target}{filter} is not shown."),
        "to.have.text" if expected.as_deref() == Some("") => {
            format!("{target}{filter} is{not} empty.")
        }
        "to.have.text" | "to.contain.text" => {
            let expected = expected?;
            let verb = if substring { "includes" } else { "reads" };
            if negated {
                format!(
                    "{target}{filter} does not {} “{expected}”.",
                    verb.trim_end_matches('s')
                )
            } else {
                format!("{target}{filter} {verb} “{expected}”.")
            }
        }
        "to.have.count" => {
            let count = params["expectedNumber"].as_f64()?;
            count_line(&naming, &target, &filter, count, negated)
        }
        "to.have.value" => format!("{target}{filter} does{not} hold “{}”.", expected?),
        "to.be.checked" => format!("{target}{filter} is{not} ticked."),
        "to.be.enabled" => format!(
            "{target}{filter} can{} be used.",
            if negated { "not" } else { "" }
        ),
        "to.be.disabled" => format!("{target}{filter} is{not} greyed out."),
        _ => return None,
    };
    Some(line)
}

/// A count check: "There is one row with “Paid” on screen.", "There are 3 rows on screen.";
/// for a named target, "The **Pay** button is shown twice."
fn count_line(naming: &Naming, target: &str, filter: &str, count: f64, negated: bool) -> String {
    if count.fract() != 0.0 || count < 0.0 {
        return format!("{target}{filter} is shown {count} times.");
    }
    let count = count as u64;
    if negated {
        return match count {
            0 => format!("{target}{filter} is shown."),
            1 => format!("{target}{filter} is not shown exactly once."),
            n => format!("{target}{filter} is not shown exactly {n} times."),
        };
    }
    match (&naming.name, &naming.noun) {
        // A kind of element, counted: "3 rows with “Paid” are shown."
        (None, Some(noun)) => match count {
            0 => format!("There is no {noun}{filter} on screen."),
            1 => format!("There is one {noun}{filter} on screen."),
            n => format!("There are {n} {}{filter} on screen.", plural(noun)),
        },
        _ => match count {
            0 => format!("{target}{filter} is not shown."),
            1 => format!("{target}{filter} is shown once."),
            2 => format!("{target}{filter} is shown twice."),
            n => format!("{target}{filter} is shown {n} times."),
        },
    }
}

fn plural(noun: &str) -> String {
    match noun {
        "status message" => "status messages".to_owned(),
        "menu item" => "menu items".to_owned(),
        "box" | "checkbox" => format!("{noun}es"),
        _ => format!("{noun}s"),
    }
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
    use crate::Element;
    use serde_json::json;

    /// A library call, as the reader makes it.
    fn call(method: &str, params: Value, start: f64, input_pos: usize) -> Action {
        Action {
            call_id: format!("call@{input_pos}"),
            method: method.to_owned(),
            params,
            start,
            end: None,
            point: None,
            bbox: None,
            error: None,
            group: Vec::new(),
            runner_params: None,
            title: None,
            element: None,
            context: 0,
            input_pos,
            has_input: true,
        }
    }

    fn frame(pos: usize, timestamp: f64) -> crate::Frame {
        crate::Frame {
            entry: String::new(),
            timestamp,
            width: 1280.0,
            context: 0,
            pos,
        }
    }

    fn texts(run: &Run) -> Vec<String> {
        steps(run, None).into_iter().map(|step| step.text).collect()
    }

    fn element(tag: &str) -> Element {
        Element {
            tag: tag.to_owned(),
            ..Element::default()
        }
    }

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
        // `://` in the query doesn't make the address absolute, and the query is left out.
        let next = "/login?next=https://app.example.com/dashboard&code=SECRETabc123";
        assert_eq!(
            absolute_url(Some("http://localhost:4173"), next),
            format!("http://localhost:4173{next}")
        );
        for (base_url, text) in [
            (None, "Open **/login**."),
            (Some("http://localhost:4173"), "Open the **/login** page."),
        ] {
            let run = Run {
                base_url: base_url.map(str::to_owned),
                actions: vec![call("goto", json!({ "url": next }), 0.0, 0)],
                ..Run::default()
            };
            let step = &steps(&run, None)[0];
            assert!(!format!("{step:?}").contains("SECRET"), "{step:?}");
            assert_eq!(step.text, text);
        }
    }

    fn fill(selector: &str, locator: Option<&str>) -> Action {
        let mut action = call(
            "fill",
            json!({ "selector": selector, "value": "hunter2" }),
            0.0,
            0,
        );
        action.runner_params = locator.map(|locator| json!({ "locator": locator }));
        action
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
        // Named nothing like a secret, but the page says it is a password field.
        let mut field = fill("#f2", None);
        field.element = Some(Element {
            input_type: Some("password".to_owned()),
            ..element("input")
        });
        assert!(looks_secret(&field));
    }

    #[test]
    fn addresses_opened_hide_local_hosts_tokens_and_queries() {
        assert_eq!(
            open_sentence("http://localhost:4173/", None),
            "Open the app."
        );
        assert_eq!(
            open_sentence("http://127.0.0.1:3000/invoices?tab=unpaid", None),
            "Open the **/invoices** page."
        );
        assert_eq!(
            open_sentence("http://[::1]:3000/settings", None),
            "Open the **/settings** page."
        );
        assert_eq!(
            open_sentence("http://acme.localhost:3000/", None),
            "Open the app."
        );
        assert_eq!(
            open_sentence(
                "http://192.168.1.20:8080/team/9f8e7d6c5b4a39281706/members",
                None
            ),
            "Open the **/team/…/members** page."
        );
        assert_eq!(
            open_sentence("https://example.com/a_b?session=s3cr3t", None),
            "Open **https://example.com/a\\_b**."
        );
        assert_eq!(
            open_sentence(
                "http://localhost:4173/invoices",
                Some("https://app.example.com/")
            ),
            "Open **https://app.example.com/invoices**."
        );
        assert_eq!(
            open_sentence(
                "http://localhost:4173/reset-password/0a1b2c3d4e5f60718293",
                Some("https://app.example.com/")
            ),
            "Open **https://app.example.com/reset-password/…**."
        );
        // steps.json's value is cleaned the same way.
        let run = Run {
            base_url: Some("http://localhost:3000".to_owned()),
            actions: vec![call(
                "goto",
                json!({ "url": "/invite/team-code?x=1" }),
                0.0,
                1,
            )],
            ..Run::default()
        };
        let step = &steps(&run, None)[0];
        assert_eq!(
            step.value.as_deref(),
            Some("http://localhost:3000/invite/…")
        );
        assert_eq!(step.text, "Open the **/invite/…** page.");
    }

    /// The demo's create-invoice run (Playwright 1.66, `slowMo: 100`), as recorded: each
    /// call's start and the event position of its input, each frame's position and
    /// `timestamp`. The fills, the select and the tick don't change the page much, so a
    /// rule that only stops at the next click showed all four fields filled on every one.
    /// The page opened shows the frame recorded while the click waited for its button.
    #[test]
    fn each_step_shows_the_frame_before_the_next_step_acts() {
        let run = Run {
            actions: vec![
                call("goto", json!({}), 1008.929, 5),
                call("click", json!({ "selector": "#new" }), 1192.382, 27),
                call("fill", json!({ "selector": "#customer" }), 1339.042, 48),
                call("fill", json!({ "selector": "#amount" }), 1450.205, 60),
                call("selectOption", json!({ "selector": "#due" }), 1561.448, 72),
                call("check", json!({ "selector": "#email" }), 1671.018, 88),
                call("click", json!({ "selector": "#create" }), 1788.309, 106),
                call("click", json!({ "selector": "#paid" }), 1925.533, 136),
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
        assert_eq!(shown, [1, 1, 3, 5, 6, 7, 7, 8]);
    }

    /// The pictures judged by made-up thumbnails, one per frame.
    fn seen(run: &Run, thumbs: Vec<Vec<u8>>) -> Vec<Step> {
        steps_seen(run, None, &mut Looks::with_thumbs(run, thumbs))
    }

    /// Cal.com's "New event type" dialog fades in over 300 ms, and the test types into it as
    /// soon as its fields exist: the frames after each fill show it barely there. A fill
    /// shows it once it settled, through the later typing but not past the next click; the
    /// page from before the fill didn't show the field, so it isn't used either.
    #[test]
    fn typing_into_a_dialog_fading_in_shows_it_settled() {
        use crate::looks::tests::{dialog, page};
        let mut submit = call("click", json!({ "selector": "#continue" }), 300.0, 20);
        submit.end = Some(320.0);
        let run = Run {
            actions: vec![
                call("click", json!({ "selector": "#new" }), 0.0, 1),
                call("fill", json!({ "selector": "#title" }), 100.0, 5),
                call("fill", json!({ "selector": "#length" }), 120.0, 7),
                submit,
            ],
            frames: vec![
                frame(0, 0.0),    // 0: the list
                frame(3, 50.0),   // 1: the list
                frame(6, 110.0),  // 2: the dialog, 20% there
                frame(8, 130.0),  // 3: 40%
                frame(9, 150.0),  // 4: 60%
                frame(10, 170.0), // 5: 80%
                frame(11, 190.0), // 6: all there
                frame(12, 400.0), // 7: the same
                frame(21, 450.0), // 8: the next page
            ],
            ..Run::default()
        };
        let mut thumbs = vec![page(0), page(0)];
        thumbs.extend([0.2, 0.4, 0.6, 0.8, 1.0, 1.0].map(dialog));
        thumbs.push(page(0).iter().map(|p| 255 - p).collect());
        let steps = seen(&run, thumbs.clone());
        let picked: Vec<_> = steps
            .iter()
            .map(|step| (step.frame_before, step.frame_after))
            .collect();
        assert_eq!(
            picked,
            [
                (Some(0), Some(1)),
                (Some(6), Some(6)),
                (Some(7), Some(7)),
                (Some(7), Some(8)),
            ]
        );
        // By position alone, each fill shows the frames right after it.
        assert_eq!(super::steps(&run, None)[1].frame_after, Some(2));
        // A page that scrolls while the dialog settles: the box measured on the fill would no
        // longer fit, so the fill shows the last frame before the scroll.
        thumbs[4] = page(5);
        thumbs[5] = page(5);
        thumbs[6] = page(5);
        let steps = seen(&run, thumbs);
        assert_eq!(steps[1].frame_after, Some(3));
    }

    /// Cal.com's list painted only after the test, having checked it was there, clicked
    /// "New": the frames before the click show it loading. The first frame after the click
    /// shows the list (the dialog it opens comes later), so the click and the page opened
    /// before it show that one. Without a check in between, the frame before stays.
    #[test]
    fn a_screencast_behind_the_test_catches_up_just_after_the_click() {
        use crate::looks::tests::{dialog, page};
        let mut expect = call("expect", json!({ "selector": "#list" }), 100.0, 4);
        expect.end = Some(150.0);
        expect.has_input = false;
        let mut click = call("click", json!({ "selector": "#new" }), 200.0, 10);
        click.end = Some(230.0);
        click.point = Some(Point { x: 1200.0, y: 40.0 });
        let mut run = Run {
            actions: vec![call("goto", json!({ "url": "/" }), 0.0, 0), expect, click],
            frames: vec![
                frame(1, 50.0),   // 0: loading
                frame(11, 240.0), // 1: the list
                frame(12, 400.0), // 2: the dialog
            ],
            ..Run::default()
        };
        let thumbs = vec![vec![240; page(0).len()], page(0), dialog(1.0)];
        let picked = |steps: Vec<Step>| (steps[0].frame_after, steps[1].frame_before);
        assert_eq!(picked(seen(&run, thumbs.clone())), (Some(1), Some(1)));
        run.actions.remove(1);
        assert_eq!(picked(seen(&run, thumbs)), (Some(0), Some(0)));
    }

    #[test]
    fn markdown_is_escaped() {
        assert_eq!(escape_markdown("a*b <i>[x]"), "a\\*b \\<i\\>\\[x\\]");
    }

    fn evaluate(selector: &str, start: f64, pos: usize) -> Action {
        let mut action = call(
            "waitForSelector",
            json!({ "selector": selector, "state": "attached" }),
            start,
            pos,
        );
        action.title = Some("Evaluate".to_owned());
        action
    }

    /// `locator.evaluate` helpers that set a form's fields and submit it: the trace has the
    /// elements, not what was done to them, so the step says so instead of jumping.
    #[test]
    fn elements_used_by_a_script_make_a_step_that_says_so() {
        let mut run = Run {
            actions: vec![
                call(
                    "click",
                    json!({ "selector": "internal:role=button[name=\"Add\"i]" }),
                    0.0,
                    1,
                ),
                evaluate("internal:role=dialog >> internal:label=\"Name\"i", 10.0, 3),
                evaluate(
                    "internal:role=dialog >> internal:label=\"Amount\"i",
                    20.0,
                    4,
                ),
                evaluate(
                    "internal:role=dialog >> internal:role=button[name=\"Save\"s]",
                    30.0,
                    5,
                ),
                call(
                    "click",
                    json!({ "selector": "internal:role=link[name=\"Home\"i]" }),
                    90.0,
                    9,
                ),
            ],
            frames: vec![frame(2, 5.0), frame(6, 40.0)],
            ..Run::default()
        };
        let steps = steps(&run, None);
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[1].action, ActionKind::Script);
        assert_eq!(
            steps[1].text,
            "Use the **Name** field, the **Amount** field and the **Save** button. The \
             recording doesn't show how: the test did this with a script."
        );
        assert_eq!(steps[1].frames[0], 1);
        // A script after which the page didn't change only read it: no step.
        run.frames.pop();
        assert_eq!(texts(&run).len(), 2);
    }

    #[test]
    fn typing_with_no_box_is_marked_where_the_click_that_opened_the_field_landed() {
        let mut click = call(
            "click",
            json!({ "selector": "internal:testid=[data-testid=\"amount\"s]" }),
            0.0,
            1,
        );
        click.point = Some(Point { x: 50.0, y: 20.0 });
        let typed = call(
            "type",
            json!({ "selector": "internal:testid=[data-testid=\"amount\"s] >> internal:role=textbox", "text": "12" }),
            10.0,
            3,
        );
        let other = call(
            "type",
            json!({ "selector": "internal:role=textbox", "text": "3" }),
            20.0,
            5,
        );
        let run = Run {
            actions: vec![click, typed, other],
            ..Run::default()
        };
        let steps = steps(&run, None);
        assert_eq!(steps[1].point, Some(Point { x: 50.0, y: 20.0 }));
        assert_eq!(steps[1].highlight, Highlight::Click);
        assert_eq!(steps[2].point, None);
    }

    #[test]
    fn the_element_recorded_names_test_ids_css_selectors_and_regexes() {
        let mut skip = call(
            "click",
            json!({ "selector": "internal:testid=[data-testid=\"dialog-not-now\"s]" }),
            0.0,
            1,
        );
        skip.element = Some(Element {
            text: Some("Not now".to_owned()),
            ..element("button")
        });
        let mut star = call(
            "click",
            json!({ "selector": "div >> svg >> nth=3" }),
            1.0,
            2,
        );
        star.element = Some(element("svg"));
        star.point = Some(Point { x: 1.0, y: 1.0 });
        let mut go = call(
            "click",
            json!({ "selector": "internal:role=button[name=/^Save(,|$)/]" }),
            2.0,
            3,
        );
        go.point = Some(Point { x: 1.0, y: 1.0 });
        let mut menu = call(
            "click",
            json!({ "selector": "internal:role=button" }),
            3.0,
            4,
        );
        menu.element = Some(Element {
            label: Some("Open menu".to_owned()),
            ..element("button")
        });
        let unknown = call(
            "click",
            json!({ "selector": "input[name=\"rows\\.1\\.email\"]" }),
            4.0,
            5,
        );
        let mut seeded = call(
            "click",
            json!({ "selector": "internal:role=option[name=\"Region 1765432109876\"i]" }),
            5.0,
            6,
        );
        seeded.point = Some(Point { x: 1.0, y: 1.0 });
        let run = Run {
            actions: vec![skip, star, go, menu, unknown, seeded],
            ..Run::default()
        };
        assert_eq!(
            texts(&run),
            [
                "Click the **Not now** button.",
                "Click the highlighted icon.",
                "Click the **Save** button.",
                "Click the **Open menu** button.",
                "Click the element.",
                "Click the **Region** option.",
            ]
        );
    }

    fn expect(selector: &str, expression: &str, extra: Value, pos: usize) -> Action {
        let mut params = json!({ "selector": selector, "expression": expression, "isNot": false });
        for (key, value) in extra.as_object().into_iter().flatten() {
            params[key] = value.clone();
        }
        call("expect", params, pos as f64, pos)
    }

    #[test]
    fn checks_keep_their_filter_read_well_and_are_said_once() {
        let rows =
            "internal:testid=[data-testid=\"table\"s] >> internal:testid=[data-testid=\"row\"s]";
        let run = Run {
            actions: vec![
                call(
                    "click",
                    json!({ "selector": "internal:role=link[name=\"Plans\"i]" }),
                    0.0,
                    1,
                ),
                expect(
                    &format!("{rows} >> internal:has-text=\"Monthly\"i"),
                    "to.have.count",
                    json!({ "expectedNumber": 1 }),
                    2,
                ),
                expect(
                    &format!("{rows} >> internal:has-text=\"Monthly\"i"),
                    "to.have.count",
                    json!({ "expectedNumber": 1 }),
                    3,
                ),
                expect(rows, "to.have.count", json!({ "expectedNumber": 3 }), 4),
                expect(
                    "internal:role=row",
                    "to.have.count",
                    json!({ "expectedNumber": 0 }),
                    5,
                ),
                expect(
                    "internal:role=button[name=\"Pay\"i]",
                    "to.have.count",
                    json!({ "expectedNumber": 2 }),
                    6,
                ),
                expect("internal:text=\"Saved\"i", "to.be.hidden", json!({}), 7),
                expect(
                    "internal:role=link[name=\"Plans\"i]",
                    "to.be.hidden",
                    json!({}),
                    8,
                ),
                expect("internal:text=\"Draft\"i", "to.be.visible", json!({}), 9),
                expect(
                    "internal:text=\"Draft\"i",
                    "to.be.visible",
                    json!({ "isNot": true }),
                    10,
                ),
            ],
            ..Run::default()
        };
        assert_eq!(
            steps(&run, None)[0].expectations,
            [
                "There is one row with “Monthly” on screen.",
                "There are 3 rows on screen.",
                "There is no row on screen.",
                "The **Pay** button is shown twice.",
                "**Saved** is not shown.",
                "The **Plans** link is no longer shown.",
                "**Draft** is shown.",
                "**Draft** is no longer shown.",
            ]
        );
    }

    #[test]
    fn hook_and_retried_navigations_and_helper_keys_fold_into_their_steps() {
        let enter = || call("keyboardPress", json!({ "key": "Enter" }), 0.0, 0);
        let mut focus = call(
            "focus",
            json!({ "selector": "internal:role=row[name=\"Ana\"i] >> internal:role=button" }),
            0.0,
            0,
        );
        focus.element = Some(Element {
            label: Some("Actions".to_owned()),
            ..element("button")
        });
        let field = "internal:label=\"Amount\"i";
        let mut actions = vec![
            call("goto", json!({ "url": "http://localhost:3000/" }), 0.0, 0),
            call("goto", json!({ "url": "http://localhost:3000/" }), 0.0, 0),
            focus.clone(),
            enter(),
            call("keyboardPress", json!({ "key": "Escape" }), 0.0, 0),
            focus,
            enter(),
            call(
                "click",
                json!({ "selector": "internal:role=menuitem[name=\"Remove\"i]" }),
                0.0,
                0,
            ),
            call("type", json!({ "selector": field, "text": "12" }), 0.0, 0),
            call("keyboardPress", json!({ "key": "Tab" }), 0.0, 0),
            call(
                "press",
                json!({ "selector": field, "key": "ControlOrMeta+a" }),
                0.0,
                0,
            ),
            call("fill", json!({ "selector": field, "value": "15" }), 0.0, 0),
            call("keyboardPress", json!({ "key": "Enter" }), 0.0, 0),
            call(
                "click",
                json!({ "selector": "internal:text=\"Notes\"s" }),
                0.0,
                0,
            ),
            call(
                "click",
                json!({ "selector": "internal:text=\"Notes\"s" }),
                0.0,
                0,
            ),
            call("keyboardPress", json!({ "key": "Escape" }), 0.0, 0),
        ];
        for (i, action) in actions.iter_mut().enumerate() {
            action.start = i as f64;
            action.input_pos = i;
        }
        let run = Run {
            actions,
            ..Run::default()
        };
        assert_eq!(
            texts(&run),
            [
                "Open the app.",
                "Press **Enter** on the **Actions** button.",
                "Click the **Remove** menu item.",
                "Type “12” in the **Amount** field, then press **Tab**.",
                "Press **Ctrl+A (Cmd+A on a Mac)** in the **Amount** field, then type “15”, then \
                 press **Enter**.",
                "Click **Notes**, then click it again.",
                "Press **Escape**.",
            ]
        );
    }

    /// `page.keyboard.type` after a click types where the click put the focus; a key after
    /// typing is shown by the page after the key.
    #[test]
    fn keyboard_typing_joins_the_click_and_a_folded_key_shows_the_page_after_it() {
        let mut click = call(
            "click",
            json!({ "selector": "internal:label=\"Name\"i" }),
            0.0,
            1,
        );
        click.bbox = Some(Rect {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0,
        });
        let run = Run {
            actions: vec![
                click,
                call("keyboardType", json!({ "text": "Sam" }), 10.0, 3),
                call("keyboardPress", json!({ "key": "Enter" }), 20.0, 5),
            ],
            frames: vec![frame(0, 0.0), frame(4, 15.0), frame(6, 25.0)],
            ..Run::default()
        };
        let steps = steps(&run, None);
        assert_eq!(steps.len(), 1);
        assert_eq!(
            steps[0].text,
            "Click the **Name** field, then type “Sam”, then press **Enter**."
        );
        assert_eq!(
            steps[0].bbox,
            Some(Rect {
                x: 1.0,
                y: 2.0,
                width: 3.0,
                height: 4.0
            })
        );
        assert_eq!((steps[0].frames[0], steps[0].frame_after), (2, Some(2)));
    }

    /// `getByLabel('Password').click()` (or `.focus()`) then `keyboard.type(…)`: the text
    /// typed has no target of its own, so the field the click or focus chose decides.
    #[test]
    fn keyboard_typing_into_a_secret_field_a_click_or_focus_chose_is_left_out() {
        let run = Run {
            actions: vec![
                call(
                    "click",
                    json!({ "selector": "internal:label=\"Password\"i" }),
                    0.0,
                    1,
                ),
                call("keyboardType", json!({ "text": "hunter2pass" }), 10.0, 3),
            ],
            ..Run::default()
        };
        let found = steps(&run, None);
        assert!(!format!("{found:?}").contains("hunter2pass"), "{found:?}");
        assert_eq!(found[1].value, None);
        assert_eq!(found[1].text, "Fill in the field.");

        let mut run = Run {
            actions: vec![
                call("goto", json!({ "url": "/" }), 0.0, 1),
                call("focus", json!({ "selector": "#f2" }), 5.0, 2),
                call("keyboardType", json!({ "text": "hunter2pass" }), 10.0, 3),
            ],
            ..Run::default()
        };
        run.actions[1].element = Some(Element {
            label: Some("Recovery code".to_owned()),
            placeholder: Some("API key".to_owned()),
            ..element("input")
        });
        assert!(!format!("{:?}", steps(&run, None)).contains("hunter2pass"));

        // After a fill into the secret field, the same.
        let run_after_fill = Run {
            actions: vec![
                fill("internal:label=\"Password\"i", None),
                call("keyboardType", json!({ "text": "hunter2pass" }), 10.0, 3),
            ],
            ..Run::default()
        };
        assert!(!format!("{:?}", steps(&run_after_fill, None)).contains("hunter2pass"));

        // Not a secret field: the text stays.
        run.actions[1].element = Some(element("input"));
        assert_eq!(steps(&run, None)[1].value.as_deref(), Some("hunter2pass"));
    }

    /// `page.locator('#search').fill(…)` on `<label for=search>API key</label>`: the selector
    /// says nothing, the name the guide shows does.
    #[test]
    fn a_field_the_page_names_as_secret_is_secret() {
        for (label, placeholder, title) in [
            (Some("API key"), None, None),
            (None, Some("Access token"), None),
            (None, None, Some("Client secret")),
        ] {
            let mut field = fill("#search", None);
            field.element = Some(Element {
                label: label.map(str::to_owned),
                placeholder: placeholder.map(str::to_owned),
                title: title.map(str::to_owned),
                ..element("input")
            });
            assert!(looks_secret(&field), "{label:?} {placeholder:?} {title:?}");
            let run = Run {
                actions: vec![field],
                ..Run::default()
            };
            let steps = steps(&run, None);
            assert_eq!(steps[0].value, None);
            assert!(!steps[0].text.contains("hunter2"), "{}", steps[0].text);
        }
        let mut field = fill("#search", None);
        field.element = Some(Element {
            label: Some("Search".to_owned()),
            ..element("input")
        });
        assert!(!looks_secret(&field));
    }

    #[test]
    fn typing_into_a_combobox_is_typing_into_a_field_and_uploads_read_well() {
        let run = Run {
            actions: vec![
                call(
                    "fill",
                    json!({ "selector": "internal:testid=[data-testid=\"notes\"s] >> internal:role=combobox", "value": "Lunch" }),
                    0.0,
                    1,
                ),
                call(
                    "setInputFiles",
                    json!({ "localPaths": ["/tmp/x/budget.json"] }),
                    1.0,
                    2,
                ),
            ],
            ..Run::default()
        };
        assert_eq!(
            texts(&run),
            ["Type “Lunch” in the field.", "Upload **budget.json**."]
        );
    }
}
