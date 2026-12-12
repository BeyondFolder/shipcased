//! The release note, and what happens with a key when the model can't be reached.

mod common;

use std::path::Path;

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
            "--no-model",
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

/// `guide --trace <the create-invoice trace> --out <out>` and `extra`.
fn args(out: &Path, extra: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = ["guide", "--trace"].map(str::to_owned).to_vec();
    args.push(create_invoice_trace().display().to_string());
    args.push("--out".to_owned());
    args.push(out.display().to_string());
    args.extend(extra.iter().map(|arg| (*arg).to_owned()));
    args
}

fn run(args: &[String], env: &[(&str, &str)]) -> common::Run {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    shipcased_with(&args, env)
}

#[test]
fn without_a_key_it_fails_early_and_says_why_unless_told_no_model() {
    let out = tempfile::tempdir().unwrap();
    let guide_dir = out.path().join("guide");
    for env in [&[][..], &[("ANTHROPIC_API_KEY", " ")][..]] {
        let failed = run(&args(&guide_dir, &[]), env);
        assert_eq!(failed.code, 2, "{failed:#?}");
        assert!(
            failed.stderr.contains("ANTHROPIC_API_KEY isn't set")
                && failed.stderr.contains("release note")
                && failed.stderr.contains("--no-model"),
            "{failed:#?}"
        );
        assert!(!guide_dir.exists(), "nothing is written");
    }

    // Another provider's model needs that provider's key.
    let failed = run(
        &args(&guide_dir, &["--model", "openai/gpt-5"]),
        &[("ANTHROPIC_API_KEY", "not-a-key")],
    );
    assert_eq!(failed.code, 2, "{failed:#?}");
    assert!(
        failed.stderr.contains("OPENAI_API_KEY isn't set"),
        "{failed:#?}"
    );

    // A key pasted with a line break is a mistake to fix, not a request that fails later.
    let failed = run(
        &args(&guide_dir, &[]),
        &[("ANTHROPIC_API_KEY", "not-a-key\n")],
    );
    assert_eq!(failed.code, 2, "{failed:#?}");
    assert!(failed.stderr.contains("line break"), "{failed:#?}");

    let plain = run(&args(&guide_dir, &["--no-model"]), &[]);
    assert_eq!(plain.code, 0, "{plain:#?}");
    assert_eq!(plain.stderr, "");
    assert!(plain.stdout.contains("No model was used"), "{plain:#?}");
    assert!(!guide_dir.join("changes.json").exists());
}

#[test]
fn a_model_that_cannot_be_reached_never_fails_the_run() {
    let with_key = tempfile::tempdir().unwrap();
    // Nothing listens on port 9 (discard): the request fails at once, with no network.
    let failed = run(
        &args(with_key.path(), &[]),
        &[
            ("ANTHROPIC_API_KEY", "not-a-key"),
            ("ANTHROPIC_BASE_URL", "http://127.0.0.1:9"),
        ],
    );
    assert_eq!(failed.code, 0, "{failed:#?}");
    assert!(
        failed.stderr.contains("the model's text wasn't used"),
        "{failed:#?}"
    );
    // The code changes were looked for (the test runs outside any git repository), so
    // changes.json says what was read: nothing, and no items.
    let changes: serde_json::Value =
        serde_json::from_str(&read(&with_key.path().join("changes.json"))).unwrap();
    assert_eq!(changes["range"], serde_json::Value::Null);
    assert_eq!(changes["items"], serde_json::json!([]));
    assert_eq!(changes.get("model"), Some(&serde_json::Value::Null));

    let without = tempfile::tempdir().unwrap();
    guide(&create_invoice_trace(), without.path());
    for file in ["guide.md", "release-note.md"] {
        assert_eq!(
            read(&with_key.path().join(file)),
            read(&without.path().join(file))
        );
    }

    // --no-model doesn't try, and leaves no changes.json from the run before.
    let quiet = run(
        &args(with_key.path(), &["--no-model"]),
        &[("ANTHROPIC_API_KEY", "not-a-key")],
    );
    assert_eq!(quiet.code, 0, "{quiet:#?}");
    assert_eq!(quiet.stderr, "");
    assert!(!with_key.path().join("changes.json").exists());
}
