#!/usr/bin/env bash
# Posts the release note as the pull request's comment, or edits the one already there: the
# oldest one a bot (the workflow's token) wrote that starts with the marker. Never fails the
# job: a fork's pull request gets a read-only token, and the note is in the job summary.
set -uo pipefail

readonly marker='<!-- shipcased -->'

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
if [[ -z "$(jq -r '.model // empty' "$INPUT_OUT/steps.json" 2>/dev/null)" ]]; then
  footer+=" · Written without a model; set \`anthropic-api-key\` to have the guide and this note written for non-technical readers."
fi
footer+=" · Made by shipcased from the Playwright trace.</sub>"
body="$marker"$'\n'"$(cat "$INPUT_OUT/release-note.md")"$'\n\n'"$footer"

if ! comments=$(gh api --paginate --slurp "repos/$repo/issues/$number/comments" 2>/dev/null); then
  # Not knowing whether there's one, posting could add a second.
  notice "couldn't read the pull request's comments, so the release note wasn't posted; it's in the job summary"
  exit 0
fi
existing=$(jq -r --arg marker "$marker" \
  '[.[][] | select(.user.type == "Bot" and (.body | startswith($marker)))][0].id // empty' \
  <<<"$comments")
if [[ -n "$existing" ]]; then
  gh api --method PATCH "repos/$repo/issues/comments/$existing" -f body="$body" >/dev/null 2>&1 \
    || notice "couldn't update the pull request comment; the release note is in the job summary"
else
  gh api --method POST "repos/$repo/issues/$number/comments" -f body="$body" >/dev/null 2>&1 \
    || notice "couldn't post the pull request comment (a fork's pull request gets a read-only token); the release note is in the job summary"
fi
exit 0
