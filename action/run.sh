#!/usr/bin/env bash
# Runs `shipcased guide` for the action (action.yml). The pull request's title, description
# and commits come from the event ($GITHUB_EVENT_PATH), or, outside a pull request, the
# commits since the last tag; the release note points to this run,
# whose page lists the guide's artifacts. The release note also goes to the job summary.
# Writes `page`, a copy of guide.html named after the artifact, to $GITHUB_OUTPUT.
set -euo pipefail

run_url="${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-}/actions/runs/${GITHUB_RUN_ID:-}"
# The note goes to reviewers in the pull request comment, so its items name their commits.
args=(guide --trace "$INPUT_TRACE" --out "$INPUT_OUT" --guide-link "$run_url" --commits)
if [[ -n "${INPUT_BASE_URL:-}" ]]; then
  args+=(--base-url "$INPUT_BASE_URL")
fi
if [[ -n "${INPUT_MODEL:-}" ]]; then
  export SHIPCASED_MODEL=$INPUT_MODEL
fi

# A model writes the guide and the release note, with the key. A secret pasted with a line
# break around it still works.
key=$(printf '%s' "${INPUT_API_KEY:-}" | tr -d '[:space:]')
head_repo=""
if [[ -n "${GITHUB_EVENT_PATH:-}" && -f "$GITHUB_EVENT_PATH" ]]; then
  head_repo=$(jq -r '.pull_request.head.repo.full_name // empty' "$GITHUB_EVENT_PATH")
fi
if [[ "${INPUT_NO_MODEL:-false}" == "true" ]]; then
  args+=(--no-model)
elif [[ -n "$key" ]]; then
  export ANTHROPIC_API_KEY=$key
elif [[ -n "$head_repo" && "$head_repo" != "${GITHUB_REPOSITORY:-}" ]] ||
  [[ "${GITHUB_ACTOR:-}" == "dependabot[bot]" ]]; then
  # A pull request from a fork (or Dependabot's) gets no secrets: plain text, said so.
  echo "::notice title=shipcased::This pull request's run gets no secrets (it comes from a fork or Dependabot), so the guide and release note are the plain text from the trace, without a model."
  args+=(--no-model)
else
  echo "::error title=shipcased::ANTHROPIC_API_KEY isn't set. shipcased has a model write the guide and the release note from the recording and the code changes, with your key: pass it as \`anthropic-api-key: \${{ secrets.ANTHROPIC_API_KEY }}\`, or set \`no-model: true\` for the plain text built from the trace alone."
  exit 2
fi

"$BINARY" "${args[@]}"

page="${RUNNER_TEMP:-/tmp}/${INPUT_ARTIFACT_NAME:-shipcased-guide}.html"
cp "$INPUT_OUT/guide.html" "$page"
echo "page=$page" >>"${GITHUB_OUTPUT:-/dev/null}"

if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  cat "$INPUT_OUT/release-note.md" >>"$GITHUB_STEP_SUMMARY"
fi
