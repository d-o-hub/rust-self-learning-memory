#!/usr/bin/env bash
# do-harness Compatibility Contract Test
#
# WHY: scripts/check-do-harness-compat.sh and scripts/check-do-harness-doctrine.sh
# assert that the harness CLI honors the contract the agent workflow is written
# against. A probe that cannot fail is worthless - it is the same vacuous-green class
# that made the old harness-check.sh dangerous (issue #1246): the reader trusts the
# word "Passed" and never asks whether anything actually ran.
#
# So this file feeds both probes a stub do-harness and breaks one contract element per
# case, asserting the probe turns red *and names the right check*. Case 1 is a faithful
# stub that must go green - that is what stops an always-red fixture from looking like
# diligence. Every mutation is checked for having changed something, because a sed
# no-op reports "NOT-FIRED" as a pass (LESSON-063).
#
# Usage: bash scripts/test-do-harness-compat.sh
# Exit codes: 0 every contract case behaved, 1 at least one did not.

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
COMPAT="$ROOT/scripts/check-do-harness-compat.sh"
DOCTRINE="$ROOT/scripts/check-do-harness-doctrine.sh"

WORK=$(mktemp -d)
BIN=$WORK/bin
SHADOW=$WORK/shadow
FLOOR_PATH="/usr/bin:/bin"
PROBE=$BIN/do-harness
ROOT_OK=$WORK/repo
PASS=0
FAILURES=0
RUN_RC=0
RUN_OUT=""
PATH_EXTRA=""

mkdir -p "$BIN" "$SHADOW"
trap 'rm -rf "$WORK"' EXIT

# ------------------------------------------------------------------ the stub CLI
# Answers exactly the invocations the two probes make. STUB_* variables are the
# mutations; unset means "the contract is honored".
cat >"$PROBE" <<'STUB'
#!/usr/bin/env bash
root=""
declare -a args=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --root)
            root="$2"
            shift 2
            ;;
        -q) shift ;;
        *)
            args+=("$1")
            shift
            ;;
    esac
done
sub="${args[0]:-}"
rest="${args[*]:-}"
cfg="$root/do-harness.toml"

# A missing root is "could not run" for every subcommand.
if [[ -n "$root" && ! -d "$root" ]]; then
    echo "error: root is not a directory: $root" >&2
    exit "${STUB_BADROOT_RC:-2}"
fi

set_members() {
    [[ -f "$cfg" ]] || return 0
    sed -n '/^\[signal-sets\]/,/^\[\[/p' "$cfg" | tr -d '\n' |
        grep -oE "(^|[^a-zA-Z0-9_-])$1[[:space:]]*=[[:space:]]*\[[^]]*\]" |
        grep -oE '"[a-z0-9_-]+"' | tr -d '"' | LC_ALL=C sort
}

known_set() { # $1 = set name
    [[ -f "$cfg" ]] || return 1
    grep -qE "^$1[[:space:]]*=" <<<"$(sed -n '/^\[signal-sets\]/,/^\[\[/p' "$cfg")"
}

json_sensor() { # $1 name, $2 sensor-ok, $3 failed-entry (empty for none), $4 exit_code
    local failed='[]'
    local unrunnable='[]'
    [[ -z "$3" ]] || failed="[\"$3\"]"
    [[ "$1" != ghost ]] || unrunnable='["ghost"]'
    printf '{"ok":%s,"failed":%s,"unrunnable":%s,"sensors":[{"name":"%s","ok":%s,"exit_code":%s,"duration_ms":7,"allow_failure":false,"warned":false}]}\n' \
        "$2" "$failed" "$unrunnable" "$1" "$2" "$4"
}

write_evidence_if_asked() {
    [[ "$rest" == *"--evidence "* ]] || return 0
    local ev="${rest##*--evidence }"
    ev="${ev%% *}"
    [[ -n "$ev" ]] && printf '{"schema_version":4,"sensors":[{"name":"green","argv":["bash","-c","true"]}]}' >"$ev"
    return 0
}

case "$sub" in
    version)
        printf '{"name":"do-harness","version":"%s","commit":"abc1234","commit_date":"2026-09-15","dirty":%s}\n' \
            "${STUB_VERSION:-0.7.0}" "${STUB_DIRTY:-false}"
        exit 0
        ;;
    --help)
        echo "Commands:"
        # shellcheck disable=SC2086  # intentional word splitting of the subcommand list
        for s in ${STUB_SUBS:-verify status explain list doctor version}; do
            echo "  $s    stub"
        done
        exit 0
        ;;
    verify)
        if [[ "$rest" == *"--help"* ]]; then
            echo "Options:"
            # shellcheck disable=SC2086  # intentional word splitting of the flag list
            for f in ${STUB_VERIFY_FLAGS:---set --only --strict --record --format --exclude --config --root}; do
                echo "      $f <V>"
            done
            exit 0
        fi
        if [[ "$rest" =~ --set[[:space:]]+([^[:space:]]+) ]]; then
            known_set "${BASH_REMATCH[1]}" ||
                {
                    echo "error: unknown signal set '${BASH_REMATCH[1]}'" >&2
                    exit "${STUB_SET_RC:-2}"
                }
        fi
        if [[ "$rest" =~ --only[[:space:]]+([^[:space:]]+) ]]; then
            s="${BASH_REMATCH[1]}"
            grep -qE "^name = \"$s\"" "$cfg" ||
                {
                    echo "error: unknown sensor(s): $s" >&2
                    exit "${STUB_ONLY_RC:-2}"
                }
        fi
        case "$rest" in
            *--only\ green*)
                write_evidence_if_asked
                json_sensor green true "" 0
                echo
                exit "${STUB_GREEN_RC:-0}"
                ;;
            *--only\ red*)
                json_sensor red false red 3
                echo
                exit "${STUB_RED_RC:-1}"
                ;;
            *--only\ ghost*)
                json_sensor ghost false ghost null
                echo
                if [[ "$rest" == *--strict* ]]; then
                    exit "${STUB_GHOST_STRICT_RC:-2}"
                fi
                exit "${STUB_GHOST_RC:-2}"
                ;;
            *--set\ verification*)
                printf '{"ok":false,"failed":["red","ghost"],"unrunnable":["ghost"],"sensors":[]}\n'
                exit "${STUB_MIXED_RC:-1}"
                ;;
            *--only\ fmt*)
                code="${STUB_FMT_CODE:-0}"
                ok=true
                [[ "$code" == 0 ]] || ok=false
                printf '{"ok":%s,"failed":[],"sensors":[{"name":"fmt","ok":%s,"exit_code":%s,"duration_ms":700,"allow_failure":false,"warned":false}]}\n' \
                    "$ok" "$ok" "$code"
                if [[ -n "${STUB_FMT_RC:-}" ]]; then
                    exit "$STUB_FMT_RC"
                fi
                [[ "$code" == 0 ]] && exit 0
                exit 1
                ;;
            *--set\ feedback\ --strict\ --record*)
                json_sensor green true "" 0
                echo
                exit "${STUB_RECORD_RC:-0}"
                ;;
            *)
                echo "error: unsupported invocation: $rest" >&2
                exit 2
                ;;
        esac
        ;;
    status)
        if [[ "$rest" == *"--help"* ]]; then
            echo "Options:"
            echo "      --set <V>"
            echo "      --format <V>"
            exit 0
        fi
        if [[ "$rest" =~ --set[[:space:]]+([^[:space:]]+) ]]; then
            known_set "${BASH_REMATCH[1]}" ||
                {
                    echo "error: unknown signal set '${BASH_REMATCH[1]}'" >&2
                    exit "${STUB_STATUS_SET_RC:-2}"
                }
        fi
        echo '{"state":"green","set":"feedback","reason":"current"}'
        exit 0
        ;;
    explain)
        if [[ "$rest" == *"--help"* ]]; then
            echo "Options:"
            echo "      --set <V>"
            echo "      --format <V>"
            echo "      --changed"
            exit 0
        fi
        [[ "$rest" =~ --set[[:space:]]+([^[:space:]]+) ]] || exit 2
        s="${BASH_REMATCH[1]}"
        known_set "$s" ||
            {
                echo "error: unknown signal set '$s'" >&2
                exit 2
            }
        members=$(set_members "$s")
        if [[ -n "${STUB_SETS_MISMATCH:-}" ]]; then
            members=$(grep -v "^${STUB_SETS_MISMATCH}$" <<<"$members" || true)
        fi
        printf '{"set":"%s","changed_files":[],"selected":[%s],"skipped":[]}\n' "$s" \
            "$(printf '%s\n' "$members" | grep . | sed 's/.*/{"name":"&","reason":"stub"}/' | paste -sd, -)"
        exit 0
        ;;
    list)
        [[ -f "$cfg" ]] || {
            echo "error: no do-harness.toml under $root" >&2
            exit 2
        }
        grep -oE '^name = "[a-z0-9_-]+"' "$cfg" | sed 's/.*"\(.*\)"/\1/'
        exit 0
        ;;
    doctor)
        echo "Doctor checks passed."
        exit "${STUB_DOCTOR_RC:-0}"
        ;;
    *)
        echo "error: unknown subcommand $sub" >&2
        exit 2
        ;;
esac
STUB
chmod +x "$PROBE"

# --------------------------------------------------------------- test workspace
build_repo_fixture() {
    local r=$1
    rm -rf "$r"
    mkdir -p "$r/scripts/probe" "$r/.agents/skills/harness"
    cat >"$r/do-harness.toml" <<'TOML'
language = "rust"

[signal-sets]
feedback = ["probe-green"]
verification = ["probe-green", "probe-red"]

[[sensors]]
name = "probe-green"
argv = ["bash", "scripts/probe/green.sh"]

[[sensors]]
name = "probe-red"
argv = ["bash", "scripts/probe/red.sh"]

[[sensors]]
name = "fmt"
argv = ["cargo", "fmt", "--all", "--", "--check"]
TOML
    printf 'exit 0\n' >"$r/scripts/probe/green.sh"
    printf 'exit 1\n' >"$r/scripts/probe/red.sh"
    chmod +x "$r/scripts/probe/"*.sh
    printf 'pin = "0.7.0"\nvalidated_through = "0.7.0"\n' >"$r/scripts/do-harness-version.txt"
    printf 'Pinned harness version: v0.7.0.\n' >"$r/AGENTS.md"
    printf 'Signal sets (pinned harness version v0.7.0):\n' >"$r/HARNESS.md"
    printf 'Pinned harness version: v0.7.0.\n' >"$r/.agents/skills/harness/SKILL.md"
}
build_repo_fixture "$ROOT_OK"

clear_env() {
    PATH_EXTRA=""
    unset STUB_VERSION STUB_DIRTY STUB_SUBS STUB_VERIFY_FLAGS STUB_SET_RC STUB_ONLY_RC \
        STUB_GREEN_RC STUB_RED_RC STUB_GHOST_RC STUB_GHOST_STRICT_RC STUB_MIXED_RC STUB_RECORD_RC \
        STUB_STATUS_SET_RC STUB_DOCTOR_RC STUB_SETS_MISMATCH STUB_FMT_RC STUB_FMT_CODE \
        STUB_BADROOT_RC 2>/dev/null || true
}

run_compat() {
    local r="$1"
    shift
    RUN_RC=0
    # env, never an assignment prefix or a subshell export: a newline ends a prefix list,
    # so a prefix spread across lines silently stops reaching the child and the probe
    # measures nothing, and `export` inside `$( )` only scopes to a subshell the parent
    # cannot read back.
    RUN_OUT=$(
        env PATH="$PATH_EXTRA$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
            bash "$COMPAT" --root "$r" "$@" 2>&1
    ) || RUN_RC=$?
}
run_doctrine() {
    RUN_RC=0
    RUN_OUT=$(
        env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
            bash "$DOCTRINE" 2>&1
    ) || RUN_RC=$?
}

pass() {
    PASS=$((PASS + 1))
    echo "ok   - $1"
}
fail() {
    printf 'FAIL - %s\n' "$1" >&2
    if [[ -n "$RUN_OUT" ]]; then
        printf '%s\n' "$RUN_OUT" | sed 's/^/       /' >&2
    fi
    FAILURES=$((FAILURES + 1))
}
expect_red() { # label expected-substring
    if [[ "$RUN_RC" -eq 1 ]] && grep -qF -- "$2" <<<"$RUN_OUT"; then
        pass "$1"
    else
        fail "$1 (rc=$RUN_RC, wanted '$2')"
    fi
}
expect_compat_green() {
    if [[ "$RUN_RC" -eq 0 ]] && grep -q 'Compatibility Passed' <<<"$RUN_OUT"; then
        pass "$1"
    else
        fail "$1 (rc=$RUN_RC, expected green)"
    fi
}
expect_doctrine_green() {
    if [[ "$RUN_RC" -eq 0 ]] && grep -q 'Status Contract Passed' <<<"$RUN_OUT"; then
        pass "$1"
    else
        fail "$1 (rc=$RUN_RC, expected green)"
    fi
}

expect_blocked() { # label expected-substring
    if [[ "$RUN_RC" -eq 2 ]] && grep -qF -- "$2" <<<"$RUN_OUT"; then
        pass "$1"
    else
        fail "$1 (rc=$RUN_RC, expected 2 = nothing verified)"
    fi
}

echo "=== do-harness Compatibility Contract Cases ==="

# 1. The control. A faithful stub must go green, or every case below proves nothing.
clear_env
run_compat "$ROOT_OK" --expect-version 0.7.0
expect_compat_green "faithful stub: compat passes"
run_doctrine
expect_doctrine_green "faithful stub: doctrine passes"

# 2. Binary older than the tracked pin.
clear_env
export STUB_VERSION=0.0.9
run_compat "$ROOT_OK"
expect_red "older-than-pin binary is refused" "older than the tracked pin 0.7.0"

# 3. A routing doc naming a version the pin file does not.
clear_env
printf 'Pinned compatible harness version: v9.9.9.\n' >"$ROOT_OK/AGENTS.md"
run_compat "$ROOT_OK"
expect_red "prose pin drift is caught" "claims a pinned harness version 9.9.9"
printf 'Pinned harness version: v0.7.0.\n' >"$ROOT_OK/AGENTS.md"

# 4. A documented subcommand disappears.
clear_env
export STUB_SUBS="verify status list doctor version"
run_compat "$ROOT_OK"
expect_red "dropped 'explain' subcommand is caught" "not offered by '--help'"

# 5. verify stops documenting --strict.
clear_env
export STUB_VERIFY_FLAGS="--set --only --record --format --exclude --config --root"
run_compat "$ROOT_OK"
expect_red "dropped '--strict' is caught" "verify no longer documents: --strict"

# 6. The CLI and do-harness.toml disagree about set membership.
clear_env
export STUB_SETS_MISMATCH="probe-red"
run_compat "$ROOT_OK"
expect_red "set-membership drift is caught" "differs from do-harness.toml"

# 7. A sensor's argv script has been renamed away.
clear_env
rm -f "$ROOT_OK/scripts/probe/red.sh"
run_compat "$ROOT_OK"
expect_red "missing sensor argv path is caught" "missing script(s)"
printf 'exit 1\n' >"$ROOT_OK/scripts/probe/red.sh"
chmod +x "$ROOT_OK/scripts/probe/red.sh"

# 8. fmt is red but the CLI reports the run as green.
clear_env
export STUB_FMT_CODE=1 STUB_FMT_RC=0
run_compat "$ROOT_OK"
expect_red "a red sensor reported as green is caught" "reported as green"

# 9. PATH shadowing: two distinct binaries, so ordering decides which one answers.
clear_env
cp "$PROBE" "$SHADOW/do-harness"
chmod +x "$SHADOW/do-harness"
PATH_EXTRA="$SHADOW:" run_compat "$ROOT_OK"
expect_red "two do-harness binaries on PATH is caught" "several do-harness binaries on PATH"
rm -f "$SHADOW/do-harness"

# 10. The binary is not the artifact CI checksum-verified.
clear_env
run_compat "$ROOT_OK" --expect-version 0.7.0 --expect-sha256 deadbeef
expect_red "checksum mismatch is caught" "not the checksum this run was told to expect"

# 11. A dirty build cannot back published compat evidence.
clear_env
export STUB_DIRTY=true
run_compat "$ROOT_OK" --expect-version 0.7.0
expect_red "a dirty build is refused in a pinned run" "dirty build"

# 12. Nothing to verify must never read as a pass: missing version file, no binary.
clear_env
rm -f "$ROOT_OK/scripts/do-harness-version.txt"
run_compat "$ROOT_OK"
expect_blocked "a missing version file blocks the probe" "no tracked version reference"
build_repo_fixture "$ROOT_OK"
RUN_RC=0
RUN_OUT=$(
    env PATH="$FLOOR_PATH" DO_HARNESS_BIN="$WORK/no-such-binary" \
        bash "$COMPAT" --root "$ROOT_OK" 2>&1
) || RUN_RC=$?
expect_blocked "an unusable binary blocks rather than passes" "HARNESS BLOCKED"

# 13. Doctrine mutations: the three exit tiers and the --strict evidence gate.
clear_env
export STUB_RED_RC=0
run_doctrine
expect_red "a failing sensor that exits 0 is caught" "contract says 1"

clear_env
export STUB_GHOST_STRICT_RC=0
run_doctrine
expect_red "--strict accepting weak evidence is caught" "expected 2 (unrunnable), never a pass"

clear_env
export STUB_MIXED_RC=2
run_doctrine
expect_red "a mixed run that exits 2 is caught" "contract says 1"
clear_env
export STUB_SET_RC=1
run_doctrine
expect_red "an unknown set that does not exit 2 is caught" "'verify --set nosuchset' exited 1"

clear_env
export STUB_GREEN_RC=1
run_doctrine
expect_red "a passing sensor that exits 1 is caught" "contract says 0"

# 14. Pack input contract. A sensor that declares no `inputs` gets the
# `input:git-index-and-nonignored-untracked` fallback recorded as a null digest,
# which makes `do-harness status --set <set>` report
# `stale (inputs_changed_or_unknown)` for every change and breaks the documented
# "confirm green local evidence boundary" line. The probe asserts the pack of the
# repository it lives in, so these cases run a copy of it inside a fixture whose
# pack is the mutation.
build_pack_fixture() {
    local r=$1
    rm -rf "$r"
    mkdir -p "$r/scripts"
    cp "$DOCTRINE" "$r/scripts/check-do-harness-doctrine.sh"
}

build_pack_fixture "$WORK/pack-no-inputs"
cat >"$WORK/pack-no-inputs/do-harness.toml" <<'TOML'
[[sensors]]
name = "probe-green"
argv = ["bash", "scripts/probe/green.sh"]
TOML
clear_env
RUN_RC=0
RUN_OUT=$(
    env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
        bash "$WORK/pack-no-inputs/scripts/check-do-harness-doctrine.sh" 2>&1
) || RUN_RC=$?
expect_red "a sensor that declares no 'inputs' is caught" \
    "sensors declare no inputs (status can never report green): probe-green"

build_pack_fixture "$WORK/pack-empty-inputs"
cat >"$WORK/pack-empty-inputs/do-harness.toml" <<'TOML'
[[sensors]]
name = "probe-green"
argv = ["bash", "scripts/probe/green.sh"]
inputs = []
TOML
clear_env
RUN_RC=0
RUN_OUT=$(
    env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
        bash "$WORK/pack-empty-inputs/scripts/check-do-harness-doctrine.sh" 2>&1
) || RUN_RC=$?
expect_red "an empty 'inputs' list is caught" \
    "sensors declare an empty inputs list, which upstream treats as the omitted case"

build_pack_fixture "$WORK/pack-empty-glob"
cat >"$WORK/pack-empty-glob/do-harness.toml" <<'TOML'
[[sensors]]
name = "probe-green"
argv = ["bash", "scripts/probe/green.sh"]
inputs = ["no/such/glob/**/*.rs"]
TOML
clear_env
RUN_RC=0
RUN_OUT=$(
    env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
        bash "$WORK/pack-empty-glob/scripts/check-do-harness-doctrine.sh" 2>&1
) || RUN_RC=$?
expect_red "an input glob matching no file is caught" \
    "input patterns match no file (record a null digest): probe-green:no/such/glob/**/*.rs"

# 15. The pack section's interpreter must fail closed. The probe runs under
# `set -uo pipefail` with no `-e`, so an absent, failing or silent python3 would
# otherwise leave the read loop with nothing to consume and let the probe print
# "Passed" without asserting the pack at all - the vacuous-green class this file
# exists to prevent.
mkdir -p "$WORK/py-fail" "$WORK/py-silent"
printf '#!/usr/bin/env bash\necho "no tomllib" >&2\nexit 3\n' >"$WORK/py-fail/python3"
printf '#!/usr/bin/env bash\nexit 0\n' >"$WORK/py-silent/python3"
chmod +x "$WORK/py-fail/python3" "$WORK/py-silent/python3"

clear_env
RUN_RC=0
RUN_OUT=$(
    env PATH="$WORK/py-fail:$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" bash "$DOCTRINE" 2>&1
) || RUN_RC=$?
expect_red "a failing python3 blocks the pack contract" "could not be evaluated (python3 exited 3)"

clear_env
RUN_RC=0
RUN_OUT=$(
    env PATH="$WORK/py-silent:$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" bash "$DOCTRINE" 2>&1
) || RUN_RC=$?
expect_red "a silent python3 blocks the pack contract" "could not be evaluated (it produced no output)"

# 16. A file compiled in by include_str!/include_bytes! is a build input that no
# `*.rs` glob covers, and `verify --unchanged=skip` reuses a recorded pass on the
# declared digests alone. The probe must catch a sensor that claims the Rust
# sources but not the file they embed.
build_pack_fixture "$WORK/pack-embedded"
mkdir -p "$WORK/pack-embedded/src"
printf 'const O: &str = include_str!("ontology.json");\n' >"$WORK/pack-embedded/src/a.rs"
printf '{}\n' >"$WORK/pack-embedded/src/ontology.json"
cat >"$WORK/pack-embedded/do-harness.toml" <<'TOML'
[[sensors]]
name = "probe-green"
argv = ["bash", "scripts/probe/green.sh"]
inputs = ["**/*.rs"]
TOML
git -C "$WORK/pack-embedded" init -q
git -C "$WORK/pack-embedded" add -A
git -C "$WORK/pack-embedded" -c user.email=t@t -c user.name=t -c commit.gpgsign=false \
    commit -qm init
clear_env
RUN_RC=0
RUN_OUT=$(
    env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
        bash "$WORK/pack-embedded/scripts/check-do-harness-doctrine.sh" 2>&1
) || RUN_RC=$?
expect_red "a sensor that claims Rust sources but not their embedded file is caught" \
    "src/ontology.json (embedded by src/a.rs): probe-green"

# 17. The contract reads every Rust source, so a pack whose contract sensor declares
# none of them cannot invalidate the contract's own recorded pass: a source that adds
# an undeclared include_str! would be reused, even though that is what the contract
# detects. The probe must reject the pack that runs it.
build_pack_fixture "$WORK/pack-selfdecl"
cat >"$WORK/pack-selfdecl/do-harness.toml" <<'TOML'
[[sensors]]
name = "harness-doctrine"
argv = ["bash", "scripts/check-do-harness-doctrine.sh"]
inputs = ["scripts/check-do-harness-doctrine.sh"]
TOML
git -C "$WORK/pack-selfdecl" init -q
git -C "$WORK/pack-selfdecl" add -A
git -C "$WORK/pack-selfdecl" -c user.email=t@t -c user.name=t -c commit.gpgsign=false \
    commit -qm init
clear_env
RUN_RC=0
RUN_OUT=$(
    env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
        bash "$WORK/pack-selfdecl/scripts/check-do-harness-doctrine.sh" 2>&1
) || RUN_RC=$?
expect_red "a pack whose contract sensor declares none of the sources it reads is caught" \
    "the sensor that runs this probe declares no Rust source pattern"

# 18. `scripts/check-dependency-audit.sh` hands cargo-audit a lockfile and nothing
# else, so cargo-audit reads its waiver list from `.cargo/audit.toml`. That file is
# not a harness policy input (a probe edit to it left `policy_fingerprint` unchanged)
# and it decides the script's verdict (deleting the RUSTSEC-2023-0071 entry took the
# counted vulnerabilities from 3 to 4), so an entry that runs the script without
# declaring it can reuse a recorded pass over a removed waiver. The second fixture is
# the same pack *with* the declaration and must go green, so the rule cannot be
# satisfied by refusing every pack.
for waiver_case in undeclared declared; do
    r="$WORK/pack-audit-$waiver_case"
    build_pack_fixture "$r"
    mkdir -p "$r/.cargo"
    printf '# waiver list\n' >"$r/.cargo/audit.toml"
    printf '#!/usr/bin/env bash\nexit 0\n' >"$r/scripts/check-dependency-audit.sh"
    if [[ "$waiver_case" == declared ]]; then
        inputs='["scripts/check-dependency-audit.sh", ".cargo/audit.toml"]'
    else
        inputs='["scripts/check-dependency-audit.sh"]'
    fi
    cat >"$r/do-harness.toml" <<TOML
[[sensors]]
name = "probe-green"
argv = ["bash", "scripts/check-dependency-audit.sh"]
inputs = $inputs
TOML
    git -C "$r" init -q
    git -C "$r" add -A
    git -C "$r" -c user.email=t@t -c user.name=t -c commit.gpgsign=false \
        commit -qm init
    clear_env
    RUN_RC=0
    RUN_OUT=$(
        env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
            bash "$r/scripts/check-do-harness-doctrine.sh" 2>&1
    ) || RUN_RC=$?
    if [[ "$waiver_case" == undeclared ]]; then
        expect_red "an entry running the audit script without its waiver list is caught" \
            "declare no .cargo/audit.toml (cargo-audit's waiver list; a waiver edit would be reused): probe-green"
    else
        expect_doctrine_green "the same entry declaring cargo-audit's waiver list passes"
    fi
done

# 19. `.cargo/config.toml` sets the build knobs the harness records as policy inputs
# (`RUSTFLAGS`, `RUSTC`, `CARGO_BUILD_TARGET`) - this workspace's rustflags and
# profiles live there - but the file is not a policy input itself (a probe edit left
# `policy_fingerprint` unchanged), so a sensor that omits it reuses a recorded pass
# over a changed build configuration. The rule is uniform on purpose: deriving
# "this argv reaches cargo" missed `quality-gates`, whose argv is a `bash -c` string
# naming its script, so the fixture below uses a plain non-cargo argv and still has
# to be caught. Both directions, so the rule cannot pass by rejecting every pack.
for config_case in undeclared declared; do
    r="$WORK/pack-build-config-$config_case"
    build_pack_fixture "$r"
    mkdir -p "$r/.cargo" "$r/scripts/probe"
    printf '[build]\njobs = -1\n' >"$r/.cargo/config.toml"
    printf '#!/usr/bin/env bash\nexit 0\n' >"$r/scripts/probe/green.sh"
    if [[ "$config_case" == declared ]]; then
        inputs='["scripts/probe/green.sh", ".cargo/config.toml"]'
    else
        inputs='["scripts/probe/green.sh"]'
    fi
    cat >"$r/do-harness.toml" <<TOML
[[sensors]]
name = "probe-green"
argv = ["bash", "scripts/probe/green.sh"]
inputs = $inputs
TOML
    git -C "$r" init -q
    git -C "$r" add -A
    git -C "$r" -c user.email=t@t -c user.name=t -c commit.gpgsign=false \
        commit -qm init
    clear_env
    RUN_RC=0
    RUN_OUT=$(
        env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
            bash "$r/scripts/check-do-harness-doctrine.sh" 2>&1
    ) || RUN_RC=$?
    if [[ "$config_case" == undeclared ]]; then
        expect_red "a sensor without .cargo/config.toml is caught" \
            "declare no .cargo/config.toml (the harness tracks build flags as policy inputs, not this file): probe-green"
    else
        expect_doctrine_green "the same sensor declaring .cargo/config.toml passes"
    fi
done

# 20. The pack's other rules resolve every declared pattern (the match-a-file rule)
# and the probe reads those sources, so a change to any pattern's match set can flip
# this contract's verdict. The sensor running the probe must therefore declare every
# pattern the pack declares, or such a change reuses its recorded pass - and the
# checked list is the pack's own, so a new pattern cannot escape it.
for union_case in thin complete; do
    r="$WORK/pack-probe-union-$union_case"
    build_pack_fixture "$r"
    mkdir -p "$r/.cargo" "$r/scripts/probe" "$r/src"
    printf '[build]\njobs = -1\n' >"$r/.cargo/config.toml"
    printf '#!/usr/bin/env bash\nexit 0\n' >"$r/scripts/probe/green.sh"
    printf '// fixture crate\n' >"$r/src/lib.rs"
    if [[ "$union_case" == complete ]]; then
        probe_inputs='["scripts/check-do-harness-doctrine.sh", "scripts/probe/green.sh", "**/*.rs", ".cargo/config.toml"]'
    else
        probe_inputs='["scripts/check-do-harness-doctrine.sh", "**/*.rs", ".cargo/config.toml"]'
    fi
    cat >"$r/do-harness.toml" <<TOML
[[sensors]]
name = "probe-green"
argv = ["bash", "scripts/probe/green.sh"]
inputs = ["scripts/probe/green.sh", ".cargo/config.toml"]

[[sensors]]
name = "probe-doctrine"
argv = ["bash", "scripts/check-do-harness-doctrine.sh"]
inputs = $probe_inputs
TOML
    git -C "$r" init -q
    git -C "$r" add -A
    git -C "$r" -c user.email=t@t -c user.name=t -c commit.gpgsign=false \
        commit -qm init
    clear_env
    RUN_RC=0
    RUN_OUT=$(
        env PATH="$BIN:$FLOOR_PATH" DO_HARNESS_BIN="$PROBE" \
            bash "$r/scripts/check-do-harness-doctrine.sh" 2>&1
    ) || RUN_RC=$?
    if [[ "$union_case" == thin ]]; then
        expect_red "the sensor running the probe must declare the pack's own patterns" \
            "probe-doctrine runs this probe and declares only 3 of the 4 patterns the pack declares, so a change to the others reuses its recorded pass: scripts/probe/green.sh"
    else
        expect_doctrine_green "the same sensor declaring the pack's patterns passes"
    fi
done

# 21. The tracked version contract has one reader (issue #1387). The parser must refuse
# every shape of a partial or malformed edit, on local bytes only, and the `harness-compat`
# job must take its version from that parser instead of a static matrix entry - otherwise
# an edit that raises one field and forgets the other stays green at the old pin without
# ever exercising the release it now claims to have validated. Each invalid fixture runs
# with every downloader stubbed on PATH, so "refused before any download" is asserted, not
# assumed from the step order in the workflow.
PINLIB="$ROOT/scripts/lib/do-harness-pin.sh"
PIN_DIR=$WORK/pin
NETLOG=$WORK/net-calls.log
mkdir -p "$PIN_DIR" "$WORK/net"
: >"$NETLOG"
for downloader in gh curl wget; do
    cat >"$WORK/net/$downloader" <<STUB
#!/usr/bin/env bash
printf '%s %s\n' "\$0" "\$*" >>"$NETLOG"
exit 99
STUB
    chmod +x "$WORK/net/$downloader"
done

run_pin() { # $1 = fixture file name under $PIN_DIR
    RUN_RC=0
    RUN_OUT=$(
        env PATH="$WORK/net:$FLOOR_PATH" bash "$PINLIB" "$PIN_DIR/$1" 2>&1
    ) || RUN_RC=$?
}

pin_case() { # label, fixture file name, content (printf escapes), expected diagnostic
    local label="$1" name="$2" content="$3" want="$4"
    printf '%b' "$content" >"$PIN_DIR/$name"
    run_pin "$name"
    if [[ "$RUN_RC" -eq 0 ]]; then
        fail "$label (the parser accepted an invalid file)"
        return
    fi
    if ! grep -qF -- "$want" <<<"$RUN_OUT"; then
        fail "$label (rc=$RUN_RC, wanted '$want')"
        return
    fi
    if [[ -s "$NETLOG" ]]; then
        fail "$label (the refusal reached the network: $(tr '\n' ' ' <"$NETLOG"))"
        return
    fi
    pass "$label"
}

pin_case "the issue's reproduction (validated_through newer) is refused" \
    "ceiling-ahead.txt" 'pin = "0.11.0"\nvalidated_through = "0.11.1"\n' \
    'pin = "0.11.0" but validated_through = "0.11.1" (line 2)'
pin_case "the other direction (pin newer) is refused" \
    "pin-ahead.txt" 'pin = "0.11.1"\nvalidated_through = "0.11.0"\n' \
    'pin = "0.11.1" but validated_through = "0.11.0"'
pin_case "a duplicate pin key is refused even with the same value" \
    "dup-pin.txt" 'pin = "0.11.0"\npin = "0.11.0"\nvalidated_through = "0.11.0"\n' \
    "dup-pin.txt:2: duplicate 'pin' key (already defined on line 1)"
pin_case "a duplicate validated_through key is refused" \
    "dup-ceiling.txt" 'pin = "0.11.0"\nvalidated_through = "0.11.0"\nvalidated_through = "0.11.0"\n' \
    "dup-ceiling.txt:3: duplicate 'validated_through' key"
pin_case "an empty value is refused" \
    "empty.txt" 'pin = ""\nvalidated_through = ""\n' "'pin' is empty"
pin_case "a leading 'v' is refused" \
    "leading-v.txt" 'pin = "v0.11.0"\nvalidated_through = "v0.11.0"\n' \
    "'pin = \"v0.11.0\"' is not a bare MAJOR.MINOR.PATCH version"
pin_case "a two-component version is refused" \
    "two-part.txt" 'pin = "0.11"\nvalidated_through = "0.11"\n' \
    "'pin = \"0.11\"' is not a bare MAJOR.MINOR.PATCH version"
pin_case "a prerelease suffix is refused" \
    "prerelease.txt" 'pin = "0.11.0-rc.1"\nvalidated_through = "0.11.0-rc.1"\n' \
    "'pin = \"0.11.0-rc.1\"' is not a bare MAJOR.MINOR.PATCH version"
pin_case "an unquoted value is refused" \
    "unquoted.txt" 'pin = 0.11.0\nvalidated_through = "0.11.0"\n' \
    "must be a double-quoted string"
pin_case "a missing validated_through key is refused" \
    "no-ceiling.txt" 'pin = "0.11.0"\n' \
    "no 'validated_through = \"MAJOR.MINOR.PATCH\"' line"
pin_case "a missing pin key is refused" \
    "no-pin.txt" 'validated_through = "0.11.0"\n' \
    "no 'pin = \"MAJOR.MINOR.PATCH\"' line"

run_pin "not-there.txt"
if [[ "$RUN_RC" -ne 0 ]] && grep -qF 'no such file' <<<"$RUN_OUT" && [[ ! -s "$NETLOG" ]]; then
    pass "a missing version file is refused"
else
    fail "a missing version file is refused (rc=$RUN_RC)"
fi

# The positive control: a synchronized bump resolves to exactly the bumped release, so no
# workflow edit is part of a bump (the job-wiring checks below prove the job has no copy).
printf '%b' 'pin = "0.12.0"\nvalidated_through = "0.12.0"\n' >"$PIN_DIR/bump.txt"
run_pin "bump.txt"
if [[ "$RUN_RC" -eq 0 && "$RUN_OUT" == "0.12.0" ]]; then
    pass "a synchronized bump selects exactly the tracked release (0.12.0)"
else
    fail "a synchronized bump selects exactly the tracked release (rc=$RUN_RC, got '$RUN_OUT')"
fi

# The probe must refuse the same file before it resolves - let alone runs - a binary.
build_repo_fixture "$ROOT_OK"
printf 'pin = "0.7.0"\nvalidated_through = "0.7.1"\n' >"$ROOT_OK/scripts/do-harness-version.txt"
RECORDER=$WORK/recording-do-harness
cat >"$RECORDER" <<'REC'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$RECORD_LOG"
exit 0
REC
chmod +x "$RECORDER"
RECORD_LOG=$WORK/binary-calls.log
: >"$RECORD_LOG"
clear_env
RUN_RC=0
RUN_OUT=$(
    env PATH="$WORK/net:$FLOOR_PATH" DO_HARNESS_BIN="$RECORDER" RECORD_LOG="$RECORD_LOG" \
        bash "$COMPAT" --root "$ROOT_OK" 2>&1
) || RUN_RC=$?
if [[ "$RUN_RC" -eq 1 ]] &&
    grep -qF 'is not a usable version contract' <<<"$RUN_OUT" &&
    [[ ! -s "$RECORD_LOG" ]] && [[ ! -s "$NETLOG" ]]; then
    pass "the probe refuses a divergent pin file before resolving a binary"
else
    fail "the probe refuses a divergent pin file before resolving a binary (rc=$RUN_RC)"
fi
build_repo_fixture "$ROOT_OK"

# The job's own wiring: one parser, invoked before any download, and no version literal to
# keep in step with the tracked file. A static value here is exactly the partial-edit hole
# the issue describes, so the absence of one is part of the contract. Comments are stripped
# first: this section's own prose names the matrix it replaced, and that is not a value.
RUN_OUT=""
WORKFLOW="$ROOT/.github/workflows/skill-evals.yml"
JOB_BLOCK=$(awk '/^  harness-compat:/ { inside = 1 } inside && /^  [a-z][a-zA-Z0-9_-]*:/ && !/^  harness-compat:/ { exit } inside { print }' "$WORKFLOW")
JOB_CODE=$(awk '{ sub(/[[:space:]]#.*$/, "") } NF { print }' <<<"$JOB_BLOCK")
if [[ -n "$JOB_BLOCK" ]] && grep -qF 'bash scripts/lib/do-harness-pin.sh' <<<"$JOB_BLOCK"; then
    pass "the harness-compat job resolves the version through the shared parser"
else
    fail "the harness-compat job does not resolve the version through the shared parser"
fi
PIN_AT=$(grep -nF 'bash scripts/lib/do-harness-pin.sh' <<<"$JOB_BLOCK" | head -1 | cut -d: -f1)
DOWNLOAD_AT=$(grep -nF 'gh release download' <<<"$JOB_BLOCK" | head -1 | cut -d: -f1)
if [[ -n "$PIN_AT" && -n "$DOWNLOAD_AT" && "$PIN_AT" -lt "$DOWNLOAD_AT" ]]; then
    pass "the version is resolved before anything is downloaded"
else
    fail "the version is not resolved before anything is downloaded (resolve=$PIN_AT download=$DOWNLOAD_AT)"
fi
LITERALS=$(grep -nE '[0-9]+\.[0-9]+\.[0-9]+' <<<"$JOB_CODE" || true)
if [[ -z "$LITERALS" && "$JOB_CODE" != *matrix* ]]; then
    pass "the job carries no version literal and no matrix entry"
else
    printf '%s\n' "$LITERALS" >&2
    fail "the job still carries a version literal or a matrix entry"
fi
if grep -qF -- "--expect-version \"\$DH_VERSION\"" <<<"$JOB_BLOCK" &&
    grep -qF -- "--expect-sha256 \"\$DH_BINARY_SHA256\"" <<<"$JOB_BLOCK"; then
    pass "the exact-version assertion and the checksum use the resolved value"
else
    fail "the exact-version assertion or the checksum does not use the resolved value"
fi

echo
if [[ "$FAILURES" -gt 0 ]]; then
    echo "HARNESS VIOLATION: harness-compat-contract - $FAILURES contract case(s) failed" >&2
    exit 1
fi
echo "=== do-harness Compatibility Contract Passed ($PASS cases) ==="
