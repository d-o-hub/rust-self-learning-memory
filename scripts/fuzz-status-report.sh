#!/usr/bin/env bash
# fuzz-status-report.sh — ADR-079/CIT-A5 fuzz evidence gate
#
# Usage:
#   ./scripts/fuzz-status-report.sh
#
# Env:
#   FUZZ_STATUS_FILE        per-target exit statuses written by the fuzz steps
#                           (default $RUNNER_TEMP/fuzz-status.txt)
#   FUZZ_ARTIFACT_DIR       cargo-fuzz output directory (default fuzz/artifacts)
#   FUZZ_EXPECTED_TARGETS   targets the run must report (default: the three
#                           fuzz targets the workflow runs)
#
# Reason for a script: a green conclusion must never be the only durable signal
# (ADR-079/CIT-A5). Crashes, timeouts, startup failures and unreported targets
# annotate the run and fail this informational job so they cannot be
# greenwashed. Extracting the gate from the workflow `run:` block is what lets
# scripts/test-fuzz-workflow.sh simulate a failure and prove it still fails here
# (issue #1473).

set -euo pipefail

STATUS_FILE="${FUZZ_STATUS_FILE:-${RUNNER_TEMP:-/tmp}/fuzz-status.txt}"
ARTIFACT_DIR="${FUZZ_ARTIFACT_DIR:-fuzz/artifacts}"
EXPECTED="${FUZZ_EXPECTED_TARGETS:-fuzz_mcp_jsonrpc fuzz_postcard_roundtrip fuzz_search_matchers}"

FAILED=0
REPORTED=""

if [[ -f "$STATUS_FILE" ]]; then
  while IFS='=' read -r target rc || [[ -n "$target" ]]; do
    [[ -n "$target" ]] || continue
    REPORTED="$REPORTED $target"
    if [[ "$rc" != "0" ]]; then
      echo "::error::Fuzz target $target exited with status $rc (startup failure, timeout, or crash)"
      FAILED=1
    else
      echo "OK: $target completed with exit 0"
    fi
  done < "$STATUS_FILE"
else
  echo "::warning::No fuzz status file at $STATUS_FILE - no target reported a result"
fi

for target in $EXPECTED; do
  case " $REPORTED " in
    *" $target "*) : ;;
    *) echo "::warning::Fuzz target $target never reported a status (cancelled or skipped) - evidence may be missing"; FAILED=1 ;;
  esac
done

ARTIFACTS="$(find "$ARTIFACT_DIR" -type f \( -name 'crash-*' -o -name 'timeout-*' -o -name 'oom-*' \) -print -quit 2> /dev/null || true)"
if [[ -n "$ARTIFACTS" ]]; then
  echo "::error::cargo-fuzz produced crash/timeout/oom artifacts ($ARTIFACTS); see the 'fuzz-artifacts' upload. Triage required."
  FAILED=1
fi

if [[ "$FAILED" = "1" ]]; then
  echo "Fuzz run reported failures - see annotations; evidence uploaded under 'fuzz-artifacts'."
  exit 1
fi
echo "No fuzz crashes, timeouts, or startup failures detected."
