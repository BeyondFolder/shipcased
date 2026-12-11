//! The release note, and what happens with a key when the model can't be reached.

mod common;

use common::{create_invoice_trace, demo_results, guide, read, shipcased_with};

#[test]
fn without_a_key_the_release_note_comes_from_the_pull_request_and_the_tests() {
    let dir = tempfile::tempdir().unwrap();
    let body = dir.path().join("body.md");
    std::fs::write(
        &body,
        "<!-- What does this change? -->\n## Summary\n\nCustomers can now mark an invoice as \
         paid from the list.\n\n## Checklist\n\n- [x] Tests\n",
    )
    .unwrap();
    let out = dir.path().join("out");
    let run = shipcased_with(
        &[
            "guide",
            "--trace",
            demo_results().to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--pr-title",
            "Mark invoices as paid",
            "--pr-body-file",
            body.to_str().unwrap(),
            "--guide-link",
            "https://example.com/run/1",
        ],
        &[],
    );
    assert_eq!(run.code, 0, "{run:#?}");
    assert!(run.stdout.contains("No model was used"), "{run:#?}");
    insta::assert_snapshot!("plain_release_note", read(&out.join("release-note.md")));
}

#[test]
fn with_no_pull_request_the_note_is_titled_after_the_guide() {
    let out = tempfile::tempdir().unwrap();
    guide(&create_invoice_trace(), out.path());
    assert_eq!(
        read(&out.path().join("release-note.md")),
        "## Create an invoice and mark it as paid\n\nWhat you can do:\n\n\
         - Create an invoice and mark it as paid\n\n\
         How to use it, step by step with screenshots: [the usage guide](guide.html).\n"
    );
}

#[test]
fn a_model_that_cannot_be_reached_never_fails_the_run() {
    let with_key = tempfile::tempdir().unwrap();
    let args = |out: &std::path::Path| {
        vec![
            "guide".to_owned(),
            "--trace".to_owned(),
            create_invoice_trace().display().to_string(),
            "--out".to_owned(),
            out.display().to_string(),
        ]
    };
    let argv = args(with_key.path());
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    // Nothing listens on port 9 (discard): the request fails at once, with no network.
    let run = shipcased_with(
        &argv,
        &[
            ("ANTHROPIC_API_KEY", "not-a-key"),
            ("ANTHROPIC_BASE_URL", "http://127.0.0.1:9"),
        ],
    );
    assert_eq!(run.code, 0, "{run:#?}");
    assert!(
        run.stderr.contains("the model's text wasn't used"),
        "{run:#?}"
    );

    let without = tempfile::tempdir().unwrap();
    guide(&create_invoice_trace(), without.path());
    for file in ["guide.md", "release-note.md"] {
        assert_eq!(
            read(&with_key.path().join(file)),
            read(&without.path().join(file))
        );
    }

    // --no-model doesn't try.
    let mut argv = args(with_key.path());
    argv.push("--no-model".to_owned());
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let run = shipcased_with(&argv, &[("ANTHROPIC_API_KEY", "not-a-key")]);
    assert_eq!(run.code, 0, "{run:#?}");
    assert_eq!(run.stderr, "");

    // A model that isn't Anthropic's is a warning too, not a failure.
    let argv = args(with_key.path());
    let mut argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    argv.extend(["--model", "openai/gpt-5"]);
    let run = shipcased_with(&argv, &[("ANTHROPIC_API_KEY", "not-a-key")]);
    assert_eq!(run.code, 0, "{run:#?}");
    assert!(run.stderr.contains("isn't an Anthropic model"), "{run:#?}");
}

#[test]
fn a_key_pasted_with_a_newline_still_reaches_the_model() {
    let out = tempfile::tempdir().unwrap();
    let run = shipcased_with(
        &[
            "guide",
            "--trace",
            create_invoice_trace().to_str().unwrap(),
            "--out",
            out.path().to_str().unwrap(),
        ],
        &[
            ("ANTHROPIC_API_KEY", "not-a-key\n"),
            ("ANTHROPIC_BASE_URL", "http://127.0.0.1:9"),
        ],
    );
    assert_eq!(run.code, 0, "{run:#?}");
    // The request was made (and found nothing listening), not refused as a bad header.
    assert!(
        run.stderr.contains("the model's text wasn't used"),
        "{run:#?}"
    );
    assert!(!run.stderr.contains("header"), "{run:#?}");
}
