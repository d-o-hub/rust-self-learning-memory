#!/usr/bin/env bash
# check-test-fixture-duplication.sh — pre-push copy-paste guard for Rust test
# fixtures: the failure class that failed SonarCloud "Duplication on New Code" on
# PRs #1358, #1360 and #1361.
#
# WHY: all three went red after the push, because a test fixture written in one
# file had been copied into another. SonarCloud runs post-push; this sensor runs
# on the same tree before it, so the copy is caught locally.
#
# WHY MESSAGE TWEAKS DO NOT HELP (the trap this script encodes): SonarCloud's
# copy-paste detector normalises literals. Two blocks that differ only in a
# panic/error message, an expected string or a numeric value still count as the
# same duplicated block, so editing those literals does NOT clear the finding and
# the gate goes red again on the next push. This sensor normalises the same way
# (comments stripped, whitespace collapsed, string/char/numeric literals replaced
# by placeholders) on purpose: a local run must not report clean where SonarCloud
# reports duplication. The only real fix is removing the copy — share one
# fixture/helper, or genuinely rewrite the block.
#
# WHAT IT DOES: enumerates Rust test sources with `git ls-files` (tracked plus
# non-ignored untracked; never `find`, so `target/` and other ignored trees are
# out) for */tests/**/*.rs, */src/**/tests*.rs and */src/**/tests/**/*.rs (the
# last is already inside the first), normalises each line, drops blanks and
# pure-punctuation lines, and reports maximal blocks of >= 30 normalised lines
# shared by two DIFFERENT files (a copy wholly inside one file is not reported).
# The total is ratcheted against scripts/test-fixture-duplication-baseline.txt:
# the baseline may go down, never up.
#
# Modes: --check (default) | --write (reseed the baseline) | --self-test
#        [--root DIR] [--baseline FILE]
# Exit: 0 clean (at or below the baseline), 1 above the baseline (or a
# missing/malformed baseline), 2 nothing could be checked (no python3, not a git
# work tree, usage error). Never read 2 as a pass.

set -euo pipefail

if ! command -v python3 >/dev/null 2>&1; then
  echo "ERROR: python3 is required (nothing could be checked)" >&2
  exit 2
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly SCRIPT_DIR
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
readonly PROJECT_ROOT
export FIXTURE_DUP_ROOT="$PROJECT_ROOT"
# ${BASH_SOURCE[0]##*/} rather than a basename subshell: SC2155 masks status codes.
export FIXTURE_DUP_SCRIPT="$SCRIPT_DIR/${BASH_SOURCE[0]##*/}"

# Throwaway fixture trees for --self-test. This is also why the script does not
# `exec python3`: an exec discards the EXIT trap and the trees would leak.
SELFTEST_TMP=""
for arg in "$@"; do
  if [[ "$arg" == "--self-test" ]]; then SELFTEST_TMP="$(mktemp -d)"; fi
done
trap 'if [[ -n "$SELFTEST_TMP" ]]; then rm -rf "$SELFTEST_TMP"; fi' EXIT
export FIXTURE_DUP_SELFTEST_DIR="$SELFTEST_TMP"

python3 - "$@" <<'PY'
"""Copy-paste detector for Rust test fixtures (SonarCloud new-code duplication)."""
import os
import re
import subprocess
import sys
from pathlib import Path

USAGE = "usage: check-test-fixture-duplication.sh [--check|--write|--self-test] [--root DIR] [--baseline FILE]"
PREFIX = "[test-fixture-duplication]"
BASELINE_REL = "scripts/test-fixture-duplication-baseline.txt"
BASELINE_HEAD = """# Duplicated test-fixture lines (blocks of >= 30 normalised lines shared
#   by two different files) for scripts/check-test-fixture-duplication.sh
#   — ratchet ceiling, never raise it: remove the copy, then re-run --write
# Regenerate with: ./scripts/check-test-fixture-duplication.sh --write
"""
# 30 normalised lines, not the 40 this started at: the residual block SonarCloud
# flagged on PR #1361 after the shared-fixture refactor measured 34 normalised
# lines, so a 40-line window modelled the gate but could not see what it was
# reporting. 30 catches that class and still ignores a test's own prologue.
BLOCK = 30
TEST_PATH_RE = re.compile(r"(?:^|/)tests/[^/].*\.rs$|(?:^|/)src/(?:[^/]+/)*tests[^/]*\.rs$")
TRIVIAL_RE = re.compile(r"^[{}()\[\];,:]+$")
STR_RE = re.compile(r'r?#*"(?:\\.|[^"\\])*"#*')  # string, raw strings included
CHAR_RE = re.compile(r"'(?:\\.|[^'\\])'")
NUM_RE = re.compile(
    r"(?<![\w.])[0-9][0-9_]*(?:\.[0-9_]+)?(?:[eE][+-]?[0-9]+)?"
    r"(?:[fiu](?:8|16|32|64|128|size))?(?![\w])"
)

def die(message, code=2):
    print(f"ERROR: {message}", file=sys.stderr)
    sys.exit(code)

def normalise(raw):
    """Literals -> placeholders, drop the //-comment, collapse whitespace.

    Literal-first makes the comment split exact: every string and char is already
    a placeholder, so the first `//` left on the line starts a real comment (a URL
    in a doc comment or a `'/'` char has already been normalised). This is the
    normalisation SonarCloud applies, which is why a literal-only edit is no fix.
    """
    text = NUM_RE.sub("N", CHAR_RE.sub("'C'", STR_RE.sub('"S"', raw)))
    return " ".join(text.split("//", 1)[0].split())

def git_listing(root, *flags):
    result = subprocess.run(["git", "ls-files", "-z", *flags, "--", "*.rs"], cwd=root, capture_output=True)
    if result.returncode:
        detail = result.stderr.decode("utf-8", "replace").strip()
        die(f"cannot enumerate {root} ({detail}): not a git work tree, so nothing could be checked")
    return [name for name in result.stdout.decode("utf-8", "replace").split("\0") if name]

def load(root):
    """[(relpath, [normalised non-trivial line], [source line number])]."""
    names = set(git_listing(root)) | set(git_listing(root, "--others", "--exclude-standard"))
    units = []
    for name in sorted(n for n in names if TEST_PATH_RE.search(n)):
        path = root / name
        text = path.read_text(encoding="utf-8", errors="ignore") if path.is_file() else ""
        rows = [(normalise(raw), number) for number, raw in enumerate(text.splitlines(), 1)]
        kept = [(line, number) for line, number in rows if line and not TRIVIAL_RE.fullmatch(line)]
        units.append((name, [line for line, _ in kept], [number for _, number in kept]))
    return units

def find_blocks(units):
    """Maximal runs of >= BLOCK normalised lines shared by two DIFFERENT files."""
    index = {}
    for file_index, (_, lines, _) in enumerate(units):
        for start in range(len(lines) - BLOCK + 1):
            index.setdefault(tuple(lines[start : start + BLOCK]), []).append((file_index, start))
    # (left file, right file, offset) -> left-side window starts on that diagonal.
    diagonals = {}
    for hits in index.values():
        if len({file_index for file_index, _ in hits}) < 2:
            continue  # a copy wholly inside one file is not duplication
        for position, (left, left_start) in enumerate(hits):
            for right, right_start in hits[position + 1 :]:
                if left != right:
                    diagonals.setdefault((left, right, right_start - left_start), []).append(left_start)
    blocks = []
    for (left, right, offset), starts in diagonals.items():
        starts.sort()
        runs, first, previous = [], starts[0], starts[0]
        for start in starts[1:]:
            if start > previous + BLOCK:  # a gap in the windows ends the run
                runs.append((first, previous))
                first = start
            previous = start
        runs.append((first, previous))
        blocks.extend((left, right, s, e + BLOCK - 1, s + offset, e + BLOCK - 1 + offset) for s, e in runs)
    return blocks

def describe(units, block):
    left, right, start, end, pstart, pend = block
    here, there = units[left], units[right]
    return (f"{here[0]}:{here[2][start]} .. {here[0]}:{here[2][end]} ({end - start + 1} lines) duplicates "
            f"{there[0]}:{there[2][pstart]} .. {there[0]}:{there[2][pend]}")

def total_lines(blocks):
    return sum(end - start + 1 for _, _, start, end, _, _ in blocks)

def baseline_value(path):
    fields = [line.strip() for line in path.read_text(encoding="utf-8").splitlines()]
    numbers = [field for field in fields if field and not field.startswith("#")]
    if len(numbers) != 1 or not numbers[0].isdigit():
        die(f"invalid baseline in {path}: expected exactly one integer; run --write", 1)
    return int(numbers[0])

def build_tree(base, name, files):
    root = base / name
    for relative, text in files.items():
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    for command in (["git", "init", "-q", "-b", "main"], ["git", "add", "-A"]):
        subprocess.run(command, cwd=root, check=True, capture_output=True)
    return root

def fixture(count, name, literal):
    rows = [f'    let {name}_{i:02d} = Episode::new("{literal}-{i}");' for i in range(count)]
    return "async fn scenario() {\n" + "\n".join(rows) + "\n}\n"

def rewritten_fixture(count):
    """A genuine rewrite: different call, different row shape, not a literal edit."""
    rows = [f"    let row_{i:02d} = rebuild(&store, {i}).await?;" for i in range(count)]
    return "async fn scenario() {\n" + "\n".join(rows) + "\n}\n"

def run_check(root, baseline):
    command = [os.environ["FIXTURE_DUP_SCRIPT"], "--check", "--root", str(root), "--baseline", str(baseline)]
    return subprocess.run(command, capture_output=True, text=True)

def self_test(base):
    """Prove the classifier in both directions on throwaway fixture trees."""
    failures = 0

    def report(case, label, passed, detail=""):
        nonlocal failures
        failures += 0 if passed else 1
        print(f"{PREFIX} {'PASS' if passed else 'FAIL'}: ({case}) {label}" + ("" if passed else f" [{detail}]"),
              file=sys.stdout if passed else sys.stderr)

    def case(name, label, files, want_blocks, want_exit=None, want_lines=0):
        root = build_tree(base, name, files)
        blocks = find_blocks(load(root))
        (root / "baseline.txt").write_text("0\n", encoding="utf-8")
        run = run_check(root, root / "baseline.txt")
        passed = (bool(blocks) is want_blocks and total_lines(blocks) >= want_lines
                  and (want_exit is None or run.returncode == want_exit))
        report(name, label, passed, f"blocks={len(blocks)} lines={total_lines(blocks)} exit={run.returncode}")

    # (a) the same 45-line block, literals only differ -> detected, --check exits 1.
    # (b) one block genuinely rewritten -> not detected, --check exits 0.
    # (c) shared 20-line block -> under the 30-line threshold, not detected.
    # (d) a block duplicated wholly inside ONE file, plus an unrelated second file.
    copied = fixture(45, "first", "alpha")
    case("a", "45-line block differing only in string literals IS detected",
         {"crate/tests/dup_a.rs": copied, "crate/tests/dup_b.rs": fixture(45, "first", "beta")}, True, 1, 45)
    case("b", "genuinely rewritten 45-line block is NOT detected",
         {"crate/tests/dup_a.rs": copied, "crate/tests/dup_b.rs": rewritten_fixture(45)}, False, 0)
    case("c", "shared 20-line block is under the threshold and NOT detected",
         {"crate/tests/short_a.rs": fixture(20, "short", "gamma"),
          "crate/tests/short_b.rs": fixture(20, "short", "delta")}, False)
    doubled = fixture(45, "inside", "epsilon")
    case("d", "block duplicated wholly inside one file is NOT reported",
         {"crate/tests/single_file.rs": doubled + doubled,
          "crate/tests/other_file.rs": "fn unrelated() {\n    assert_eq!(1 + 1, 2);\n}\n"}, False)

    if failures:
        print(f"{PREFIX} FAIL: {failures} self-test case(s) misbehaved", file=sys.stderr)
        return 1
    print(f"{PREFIX} OK: self-test 4/4 cases")
    return 0

def parse(args):
    options = {"mode": "check", "root": None, "baseline": None}
    index = 0
    while index < len(args):
        arg = args[index]
        if arg in ("--check", "--write", "--update", "--self-test"):
            options["mode"] = {"--update": "write"}.get(arg, arg[2:])
        elif arg in ("-h", "--help"):
            options["mode"] = "help"
        elif arg.startswith(("--root", "--baseline")):
            key, separator, value = arg.partition("=")
            if not separator:
                index += 1
                if index >= len(args):
                    die(f"{key} needs a value\n{USAGE}")
                value = args[index]
            options[key[2:]] = value
        else:
            die(f"unknown argument: {arg}\n{USAGE}")
        index += 1
    return options

def write_baseline(root, path, blocks, total):
    previous = baseline_value(path) if path.is_file() else None
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"{BASELINE_HEAD}{total}\n", encoding="utf-8")
    shown = path.relative_to(root).as_posix() if path.is_relative_to(root) else str(path)
    print(f"{PREFIX} OK: baseline {shown} {'none' if previous is None else previous} -> {total} "
          f"duplicated line(s) across {len(blocks)} block(s)")
    return 0

def main():
    options = parse(sys.argv[1:])
    if options["mode"] == "help":
        print(USAGE)
        return 0
    if options["mode"] == "self-test":
        where = os.environ.get("FIXTURE_DUP_SELFTEST_DIR")
        if not where:
            die("--self-test needs FIXTURE_DUP_SELFTEST_DIR (run the script, not the python)")
        return self_test(Path(where))
    root = Path(options["root"] or os.environ.get("FIXTURE_DUP_ROOT") or ".").resolve()
    baseline_path = Path(options["baseline"]).resolve() if options["baseline"] else root / BASELINE_REL
    units = load(root)
    blocks = find_blocks(units)
    total = total_lines(blocks)
    if options["mode"] == "write":
        return write_baseline(root, baseline_path, blocks, total)

    recorded = baseline_value(baseline_path) if baseline_path.is_file() else None
    if recorded is None:
        print(f"{PREFIX} FAIL: missing baseline {baseline_path}; run --write", file=sys.stderr)
        return 1
    if total <= recorded:
        if total < recorded:
            print(f"{PREFIX} WARN: {total} duplicated line(s) is below the baseline {recorded}; "
                  f"lower it to {total} (--write)")
        print(f"{PREFIX} OK: {total} duplicated line(s) in {len(blocks)} block(s) at or below the baseline {recorded}")
        return 0
    for block in sorted(blocks, key=lambda item: (units[item[0]][0], item[2], units[item[1]][0])):
        print(f"{PREFIX} FAIL: {describe(units, block)}", file=sys.stderr)
    print(f"{PREFIX} FAIL: {total} duplicated line(s) in {len(blocks)} block(s) is above the baseline "
          f"{recorded}; remove the copy (editing messages/literals does not clear it)", file=sys.stderr)
    return 1

if __name__ == "__main__":
    sys.exit(main())
PY
