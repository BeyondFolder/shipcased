#!/usr/bin/env bash
# Posts the release note as the pull request's comment, or edits the one already there: the
# oldest one that starts with the marker and was written by github-actions[bot] or by the
# token's own user (a personal `github-token`). The marker names the artifact, so jobs of a
# matrix keep their own comment. Anyone can post a comment starting with the marker, so one
# by somebody else is never edited. Never fails the job: a fork's pull request gets a
# read-only token, and the note is in the job summary.
set -uo pipefail

readonly marker="<!-- shipcased:${INPUT_ARTIFACT_NAME:-shipcased-guide} -->"

notice() {
  echo "::notice title=shipcased::$*"
}

number=$(jq -r '.pull_request.number // empty' "$GITHUB_EVENT_PATH")
repo=${GITHUB_REPOSITORY:-}
[[ -n "$number" && -n "$repo" ]] || exit 0

if [[ -n "${PAGE_URL:-}" ]]; then
  footer="<sub>Usage guide: [open guide.html]($PAGE_URL), one page with its screenshots"
  if [[ -n "${FOLDER_URL:-}" ]]; then
    footer+=" · [all files]($FOLDER_URL): Markdown, images, steps.json"
  fi
else
  footer="<sub>Usage guide: in this run's artifacts"
fi
if [[ -n "${VIDEO_URL:-}" ]]; then
  footer+=" · [demo video]($VIDEO_URL): demo.mp4 with captions"
fi
if [[ -z "$(jq -r '.model // empty' "$INPUT_OUT/steps.json" 2>/dev/null)" ]]; then
  if [[ "${HAS_MODEL_KEY:-false}" == "true" && "${INPUT_NO_MODEL:-false}" != "true" ]]; then
    footer+=" · Written without a model: the model couldn't be used this time (the job's log says why)."
  else
    footer+=" · Written without a model; set \`anthropic-api-key\` to have the guide and this note written for non-technical readers."
  fi
fi
footer+=" · Made by shipcased from the Playwright trace.</sub>"
note=$(cat "$INPUT_OUT/release-note.md")
# A zero-width space after each @ so that a name quoted from the pull request doesn't ping.
note=${note//@/@$'\xe2\x80\x8b'}
body="$marker"$'\n'"$note"$'\n\n'"$footer"

if ! comments=$(gh api --paginate --slurp "repos/$repo/issues/$number/comments" 2>/dev/null); then
  # Not knowing whether there's one, posting could add a second.
  notice "couldn't read the pull request's comments, so the release note wasn't posted; it's in the job summary"
  exit 0
fi
# The default token can't ask who it is (it is github-actions[bot]); a personal one can.
me=$(gh api user --jq .login 2>/dev/null) || me=""
existing=$(jq -r --arg marker "$marker" --arg me "$me" \
  '[.[][] | select((.user.login == "github-actions[bot]" or ($me != "" and .user.login == $me))
      and (.body // "" | startswith($marker)))][0].id // empty' \
  <<<"$comments")
if [[ -n "$existing" ]]; then
  gh api --method PATCH "repos/$repo/issues/comments/$existing" -f body="$body" >/dev/null 2>&1 \
    || notice "couldn't update the pull request comment; the release note is in the job summary"
else
  gh api --method POST "repos/$repo/issues/$number/comments" -f body="$body" >/dev/null 2>&1 \
    || notice "couldn't post the pull request comment (a fork's pull request gets a read-only token); the release note is in the job summary"
fi
exit 0
