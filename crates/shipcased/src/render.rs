//! Rendering the guide as Markdown (`guide.md`, images linked) and as one self-contained
//! HTML page (`guide.html`, images embedded) for people who never open a terminal.

use std::fmt::Write as _;
use std::path::Path;

use base64::Engine as _;

use crate::guide::{Guide, GuideStep, GuideTest};

const NO_SCREENSHOTS: &str =
    "This test's trace has no screenshots, so this part of the guide is text only.";

pub fn markdown(guide: &Guide) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# {}\n", guide.title);
    let _ = writeln!(out, "{}\n", intro(guide));
    for test in &guide.tests {
        if guide.tests.len() > 1 {
            let _ = writeln!(out, "## {}\n", test.heading);
        }
        if !test.has_screenshots {
            let _ = writeln!(out, "> {NO_SCREENSHOTS}\n");
        }
        let level = if guide.tests.len() > 1 { "###" } else { "##" };
        for (title, steps) in test.sections() {
            if let Some(title) = title {
                let _ = writeln!(out, "{level} {title}\n");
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
    if let Some(error) = &step.step.error {
        let _ = writeln!(out, "> This step failed in the test run: {error}\n");
    }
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

fn intro(guide: &Guide) -> String {
    if let Some(intro) = &guide.intro {
        return intro.clone();
    }
    let steps: usize = guide.tests.iter().map(|test| test.steps.len()).sum();
    let tests = guide.tests.len();
    format!(
        "{steps} step{} from {tests} recorded test run{}. The screenshots come from the run; \
         the highlighted box marks where to click or type.",
        if steps == 1 { "" } else { "s" },
        if tests == 1 { "" } else { "s" },
    )
}

/// `Click the **Save** button.` → `Click the Save button.`
fn plain(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

/// Escapes HTML, then turns `**bold**` and `` `code` `` into tags.
fn inline(text: &str) -> String {
    let escaped = escape(text);
    let mut out = String::with_capacity(escaped.len());
    let mut bold = false;
    let mut code = false;
    let mut rest = escaped.as_str();
    while let Some(i) = rest.find(['*', '`']) {
        out.push_str(&rest[..i]);
        if rest[i..].starts_with("**") {
            out.push_str(if bold { "</strong>" } else { "<strong>" });
            bold = !bold;
            rest = &rest[i + 2..];
        } else if rest[i..].starts_with('`') {
            out.push_str(if code { "</code>" } else { "<code>" });
            code = !code;
            rest = &rest[i + 1..];
        } else {
            out.push('*');
            rest = &rest[i + 1..];
        }
    }
    out.push_str(rest);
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

/// An image from the output directory as a `data:` URL, so the page works on its own.
fn embedded(out_dir: &Path, relative: &str) -> Result<String, String> {
    let path = out_dir.join(relative);
    let bytes = std::fs::read(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let mime = if relative.ends_with(".png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    Ok(format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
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
.failed { margin-top: 12px; padding: 10px 14px; background: #fff0f0; border-radius: 8px; color: #8a1c1c; }
.note { padding: 12px 16px; background: #fff8e6; border-radius: 8px; color: #6b4d00; }
.result { margin: 24px 0; }
code { font: 0.92em ui-monospace, SFMono-Regular, Menlo, monospace; background: #eef0f6; padding: 1px 5px; border-radius: 4px; }
footer { margin-top: 48px; color: var(--muted); font-size: 14px; }
"#;

pub fn html(guide: &Guide, out_dir: &Path) -> Result<String, String> {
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
        html_test(&mut out, guide, test, out_dir)?;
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
    Ok(out)
}

fn html_test(
    out: &mut String,
    guide: &Guide,
    test: &GuideTest,
    out_dir: &Path,
) -> Result<(), String> {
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
            if let Some(error) = &step.step.error {
                let _ = writeln!(
                    out,
                    "<p class=\"failed\">This step failed in the test run: {}</p>",
                    escape(error)
                );
            }
            if let Some(screenshot) = &step.screenshot {
                let _ = writeln!(
                    out,
                    "<img src=\"{}\" alt=\"Step {}: {}\" loading=\"lazy\">",
                    embedded(out_dir, screenshot)?,
                    step.number,
                    escape(&plain(&step.step.text)),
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
            embedded(out_dir, result)?
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_markup_is_escaped_first() {
        assert_eq!(
            inline("Click the **<New>** button, then `#id`."),
            "Click the <strong>&lt;New&gt;</strong> button, then <code>#id</code>."
        );
        assert_eq!(inline("a * b"), "a * b");
    }
}
