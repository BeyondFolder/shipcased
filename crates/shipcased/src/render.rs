//! Rendering the guide as Markdown (`guide.md`, images linked) and as one self-contained
//! HTML page (`guide.html`, images embedded) for people who never open a terminal.
//!
//! Step sentences and "you should see" lines are Markdown, with recorded names and values
//! already escaped. Titles, the intro and headings are plain text, escaped here.

use std::fmt::Write as _;

use base64::Engine as _;
use shipcased_trace::{ActionKind, Highlight, escape_markdown};

use crate::guide::{Guide, GuideStep, GuideTest};

const NO_SCREENSHOTS: &str =
    "This test's trace has no screenshots, so this part of the guide is text only.";

pub fn markdown(guide: &Guide) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {}\n", escape_markdown(&guide.title));
    let _ = writeln!(out, "{}\n", escape_markdown(&intro(guide)));
    for test in &guide.tests {
        if guide.tests.len() > 1 {
            let _ = writeln!(out, "## {}\n", escape_markdown(&test.heading));
        }
        if !test.has_screenshots {
            let _ = writeln!(out, "> {NO_SCREENSHOTS}\n");
        }
        let level = if guide.tests.len() > 1 { "###" } else { "##" };
        for (title, steps) in test.sections() {
            if let Some(title) = title {
                let _ = writeln!(out, "{level} {}\n", escape_markdown(&title));
            }
            for step in steps {
                markdown_step(&mut out, step);
            }
        }
        if let Some(result) = &test.result_screenshot {
            let _ = writeln!(out, "**Result:**\n\n![The page at the end]({result})\n");
        }
    }
    if let Some(model) = &guide.model {
        let _ = writeln!(out, "---\n\n_{}_", written_by(model));
    }
    out
}

/// Who wrote the text, said where a model did.
fn written_by(model: &str) -> String {
    format!("The steps and screenshots come from a recorded test run; the wording is by {model}.")
}

fn markdown_step(out: &mut String, step: &GuideStep) {
    let _ = writeln!(out, "**Step {}.** {}\n", step.number, step.step.text);
    if let Some(screenshot) = &step.screenshot {
        let _ = writeln!(
            out,
            "![Step {}: {}]({screenshot})\n",
            step.number,
            plain(&step.step.text)
        );
    }
    if !step.step.expectations.is_empty() {
        out.push_str("You should see:\n\n");
        for line in &step.step.expectations {
            let _ = writeln!(out, "- {line}");
        }
        out.push('\n');
    }
}

/// The model's intro, or how many steps and runs; then what the pictures' marks mean.
fn intro(guide: &Guide) -> String {
    let intro = guide.intro.clone().unwrap_or_else(|| {
        let steps: usize = guide.tests.iter().map(|test| test.steps.len()).sum();
        let tests = guide.tests.len();
        format!(
            "{steps} step{} from {tests} recorded test run{}.",
            if steps == 1 { "" } else { "s" },
            if tests == 1 { "" } else { "s" },
        )
    });
    match marks(guide) {
        Some(marks) => format!("{intro} {marks}"),
        None => intro,
    }
}

/// What the screenshots' marks mean, said only for the marks this guide draws (`annotate`):
/// a box around the element, an arrow at a click the trace has no box for, none at all.
fn marks(guide: &Guide) -> Option<String> {
    let pictured = || {
        guide
            .tests
            .iter()
            .flat_map(|test| &test.steps)
            .filter(|step| step.screenshot.is_some())
    };
    pictured().next()?;
    let marked = |step: &&GuideStep| step.step.highlight != Highlight::None;
    let boxes = pictured().any(|step| marked(&step) && step.step.bbox.is_some());
    let arrows = pictured()
        .any(|step| marked(&step) && step.step.bbox.is_none() && step.step.point.is_some());
    let unmarked = pictured().any(|step| {
        !marked(&step)
            && !matches!(
                step.step.action,
                ActionKind::Navigate | ActionKind::GoBack | ActionKind::Script
            )
    });
    let mut parts = Vec::new();
    if boxes {
        parts.push("an orange box marks the element to click or type in");
    }
    if arrows {
        parts.push(if boxes {
            "an orange arrow points at the spot when the recording has no outline of the element"
        } else {
            "an orange arrow points at the spot to click or type in"
        });
    }
    if unmarked {
        parts.push(if parts.is_empty() {
            "they carry no marks, as the recording didn't say where on the page each step acted"
        } else {
            "a step without a mark shows the page as it was"
        });
    }
    let parts = match parts.as_slice() {
        [] => return None,
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    };
    Some(format!("The screenshots come from the run: {parts}."))
}

/// `Click the **Save** button.` → `Click the Save button.` Markdown escapes stay, as the
/// alt text is Markdown too.
fn plain(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

/// Turns the Markdown of a step (`**bold**`, `` `code` ``, `\*` escapes) into HTML, with
/// everything else escaped.
fn inline(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut bold = false;
    let mut code = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '`' => {
                out.push_str(if code { "</code>" } else { "<code>" });
                code = !code;
            }
            // Inside code, Markdown reads nothing else.
            _ if code => out.push_str(&escape(&c.to_string())),
            '\\' if chars.peek().is_some_and(char::is_ascii_punctuation) => {
                let next = chars.next().unwrap_or(c);
                out.push_str(&escape(&next.to_string()));
            }
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
                out.push_str(if bold { "</strong>" } else { "<strong>" });
                bold = !bold;
            }
            _ => out.push_str(&escape(&c.to_string())),
        }
    }
    if code {
        out.push_str("</code>");
    }
    if bold {
        out.push_str("</strong>");
    }
    out
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A screenshot as a `data:` URL, so the page works on its own.
fn embedded(guide: &Guide, relative: &str) -> String {
    let bytes = guide.images.get(relative).map_or(&[][..], Vec::as_slice);
    let mime = if relative.ends_with(".png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

const STYLE: &str = r#"
:root { color-scheme: light; --accent: #ff5a1f; --ink: #1d2230; --muted: #626a7e; --line: #e3e6ee; }
* { box-sizing: border-box; }
body { margin: 0; background: #f6f7fb; color: var(--ink); font: 16px/1.6 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }
main { max-width: 920px; margin: 0 auto; padding: 48px 24px 80px; }
h1 { font-size: 32px; line-height: 1.2; margin: 0 0 8px; }
.intro { color: var(--muted); margin: 0 0 32px; }
h2 { font-size: 24px; margin: 48px 0 8px; }
h3 { font-size: 19px; margin: 36px 0 12px; padding-top: 8px; border-top: 1px solid var(--line); }
.step { background: #fff; border: 1px solid var(--line); border-radius: 12px; padding: 18px 20px; margin: 16px 0; }
.step p { margin: 0; }
.step .what { display: flex; gap: 12px; align-items: baseline; }
.number { flex: none; display: inline-grid; place-items: center; width: 28px; height: 28px; border-radius: 50%; background: var(--accent); color: #fff; font-weight: 700; font-size: 14px; }
.step img, .result img { display: block; width: 100%; height: auto; margin-top: 14px; border: 1px solid var(--line); border-radius: 8px; }
.see { margin: 14px 0 0; padding: 10px 14px; background: #f0faf3; border-radius: 8px; color: #1f5b35; font-size: 15px; }
.see ul { margin: 4px 0 0; padding-left: 20px; }
.note { padding: 12px 16px; background: #fff8e6; border-radius: 8px; color: #6b4d00; }
.result { margin: 24px 0; }
code { font: 0.92em ui-monospace, SFMono-Regular, Menlo, monospace; background: #eef0f6; padding: 1px 5px; border-radius: 4px; }
footer { margin-top: 48px; color: var(--muted); font-size: 14px; }
"#;

pub fn html(guide: &Guide) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<main>\n\
         <h1>{title}</h1>\n<p class=\"intro\">{intro}</p>\n",
        title = escape(&guide.title),
        intro = escape(&intro(guide)),
    );
    for test in &guide.tests {
        html_test(&mut out, guide, test);
    }
    let _ = write!(
        out,
        "<footer>Made by shipcased from a Playwright trace: the steps and screenshots come \
         from the test run.{}</footer>\n</main>\n</body>\n</html>\n",
        guide
            .model
            .as_deref()
            .map_or(String::new(), |model| format!(
                " The wording is by {}.",
                escape(model)
            ))
    );
    out
}

fn html_test(out: &mut String, guide: &Guide, test: &GuideTest) {
    let several = guide.tests.len() > 1;
    if several {
        let _ = writeln!(out, "<h2>{}</h2>", escape(&test.heading));
    }
    if !test.has_screenshots {
        let _ = writeln!(out, "<p class=\"note\">{}</p>", escape(NO_SCREENSHOTS));
    }
    let tag = if several { "h3" } else { "h2" };
    for (title, steps) in test.sections() {
        if let Some(title) = title {
            let _ = writeln!(out, "<{tag}>{}</{tag}>", escape(&title));
        }
        for step in steps {
            let _ = write!(
                out,
                "<section class=\"step\" id=\"step-{n}\">\n<p class=\"what\"><span class=\"number\">{n}</span><span>{text}</span></p>\n",
                n = step.number,
                text = inline(&step.step.text),
            );
            if let Some(screenshot) = &step.screenshot {
                let _ = writeln!(
                    out,
                    "<img src=\"{}\" alt=\"Step {}: {}\" loading=\"lazy\">",
                    embedded(guide, screenshot),
                    step.number,
                    escape(&unescape(&plain(&step.step.text))),
                );
            }
            if !step.step.expectations.is_empty() {
                out.push_str("<div class=\"see\">You should see:<ul>");
                for line in &step.step.expectations {
                    let _ = write!(out, "<li>{}</li>", inline(line));
                }
                out.push_str("</ul></div>\n");
            }
            out.push_str("</section>\n");
        }
    }
    if let Some(result) = &test.result_screenshot {
        let _ = writeln!(
            out,
            "<div class=\"result\"><strong>Result:</strong><img src=\"{}\" alt=\"The page at the end\" loading=\"lazy\"></div>",
            embedded(guide, result)
        );
    }
}

/// Drops Markdown's backslash escapes: `a\*b` → `a*b`.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn guide(steps: Vec<(ActionKind, Highlight, bool, bool)>) -> Guide {
        let steps = steps
            .into_iter()
            .enumerate()
            .map(|(i, (action, highlight, bbox, point))| {
                let mut step = shipcased_trace::Step::default();
                step.action = action;
                step.highlight = highlight;
                step.bbox = bbox.then_some(shipcased_trace::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                });
                step.point = point.then_some(shipcased_trace::Point { x: 0.0, y: 0.0 });
                GuideStep {
                    number: i + 1,
                    screenshot: Some(format!("steps/{i}.jpg")),
                    recorded_text: None,
                    step,
                }
            })
            .collect();
        Guide {
            schema_version: 1,
            title: "T".to_owned(),
            intro: None,
            model: None,
            tests: vec![GuideTest {
                heading: "T".to_owned(),
                test: None,
                trace: "t.zip".to_owned(),
                playwright_version: None,
                browser: None,
                has_screenshots: true,
                steps,
                result_screenshot: None,
                section_headings: Default::default(),
            }],
            warnings: Vec::new(),
            images: Default::default(),
        }
    }

    #[test]
    fn the_intro_says_what_the_marks_drawn_mean() {
        let click = (ActionKind::Click, Highlight::Click, true, true);
        let arrow = (ActionKind::Click, Highlight::Click, false, true);
        let bare = (ActionKind::Press, Highlight::None, false, false);
        let open = (ActionKind::Navigate, Highlight::None, false, false);
        assert_eq!(
            intro(&guide(vec![open, click])),
            "2 steps from 1 recorded test run. The screenshots come from the run: an orange box \
             marks the element to click or type in."
        );
        assert_eq!(
            intro(&guide(vec![arrow, bare])),
            "2 steps from 1 recorded test run. The screenshots come from the run: an orange \
             arrow points at the spot to click or type in, and a step without a mark shows the \
             page as it was."
        );
        assert!(
            intro(&guide(vec![click, arrow]))
                .contains("box marks the element to click or type in, and an orange arrow points")
        );
    }

    #[test]
    fn inline_markup_is_escaped_first() {
        assert_eq!(
            inline("Click the **<New>** button, then `#id`."),
            "Click the <strong>&lt;New&gt;</strong> button, then <code>#id</code>."
        );
        assert_eq!(inline("a * b"), "a * b");
        assert_eq!(
            inline("Type “\\<img\\> a\\*\\*b” in **x**, `a**b<`."),
            "Type “&lt;img&gt; a**b” in <strong>x</strong>, <code>a**b&lt;</code>."
        );
        assert_eq!(unescape("a\\*b\\\\c"), "a*b\\c");
    }
}
