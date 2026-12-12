#!/usr/bin/env bash
# Where the action's shipcased binary is (action.yml), first match wins:
#   1. the one given in `path`;
#   2. the prebuilt binary from shipcased.tech/dl/<version>/, checked against SHA256SUMS there,
#      when the action is used at the tag of its version (`@v0.1.0`) and there's a build for
#      this runner. Only at that tag: on a branch like @main the source can be newer than the
#      binary of the same version;
#   3. one built from the action's own source, cached under a key made from a hash of that
#      source (action.yml builds it when the cache misses).
# Writes `binary`, and for 3 `dir` and `key`, to $GITHUB_OUTPUT; `prebuilt=true` for 1 and 2.
# Written for bash 3.2 too (macOS's /bin/bash).
set -euo pipefail

readonly downloads=${SHIPCASED_DOWNLOAD_URL:-https://shipcased.tech/dl}

notice() {
  echo "::notice title=shipcased::$*"
}

if [[ -n "${INPUT_PATH:-}" ]]; then
  echo "binary=$INPUT_PATH" >>"$GITHUB_OUTPUT"
  echo "prebuilt=true" >>"$GITHUB_OUTPUT"
  exit 0
fi

# Downloads the prebuilt binary into $RUNNER_TEMP and sets `binary` to it, or returns 1.
prebuilt() {
  local version target
  version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$GITHUB_ACTION_PATH/Cargo.toml" | head -n 1)
  # The ref the workflow used: GitHub checks a remote action out to _actions/<owner>/<repo>/<ref>,
  # so the folder's name says it when GITHUB_ACTION_REF is empty (it can be, in composite steps).
  local ref=${GITHUB_ACTION_REF:-}
  ref=${ref:-$(basename "$GITHUB_ACTION_PATH")}
  [[ -n "$version" && "$ref" == "v$version" ]] || return 1
  case "${RUNNER_OS:-}/${RUNNER_ARCH:-}" in
    Linux/X64) target=x86_64-unknown-linux-gnu ;;
    Linux/ARM64) target=aarch64-unknown-linux-gnu ;;
    macOS/X64) target=x86_64-apple-darwin ;;
    macOS/ARM64) target=aarch64-apple-darwin ;;
    *) return 1 ;;
  esac
  local dir="${RUNNER_TEMP:-/tmp}/shipcased-$version"
  local archive="shipcased-$target.tar.gz"
  local url="$downloads/$version"
  binary="$dir/shipcased-$target/shipcased"
  if [[ ! -x "$binary" ]]; then
    mkdir -p "$dir"
    curl -fsSL --retry 3 -o "$dir/SHA256SUMS" "$url/SHA256SUMS" || return 1
    curl -fsSL --retry 3 -o "$dir/$archive" "$url/$archive" || return 1
    local expected actual
    expected=$(awk -v f="$archive" '$2 == f || $2 == "*" f { print $1; exit }' "$dir/SHA256SUMS")
    actual=$(shasum -a 256 "$dir/$archive" | awk '{ print $1 }')
    if [[ -z "$expected" || "$expected" != "$actual" ]]; then
      notice "the download of shipcased $version for $target doesn't match its checksum; building it instead"
      return 1
    fi
    tar -xzf "$dir/$archive" -C "$dir" || return 1
  fi
  [[ -x "$binary" ]]
}

if prebuilt; then
  echo "binary=$binary" >>"$GITHUB_OUTPUT"
  echo "prebuilt=true" >>"$GITHUB_OUTPUT"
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
