#!/usr/bin/env bash
# Where the action's shipcased binary is (action.yml): the one given in `path`, or one built
# from the action's own source, cached under a key made from a hash of that source. Writes
# `binary`, `dir` and `key` to $GITHUB_OUTPUT.
set -euo pipefail

if [[ -n "${INPUT_PATH:-}" ]]; then
  echo "binary=$INPUT_PATH" >>"$GITHUB_OUTPUT"
  exit 0
fi
if ! command -v cargo >/dev/null; then
  echo "::error title=shipcased::cargo isn't installed on this runner: add dtolnay/rust-toolchain@stable before this action, or give a binary in \`path\`"
  exit 2
fi

cd "$GITHUB_ACTION_PATH"
hash=$(find Cargo.toml Cargo.lock crates -type f \( -name '*.rs' -o -name 'Cargo.toml' -o -name 'Cargo.lock' \) \
  -not -path '*/tests/*' | LC_ALL=C sort | xargs shasum -a 256 | shasum -a 256 | cut -c1-16)
dir="${RUNNER_TOOL_CACHE:-$HOME}/shipcased/$hash"
{
  # ImageOS (ubuntu24, ubuntu22, …): a build on a newer image needs its newer glibc.
  echo "key=shipcased-${RUNNER_OS:-os}-${ImageOS:-image}-${RUNNER_ARCH:-arch}-$hash"
  echo "dir=$dir"
  echo "binary=$dir/bin/shipcased"
} >>"$GITHUB_OUTPUT"
