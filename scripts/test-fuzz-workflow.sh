#!/usr/bin/env bash
# test-fuzz-workflow.sh — fuzz workflow fixtures (issue #1473)
#
# Usage:
#   ./scripts/test-fuzz-workflow.sh --cache-fixtures     # selection + cache key
#   ./scripts/test-fuzz-workflow.sh --workflow-fixtures  # fuzz.yml contract
#   ./scripts/test-fuzz-workflow.sh --status-fixtures    # final status gate
#   ./scripts/test-fuzz-workflow.sh --fixtures           # all three
#
# Covers the acceptance tests of issue #1473:
#   1. Empty cache, matching cache and stale binary in a temporary PATH: the
#      pinned cargo-fuzz release is selected, or the run fails visibly.
#   2. Changing the pinned release, the toolchain, the OS or the architecture
#      changes the cache key, and a matching warm cache skips installation.
#   3. All three fuzz targets run in the workflow, and a simulated target
#      failure still reaches the final status check.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

MODE="${1:---fixtures}"
WF=".github/workflows/fuzz.yml"
SETUP="./scripts/setup-cargo-fuzz.sh"
REPORT="./scripts/fuzz-status-report.sh"
PIN="0.13.2"
TOOLCHAIN="nightly-2026-09-26"
TARGETS="fuzz_mcp_jsonrpc fuzz_postcard_roundtrip fuzz_search_matchers"
SAFE_PATH="/usr/local/bin:/usr/bin:/bin"

WORK=""
CASE=""
RC=0
VERSION_UNDER_TEST="$PIN"
TOOLCHAIN_UNDER_TEST="$TOOLCHAIN"
FAKE_INSTALL="ok"

fail() {
  echo "HARNESS VIOLATION: fuzz-workflow — $1" >&2
  exit 1
}

cleanup() {
  if [[ -n "$WORK" && -d "$WORK" ]]; then
    rm -rf "$WORK"
  fi
}
trap cleanup EXIT

new_work() {
  cleanup
  WORK="$(mktemp -d)"
}

expect_line() {
  local pattern="$1" file="$2" message="$3"
  [[ -f "$file" ]] || fail "$message (missing $(basename "$file"))"
  grep -qE -- "$pattern" "$file" || fail "$message (no match for '$pattern' in $(basename "$file"))"
}

expect_absent() {
  local pattern="$1" file="$2" message="$3"
  [[ -f "$file" ]] || return 0
  if grep -qE -- "$pattern" "$file"; then
    fail "$message (matched '$pattern' in $(basename "$file"))"
  fi
}

# ---------------------------------------------------------------- cache fixtures

write_fake_tools() {
  cat > "$CASE/bin/cargo" <<'FAKE_CARGO'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "${FAKE_CARGO_LOG:-/dev/null}"
case "${1:-}" in
  --version)
    echo "cargo 1.99.1 (fake)"
    ;;
  install)
    shift
    version=""
    while [[ $# -gt 0 ]]; do
      case "$1" in
        --version)
          version="${2:-}"
          shift 2
          ;;
        *) shift ;;
      esac
    done
    case "${FAKE_CARGO_INSTALL:-ok}" in
      fail)
        echo "fake cargo: install disabled" >&2
        exit 1
        ;;
      noop)
        echo "fake cargo: install did nothing"
        ;;
      *)
        [[ -n "$version" ]] || {
          echo "fake cargo install: no --version given" >&2
          exit 64
        }
        printf '#!/usr/bin/env bash\necho "cargo-fuzz %s"\n' "$version" > "${CARGO_HOME:?}/bin/cargo-fuzz"
        chmod +x "${CARGO_HOME}/bin/cargo-fuzz"
        ;;
    esac
    ;;
  fuzz)
    shift
    binary="${CARGO_HOME:-$HOME/.cargo}/bin/cargo-fuzz"
    [[ -x "$binary" ]] || {
      echo "fake cargo: no cargo-fuzz on PATH" >&2
      exit 1
    }
    exec "$binary" "$@"
    ;;
  *)
    echo "fake cargo: unsupported invocation: $*" >&2
    exit 64
    ;;
esac
FAKE_CARGO
  chmod +x "$CASE/bin/cargo"

  cat > "$CASE/bin/rustc" <<'FAKE_RUSTC'
#!/usr/bin/env bash
echo "rustc 1.99.1-nightly (fake)"
FAKE_RUSTC
  chmod +x "$CASE/bin/rustc"
}

new_case() {
  new_work
  CASE="$WORK/$1"
  mkdir -p "$CASE/bin" "$CASE/cargo-home/bin"
  write_fake_tools
}

place_cargo_fuzz() {
  printf '#!/usr/bin/env bash\necho "cargo-fuzz %s"\n' "$1" > "$CASE/cargo-home/bin/cargo-fuzz"
  chmod +x "$CASE/cargo-home/bin/cargo-fuzz"
}

run_setup() {
  RC=0
  (
    env \
      PATH="$CASE/bin:$CASE/cargo-home/bin:$SAFE_PATH" \
      CARGO_HOME="$CASE/cargo-home" \
      CARGO_FUZZ_VERSION="$VERSION_UNDER_TEST" \
      RUSTUP_TOOLCHAIN="$TOOLCHAIN_UNDER_TEST" \
      RUNNER_OS=Linux \
      RUNNER_ARCH=X64 \
      FAKE_CARGO_LOG="$CASE/cargo.log" \
      FAKE_CARGO_INSTALL="$FAKE_INSTALL" \
      CARGO_FUZZ_REPORT_FILE="$CASE/tool-versions.txt" \
      "$SETUP" "$1"
  ) > "$CASE/stdout.txt" 2>&1 || RC=$?
}

reset_selection() {
  VERSION_UNDER_TEST="$PIN"
  TOOLCHAIN_UNDER_TEST="$TOOLCHAIN"
  FAKE_INSTALL="ok"
}

check_cache_selection() {
  reset_selection

  new_case empty-cache
  run_setup --ensure
  [[ "$RC" -eq 0 ]] || fail "empty cache: --ensure exited $RC: $(cat "$CASE/stdout.txt")"
  expect_line "install cargo-fuzz --version ${PIN} --locked --force" "$CASE/cargo.log" \
    "empty cache: the pinned release must be installed with --locked"
  expect_line "cargo-fuzz: ${PIN}" "$CASE/tool-versions.txt" \
    "empty cache: the recorded cargo-fuzz version must be the pin"
  expect_line "toolchain: ${TOOLCHAIN}" "$CASE/tool-versions.txt" \
    "empty cache: the recorded toolchain must be the pin"

  new_case warm-cache
  place_cargo_fuzz "$PIN"
  run_setup --ensure
  [[ "$RC" -eq 0 ]] || fail "matching cache: --ensure exited $RC: $(cat "$CASE/stdout.txt")"
  expect_absent "install " "$CASE/cargo.log" \
    "matching cache: a warm run with the pinned version must not install"
  expect_line "install skipped" "$CASE/stdout.txt" \
    "matching cache: the skip must be visible in the log"
  expect_line "cargo-fuzz: ${PIN}" "$CASE/tool-versions.txt" \
    "matching cache: the recorded cargo-fuzz version must be the pin"

  new_case stale-binary
  place_cargo_fuzz "0.11.0"
  run_setup --ensure
  [[ "$RC" -eq 0 ]] || fail "stale binary: --ensure exited $RC: $(cat "$CASE/stdout.txt")"
  expect_line "install cargo-fuzz --version ${PIN} --locked --force" "$CASE/cargo.log" \
    "stale binary: a mismatched restore must reinstall the pinned release"
  expect_line "cargo-fuzz: ${PIN}" "$CASE/tool-versions.txt" \
    "stale binary: the record must name the reinstalled release"

  new_case install-failure
  FAKE_INSTALL="fail"
  run_setup --ensure
  FAKE_INSTALL="ok"
  [[ "$RC" -ne 0 ]] || fail "install failure: --ensure must fail when the install fails"
  expect_line "::error::Failed to install the pinned cargo-fuzz" "$CASE/stdout.txt" \
    "install failure: the failure must be annotated"

  new_case stale-survives-install
  place_cargo_fuzz "0.11.0"
  FAKE_INSTALL="noop"
  run_setup --ensure
  FAKE_INSTALL="ok"
  [[ "$RC" -ne 0 ]] || fail "verify failure: --ensure must fail when the version still differs"
  expect_line "::error::cargo-fuzz ${PIN} is required" "$CASE/stdout.txt" \
    "verify failure: a surviving stale binary must be a visible failure"

  new_case unpinned
  VERSION_UNDER_TEST=""
  run_setup --ensure
  reset_selection
  [[ "$RC" -eq 2 ]] || fail "unpinned: --ensure must refuse to run without CARGO_FUZZ_VERSION (exit $RC)"
  expect_line "CARGO_FUZZ_VERSION is required" "$CASE/stdout.txt" \
    "unpinned: the refusal must name the missing pin"

  echo "OK: empty cache, matching cache and stale binary select the pinned release or fail visibly"
}

check_cache_key() {
  local base other

  base="$(env CARGO_FUZZ_VERSION="$PIN" RUSTUP_TOOLCHAIN="$TOOLCHAIN" RUNNER_OS=Linux RUNNER_ARCH=X64 "$SETUP" --cache-key)"
  [[ "$base" == "Linux-X64-cargo-fuzz-${PIN}-${TOOLCHAIN}" ]] || \
    fail "cache key shape changed: got '$base', expected 'Linux-X64-cargo-fuzz-${PIN}-${TOOLCHAIN}'"

  other="$(env CARGO_FUZZ_VERSION=0.11.0 RUSTUP_TOOLCHAIN="$TOOLCHAIN" RUNNER_OS=Linux RUNNER_ARCH=X64 "$SETUP" --cache-key)"
  [[ "$other" != "$base" ]] || fail "changing the pinned cargo-fuzz release must invalidate the key"

  other="$(env CARGO_FUZZ_VERSION="$PIN" RUSTUP_TOOLCHAIN=nightly-2026-01-01 RUNNER_OS=Linux RUNNER_ARCH=X64 "$SETUP" --cache-key)"
  [[ "$other" != "$base" ]] || fail "changing the toolchain must invalidate the key"

  other="$(env CARGO_FUZZ_VERSION="$PIN" RUSTUP_TOOLCHAIN="$TOOLCHAIN" RUNNER_OS=macOS RUNNER_ARCH=X64 "$SETUP" --cache-key)"
  [[ "$other" != "$base" ]] || fail "changing the runner OS must invalidate the key"

  other="$(env CARGO_FUZZ_VERSION="$PIN" RUSTUP_TOOLCHAIN="$TOOLCHAIN" RUNNER_OS=Linux RUNNER_ARCH=ARM64 "$SETUP" --cache-key)"
  [[ "$other" != "$base" ]] || fail "changing the runner architecture must invalidate the key"

  echo "OK: cache key carries the release, toolchain, OS and architecture"
}

# ------------------------------------------------------------- workflow fixtures

check_workflow() {
  [[ -f "$WF" ]] || fail "missing $WF"

  local permissions report_start report_step target
  permissions="$(sed -n '/^permissions:/,/^[^ ]/p' "$WF" | head -n -1)"
  grep -qE 'contents:[[:space:]]*read' <<< "$permissions" || \
    fail "$WF must default to workflow-level 'contents: read' (issue #1473)"
  if grep -qE ':[[:space:]]*write' <<< "$permissions"; then
    fail "$WF must not grant workflow-level write permissions (issue #1473)"
  fi

  expect_line '^[[:space:]]+persist-credentials:[[:space:]]*false' "$WF" \
    "checkout must disable credential persistence (issue #1473)"

  expect_line 'setup-cargo-fuzz\.sh --cache-key' "$WF" \
    "the cache key must come from scripts/setup-cargo-fuzz.sh"
  expect_line 'steps\.[A-Za-z0-9_-]+\.outputs\.key' "$WF" \
    "the cache step must consume the resolved key output"
  expect_line "CARGO_FUZZ_VERSION:[[:space:]]*'?${PIN}'?" "$WF" \
    "the workflow must pin cargo-fuzz ${PIN}"
  expect_absent 'runner\.os \}\}-cargo-fuzz$' "$WF" \
    "the cache key must not depend on the runner OS alone"
  expect_absent '^[[:space:]]+restore-keys:' "$WF" \
    "a restore-key fallback would restore a stale executable"
  expect_line 'setup-cargo-fuzz\.sh --ensure' "$WF" \
    "the install step must verify the restored version"
  expect_absent 'cargo install cargo-fuzz' "$WF" \
    "installs must stay version-pinned inside scripts/setup-cargo-fuzz.sh"

  for target in $TARGETS; do
    expect_line "cargo fuzz run ${target} " "$WF" "missing fuzz target ${target}"
  done

  report_start="$(grep -nE -- '- name: Report Fuzz Status' "$WF" | head -n1 | cut -d: -f1)"
  [[ -n "$report_start" ]] || fail "$WF has no 'Report Fuzz Status' step (ADR-079)"
  report_step="$(sed -n "${report_start},$((report_start + 12))p" "$WF")"
  grep -qE 'if:[[:space:]]*always\(\)' <<< "$report_step" || \
    fail "the final status check must run with 'if: always()'"
  grep -qE 'scripts/fuzz-status-report\.sh' <<< "$report_step" || \
    fail "the final status check must call scripts/fuzz-status-report.sh"

  expect_line 'if:[[:space:]]*always\(\)' "$WF" \
    "the crash-artifact upload must run with 'if: always()'"

  echo "OK: fuzz.yml pins the release, keys the cache on it, and keeps the ADR-079 status gate"
}

# --------------------------------------------------------------- status fixtures

run_report() {
  RC=0
  (
    env FUZZ_STATUS_FILE="$1" FUZZ_ARTIFACT_DIR="$2" "$REPORT"
  ) > "$3" 2>&1 || RC=$?
}

check_status() {
  local dir out

  new_work
  dir="$WORK/status"
  mkdir -p "$dir/artifacts" "$dir/empty-artifacts"

  printf '%s\n' "fuzz_mcp_jsonrpc=0" "fuzz_postcard_roundtrip=0" "fuzz_search_matchers=0" > "$dir/all-ok.txt"
  run_report "$dir/all-ok.txt" "$dir/empty-artifacts" "$dir/all-ok.out"
  [[ "$RC" -eq 0 ]] || fail "status: a clean run must pass, got $RC: $(cat "$dir/all-ok.out")"
  expect_line "No fuzz crashes, timeouts, or startup failures detected" "$dir/all-ok.out" \
    "status: a clean run must say so"

  printf '%s\n' "fuzz_mcp_jsonrpc=0" "fuzz_postcard_roundtrip=1" "fuzz_search_matchers=0" > "$dir/failure.txt"
  run_report "$dir/failure.txt" "$dir/empty-artifacts" "$dir/failure.out"
  [[ "$RC" -ne 0 ]] || fail "status: a simulated target failure must fail the final check"
  expect_line "::error::Fuzz target fuzz_postcard_roundtrip exited with status 1" "$dir/failure.out" \
    "status: a failing target must be annotated by name"

  printf '%s\n' "fuzz_mcp_jsonrpc=0" "fuzz_postcard_roundtrip=0" > "$dir/unreported.txt"
  run_report "$dir/unreported.txt" "$dir/empty-artifacts" "$dir/unreported.out"
  [[ "$RC" -ne 0 ]] || fail "status: an unreported target must fail the final check"
  expect_line "::warning::Fuzz target fuzz_search_matchers never reported" "$dir/unreported.out" \
    "status: a missing target must be named"

  run_report "$dir/missing.txt" "$dir/empty-artifacts" "$dir/missing.out"
  [[ "$RC" -ne 0 ]] || fail "status: a missing status file must fail the final check"
  expect_line "No fuzz status file" "$dir/missing.out" \
    "status: a missing status file must be reported"

  mkdir -p "$dir/artifacts/fuzz_mcp_jsonrpc"
  : > "$dir/artifacts/fuzz_mcp_jsonrpc/crash-1c0ffee"
  run_report "$dir/all-ok.txt" "$dir/artifacts" "$dir/artifact.out"
  [[ "$RC" -ne 0 ]] || fail "status: a crash artifact must fail the final check"
  expect_line "cargo-fuzz produced crash/timeout/oom artifacts" "$dir/artifact.out" \
    "status: crash artifacts must be annotated"

  out="$(grep -cE '^::error::' "$dir/failure.out" || true)"
  [[ "$out" -ge 1 ]] || fail "status: a target failure must print an ::error:: annotation"

  echo "OK: a simulated fuzz failure reaches the final status check"
}

case "$MODE" in
  --cache-fixtures)
    check_cache_selection
    check_cache_key
    ;;
  --workflow-fixtures) check_workflow ;;
  --status-fixtures) check_status ;;
  --fixtures)
    check_cache_selection
    check_cache_key
    check_workflow
    check_status
    ;;
  -h | --help)
    sed -n '2,19p' "$0"
    exit 0
    ;;
  *)
    echo "Unknown mode: $MODE" >&2
    exit 2
    ;;
esac
