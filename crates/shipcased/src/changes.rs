//! What changed in the code: the range of commits since the last release (or the pull
//! request's), their messages, the changed files with their line counts, and patch text cut
//! to a budget, all read with assertrust-git (`docs/architecture.md`, "Code changes"). The
//! model writes the release note from it; each item it writes must cite commits of the range
//! ([`ground`]), and `changes.json` records the range, the commits and the items.

use std::collections::HashMap;
use std::path::Path;

use assertrust_git::{ChangeStatus, Classifier, Commit, FileChange, FileKind, Mode, Repo, Rev};
use serde::Serialize;

use crate::guide::Guide;
use crate::write::Proposed;

/// Bytes of patch text sent in all, and at most per file, so one big file can't take it all.
pub const PATCH_BUDGET: usize = 60_000;
pub const PATCH_PER_FILE: usize = 12_000;
/// Below this, what's left of the budget isn't worth another file.
const MIN_PATCH: usize = 400;

/// Bumped when a field of `changes.json` changes meaning or goes away.
const SCHEMA_VERSION: u32 = 1;

/// Where a range starts, and how that was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    /// `--since`.
    Flag,
    /// The newest tag reachable from the head: the last release.
    Tag,
    /// The pull request's base, from the GitHub Actions event.
    PullRequest,
}

impl Since {
    fn as_str(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Tag => "tag",
            Self::PullRequest => "pull_request",
        }
    }
}

/// The commits and files between where the range starts and its head.
#[derive(Debug)]
pub struct Range {
    /// The start as given: a tag, the `--since` value, or the pull request's base SHA.
    pub since: String,
    pub from: Since,
    /// The merge-base of the start and the head: the files are compared from there.
    pub base: String,
    pub head: String,
    /// The commits the head adds, oldest first, merge commits apart.
    pub commits: Vec<Commit>,
    pub merges: Vec<Commit>,
    pub files: Vec<File>,
    /// `(path, patch)` in the order sent, secret-looking lines hidden.
    pub patches: Vec<(String, String)>,
    /// Patch lines replaced because they looked like a key or token.
    pub hidden_lines: usize,
}

/// One changed file.
#[derive(Debug)]
pub struct File {
    pub change: FileChange,
    pub added: u64,
    pub deleted: u64,
    pub binary: bool,
    /// What happened to its patch: `sent`, `cut` (its first lines), `budget` (no room
    /// left), or why it's never sent: `secret`, `lockfile`, `generated`, `snapshot`,
    /// `vendored`, `binary`.
    pub patch: &'static str,
}

impl Range {
    /// The range from `since` to `head` in the repository at `dir`: `since...head`, what the
    /// head adds since it split off from `since`.
    pub fn read(dir: &Path, since: &str, from: Since, head: &str) -> Result<Self, String> {
        let repo = Repo::open(dir).map_err(|err| err.to_string())?;
        let head_sha = repo.resolve(head).map_err(|err| err.to_string())?;
        let since_sha = repo.resolve(since).map_err(|err| err.to_string())?;
        let analysis = repo
            .analyze(
                &Mode::Range(format!("{since_sha}...{head_sha}")),
                &Classifier::default(),
            )
            .map_err(|err| err.to_string())?;
        let Some(net) = analysis.net else {
            return Err("git compared no files".to_owned());
        };
        let Rev::Commit(base) = net.before else {
            return Err("git compared no commits".to_owned());
        };
        let mut stats: HashMap<String, _> = repo
            .diff_stats(&base, &head_sha)
            .map_err(|err| err.to_string())?
            .into_iter()
            .map(|stat| (stat.path.clone(), stat))
            .collect();
        let mut files: Vec<File> = net
            .files
            .into_iter()
            .map(|change| {
                let stat = stats.remove(change.path());
                let binary = stat.as_ref().is_some_and(|stat| stat.binary);
                File {
                    patch: never_sent(change.path(), binary).unwrap_or("budget"),
                    added: stat.as_ref().map_or(0, |stat| stat.added),
                    deleted: stat.as_ref().map_or(0, |stat| stat.deleted),
                    binary,
                    change,
                }
            })
            .collect();
        let (patches, hidden_lines) = pick_patches(&repo, &base, &head_sha, &mut files)?;
        Ok(Self {
            since: since.to_owned(),
            from,
            base,
            head: head_sha,
            commits: analysis.steps.into_iter().map(|step| step.commit).collect(),
            merges: analysis.skipped_merges,
            files,
            patches,
            hidden_lines,
        })
    }

    /// The range as a reader reads it: `v0.1.0...HEAD`, or the pull request's.
    pub fn label(&self) -> String {
        match self.from {
            Since::PullRequest => "the pull request's commits".to_owned(),
            _ => format!("the commits since {}", self.since),
        }
    }

    /// The commit whose SHA starts with `cited` (7 characters or more), when exactly one does.
    fn commit(&self, cited: &str) -> Option<&Commit> {
        let cited = cited.trim().to_ascii_lowercase();
        if cited.len() < 7 || !cited.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut found = self
            .commits
            .iter()
            .chain(&self.merges)
            .filter(|commit| commit.sha.starts_with(&cited));
        found.next().filter(|_| found.next().is_none())
    }

    /// One warning saying what of the code changes the model wasn't sent, or nothing when it
    /// got every patch.
    pub fn left_out(&self) -> Option<String> {
        let mut parts = Vec::new();
        let list = |patch: &str| -> Vec<&str> {
            self.files
                .iter()
                .filter(|file| file.patch == patch)
                .map(|file| file.change.path())
                .collect()
        };
        let names = |paths: &[&str]| {
            let mut text = paths.iter().take(5).copied().collect::<Vec<_>>().join(", ");
            if paths.len() > 5 {
                text.push_str(&format!(" and {} more", paths.len() - 5));
            }
            text
        };
        let cut = list("cut");
        if !cut.is_empty() {
            parts.push(format!("cut short: {}", names(&cut)));
        }
        let budget = list("budget");
        if !budget.is_empty() {
            parts.push(format!("no room left: {}", names(&budget)));
        }
        let skipped: Vec<&str> = self
            .files
            .iter()
            .filter(|file| !matches!(file.patch, "sent" | "cut" | "budget" | "secret"))
            .map(|file| file.change.path())
            .collect();
        if !skipped.is_empty() {
            parts.push(format!(
                "lockfiles, generated, snapshot, vendored or binary files: {}",
                names(&skipped)
            ));
        }
        let secret = list("secret");
        if !secret.is_empty() {
            parts.push(format!(
                "files that look like secrets or env files, never sent: {}",
                names(&secret)
            ));
        }
        if self.hidden_lines > 0 {
            parts.push(format!(
                "{} line(s) that looked like a private key, a token or a password, replaced \
                 (only those shapes are found)",
                self.hidden_lines
            ));
        }
        (!parts.is_empty()).then(|| {
            format!(
                "the model got the code changes' patches up to {} KB ({} KB per file, \
                 user-facing source first); left out of them: {}",
                PATCH_BUDGET / 1000,
                PATCH_PER_FILE / 1000,
                parts.join("; ")
            )
        })
    }
}

/// Why a file's patch is never sent, if it isn't: it may hold secrets, or it's noise that
/// says nothing about what users get.
fn never_sent(path: &str, binary: bool) -> Option<&'static str> {
    let lower = path.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('/').collect();
    let name = parts.last().copied().unwrap_or_default();
    let dirs = &parts[..parts.len().saturating_sub(1)];
    let extension = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    let secret = name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".env")
        || [
            "pem", "key", "p12", "pfx", "jks", "keystore", "asc", "gpg", "kdbx", "tfvars",
            "tfstate",
        ]
        .contains(&extension)
        || [
            ".npmrc",
            ".pypirc",
            ".netrc",
            ".htpasswd",
            ".git-credentials",
            ".dockercfg",
        ]
        .contains(&name)
        || name.starts_with("id_rsa")
        || name.starts_with("id_dsa")
        || name.starts_with("id_ecdsa")
        || name.starts_with("id_ed25519")
        || [
            "secret",
            "credential",
            "password",
            "passwd",
            "private_key",
            "privatekey",
        ]
        .iter()
        .any(|word| name.contains(word));
    if secret {
        return Some("secret");
    }
    if binary {
        return Some("binary");
    }
    let lockfiles = [
        "package-lock.json",
        "npm-shrinkwrap.json",
        "pnpm-lock.yaml",
        "go.sum",
        "packages.lock.json",
    ];
    if extension == "lock" || name == "bun.lockb" || lockfiles.contains(&name) {
        return Some("lockfile");
    }
    if extension == "snap"
        || name.ends_with(".snap.new")
        || dirs
            .iter()
            .any(|dir| *dir == "__snapshots__" || dir.ends_with("-snapshots"))
    {
        return Some("snapshot");
    }
    if dirs.iter().any(|dir| {
        [
            "vendor",
            "vendored",
            "third_party",
            "third-party",
            "node_modules",
        ]
        .contains(dir)
    }) {
        return Some("vendored");
    }
    let generated = name.ends_with(".min.js")
        || name.ends_with(".min.css")
        || extension == "map"
        || name.contains(".generated.")
        || name.ends_with(".pb.go")
        || name.ends_with("_pb2.py")
        || name.ends_with(".g.dart")
        || dirs
            .iter()
            .any(|dir| ["dist", "generated", "__generated__", ".next"].contains(dir));
    generated.then_some("generated")
}

/// Which patches come first: the code users meet, then the rest, tests and CI last.
fn rank(kind: FileKind) -> u8 {
    match kind {
        FileKind::Source => 0,
        FileKind::Other => 1,
        FileKind::Test => 2,
        FileKind::TestSupport => 3,
        FileKind::Gate => 4,
    }
}

/// Reads the patches of the files that may be sent, best first, until the budget is spent.
fn pick_patches(
    repo: &Repo,
    base: &str,
    head: &str,
    files: &mut [File],
) -> Result<(Vec<(String, String)>, usize), String> {
    let mut order: Vec<usize> = (0..files.len())
        .filter(|&i| files[i].patch == "budget")
        .collect();
    order.sort_by_key(|&i| rank(files[i].change.kind));
    let mut left = PATCH_BUDGET;
    let mut patches = Vec::new();
    let mut hidden_lines = 0;
    for i in order {
        if left < MIN_PATCH {
            break;
        }
        let file = &mut files[i];
        let patch = repo
            .patch(base, head, &file.change, left.min(PATCH_PER_FILE))
            .map_err(|err| err.to_string())?;
        if patch.text.is_empty() {
            continue;
        }
        let (text, hidden) = hide_secrets(&patch.text);
        hidden_lines += hidden;
        left = left.saturating_sub(text.len());
        file.patch = if patch.is_cut() { "cut" } else { "sent" };
        patches.push((file.change.path().to_owned(), text));
    }
    Ok((patches, hidden_lines))
}

/// `patch` with each line that looks like it holds a key or token replaced, and how many.
/// A private key is hidden whole: every line from its `-----BEGIN … KEY` to its
/// `-----END … KEY`, as its body lines are plain base64.
fn hide_secrets(patch: &str) -> (String, usize) {
    let mut hidden = 0;
    let mut in_key = false;
    let mut out = String::with_capacity(patch.len());
    for line in patch.split_inclusive('\n') {
        let upper = line.to_ascii_uppercase();
        let begins = upper.contains("-----BEGIN") && upper.contains("KEY");
        let ends = upper.contains("-----END") && upper.contains("KEY");
        let key_line = in_key || begins;
        in_key = (in_key || begins) && !ends;
        if key_line || looks_secret(line) {
            hidden += 1;
            let sign = line.chars().next().filter(|c| matches!(c, '+' | '-' | ' '));
            out.extend(sign);
            out.push_str("[line hidden: it looks like a key or token]\n");
        } else {
            out.push_str(line);
        }
    }
    (out, hidden)
}

/// Whether a line of code looks like it holds a secret: a private key, a token with a
/// well-known prefix, a password in an address (`postgres://user:pass@host`), a long line of
/// base64 alone (a key's body, a certificate), or a long value of letters and digits next to
/// a word like `password` or `token`. Errs on hiding too much.
fn looks_secret(line: &str) -> bool {
    const PREFIXES: [&str; 18] = [
        "sk-",
        "sk_live_",
        "sk_test_",
        "rk_live_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxs-",
        "AKIA",
        "AIza",
        "npm_",
    ];
    const WORDS: [&str; 9] = [
        "password",
        "passwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "api-key",
        "auth",
        "access_key",
    ];
    let lower = line.to_ascii_lowercase();
    if lower.contains("private key-----") || credentials_in_address(line) || base64_only(line) {
        return true;
    }
    let words = line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'));
    if words
        .clone()
        .any(|word| word.len() >= 20 && PREFIXES.iter().any(|p| word.starts_with(p)))
    {
        return true;
    }
    WORDS.iter().any(|word| lower.contains(word))
        && words.into_iter().any(|word| {
            word.len() >= 16
                && word.bytes().any(|b| b.is_ascii_digit())
                && word.bytes().any(|b| b.is_ascii_alphabetic())
        })
}

/// Whether an address in the line carries a user and password: `scheme://user:pass@`.
fn credentials_in_address(line: &str) -> bool {
    line.match_indices("://").any(|(at, _)| {
        let rest = &line[at + 3..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '`'))
            .unwrap_or(rest.len());
        rest[..end].rsplit_once('@').is_some_and(|(user, _)| {
            user.split_once(':')
                .is_some_and(|(_, pass)| !pass.is_empty())
        })
    })
}

/// Whether a patch line is a long run of base64 and nothing else (quotes and a trailing
/// comma aside): a key's or certificate's body, an encoded secret.
fn base64_only(line: &str) -> bool {
    let text = line
        .strip_prefix(['+', '-', ' '])
        .unwrap_or(line)
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ',' | ';'));
    text.len() >= 40
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        && text.bytes().any(|b| b.is_ascii_digit())
        && text.bytes().any(|b| b.is_ascii_uppercase())
        && text.bytes().any(|b| b.is_ascii_lowercase())
}

/// A release-note item the model wrote that passed the checks: its commits (full SHAs)
/// exist in the range, and its tests in the guide.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub text: String,
    pub commits: Vec<String>,
    /// 1-based test numbers in the guide.
    pub tests: Vec<usize>,
}

/// The most words a release-note item's sentence may have: it is read at a glance.
pub const MAX_ITEM_WORDS: usize = 20;

/// The text up to the end of its first sentence: a `.`, `!` or `?` followed by a space and
/// more text. The whole text when it is one sentence.
fn first_sentence(text: &str) -> &str {
    text.char_indices()
        .find(|&(i, c)| {
            matches!(c, '.' | '!' | '?')
                && text[i + 1..].starts_with(' ')
                && text[i + 1..]
                    .trim_start()
                    .chars()
                    .next()
                    .is_some_and(char::is_uppercase)
        })
        .map_or(text, |(i, c)| &text[..i + c.len_utf8()])
}

/// The items that keep to the inputs, and a warning for each one dropped. An item's text is
/// its first sentence, of at most [`MAX_ITEM_WORDS`] words. With commits in the range, an
/// item must cite at least one, and each one it cites must be in the range; without, it must
/// cite none. Each test it links must be in the guide, and its text must be plain prose
/// ([`crate::write::markup`]).
pub fn ground(
    proposed: &[Proposed],
    range: Option<&Range>,
    guide: &Guide,
) -> (Vec<Item>, Vec<String>) {
    let has_commits =
        range.is_some_and(|range| !range.commits.is_empty() || !range.merges.is_empty());
    let mut items = Vec::new();
    let mut warnings = Vec::new();
    for (i, item) in proposed.iter().enumerate() {
        let check = || -> Result<Item, String> {
            let text = item.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                return Err("it has no text".to_owned());
            }
            // One short sentence: a second one, explaining, is left out.
            let text = first_sentence(&text).to_owned();
            let words = text.split_whitespace().count();
            if words > MAX_ITEM_WORDS {
                return Err(format!(
                    "its first sentence has {words} words, more than {MAX_ITEM_WORDS}"
                ));
            }
            if let Some(what) = crate::write::markup(&text) {
                return Err(format!("its text has {what}"));
            }
            let mut commits: Vec<String> = Vec::new();
            for cited in &item.commits {
                let sha = match range.filter(|_| has_commits) {
                    Some(range) => range
                        .commit(cited)
                        .map(|commit| commit.sha.clone())
                        .ok_or_else(|| {
                            format!("it cites `{cited}`, which isn't one of {}", range.label())
                        })?,
                    None => return Err(format!("it cites `{cited}`, but no commits were read")),
                };
                if !commits.contains(&sha) {
                    commits.push(sha);
                }
            }
            if has_commits && commits.is_empty() {
                return Err("it cites no commit".to_owned());
            }
            let mut tests = Vec::new();
            for &test in &item.tests {
                if test == 0 || test as usize > guide.tests.len() {
                    return Err(format!(
                        "it links test {test}, which the guide doesn't have"
                    ));
                }
                if !tests.contains(&(test as usize)) {
                    tests.push(test as usize);
                }
            }
            Ok(Item {
                text,
                commits,
                tests,
            })
        };
        match check() {
            Ok(item) => items.push(item),
            Err(why) => warnings.push(format!("release-note item {} was left out: {why}", i + 1)),
        }
    }
    (items, warnings)
}

/// `changes.json`: the range, its commits and files, and the release note's items with their
/// commits and the guide's tests (`docs/architecture.md`, "changes.json").
#[derive(Serialize)]
pub struct Changes<'a> {
    schema_version: u32,
    /// Absent when no model's text was used.
    model: Option<&'a str>,
    range: Option<RangeJson<'a>>,
    commits: Vec<CommitJson<'a>>,
    files: Vec<FileJson<'a>>,
    items: Vec<ItemJson<'a>>,
}

#[derive(Serialize)]
struct RangeJson<'a> {
    since: &'a str,
    from: &'static str,
    base: &'a str,
    head: &'a str,
}

#[derive(Serialize)]
struct CommitJson<'a> {
    sha: &'a str,
    subject: &'a str,
    merge: bool,
}

#[derive(Serialize)]
struct FileJson<'a> {
    path: &'a str,
    status: &'static str,
    kind: &'static str,
    added: u64,
    deleted: u64,
    binary: bool,
    patch: &'static str,
}

#[derive(Serialize)]
struct ItemJson<'a> {
    text: &'a str,
    commits: &'a [String],
    tests: Vec<TestJson<'a>>,
}

#[derive(Serialize)]
struct TestJson<'a> {
    test: usize,
    heading: &'a str,
    trace: &'a str,
}

impl<'a> Changes<'a> {
    pub fn new(range: Option<&'a Range>, items: &'a [Item], guide: &'a Guide) -> Self {
        let commit = |commit: &'a Commit, merge| CommitJson {
            sha: &commit.sha,
            subject: commit.subject(),
            merge,
        };
        let file = |file: &'a File| FileJson {
            path: file.change.path(),
            status: match file.change.status {
                ChangeStatus::Added => "added",
                ChangeStatus::Modified => "modified",
                ChangeStatus::Deleted => "deleted",
                ChangeStatus::Renamed => "renamed",
            },
            kind: file.change.kind.as_str(),
            added: file.added,
            deleted: file.deleted,
            binary: file.binary,
            patch: file.patch,
        };
        Self {
            schema_version: SCHEMA_VERSION,
            model: guide.model.as_deref(),
            range: range.map(|range| RangeJson {
                since: &range.since,
                from: range.from.as_str(),
                base: &range.base,
                head: &range.head,
            }),
            commits: range.map_or_else(Vec::new, |range| {
                let commits = range.commits.iter().map(|c| commit(c, false));
                commits
                    .chain(range.merges.iter().map(|c| commit(c, true)))
                    .collect()
            }),
            files: range.map_or_else(Vec::new, |range| range.files.iter().map(file).collect()),
            items: items
                .iter()
                .map(|item| ItemJson {
                    text: &item.text,
                    commits: &item.commits,
                    tests: item
                        .tests
                        .iter()
                        .map(|&n| TestJson {
                            test: n,
                            heading: &guide.tests[n - 1].heading,
                            trace: &guide.tests[n - 1].trace,
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_keeps_its_first_sentence() {
        assert_eq!(
            first_sentence("Create an invoice. You can also email it."),
            "Create an invoice."
        );
        assert_eq!(
            first_sentence("Pay in 2.5 seconds, e.g. by card."),
            "Pay in 2.5 seconds, e.g. by card."
        );
        assert_eq!(first_sentence("Is it paid? Now you know!"), "Is it paid?");
        assert_eq!(first_sentence("One sentence"), "One sentence");
    }

    #[test]
    fn noise_and_secrets_are_never_sent() {
        for (path, why) in [
            (".env", "secret"),
            ("config/.env.production", "secret"),
            ("deploy/prod.env", "secret"),
            ("certs/server.pem", "secret"),
            ("ops/id_ed25519", "secret"),
            ("config/secrets.yml", "secret"),
            ("app/credentials.json", "secret"),
            ("Cargo.lock", "lockfile"),
            ("web/package-lock.json", "lockfile"),
            ("pnpm-lock.yaml", "lockfile"),
            ("src/__snapshots__/app.test.ts.snap", "snapshot"),
            ("e2e/app.spec.ts-snapshots/home.png", "snapshot"),
            ("vendor/lib/x.go", "vendored"),
            ("web/dist/app.js", "generated"),
            ("public/app.min.js", "generated"),
            ("api/schema.generated.ts", "generated"),
        ] {
            assert_eq!(never_sent(path, false), Some(why), "{path}");
        }
        assert_eq!(never_sent("logo.png", true), Some("binary"));
        for path in [
            "src/app.ts",
            "README.md",
            "src/auth/token.ts",
            "lockscreen.ts",
        ] {
            assert_eq!(never_sent(path, false), None, "{path}");
        }
    }

    #[test]
    fn lines_that_look_like_keys_are_hidden() {
        // A key of a real provider's shape, made here so the source holds none that a secret
        // scanner would flag.
        let key = ["sk", "ant", "api03", "abcdefghijklmnop"].join("-");
        let patch = format!(
            "@@ -1 +1,4 @@\n\
             -const name = 'Invoices';\n\
             +const key = \"{key}\";\n\
             +password: hunter2hunter2hunter2\n\
             +const tokenLabel = \"Your token\";\n\
             +-----BEGIN RSA PRIVATE KEY-----\n"
        );
        let (text, hidden) = hide_secrets(&patch);
        assert_eq!(hidden, 3);
        assert_eq!(
            text,
            "@@ -1 +1,4 @@\n\
             -const name = 'Invoices';\n\
             +[line hidden: it looks like a key or token]\n\
             +[line hidden: it looks like a key or token]\n\
             +const tokenLabel = \"Your token\";\n\
             +[line hidden: it looks like a key or token]\n"
        );
    }

    /// A key inline in a source file: its base64 body lines say nothing like "key", and a
    /// database address carries its password with no "password" word on the line.
    #[test]
    fn a_private_key_is_hidden_whole_and_passwords_in_addresses_too() {
        let body = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7";
        let patch = format!(
            "@@ -0,0 +1,9 @@\n\
             +export const pem = `\n\
             +-----BEGIN PRIVATE KEY-----\n\
             +{body}\n\
             +{body}\n\
             +-----END PRIVATE KEY-----\n\
             +`;\n\
             +url: postgres://admin:S3cretPassw0rd@db.internal/app\n\
             +{body}\n\
             +see https://example.com/docs and user@example.com\n"
        );
        let (text, hidden) = hide_secrets(&patch);
        assert_eq!(hidden, 6, "{text}");
        for secret in ["MIIEvQ", "S3cret"] {
            assert!(!text.contains(secret), "{text}");
        }
        assert!(
            text.contains("+export const pem = `\n+[line hidden"),
            "{text}"
        );
        assert!(text.contains("+`;\n"), "{text}");
        assert!(text.contains("https://example.com/docs"), "{text}");
    }
}
