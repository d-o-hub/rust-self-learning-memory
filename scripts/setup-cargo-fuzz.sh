#!/usr/bin/env bash
# setup-cargo-fuzz.sh — install, verify and key the pinned cargo-fuzz release
#
# Usage:
#   ./scripts/setup-cargo-fuzz.sh --cache-key   # print the cache key for the pin
#   ./scripts/setup-cargo-fuzz.sh --ensure      # restore/verify the pin, fail closed
#
# Env:
#   CARGO_FUZZ_VERSION      required; the cargo-fuzz release pinned in
#                           .github/workflows/fuzz.yml
#   RUSTUP_TOOLCHAIN        the fuzz toolchain; part of the key and the record
#   RUNNER_OS, RUNNER_ARCH  GitHub runner identity; part of the key
#                           (defaults to `uname -s` / `uname -m` locally)
#   CARGO_HOME              install root, default ~/.cargo; the workflow caches
#                           its bin/cargo-fuzz
#   CARGO_FUZZ_REPORT_FILE  where --ensure records the tool versions
#                           (default $RUNNER_TEMP/fuzz-tool-versions.txt)
#   GITHUB_STEP_SUMMARY     receives the same record when set
#
# Why this exists (issue #1473): the fuzz workflow cached the executable on the
# runner OS alone and accepted whatever `cargo-fuzz` was already on PATH, so a
# warm runner and a cold runner ran different tools for the same revision. The
# key now carries the release, the toolchain, the OS and the architecture, and
# every restore is verified against the pin instead of trusted.

set -euo pipefail

die() {
  echo "setup-cargo-fuzz: $*" >&2
  exit 2
}

version="${CARGO_FUZZ_VERSION:-}"
[[ -n "$version" ]] || die "CARGO_FUZZ_VERSION is required (pin it in .github/workflows/fuzz.yml)"
toolchain="${RUSTUP_TOOLCHAIN:-}"

# `cargo fuzz --version` prints the release name and the semver; take the first
# semantic version so a clap name change cannot blank the comparison.
fuzz_version() {
  { cargo fuzz --version 2>/dev/null || true; } \
    | sed -nE 's/.*[^0-9]([0-9]+\.[0-9]+\.[0-9]+).*/\1/p' \
    | head -n1
}

cache_key() {
  local os="${RUNNER_OS:-$(uname -s)}"
  local arch="${RUNNER_ARCH:-$(uname -m)}"
  printf '%s-%s-cargo-fuzz-%s-%s\n' "$os" "$arch" "$version" "${toolchain:-unset}"
}

record() {
  local report file
  report="$(
    printf 'toolchain: %s\n' "${toolchain:-<unset>}"
    printf 'cargo: %s\n' "$(cargo --version 2>&1 | head -n1)"
    printf 'rustc: %s\n' "$(rustc --version 2>&1 | head -n1)"
    printf 'cargo-fuzz: %s\n' "$version"
  )"
  printf '%s\n' "$report"

  file="${CARGO_FUZZ_REPORT_FILE:-}"
  if [[ -z "$file" && -n "${RUNNER_TEMP:-}" ]]; then
    file="$RUNNER_TEMP/fuzz-tool-versions.txt"
  fi
  if [[ -n "$file" ]]; then
    printf '%s\n' "$report" > "$file"
  fi
  if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
    {
      echo '### cargo-fuzz tool versions'
      echo '```'
      printf '%s\n' "$report"
      echo '```'
    } >> "$GITHUB_STEP_SUMMARY"
  fi
}

ensure() {
  local found=""
  if command -v cargo-fuzz > /dev/null 2>&1; then
    found="$(fuzz_version)"
  fi

  if [[ "$found" == "$version" ]]; then
    echo "cargo-fuzz $version restored from cache - install skipped"
  else
    echo "cargo-fuzz $version required, found '${found:-nothing}' - installing the pinned release"
    if ! cargo install cargo-fuzz --version "$version" --locked --force; then
      echo "::error::Failed to install the pinned cargo-fuzz $version (see the cargo output above)"
      exit 1
    fi
    found="$(fuzz_version)"
  fi

  if [[ "$found" != "$version" ]]; then
    echo "::error::cargo-fuzz $version is required, but 'cargo fuzz --version' reports '${found:-nothing}' (resolved binary: '$(command -v cargo-fuzz || echo none)')"
    exit 1
  fi
  echo "cargo-fuzz $version verified at $(command -v cargo-fuzz)"
  record
}

case "${1:---ensure}" in
  --cache-key) cache_key ;;
  --ensure) ensure ;;
  -h | --help)
    sed -n '2,26p' "$0"
    exit 0
    ;;
  *) die "unknown mode '$1' (expected --cache-key or --ensure)" ;;
esac
