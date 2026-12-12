//! What the change is, besides the trace: the pull request's title and description, and
//! the code changes of the range (`changes.rs`). The model writes from it; without a model,
//! the release note uses the pull request's title and description, and git isn't read.

use std::fs;
use std::path::Path;

use assertrust_git::Repo;
use serde_json::Value;

use crate::changes::{Range, Since};
use crate::cli::GuideArgs;

/// Characters of the description passed on.
const MAX_BODY: usize = 6_000;

#[derive(Debug, Default)]
pub struct Context {
    pub pr_title: Option<String>,
    pub pr_body: Option<String>,
    /// The code changes, when they were read.
    pub range: Option<Range>,
}

impl Context {
    /// From the flags, then the GitHub Actions event at `event_path` for what the flags
    /// leave out. The code changes are read only `for_model`: nothing else uses them. A flag
    /// that can't be honoured (an unreadable file, a revision git doesn't know) is an error;
    /// a range found on its own (the event's, the last tag's) that can't be read is a
    /// warning, since a shallow checkout lacks the commits.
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
        if !for_model {
            return Ok(context);
        }

        let sha = |side: &str| {
            pr.and_then(|pr| pr[side]["sha"].as_str())
                .map(str::to_owned)
        };
        let head = args.head.as_deref().unwrap_or("HEAD");
        let found = match (&args.since, sha("base"), sha("head")) {
            (Some(since), _, _) => Ok(Range::read(repo, since, Since::Flag, head)?),
            (None, Some(base), Some(pr_head)) => {
                let head = args.head.clone().unwrap_or(pr_head);
                Range::read(repo, &base, Since::PullRequest, &head).map_err(|err| {
                    format!(
                        "couldn't read the pull request's commits ({err}); check out with \
                         `fetch-depth: 0` to give the model the code changes"
                    )
                })
            }
            _ => match last_release(repo, head) {
                Ok(Some(tag)) => Range::read(repo, &tag, Since::Tag, head)
                    .map_err(|err| format!("couldn't read the commits since {tag} ({err})")),
                Ok(None) => Err(format!(
                    "no tag is reachable from {head} and this isn't a pull request, so the \
                     model wasn't given the code changes: the release note comes from the \
                     tests and the pull request text only. Pass --since <tag or commit>, or \
                     fetch the history and tags (`fetch-depth: 0`)"
                )),
                Err(err) => Err(format!(
                    "couldn't look for the last release ({err}), so the model wasn't given \
                     the code changes"
                )),
            },
        };
        match found {
            Ok(range) => {
                warnings.extend(range.left_out());
                context.range = Some(range);
            }
            Err(warning) => warnings.push(warning),
        }
        Ok(context)
    }
}

/// The newest tag reachable from `head`, as `git describe --tags --abbrev=0` finds it: the
/// last release. A tag on `head` itself is the release being made, so then the one before.
fn last_release(dir: &Path, head: &str) -> Result<Option<String>, String> {
    let repo = Repo::open(dir).map_err(|err| err.to_string())?;
    let head = repo.resolve(head).map_err(|err| err.to_string())?;
    let Some(tag) = repo.latest_tag(&head).map_err(|err| err.to_string())? else {
        return Ok(None);
    };
    if repo.resolve(&tag).map_err(|err| err.to_string())? != head {
        return Ok(Some(tag));
    }
    // No parent (a first commit): no release before it.
    Ok(repo.latest_tag(&format!("{head}^")).unwrap_or(None))
}

fn read_event(path: &Path) -> Option<Value> {
    let event: Value = serde_json::from_str(&fs::read_to_string(path).ok()?).ok()?;
    event["pull_request"].is_object().then_some(event)
}

/// `text`, cut to `max` characters with a mark where it was cut.
pub(crate) fn cut(text: &str, max: usize) -> String {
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
