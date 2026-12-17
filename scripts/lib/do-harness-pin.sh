#!/usr/bin/env bash
# do-harness-pin.sh — the single parser for scripts/do-harness-version.txt.
#
# WHY (issue #1387): the tracked contract requires pin == validated_through, and two
# readers used to disagree about how strictly to enforce it — the compat probe's local
# reader checked only that both keys were *present*, and the CI job accepted a value
# matching *either* field. Raising `validated_through` alone therefore left the previous
# run green at the old pin: the job's gate evaluated
# `want != pin && want != ceiling` to false, so nothing downloaded the version the file
# had just claimed to validate. A guard shaped like a contract that enforces half of one
# is the phantom affordance class LESSON-063 describes.
#
# Both readers now resolve the file through do_harness_pin_resolve — in-process where a
# caller sources this library, as a program (`bash scripts/lib/do-harness-pin.sh`, this
# file's own executable mode) where it does not — which prints the one validated release
# (MAJOR.MINOR.PATCH, no leading `v`) or exits 1 with a message naming the file and the
# offending line. Every rejection is decided on local bytes, so an unusable file fails
# before any network access or binary download — the ordering is structural, not a step
# order someone has to remember to maintain.
#
# Refused: a missing file; a missing `pin` or `validated_through` key; a key defined
# twice, even with the same value (a copy-paste bump adds a line instead of rewriting
# one, and the second assignment is what actually takes effect); an empty value; a value
# that is not a bare MAJOR.MINOR.PATCH (a quoted `v1.2.3`, a prerelease or build suffix,
# a non-numeric component); and pin != validated_through.
#
# Source it — `source scripts/lib/do-harness-pin.sh` — and call
#   do_harness_pin_resolve [<file>]
# or execute it — `bash scripts/lib/do-harness-pin.sh [<file>]`, which is what the
# `harness-compat` job in .github/workflows/skill-evals.yml does. <file> defaults to
# scripts/do-harness-version.txt at this library's repository root, so the default works
# from any working directory.

DO_HARNESS_PIN_RELATIVE='scripts/do-harness-version.txt'
DO_HARNESS_PIN_VERSION_RE='^[0-9]+\.[0-9]+\.[0-9]+$'
DO_HARNESS_PIN_KEY_RE='^[[:space:]]*(pin|validated_through)[[:space:]]*='

# do_harness_pin_die <message> — one diagnostic shape for every rejection, so a reader
# (or a CI annotation) can grep one prefix and get the file and line that caused it.
do_harness_pin_die() {
    printf 'do-harness-pin: %s\n' "$1" >&2
}

# do_harness_pin_file — the tracked file of the repository this library lives in.
do_harness_pin_file() {
    local library_dir root
    library_dir=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
    root=$(cd "$library_dir/../.." && pwd)
    printf '%s/%s\n' "$root" "$DO_HARNESS_PIN_RELATIVE"
}

# do_harness_pin_resolve [<file>] — print the validated release, or return 1.
do_harness_pin_resolve() {
    local file="${1:-}"
    local line line_no=0 key rest value extra
    local pin='' pin_line='' validated='' validated_line=''

    [[ -n "$file" ]] || file=$(do_harness_pin_file)
    if [[ ! -f "$file" ]]; then
        do_harness_pin_die "$file: no such file — it is the single tracked harness version reference (pin and validated_through)"
        return 1
    fi

    while IFS= read -r line || [[ -n "$line" ]]; do
        line_no=$((line_no + 1))
        line="${line%$'\r'}"
        [[ "$line" =~ $DO_HARNESS_PIN_KEY_RE ]] || continue
        key="${BASH_REMATCH[1]}"

        # Duplicates first: the second assignment is the one that would win silently,
        # and a duplicate carrying the same value is still an edit nobody can review.
        if [[ "$key" == pin && -n "$pin_line" ]]; then
            do_harness_pin_die "$file:$line_no: duplicate 'pin' key (already defined on line $pin_line); a bump rewrites that line, it does not add another"
            return 1
        fi
        if [[ "$key" == validated_through && -n "$validated_line" ]]; then
            do_harness_pin_die "$file:$line_no: duplicate 'validated_through' key (already defined on line $validated_line); a bump rewrites that line, it does not add another"
            return 1
        fi

        rest="${line#*=}"
        rest="${rest%%#*}" # a trailing comment is legal in the tracked file
        value=''
        extra=''
        read -r value extra <<<"$rest"

        if [[ -z "$value" ]]; then
            do_harness_pin_die "$file:$line_no: '$key' has no value; write $key = \"MAJOR.MINOR.PATCH\""
            return 1
        fi
        if [[ -n "$extra" ]]; then
            do_harness_pin_die "$file:$line_no: '$key' has trailing text after its value ('$extra'); write exactly $key = \"MAJOR.MINOR.PATCH\""
            return 1
        fi
        if [[ ${#value} -lt 2 || "$value" != \"* || "$value" != *\" ]]; then
            do_harness_pin_die "$file:$line_no: '$key = $value' must be a double-quoted string; write $key = \"MAJOR.MINOR.PATCH\""
            return 1
        fi
        value="${value:1:${#value}-2}"
        if [[ -z "$value" ]]; then
            do_harness_pin_die "$file:$line_no: '$key' is empty; write the tracked release as $key = \"MAJOR.MINOR.PATCH\""
            return 1
        fi
        if [[ ! "$value" =~ $DO_HARNESS_PIN_VERSION_RE ]]; then
            do_harness_pin_die "$file:$line_no: '$key = \"$value\"' is not a bare MAJOR.MINOR.PATCH version (three numbers, no leading 'v', no prerelease or build suffix)"
            return 1
        fi

        if [[ "$key" == pin ]]; then
            pin="$value"
            pin_line="$line_no"
        else
            validated="$value"
            validated_line="$line_no"
        fi
    done <"$file"

    if [[ -z "$pin_line" ]]; then
        do_harness_pin_die "$file: no 'pin = \"MAJOR.MINOR.PATCH\"' line; the tracked contract requires one"
        return 1
    fi
    if [[ -z "$validated_line" ]]; then
        do_harness_pin_die "$file: no 'validated_through = \"MAJOR.MINOR.PATCH\"' line; the tracked contract requires one"
        return 1
    fi
    if [[ "$pin" != "$validated" ]]; then
        do_harness_pin_die "$file:$pin_line: pin = \"$pin\" but validated_through = \"$validated\" (line $validated_line); they must be the same release, because a guard that accepts either one leaves the old pin green while nothing exercises the newly claimed version"
        return 1
    fi

    printf '%s\n' "$pin"
}

# Executed rather than sourced: print the version (or the diagnostic) and exit with it.
if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    case "${1:-}" in
        -h | --help)
            printf 'usage: %s [<pin-file>]\n\nPrint the single validated do-harness release tracked in %s as\nMAJOR.MINOR.PATCH, or exit 1 with a message naming the offending line.\n' \
                "${BASH_SOURCE[0]}" "$DO_HARNESS_PIN_RELATIVE"
            exit 0
            ;;
    esac
    do_harness_pin_resolve "${1:-}"
fi
