//! `shipcased guide` on real Playwright traces of the demo app.

mod common;

use std::fs;

use common::{copy_trace_without, create_invoice_trace, demo_results, guide, read, shipcased};

#[test]
fn a_test_results_directory_gives_one_guide_for_every_trace() {
    let out = tempfile::tempdir().unwrap();
    let run = guide(&demo_results(), out.path());
    assert!(
        run.stdout
            .contains("12 step(s) from 2 trace(s), 12 screenshot(s)"),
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
    // 12 steps, plus the first test's end state (the second ends on its last step's picture).
    assert_eq!(
        html.matches("<img src=\"data:image/jpeg;base64,").count(),
        13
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
    let run = shipcased(&["guide", "--trace", missing.to_str().unwrap(), "--out", out]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("no such file"), "{run:#?}");

    let empty = dir.path().join("test-results");
    fs::create_dir(&empty).unwrap();
    let run = shipcased(&["guide", "--trace", empty.to_str().unwrap(), "--out", out]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("no trace zips"), "{run:#?}");

    let not_a_zip = dir.path().join("trace.zip");
    fs::write(&not_a_zip, "hello").unwrap();
    let run = shipcased(&[
        "guide",
        "--trace",
        not_a_zip.to_str().unwrap(),
        "--out",
        out,
    ]);
    assert_eq!(run.code, 2);
    assert!(run.stderr.contains("is not a Playwright trace"), "{run:#?}");
}
