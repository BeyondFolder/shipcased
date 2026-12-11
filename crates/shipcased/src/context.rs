//! What the change is, besides the trace: the pull request's title and description, and
//! the commits and files of its range (read with assertrust-git). The model writes from it;
//! without a model, the release note uses the pull request's title and description.

use std::fs;
use std::path::Path;

use assertrust_git::{Classifier, Mode, Repo};
use serde_json::Value;

use crate::cli::GuideArgs;

/// Commits and files listed for the model, at most. A pull request rarely has more; past
/// that, the subjects add little.
const MAX_COMMITS: usize = 40;
const MAX_FILES: usize = 80;
/// Characters of the description and of each commit message passed on.
const MAX_BODY: usize = 6_000;
const MAX_MESSAGE: usize = 800;

#[derive(Debug, Default)]
pub struct Context {
    pub pr_title: Option<String>,
    pub pr_body: Option<String>,
    /// `base...head`, when commits were read.
    pub range: Option<String>,
    /// Short SHA and message, oldest first.
    pub commits: Vec<(String, String)>,
    /// `M src/app.js (source)`.
    pub files: Vec<String>,
    /// How many commits and files were left out for size.
    pub cut: Vec<String>,
}

impl Context {
    /// From the flags, then the GitHub Actions event at `event_path` for what the flags
    /// leave out. The commits are read only `for_model`: nothing else uses them. A flag that
    /// can't be honoured (an unreadable file, a revision git doesn't know) is an error; a
    /// range from the event that can't be read is only a warning, since a shallow checkout
    /// doesn't have the base commit.
    pub fn gather(
        args: &GuideArgs,
        event_path: Option<&Path>,
        repo: &Path,
        for_model: bool,
        warnings: &mut Vec<String>,
    ) -> Result<Self, String> {
        let event = event_path.and_then(read_event);
        let pr = event.as_ref().map(|event| &event["pull_request"]);
        let from_event = |field: &str| {
            pr.and_then(|pr| pr[field].as_str())
                .map(str::to_owned)
                .filter(|text| !text.trim().is_empty())
        };

        let pr_body = match (&args.pr_body, &args.pr_body_file) {
            (Some(body), _) => Some(body.clone()),
            (None, Some(path)) => Some(
                fs::read_to_string(path)
                    .map_err(|err| format!("couldn't read {}: {err}", path.display()))?,
            ),
            (None, None) => from_event("body"),
        };
        let mut context = Self {
            pr_title: args.pr_title.clone().or_else(|| from_event("title")),
            pr_body: pr_body.map(|body| cut(&body, MAX_BODY)),
            ..Self::default()
        };

        let sha = |side: &str| {
            pr.and_then(|pr| pr[side]["sha"].as_str())
                .map(str::to_owned)
        };
        if !for_model {
            return Ok(context);
        }
        match (&args.base, sha("base"), sha("head")) {
            (Some(base), _, _) => context.read_range(repo, base, &args.head)?,
            (None, Some(base), Some(head)) => {
                if let Err(err) = context.read_range(repo, &base, &head) {
                    warnings.push(format!(
                        "couldn't read the pull request's commits ({err}); check out with \
                         `fetch-depth: 0` to give them to the model"
                    ));
                }
            }
            _ => {}
        }
        Ok(context)
    }

    fn read_range(&mut self, dir: &Path, base: &str, head: &str) -> Result<(), String> {
        let repo = Repo::open(dir).map_err(|err| err.to_string())?;
        let range = format!("{base}...{head}");
        let analysis = repo
            .analyze(&Mode::Range(range.clone()), &Classifier::default())
            .map_err(|err| err.to_string())?;
        let commits: Vec<_> = analysis.steps.iter().map(|step| &step.commit).collect();
        if commits.len() > MAX_COMMITS {
            self.cut.push(format!(
                "{} older commits left out",
                commits.len() - MAX_COMMITS
            ));
        }
        self.commits = commits
            .iter()
            .skip(commits.len().saturating_sub(MAX_COMMITS))
            .map(|commit| {
                (
                    commit.short_sha().to_owned(),
                    cut(commit.message.trim(), MAX_MESSAGE),
                )
            })
            .collect();
        let files = analysis.net.map(|net| net.files).unwrap_or_default();
        if files.len() > MAX_FILES {
            self.cut.push(format!(
                "{} more changed files left out",
                files.len() - MAX_FILES
            ));
        }
        self.files = files
            .iter()
            .take(MAX_FILES)
            .map(|file| {
                format!(
                    "{} {} ({})",
                    file.status.letter(),
                    file.path(),
                    file.kind.as_str()
                )
            })
            .collect();
        self.range = Some(range);
        Ok(())
    }
}

fn read_event(path: &Path) -> Option<Value> {
    let event: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    event["pull_request"].is_object().then_some(event)
}

/// `text`, cut to `max` characters with a mark where it was cut.
fn cut(text: &str, max: usize) -> String {
    match first_chars(text, max) {
        Some(kept) => format!("{kept}\n[… cut for size]"),
        None => text.to_owned(),
    }
}

/// The first `max` characters of `text`, or `None` when it is no longer than that.
pub(crate) fn first_chars(text: &str, max: usize) -> Option<&str> {
    text.char_indices().nth(max).map(|(at, _)| &text[..at])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_at_a_character_with_a_mark() {
        assert_eq!(cut("héllo", 5), "héllo");
        assert_eq!(cut("héllo", 2), "hé\n[… cut for size]");
    }
}
