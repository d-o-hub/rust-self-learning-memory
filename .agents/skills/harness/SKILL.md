---
name: harness
description: "Map the harness-engineering feedforward guides and feedback sensors, and run the self-correction protocol when a computational sensor fires. Use when a sensor fails (do-harness verify), before making code changes, or when setting up agent context for a new task. Triggers: harness, sensor fire, self-correction, harness doctor."
license: MIT
metadata:
  version: "0.1.0"
  tags: harness sensors verify self-correction
---

# Harness Skill

## What Is the Harness
Agent = Model + Harness. The harness is the system of feedforward guides (what
to do before coding) and feedback sensors (what catches violations after
coding).

- **Feedforward**: `AGENTS.md` and `.agents/skills/` — context, constraints,
  conventions read before coding.
- **Feedback**: `do-harness verify` — automated checks that fire after code
  changes. Computational output strictly supersedes LLM self-assessment.

## Step 0: Refresh `origin/main` Before Any Change

Run this before reading code for a change, before planning, and before creating
a branch or worktree:

```bash
do-harness sync --format json      # fast-forwards a clean, strictly-behind main
git fetch origin                   # fallback when the binary is unavailable
```

- Record the fetched base SHA and put it in the PR body.
- A failed fetch (network, remote, config) blocks the start; it is never a
  licence to reuse a base of unknown age.
- `do-harness sync` never stashes, rebases, or resets: a dirty or diverged
  checkout is refused (exit 1) and the refusal is the finding, not an obstacle
  to work around.
- Working in a worktree does not exempt the check: the shared object database
  and refs are the ones that moved.

Reason: a branch created against a stale base is `MERGEABLE` until the tip moves,
then it needs conflict surgery — and a rescued diff stops applying at all
(`git apply --check` and `--reverse --check` both fail). Three branches were
stranded this way in one session (LESSON-093).

## Feedback Sensors
Pinned harness version: `v0.12.0` (the newest upstream release).
The full command surface — every subcommand grouped by workflow phase, with the
generated reference for flags and defaults — lives in [`HARNESS.md`](../../../HARNESS.md)
§ CLI Map and [`docs/cli.md`](../../../docs/cli.md). Reach for it before inventing a
script: `sync`/`status` for priming, `explain`/`revalidate` for selection,
`loc`/`split`/`sensor` while implementing, `verify`/`report`/`metrics`
for evidence, `pr`/`ci-explain`/`helpers` for the PR, `release`/`audit-chain`/`dora`
for shipping, `cleanup`/`maintenance`/`doctor` for upkeep, and
`trace`/`distill`/`learn`/`overlap`/`eval` for steering. `docs sync` gates the
generated reference; `hook install` stays forbidden here. Signal sets defined in `do-harness.toml`:

| Signal Set / Mode | Command | Stage |
|-------------------|---------|-------|
| feedback | `do-harness verify --set feedback` | cheap edit loop (`fmt`, `loc`, `check`, `commit-ci-tokens`, `agents-md-ids`) |
| verification boundary | `do-harness verify --set verification --strict --record` | pre-completion contract (all quality gates) |
| verification status | `do-harness status --set verification` | confirm green evidence boundary |
| individual | `do-harness verify --only <name>` | targeted re-runs |
| diagnostics | `bash scripts/harness-check.sh arch` / `… security` | focused look at one property; never completion evidence |
| harness binary | `./scripts/check-do-harness-compat.sh --offline` | which binary resolves, prose pin vs `scripts/do-harness-version.txt`, documented flags, sensor/set parity |
| harness status contract | `./scripts/check-do-harness-doctrine.sh` | exit-code doctrine and JSON fields, exercised on fixture sensors in a temp root; then this workspace's own pack: every sensor declares a non-empty `inputs` list (`inputs = []` records a null digest like omitting it), every declared glob matches a file, a sensor claiming `*.rs` also claims every file those sources embed with `include_str!`/`include_bytes!` — including the `harness-doctrine` sensor itself, whose rule reads those sources — every entry running `scripts/check-dependency-audit.sh` claims `.cargo/audit.toml` (cargo-audit's waiver list, which the script never passes on the command line), every sensor claims `.cargo/config.toml` (the file form of the `RUSTFLAGS`/`RUSTC`/`CARGO_BUILD_TARGET` policy inputs — uniform, so no shell parsing and no new reads), and the sensor running the probe claims every pattern the pack declares (its match-a-file rule resolves them all) |

`do-harness verify` status contract in the newest release: `0` means all selected sensors
passed; `1` means a sensor failed (mixed runs stay `1`); `2` means a usage/config/discovery
error or every selected sensor was unrunnable. Unrunnable sensors appear in JSON
`.unrunnable` with `exit_code: null`; `--strict` refuses incomplete evidence. The doctrine
probe exercises these cases.

`scripts/harness-check.sh` is a shim, not a second harness: `fmt|clippy|deny|test`
delegate to those sensors with `--strict`, `all` runs the canonical verification set, and
`arch`/`security` are labelled diagnostics. Exit `2` means nothing was checked (the CLI or
the tool is absent) — never read it as a pass. It used to run its own weaker copies of the
gates (a private `--lib --tests` clippy with 27 suppressions, `PASS` for skipped
`cargo-deny`/`gitleaks`), which is how an agent could report CI readiness against a red
CI; that is issue #1246 and `scripts/test-harness-entrypoint.sh` pins the contract now.

Sensors are defined in `do-harness.toml`; run `do-harness list` to see them.

The version above is not a guess: `scripts/do-harness-version.txt` tracks only the newest
upstream release, so `pin` and `validated_through` are the same. The compat sensor goes red
if the installed binary is older than the tracked pin or any routing doc disagrees. CI runs
both probes against only that published version, checksum-verified from the release's
`checksums.txt`; `scripts/test-do-harness-compat.sh` exercises the failure paths so neither
probe can pass vacuously. When upstream publishes a new release, install it, run both
probes against that binary, record the results, and update the pin and version prose
together — both numbers in `scripts/do-harness-version.txt` (`scripts/lib/do-harness-pin.sh`
refuses a file where they disagree), and no workflow edit: CI resolves the version from
that file.

## Self-Correction Protocol
1. Read the full error output — it includes the failing check.
2. Classify the failure: formatting / compile / lint / test / config.
3. Apply the minimal fix — do not refactor unrelated code.
4. Re-run the specific sensor (`do-harness verify --only <name>`).
5. Proceed only when the sensor is green.

## Fail-Fast Policy
If the same subtask fails a sensor 3 consecutive times, halt, record the error
signature in `.do-harness/agent_state.db`, and surface a diagnostic.

## New-Repo Adoption (Dogfood Rule)
- `do-harness init` (rust pack) scaffolds a minimal crate when no
  `Cargo.toml` exists, so `init && verify` exits 0 on an empty tree;
  existing crates are never touched, not even with `--force`.
- The generic pack ships zero sensors: its `verify` pass is vacuous until
  real `[[sensors]]` are configured — not evidence.
- Never assume the harness works in this repo: re-prove with
  `do-harness verify --format json` and read the per-sensor exit codes.

## Gotchas
- Never trust LLM self-assessment over a computational sensor's exit code.
- Fix the sensor that fired; do not refactor unrelated code in the same pass.
- An empty sensor suite passes vacuously; that is not evidence.
- Exit codes for the latest harness: **0 = all selected sensors passed; 1 = a sensor
  failed (mixed runs stay 1); 2 = usage/config/discovery error or every selected sensor
  was unrunnable**. Unrunnable sensors appear in JSON `.unrunnable` with `exit_code: null`;
  `--strict` refuses incomplete evidence. The compatibility probe itself exits 2 when
  nothing was verified (for example, no binary or jq); that is not a pass.

## Steering Loop

The steering loop turns repeated sensor violations into harness improvements
instead of one-off fixes. The protocol:

1. **Trigger** — any computational sensor fires more than **2 times in one
   sprint** (across PRs/commits).
2. **Classify** — maintainability, architecture, behaviour, or security.
3. **Locate or create the guide** — find the feedforward guide in `HARNESS.md`;
   if none covers the pattern, scaffold a skill with
   `.agents/skills/skill-creator/` in `.agents/skills/<category>/`. The skill
   must *prevent* the violation, not just describe it.
4. **Update the sensor table** — point the sensor row in `HARNESS.md` at the
   guide.
5. **Log it** — add the entry to `CHANGELOG.md` under the current sprint.

### Metrics events (audit trail)

Every resolved sensor firing writes a structured event:

Path: `.agents/events/YYYY/MM/DD/<sensor>-<timestamp>.json`

```json
{
  "timestamp": "2026-07-18T12:00:00Z",
  "sensor": "clippy::too_many_arguments",
  "category": "maintainability",
  "violation_count": 3,
  "root_cause": "Function signatures grown beyond manageable parameter count",
  "guide_updated": "HARNESS.md#feedforward-guides",
  "skill_created": false,
  "resolution": "Refactored to use config struct"
}
```

`.agents/events/` is committed on purpose — it is the searchable record future
agents use to avoid repeating known violations.
