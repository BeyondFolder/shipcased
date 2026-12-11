#!/usr/bin/env bash
# Runs `shipcased guide` for the action (action.yml). The pull request's title, description
# and commits come from the event ($GITHUB_EVENT_PATH); the release note points to this run,
# whose page lists the guide's artifacts. The release note also goes to the job summary.
# Writes `page`, a copy of guide.html named after the artifact, to $GITHUB_OUTPUT.
set -euo pipefail

if [[ -n "${INPUT_API_KEY:-}" ]]; then
  export ANTHROPIC_API_KEY=$INPUT_API_KEY
fi
if [[ -n "${INPUT_MODEL:-}" ]]; then
  export SHIPCASED_MODEL=$INPUT_MODEL
fi
run_url="${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-}/actions/runs/${GITHUB_RUN_ID:-}"
args=(guide --trace "$INPUT_TRACE" --out "$INPUT_OUT" --guide-link "$run_url")
if [[ -n "${INPUT_BASE_URL:-}" ]]; then
  args+=(--base-url "$INPUT_BASE_URL")
fi

"$BINARY" "${args[@]}"

page="${RUNNER_TEMP:-/tmp}/${INPUT_ARTIFACT_NAME:-shipcased-guide}.html"
cp "$INPUT_OUT/guide.html" "$page"
echo "page=$page" >>"${GITHUB_OUTPUT:-/dev/null}"

if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  cat "$INPUT_OUT/release-note.md" >>"$GITHUB_STEP_SUMMARY"
fi
