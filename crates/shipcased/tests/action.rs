//! The action's comment script (`action/comment.sh`), run with a stand-in for `gh` that
//! lists made-up comments and records what the script sends. Unix only; skipped without
//! bash or jq.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../action/comment.sh")
}

fn have(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok()
}

/// Runs comment.sh with `comments` on the pull request and `env`; returns what `gh` was
/// asked to do after listing them (one line of arguments per call).
fn comment(
    dir: &Path,
    comments: serde_json::Value,
    model: Option<&str>,
    env: &[(&str, &str)],
) -> String {
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let listed = dir.join("comments.json");
    fs::write(&listed, json!([comments]).to_string()).unwrap();
    let calls = dir.join("calls.txt");
    let _ = fs::remove_file(&calls);
    let gh = bin.join("gh");
    fs::write(
        &gh,
        format!(
            "#!/bin/sh\ncase \"$*\" in\n  *--paginate*) cat '{}' ;;\n  'api user '*) [ -n \"$GH_LOGIN\" ] && echo \"$GH_LOGIN\" ;;\n  *) printf '%s\\n' \"$*\" >> '{}' ;;\nesac\n",
            listed.display(),
            calls.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();

    let out = dir.join("guide");
    fs::create_dir_all(&out).unwrap();
    let steps = match model {
        Some(model) => json!({ "model": model }),
        None => json!({}),
    };
    fs::write(out.join("steps.json"), steps.to_string()).unwrap();
    fs::write(out.join("release-note.md"), "## Invoices\n").unwrap();
    let event = dir.join("event.json");
    fs::write(
        &event,
        json!({ "pull_request": { "number": 7 } }).to_string(),
    )
    .unwrap();

    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let status = Command::new("bash")
        .arg(script())
        .env("PATH", path)
        .env("GITHUB_EVENT_PATH", &event)
        .env("GITHUB_REPOSITORY", "acme/app")
        .env("INPUT_OUT", &out)
        .env("INPUT_ARTIFACT_NAME", "shipcased-guide")
        .envs(env.iter().copied())
        .status()
        .unwrap();
    assert!(status.success());
    fs::read_to_string(&calls).unwrap_or_default()
}

/// Anyone can post a comment that starts with the marker: only the bot's own, or the
/// token's own user's, is edited.
#[test]
fn only_the_bot_s_own_comment_is_edited() {
    if !have("bash") || !have("jq") {
        eprintln!("skipped: needs bash and jq");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let marker = "<!-- shipcased:shipcased-guide -->";
    let someone =
        json!({ "id": 1, "user": { "login": "someone" }, "body": format!("{marker}\nmine") });
    let bot = json!({ "id": 2, "user": { "login": "github-actions[bot]" }, "body": format!("{marker}\nold") });

    let calls = comment(dir.path(), json!([someone, bot]), Some("anthropic/x"), &[]);
    assert!(
        calls.starts_with("api --method PATCH repos/acme/app/issues/comments/2 "),
        "{calls}"
    );

    // Only somebody else's: a new comment is posted instead.
    let calls = comment(dir.path(), json!([someone]), Some("anthropic/x"), &[]);
    assert!(
        calls.starts_with("api --method POST repos/acme/app/issues/7/comments "),
        "{calls}"
    );

    // With a personal token, the comment its own user wrote is the one to edit.
    let calls = comment(
        dir.path(),
        json!([someone]),
        Some("anthropic/x"),
        &[("GH_LOGIN", "someone")],
    );
    assert!(
        calls.starts_with("api --method PATCH repos/acme/app/issues/comments/1 "),
        "{calls}"
    );
}

/// The footer says the text was written without a model, and why: no key, or a key with a
/// model that couldn't be used.
#[test]
fn the_footer_says_why_there_was_no_model() {
    if !have("bash") || !have("jq") {
        eprintln!("skipped: needs bash and jq");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let calls = comment(dir.path(), json!([]), None, &[("HAS_MODEL_KEY", "false")]);
    assert!(calls.contains("set `anthropic-api-key`"), "{calls}");
    let calls = comment(dir.path(), json!([]), None, &[("HAS_MODEL_KEY", "true")]);
    assert!(calls.contains("the model couldn't be used"), "{calls}");
    assert!(!calls.contains("set `anthropic-api-key`"), "{calls}");
    let calls = comment(
        dir.path(),
        json!([]),
        Some("anthropic/x"),
        &[("HAS_MODEL_KEY", "true")],
    );
    assert!(!calls.contains("Written without a model"), "{calls}");
}
