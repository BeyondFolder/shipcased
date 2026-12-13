//! `shipcased guide` on real Playwright traces of the demo app.

mod common;

use std::fs;

use common::{
    copy_trace_without, create_invoice_trace, demo_results, edit_trace, guide, in_events,
    in_runner_events, read, shipcased, with_test_error,
};

#[test]
fn a_test_results_directory_gives_one_guide_for_every_trace() {
    let out = tempfile::tempdir().unwrap();
    let run = guide(&demo_results(), out.path());
    assert!(
        run.stdout
            .contains("11 step(s) from 2 trace(s), 11 screenshot(s)"),
        "{run:#?}"
    );
    assert_eq!(run.stderr, "");

    insta::assert_snapshot!("demo_steps_json", read(&out.path().join("steps.json")));
    insta::assert_snapshot!("demo_guide_md", read(&out.path().join("guide.md")));

    // Every screenshot the guide names exists and is a full-size frame.
    let steps: serde_json::Value =
        serde_json::from_str(&read(&out.path().join("steps.json"))).unwrap();
    for test in steps["tests"].as_array().unwrap() {
        for step in test["steps"].as_array().unwrap() {
            let path = out.path().join(step["screenshot"].as_str().unwrap());
            let image = image::open(&path).unwrap();
            // Playwright scales screencast frames down to fit 800×800: a 1280×720 viewport
            // gives 800×450 frames.
            assert_eq!(
                (image.width(), image.height()),
                (800, 450),
                "{}",
                path.display()
            );
        }
    }

    // The HTML page stands alone: its images are embedded, not linked.
    let html = read(&out.path().join("guide.html"));
    // 11 steps, plus the first test's end state (the second ends on its last step's picture).
    assert_eq!(
        html.matches("<img src=\"data:image/jpeg;base64,").count(),
        12
    );
    assert!(!html.contains("src=\"steps/"));
}

#[test]
fn the_highlight_is_drawn_around_the_clicked_element() {
    let out = tempfile::tempdir().unwrap();
    guide(&create_invoice_trace(), out.path());
    let steps: serde_json::Value =
        serde_json::from_str(&read(&out.path().join("steps.json"))).unwrap();
    // Step 2 clicks "+ New invoice".
    let step = &steps["tests"][0]["steps"][1];
    assert_eq!(step["action"], "click");
    let image = image::open(out.path().join(step["screenshot"].as_str().unwrap()))
        .unwrap()
        .to_rgb8();
    // The box is in CSS pixels of the 1280-wide viewport; the frame is 800 wide.
    let scale = 800.0 / 1280.0;
    let left = step["box"]["x"].as_f64().unwrap() * scale - 6.0 + 1.0;
    let middle = (step["box"]["y"].as_f64().unwrap()
        + step["box"]["height"].as_f64().unwrap() / 2.0)
        * scale;
    let [r, g, b] = image.get_pixel(left as u32, middle as u32).0;
    assert!(
        r > 200 && g < 140 && b < 100,
        "not the highlight colour: {r} {g} {b}"
    );
    // Far from the button, the page is dimmed: the page background is light grey, ~245.
    let [r, _, _] = image.get_pixel(400, 400).0;
    assert!(r < 170, "not dimmed: {r}");
}

#[test]
fn a_single_trace_is_titled_after_its_test() {
    let out = tempfile::tempdir().unwrap();
    guide(&create_invoice_trace(), out.path());
    let md = read(&out.path().join("guide.md"));
    assert!(
        md.starts_with("# Create an invoice and mark it as paid\n"),
        "{md}"
    );
    let steps: serde_json::Value =
        serde_json::from_str(&read(&out.path().join("steps.json"))).unwrap();
    assert_eq!(steps["tests"][0]["trace"], "trace.zip");
    // The name comes from the test file embedded in the trace, read with assertrust-ir.
    assert_eq!(steps["tests"][0]["test"]["from"], "source");
}

#[test]
fn a_trace_without_screenshots_gives_a_text_only_guide() {
    let dir = tempfile::tempdir().unwrap();
    let trace = dir.path().join("trace.zip");
    copy_trace_without(&create_invoice_trace(), &trace, |name| {
        name.starts_with("screencast/")
    });
    let out = dir.path().join("out");
    let run = guide(&trace, &out);
    assert!(run.stderr.contains("has no screenshots"), "{run:#?}");
    assert!(run.stdout.contains("0 screenshot(s)"), "{run:#?}");
    insta::assert_snapshot!("no_screenshots_guide_md", read(&out.join("guide.md")));
    assert_eq!(fs::read_dir(out.join("steps")).unwrap().count(), 0);
    assert!(read(&out.join("guide.html")).contains("text only"));
}

#[test]
fn without_the_runner_events_steps_have_no_titles_but_the_test_is_still_named() {
    let dir = tempfile::tempdir().unwrap();
    let trace = dir.path().join("trace.zip");
    copy_trace_without(&create_invoice_trace(), &trace, |name| name == "test.trace");
    let out = dir.path().join("out");
    let run = guide(&trace, &out);
    assert!(run.stderr.contains("no `test.step` titles"), "{run:#?}");
    let steps: serde_json::Value = serde_json::from_str(&read(&out.join("steps.json"))).unwrap();
    let test = &steps["tests"][0];
    assert_eq!(
        test["test"]["name"],
        "create an invoice and mark it as paid"
    );
    assert_eq!(test["test"]["from"], "source");
    assert_eq!(test["steps"].as_array().unwrap().len(), 8);
    assert!(
        test["steps"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["group"] == serde_json::json!([]))
    );
}

#[test]
fn rerunning_replaces_earlier_output() {
    let out = tempfile::tempdir().unwrap();
    guide(&demo_results(), out.path());
    guide(&create_invoice_trace(), out.path());
    let mut files: Vec<String> = fs::read_dir(out.path().join("steps"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            "01.jpg",
            "02.jpg",
            "03.jpg",
            "04.jpg",
            "05.jpg",
            "06.jpg",
            "07.jpg",
            "08-result.jpg",
            "08.jpg"
        ]
    );
}

#[test]
fn missing_or_empty_input_is_a_tool_error() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let out = out.to_str().unwrap();

    let missing = dir.path().join("nope.zip");
    let run = shipcased(&[
        "guide",
        "--no-model",
        "--trace",
        missing.to_str().unwrap(),
        "--out",
        out,
    ]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("no such file"), "{run:#?}");

    let empty = dir.path().join("test-results");
    fs::create_dir(&empty).unwrap();
    let run = shipcased(&[
        "guide",
        "--no-model",
        "--trace",
        empty.to_str().unwrap(),
        "--out",
        out,
    ]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("no trace zips"), "{run:#?}");

    let not_a_zip = dir.path().join("trace.zip");
    fs::write(&not_a_zip, "hello").unwrap();
    let run = shipcased(&[
        "guide",
        "--no-model",
        "--trace",
        not_a_zip.to_str().unwrap(),
        "--out",
        out,
    ]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("is not a Playwright trace"), "{run:#?}");
}

fn steps_json(out: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&read(&out.join("steps.json"))).unwrap()
}

#[test]
fn a_failed_test_is_left_out_and_only_the_last_retry_counts() {
    let dir = tempfile::tempdir().unwrap();
    let results = dir.path().join("test-results");
    // The create-invoice test failed its last check ("Row reads Paid") on the first try and
    // passed on the retry; the filter test failed outright.
    // As Playwright records a failure: the call's error in both event files, and the test's
    // own error in the runner's.
    let failed_check = |name: &str, bytes| {
        let from = r#"{"type":"after","callId":"hdyh@75","#;
        let to = r#"{"type":"after","callId":"hdyh@75","error":{"message":"expected Paid"},"#;
        let bytes = in_events(name, bytes, from, to);
        let bytes = in_runner_events(name, bytes, from, to);
        Some(with_test_error(name, bytes, "expected Paid"))
    };
    let create = results.join("create-chromium/trace.zip");
    edit_trace(&create_invoice_trace(), &create, failed_check);
    fs::create_dir_all(results.join("create-chromium-retry1")).unwrap();
    fs::copy(
        create_invoice_trace(),
        results.join("create-chromium-retry1/trace.zip"),
    )
    .unwrap();
    let filter =
        demo_results().join("invoices-filter-to-see-only-unpaid-invoices-chromium/trace.zip");
    edit_trace(
        &filter,
        &results.join("filter-chromium/trace.zip"),
        |name, bytes| {
            let bytes = in_events(
                name,
                bytes,
                r#""type":"after","callId":"#,
                r#""type":"after","error":{"message":"Timed out"},"callId":"#,
            );
            Some(with_test_error(name, bytes, "Timed out"))
        },
    );

    let out = dir.path().join("out");
    let run = guide(&results, &out);
    assert!(
        run.stderr
            .contains("skipped filter-chromium/trace.zip: the test failed"),
        "{run:#?}"
    );
    let steps = steps_json(&out);
    let tests = steps["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0]["trace"], "create-chromium-retry1/trace.zip");

    // With only failed tests there is no guide to make.
    fs::remove_dir_all(results.join("create-chromium-retry1")).unwrap();
    let run = shipcased(&[
        "guide",
        "--no-model",
        "--trace",
        results.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(run.code, 2, "{run:#?}");
    assert!(run.stderr.contains("no passing test"), "{run:#?}");
}

/// A call that threw inside a passing test (a fixture's `waitForResponse` with a short
/// timeout in a `try`, here a key press) leaves an error on the call, in both event files,
/// but none on the test: the test is kept, without that call as a step. Without the test
/// runner's events there is no telling it was caught, so the test is left out.
#[test]
fn an_error_the_test_caught_keeps_the_test_without_that_step() {
    let dir = tempfile::tempdir().unwrap();
    let filter =
        demo_results().join("invoices-filter-to-see-only-unpaid-invoices-chromium/trace.zip");
    let caught = |name: &str, bytes| {
        let from = r#"{"type":"after","callId":"hdyh@171","#;
        let to = r#"{"type":"after","callId":"hdyh@171","error":{"message":"Timeout 2000ms exceeded."},"#;
        let bytes = in_events(name, bytes, from, to);
        in_runner_events(name, bytes, from, to)
    };
    let trace = dir.path().join("filter/trace.zip");
    edit_trace(&filter, &trace, |name, bytes| Some(caught(name, bytes)));
    let out = dir.path().join("out");
    let run = guide(&trace, &out);
    assert!(!run.stderr.contains("skipped"), "{run:#?}");
    let steps = steps_json(&out);
    let texts: Vec<&str> = steps["tests"][0]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|step| step["text"].as_str().unwrap())
        .collect();
    assert!(texts.iter().any(|text| text.contains("orbit")), "{texts:?}");
    assert!(
        !texts.iter().any(|text| text.contains("Enter")),
        "{texts:?}"
    );

    let bare = dir.path().join("bare/trace.zip");
    edit_trace(&filter, &bare, |name, bytes| {
        (name != "test.trace").then(|| caught(name, bytes))
    });
    let run = shipcased(&[
        "guide",
        "--no-model",
        "--trace",
        bare.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert_eq!(run.code, 2, "{run:#?}");
    assert!(run.stderr.contains("the test failed"), "{run:#?}");
}

/// A test with no user steps (an API-only test: `request.get(…)`) is left out, as the video
/// leaves it out, so a guide's `steps.json` still matches the video's tests.
#[test]
fn a_test_with_no_user_steps_is_left_out_as_the_video_does() {
    let dir = tempfile::tempdir().unwrap();
    let results = dir.path().join("test-results");
    fs::create_dir_all(results.join("create-chromium")).unwrap();
    fs::copy(
        create_invoice_trace(),
        results.join("create-chromium/trace.zip"),
    )
    .unwrap();
    let filter =
        demo_results().join("invoices-filter-to-see-only-unpaid-invoices-chromium/trace.zip");
    // Every user action becomes a call that isn't a step (`nosteps.py` in the review).
    edit_trace(
        &filter,
        &results.join("api-chromium/trace.zip"),
        |name, bytes| {
            if name != "1-trace.trace" {
                return Some(bytes);
            }
            let mut text = String::from_utf8(bytes).unwrap();
            for method in ["goto", "click", "fill", "press"] {
                text = text.replace(
                    &format!(r#""method":"{method}""#),
                    r#""method":"waitForSelector""#,
                );
            }
            Some(text.into_bytes())
        },
    );
    let out = dir.path().join("out");
    let run = guide(&results, &out);
    assert!(
        run.stderr
            .contains("skipped api-chromium/trace.zip: it has no user steps"),
        "{run:#?}"
    );
    let tests = steps_json(&out)["tests"].as_array().unwrap().clone();
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0]["trace"], "create-chromium/trace.zip");
}

#[test]
fn what_is_typed_in_a_secret_field_is_never_written() {
    let dir = tempfile::tempdir().unwrap();
    let trace = dir.path().join("trace.zip");
    edit_trace(&create_invoice_trace(), &trace, |name, bytes| {
        Some(in_events(
            name,
            bytes,
            r#""selector":"internal:label=\"Customer\"s","value":"Juniper Design Co.""#,
            r#""selector":"internal:label=\"Password\"i","value":"hunter2-prod""#,
        ))
    });
    let out = dir.path().join("out");
    guide(&trace, &out);
    for file in ["guide.md", "guide.html", "steps.json", "release-note.md"] {
        assert!(!read(&out.join(file)).contains("hunter2"), "{file}");
    }
    let steps = steps_json(&out);
    let step = &steps["tests"][0]["steps"][2];
    assert_eq!(step["text"], "Fill in the **Password** field.");
    assert_eq!(step["value"], serde_json::Value::Null);
}

#[test]
fn names_and_values_are_escaped_in_markdown_and_html() {
    let dir = tempfile::tempdir().unwrap();
    let trace = dir.path().join("trace.zip");
    edit_trace(&create_invoice_trace(), &trace, |name, bytes| {
        Some(in_events(
            name,
            bytes,
            r#""value":"980""#,
            r#""value":"<img src=x onerror=alert(1)> **b** [x](y)""#,
        ))
    });
    let out = dir.path().join("out");
    guide(&trace, &out);
    let md = read(&out.join("guide.md"));
    assert!(
        md.contains(r"Type “\<img src=x onerror=alert(1)\> \*\*b\*\* \[x\](y)” in the **Amount (USD)** field."),
        "{md}"
    );
    assert!(!md.contains("“<img"));
    let html = read(&out.join("guide.html"));
    assert!(
        html.contains("Type “&lt;img src=x onerror=alert(1)&gt; **b** [x](y)” in"),
        "{html}"
    );
    assert!(!html.contains("<img src=x"));
}

#[test]
fn the_highlight_follows_the_frame_size_without_a_fixed_viewport() {
    let dir = tempfile::tempdir().unwrap();
    let trace = dir.path().join("trace.zip");
    // `viewport: null` (a maximised window): the context options name no size.
    edit_trace(&create_invoice_trace(), &trace, |name, bytes| {
        Some(in_events(
            name,
            bytes,
            r#""viewport":{"width":1280,"height":720},"#,
            "",
        ))
    });
    let out = dir.path().join("out");
    guide(&trace, &out);
    let steps = steps_json(&out);
    let step = &steps["tests"][0]["steps"][1];
    let image = image::open(out.join(step["screenshot"].as_str().unwrap()))
        .unwrap()
        .to_rgb8();
    let scale = 800.0 / 1280.0;
    let left = step["box"]["x"].as_f64().unwrap() * scale - 6.0 + 1.0;
    let middle = (step["box"]["y"].as_f64().unwrap()
        + step["box"]["height"].as_f64().unwrap() / 2.0)
        * scale;
    let [r, g, b] = image.get_pixel(left as u32, middle as u32).0;
    assert!(
        r > 200 && g < 140 && b < 100,
        "not the highlight colour: {r} {g} {b}"
    );
}

#[test]
fn a_base_url_replaces_the_recorded_origin_in_the_text_only() {
    let out = tempfile::tempdir().unwrap();
    let run = shipcased(&[
        "guide",
        "--no-model",
        "--trace",
        create_invoice_trace().to_str().unwrap(),
        "--out",
        out.path().to_str().unwrap(),
        "--base-url",
        "https://app.example.com",
    ]);
    assert_eq!(run.code, 0, "{run:#?}");
    let steps = steps_json(out.path());
    let step = &steps["tests"][0]["steps"][0];
    assert_eq!(step["text"], "Open **https://app.example.com/**.");
    assert_eq!(step["value"], "http://localhost:4173/");
}
