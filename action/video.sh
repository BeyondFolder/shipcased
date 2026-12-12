#!/usr/bin/env bash
# Runs `shipcased video` for the action (action.yml) when its `video` input is true: the
# demo video of the same traces, with the guide's text, into $VIDEO_OUT. Installs ffmpeg
# when the runner lacks it. ElevenLabs narrates with the key; without one, or on a fork's
# pull request (no secrets), the video is silent with captions.
set -euo pipefail

if ! command -v ffmpeg >/dev/null; then
  echo "Installing ffmpeg for the video"
  if command -v apt-get >/dev/null; then
    sudo apt-get update -q
    sudo apt-get install -y -q --no-install-recommends ffmpeg
  elif command -v brew >/dev/null; then
    brew install ffmpeg
  elif command -v choco >/dev/null; then
    choco install ffmpeg -y --no-progress
  else
    echo "::error title=shipcased::The video needs ffmpeg, and this runner has no package manager shipcased knows: install ffmpeg before the action."
    exit 2
  fi
fi

# INPUT_TRACE comes from the action's env; shellcheck takes it for a typo of INPUT_PACE.
# shellcheck disable=SC2153
args=(video --trace "$INPUT_TRACE" --guide "$INPUT_OUT" --out "$VIDEO_OUT")
if [[ -n "${INPUT_BASE_URL:-}" ]]; then
  args+=(--base-url "$INPUT_BASE_URL")
fi
if [[ -n "${INPUT_VOICE:-}" ]]; then
  args+=(--voice "$INPUT_VOICE")
fi
if [[ -n "${INPUT_PACE:-}" ]]; then
  args+=(--pace "$INPUT_PACE")
fi
if [[ -n "${INPUT_MODEL:-}" ]]; then
  args+=(--model "$INPUT_MODEL")
fi
if [[ -n "${INPUT_MAX_NARRATION_CHARS:-}" ]]; then
  args+=(--max-narration-chars "$INPUT_MAX_NARRATION_CHARS")
fi
# The model writes the spoken lines with the guide's key; without one, each section says
# its title.
model_key=$(printf '%s' "${INPUT_API_KEY:-}" | tr -d '[:space:]')
if [[ "${INPUT_NO_MODEL:-false}" == "true" || -z "$model_key" ]]; then
  args+=(--no-model)
else
  export ANTHROPIC_API_KEY=$model_key
fi
# A secret pasted with a line break around it still works.
key=$(printf '%s' "${INPUT_ELEVENLABS_API_KEY:-}" | tr -d '[:space:]')
if [[ -n "$key" ]]; then
  export ELEVENLABS_API_KEY=$key
else
  echo "::notice title=shipcased::No ElevenLabs key, so the demo video is silent, with captions. Pass \`elevenlabs-api-key: \${{ secrets.ELEVENLABS_API_KEY }}\` for a narration (a paid API)."
fi
export SHIPCASED_SPEECH_CACHE="$SPEECH_CACHE"

"$BINARY" "${args[@]}"
