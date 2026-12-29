#!/usr/bin/env bash
# dogfood-released-cli.sh — the mandatory post-ship check in one command.
#
# WHY: provenance proves which bytes you hold, never what they can do. The v0.2.0
# assets matched their published digest and still shipped without the Turso
# backend, so the dogfood could not verify durability (LESSON-098). The
# release-guard runbook therefore requires downloading the published asset,
# matching its digest, checking `--version`, probing capabilities, and running
# the end-to-end workflow against a fresh database — by hand, every release.
# This script is that contract, so the next release cannot do it partially.
#
# It refuses to report success unless every step holds:
#   1. the asset GitHub publishes for the tag downloads
#   2. its SHA-256 equals the digest GitHub advertises for that asset
#   3. `--version` names the tag's version
#   4. the binary carries the Turso command surface (`storage sync`)
#   5. dogfood-coding-workflow.sh passes against that binary and a fresh DB
#
# The CLI phases run by default (`--skip-mcp --skip-harness`): this check covers
# the do-memory-cli asset against a fresh database, and building the MCP server
# from source is not part of released-artifact verification. Pass `--` arguments
# to add phases back, e.g. `-- ` with no skips when an MCP asset is staged too.
#
# Usage:
#   ./scripts/dogfood-released-cli.sh v0.2.2
#   ./scripts/dogfood-released-cli.sh v0.2.2 --target aarch64-unknown-linux-gnu
#   ./scripts/dogfood-released-cli.sh v0.2.2 --keep -- --skip-harness
#
# Options:
#   --repo <owner/name>   Repository holding the release (default: this one)
#   --target <triple>     Asset target triple (default: this host's GNU target)
#   --keep                Keep the download directory and the dogfood database
#   -- <args...>          Extra arguments for dogfood-coding-workflow.sh
#
# Exit codes: 0 the released asset passed; 1 a step failed (the message names
# which); 2 bad usage or a missing prerequisite (gh, python3 fallback, network).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly SCRIPT_DIR
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
readonly ROOT
cd "$ROOT"

REPO="d-o-hub/rust-self-learning-memory"
TAG=""
TARGET=""
KEEP=0
DOGFOOD_ARGS=(--skip-mcp --skip-harness)
EXTRA_ARGS=()

usage() {
  sed -n '3,32p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
}

fail() {
  echo "❌ dogfood-released-cli: $1" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --repo) REPO="${2:?--repo needs owner/name}"; shift 2 ;;
    --target) TARGET="${2:?--target needs a triple}"; shift 2 ;;
    --keep) KEEP=1; shift ;;
    --) shift; EXTRA_ARGS=("$@"); break ;;
    -h|--help) usage; exit 0 ;;
    -*) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
    *)
      if [[ -n "$TAG" ]]; then
        echo "Unexpected argument: $1" >&2
        exit 2
      fi
      TAG="$1"
      shift
      ;;
  esac
done

[[ -n "$TAG" ]] || { usage >&2; exit 2; }
command -v gh >/dev/null 2>&1 || fail "gh CLI is required to download a published asset"
command -v sha256sum >/dev/null 2>&1 || fail "sha256sum is required to check the asset digest"

if [[ -z "$TARGET" ]]; then
  case "$(uname -m)" in
    x86_64) TARGET="x86_64-unknown-linux-gnu" ;;
    aarch64|arm64) TARGET="aarch64-unknown-linux-gnu" ;;
    *) fail "no default target for '$(uname -m)'; pass --target" ;;
  esac
fi

WORK="$(mktemp -d)"
cleanup() {
  if [[ "$KEEP" -eq 1 ]]; then
    echo "kept: $WORK"
  else
    rm -rf "$WORK"
  fi
}
trap cleanup EXIT

ASSET="do-memory-cli-${TARGET}.tar.xz"
VERSION="${TAG#v}"

echo "── Downloading $ASSET from $TAG ($REPO) ──"
gh release download "$TAG" --repo "$REPO" --pattern "$ASSET" --dir "$WORK" \
  || fail "cannot download $ASSET from $TAG"

echo "── Checking the asset digest ──"
EXPECTED="$(gh api "repos/$REPO/releases/tags/$TAG" \
  --jq ".assets[] | select(.name == \"$ASSET\") | .digest // empty")"
[[ -n "$EXPECTED" ]] || fail "$TAG/$ASSET advertises no digest; a published release must"
ACTUAL="sha256:$(sha256sum "$WORK/$ASSET" | cut -d' ' -f1)"
[[ "$ACTUAL" == "$EXPECTED" ]] || fail "digest mismatch: downloaded $ACTUAL, published $EXPECTED"
echo "  ✅ $ACTUAL"

echo "── Extracting ──"
if command -v xz >/dev/null 2>&1; then
  tar -xJf "$WORK/$ASSET" -C "$WORK"
else
  python3 - "$WORK/$ASSET" "$WORK" <<'PY' || fail "cannot extract $ASSET"
import sys, tarfile
archive, destination = sys.argv[1], sys.argv[2]
with tarfile.open(archive) as bundle:
    bundle.extractall(destination, filter="data")
PY
fi

CLI="$WORK/do-memory-cli-$TARGET/do-memory-cli"
[[ -f "$CLI" ]] || fail "the archive does not carry do-memory-cli"
chmod +x "$CLI"

echo "── Checking provenance ──"
REPORTED="$("$CLI" --version)"
echo "  $REPORTED"
grep -q "$VERSION" <<<"$REPORTED" || fail "--version does not report $VERSION"

echo "── Probing capabilities (LESSON-098) ──"
"$CLI" storage --help 2>&1 | grep -qE '^\s*sync\b' \
  || fail "the asset has no 'storage sync': the Turso backend is missing from this build"
echo "  ✅ storage sync present (Turso handle compiled in)"

echo "── Running the end-to-end workflow against a fresh database ──"
DB="$WORK/dogfood.db"
LOG="$WORK/dogfood.log"
if ! DO_MEMORY_CLI="$CLI" ./scripts/dogfood-coding-workflow.sh \
  --db "$DB" "${DOGFOOD_ARGS[@]}" "${EXTRA_ARGS[@]}" >"$LOG" 2>&1; then
  tail -40 "$LOG" >&2
  KEEP=1
  fail "the released CLI failed the workflow dogfood; the log is kept at $LOG"
fi
grep -E 'passed:|failed:|dogfood:' "$LOG"

EPISODES="$(grep -oE '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}' "$LOG" \
  | sort -u | paste -sd, - || true)"
PARITY="$(grep -E 'pattern count matches' "$LOG" | head -1 \
  | sed -E 's/\x1b\[[0-9;]*m//g' || true)"

cat <<RECORD

── Release closeout record ──
tag:        $TAG
asset:      $ASSET
digest:     $EXPECTED
version:    $REPORTED
database:   $DB
episodes:   ${EPISODES:-none parsed from the log}
parity:    ${PARITY:-not reported by the dogfood}

Paste this block into plans/STATUS/VALIDATION_LATEST.md for this release.

RECORD
