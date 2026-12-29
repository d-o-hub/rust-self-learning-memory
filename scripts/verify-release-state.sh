#!/usr/bin/env bash
# verify-release-state.sh - Verify all version references are consistent.
#
# Checks that Cargo.toml workspace version matches:
#   1. All workspace member Cargo.toml versions
#   2. ROADMAP_ACTIVE.md "Released Version" line
#   3. STATUS/CURRENT.md version references
#   4. Git tag (if --check-tag is passed)
#   5. No unreleased feat/fix commits (if --check-unreleased is passed)
#
# Exit 0 = all consistent, Exit 1 = mismatch found.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly SCRIPT_DIR
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
readonly PROJECT_ROOT

CHECK_TAG=false
CHECK_UNRELEASED=false
CHANGELOG_PATH="CHANGELOG.md"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --check-tag) CHECK_TAG=true; shift ;;
    --check-unreleased) CHECK_UNRELEASED=true; shift ;;
    --changelog) CHANGELOG_PATH="${2:?--changelog needs a path}"; shift 2 ;;
    -h|--help)
      echo "Usage: $(basename "$0") [--check-tag] [--check-unreleased]"
      echo ""
      echo "Options:"
      echo "  --check-tag         Verify latest git tag matches Cargo.toml version"
      echo "  --check-unreleased  Warn if unreleased feat/fix commits exist on main"
      echo "  --changelog <path>  Changelog to inspect (default CHANGELOG.md)"
      exit 0
      ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

cd "$PROJECT_ROOT"

failures=0
warnings=0

# ─── 1. Extract workspace version from Cargo.toml ───
WORKSPACE_VERSION=$(cargo metadata --format-version=1 --no-deps 2>/dev/null \
  | jq -r '.packages[0].version' 2>/dev/null || true)

if [[ -z "$WORKSPACE_VERSION" || "$WORKSPACE_VERSION" == "null" ]]; then
  # Fallback to grep
  WORKSPACE_VERSION=$(grep -E '^version\s*=' Cargo.toml | head -1 \
    | sed -E 's/.*"([0-9]+\.[0-9]+\.[0-9]+[^"]*)".*/\1/')
fi

if [[ -z "$WORKSPACE_VERSION" ]]; then
  echo "❌ FATAL: Could not determine workspace version from Cargo.toml"
  exit 1
fi

echo "📦 Workspace version: $WORKSPACE_VERSION"
echo ""

# ─── 2. Check all workspace member versions match ───
echo "── Checking workspace member versions ──"
MEMBERS=$(cargo metadata --format-version=1 --no-deps 2>/dev/null \
  | jq -r '.packages[] | "\(.name)=\(.version)"' 2>/dev/null || true)

if [[ -n "$MEMBERS" ]]; then
  while IFS='=' read -r name version; do
    if [[ "$version" != "$WORKSPACE_VERSION" ]]; then
      echo "  ❌ $name has version $version (expected $WORKSPACE_VERSION)"
      failures=$((failures + 1))
    else
      echo "  ✅ $name = $version"
    fi
  done <<< "$MEMBERS"
else
  echo "  ⚠️  Could not read workspace members (cargo metadata failed)"
  warnings=$((warnings + 1))
fi

# ─── 2b. Check npm package metadata ───
# A package.json version is what npm would publish, and no other check reads it:
# memory-mcp/package.json sat at 0.1.38 through twelve workspace bumps (#1365).
echo ""
echo "── Checking npm package versions ──"
while IFS= read -r pkg; do
  [[ -n "$pkg" ]] || continue
  pkg_version="$(sed -nE 's/^  "version"[[:space:]]*:[[:space:]]*"([^"]+)".*/\1/p' "$pkg" | head -1)"
  [[ -n "$pkg_version" ]] || continue
  if [[ "$pkg_version" != "$WORKSPACE_VERSION" ]]; then
    echo "  ❌ $pkg has version $pkg_version (expected $WORKSPACE_VERSION)"
    failures=$((failures + 1))
  else
    echo "  ✅ $pkg = $pkg_version"
  fi
done < <(find . -name package.json -not -path '*/node_modules/*' -not -path './target/*' 2>/dev/null | sort)

# ─── 3. Check ROADMAP_ACTIVE.md ───
echo ""
echo "── Checking ROADMAP_ACTIVE.md ──"
ROADMAP="plans/ROADMAPS/ROADMAP_ACTIVE.md"
if [[ -f "$ROADMAP" ]]; then
  # Check "Released Version" line
  ROADMAP_VERSION=$(grep -oP 'Released Version.*?v?\K[0-9]+\.[0-9]+\.[0-9]+' "$ROADMAP" | head -1 || true)
  if [[ -z "$ROADMAP_VERSION" ]]; then
    echo "  ⚠️  No 'Released Version' found in $ROADMAP"
    warnings=$((warnings + 1))
  elif [[ "$ROADMAP_VERSION" != "$WORKSPACE_VERSION" ]]; then
    echo "  ❌ $ROADMAP says v$ROADMAP_VERSION (expected v$WORKSPACE_VERSION)"
    failures=$((failures + 1))
  else
    echo "  ✅ Released Version = v$ROADMAP_VERSION"
  fi

  # Check "Unreleased on main" — should not exist after a proper release
  if grep -q "Unreleased on main" "$ROADMAP"; then
    echo "  ⚠️  $ROADMAP still references unreleased features on main"
    warnings=$((warnings + 1))
  fi
else
  echo "  ⚠️  $ROADMAP not found"
  warnings=$((warnings + 1))
fi

# ─── 4. Check STATUS/CURRENT.md ───
echo ""
echo "── Checking STATUS/CURRENT.md ──"
STATUS="plans/STATUS/CURRENT.md"
if [[ -f "$STATUS" ]]; then
  STATUS_VERSION=$(grep -oP 'Released Version.*?v?\K[0-9]+\.[0-9]+\.[0-9]+' "$STATUS" | head -1 || true)
  if [[ -z "$STATUS_VERSION" ]]; then
    # Try alternate pattern: "v0.1.26 (crates.io)"
    STATUS_VERSION=$(grep -oP 'v\K[0-9]+\.[0-9]+\.[0-9]+' "$STATUS" | head -1 || true)
  fi
  if [[ -z "$STATUS_VERSION" ]]; then
    echo "  ⚠️  No version reference found in $STATUS"
    warnings=$((warnings + 1))
  elif [[ "$STATUS_VERSION" != "$WORKSPACE_VERSION" ]]; then
    echo "  ❌ $STATUS references v$STATUS_VERSION (expected v$WORKSPACE_VERSION)"
    failures=$((failures + 1))
  else
    echo "  ✅ Status version = v$STATUS_VERSION"
  fi
else
  echo "  ⚠️  $STATUS not found"
  warnings=$((warnings + 1))
fi

# ─── 5. Check git tag (optional) ───
if [[ "$CHECK_TAG" == "true" ]]; then
  echo ""
  echo "── Checking git tag ──"
  LATEST_TAG=$(git tag --list 'v[0-9]*.[0-9]*.[0-9]*' --sort=-v:refname | head -1 || true)
  EXPECTED_TAG="v$WORKSPACE_VERSION"

  if [[ -z "$LATEST_TAG" ]]; then
    echo "  ❌ No git tags found"
    failures=$((failures + 1))
  elif [[ "$LATEST_TAG" != "$EXPECTED_TAG" ]]; then
    echo "  ❌ Latest tag is $LATEST_TAG (expected $EXPECTED_TAG)"
    COMMITS_SINCE=$(git rev-list --count "${LATEST_TAG}..HEAD" 2>/dev/null || echo "?")
    echo "     $COMMITS_SINCE commits since $LATEST_TAG"
    failures=$((failures + 1))
  else
    echo "  ✅ Latest tag = $LATEST_TAG"
  fi
fi

# ─── 6. Check for unreleased changes (optional) ───
if [[ "$CHECK_UNRELEASED" == "true" ]]; then
  echo ""
  echo "── Checking for unreleased changes ──"
  LATEST_TAG=$(git tag --list 'v[0-9]*.[0-9]*.[0-9]*' --sort=-v:refname | head -1 || true)
  if [[ -n "$LATEST_TAG" ]]; then
    FEAT_COUNT=$(git log "${LATEST_TAG}..HEAD" --oneline --grep="^feat" 2>/dev/null | wc -l || echo 0)
    FIX_COUNT=$(git log "${LATEST_TAG}..HEAD" --oneline --grep="^fix" 2>/dev/null | wc -l || echo 0)
    TOTAL_COUNT=$(git rev-list --count "${LATEST_TAG}..HEAD" 2>/dev/null || echo 0)

    if [[ "$FEAT_COUNT" -gt 0 || "$FIX_COUNT" -gt 0 ]]; then
      echo "  ⚠️  Unreleased since $LATEST_TAG: $FEAT_COUNT feat, $FIX_COUNT fix ($TOTAL_COUNT total commits)"
      warnings=$((warnings + 1))
    else
      echo "  ✅ No unreleased feat/fix commits"
    fi
  else
    echo "  ⚠️  No tags found, cannot check unreleased changes"
    warnings=$((warnings + 1))
  fi
fi

# ─── 7. Check CHANGELOG.md has entry for current version ───
# cargo-dist (release.yml) uses parse-changelog on root CHANGELOG.md.
# Duplicate ## [X.Y.Z] headings make parse-changelog fail, so GitHub Releases
# only get download tables and NO "## Release Notes" section (see v0.1.35).
# Required format matches v0.1.34: ## Release Notes + version section + downloads.
echo ""
echo "── Checking CHANGELOG.md ──"
if [[ -f "$CHANGELOG_PATH" ]]; then
  if grep -q "## \[${WORKSPACE_VERSION}\]\|## v${WORKSPACE_VERSION}\|## ${WORKSPACE_VERSION}" "$CHANGELOG_PATH"; then
    echo "  ✅ CHANGELOG.md has entry for v$WORKSPACE_VERSION"
    # A change merged after the release-preparation PR lands under [Unreleased]
    # and cargo-dist never sees it: the generated GitHub release notes are built
    # from the version section alone, so the shipped change is documented nowhere
    # (v0.2.2 shipped #1469 and #1485 that way, LESSON-104). Release time is when
    # that is still fixable, so refuse to continue with a non-empty [Unreleased].
    UNRELEASED_BODY=$(awk '/^## \[Unreleased\]/{flag=1;next} /^## \[/{flag=0} flag' "$CHANGELOG_PATH" \
      | grep -vE '^[[:space:]]*$' || true)
    if [[ -n "$UNRELEASED_BODY" ]]; then
      echo "  ❌ CHANGELOG.md [Unreleased] is not empty while releasing v$WORKSPACE_VERSION"
      echo "     Move those entries into '## [$WORKSPACE_VERSION]' before tagging:"
      printf '%s\n' "$UNRELEASED_BODY" | sed -n '1,3p' | sed 's/^/       /'
      echo "     cargo-dist builds the release notes from the version section only,"
      echo "     so anything left under [Unreleased] ships undocumented (LESSON-104)."
      failures=$((failures + 1))
    else
      echo "  ✅ CHANGELOG.md [Unreleased] is empty"
    fi
  else
    echo "  ❌ CHANGELOG.md missing entry for v$WORKSPACE_VERSION"
    failures=$((failures + 1))
  fi

  # Unique Keep-a-Changelog version headings (exclude Unreleased and dated suffixes)
  DUP_VERS=$(grep -oE '^## \[[0-9]+\.[0-9]+\.[0-9]+\]' "$CHANGELOG_PATH" \
    | while IFS= read -r line; do
        # strip ## [ and trailing ]
        ver="${line#\#\# \[}"
        ver="${ver%\]}"
        printf '%s\n' "$ver"
      done \
    | sort | uniq -d || true)
  if [[ -n "$DUP_VERS" ]]; then
    echo "  ❌ CHANGELOG.md has duplicate version headings (breaks cargo-dist notes):"
    while IFS= read -r dline; do
      [[ -z "$dline" ]] && continue
      echo "       ${dline}"
    done <<<"$DUP_VERS"
    failures=$((failures + 1))
  else
    echo "  ✅ No duplicate ## [X.Y.Z] version headings"
  fi

  if command -v parse-changelog >/dev/null 2>&1; then
    if parse-changelog "$CHANGELOG_PATH" >/dev/null 2>&1 \
      && parse-changelog "$CHANGELOG_PATH" "$WORKSPACE_VERSION" >/dev/null 2>&1; then
      echo "  ✅ parse-changelog accepts CHANGELOG.md and extracts v$WORKSPACE_VERSION"
    else
      echo "  ❌ parse-changelog cannot parse CHANGELOG.md / v$WORKSPACE_VERSION"
      echo "     cargo-dist will ship download tables only (no Release Notes)."
      while IFS= read -r dline; do
        [[ -z "$dline" ]] && continue
        echo "       ${dline}"
      done < <(parse-changelog "$CHANGELOG_PATH" 2>&1 | head -3 || true)
      failures=$((failures + 1))
    fi
  else
    # The crate is `parse-changelog`; `parse-changelog-cli` does not exist, so
    # the old hint failed the install and left agents assuming the tool was unavailable.
    echo "  ⚠️  parse-changelog not installed (cargo install --locked parse-changelog)"
    warnings=$((warnings + 1))
  fi
else
  echo "  ⚠️  $CHANGELOG_PATH not found"
  warnings=$((warnings + 1))
fi

# ─── Summary ───
echo ""
echo "════════════════════════════════════════"
if [[ $failures -gt 0 ]]; then
  echo "❌ FAILED: $failures version mismatches, $warnings warnings"
  echo ""
  echo "Before releasing, fix all mismatches:"
  echo "  1. Bump Cargo.toml: cargo release patch|minor|major"
  echo "  2. Update ROADMAP_ACTIVE.md 'Released Version' line"
  echo "  3. Update STATUS/CURRENT.md version references"
  echo "  4. Update CHANGELOG.md with release entry"
  echo "  5. Commit all changes, then tag"
  exit 1
elif [[ $warnings -gt 0 ]]; then
  echo "⚠️  PASSED with $warnings warnings"
  exit 0
else
  echo "✅ ALL CHECKS PASSED — ready to release v$WORKSPACE_VERSION"
  exit 0
fi
