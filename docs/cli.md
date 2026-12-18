# do-harness CLI Reference

The coding workflow in this repository runs one pinned `do-harness` binary;
`scripts/do-harness-version.txt` is the single tracked reference and
`./scripts/check-do-harness-compat.sh` proves the installed binary satisfies it.
Every section below is generated from the CLI definitions with
`do-harness docs sync --write`, so it cannot drift from the binary the gate pins.

## Usage

<!-- example: id=harness_cli_usage classification=illustrative reason="CLI global usage syntax" -->
```bash
do-harness [GLOBAL OPTIONS] <SUBCOMMAND>
```

## Global Options
<!-- BEGIN GENERATED: cli-globals -->
`do-harness [OPTIONS] <COMMAND>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--root <DIR>` | no | — | — | Workspace root override (default: walk up from cwd) |
| `--config <FILE>` | no | — | — | Explicit path to do-harness.toml |
| `-q, --quiet` | no | — | — | Suppress PASS/WARN verdict lines and the success footer |
| `--output <FILE>` | no | — | — | Default evidence artifact path for verify (overrides the --set default; an explicit --evidence still wins) |
| `--dry-run` | no | — | — | Dry run without side effects |
<!-- END GENERATED: cli-globals -->

## Subcommands

### `version`
<!-- BEGIN GENERATED: cli-contract version -->
`do-harness version [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract version -->

### `verify`
<!-- BEGIN GENERATED: cli-contract verify -->
`do-harness verify [OPTIONS]`

Aliases: `check`.

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--fail-fast` | no | — | — | Halt at the first failing sensor |
| `--format <FORMAT>` | no | `text` | `text`, `json`, `junit` | Output format |
| `--simulate` | no | — | — | Print the execution plan and exit without spawning a sensor or writing evidence (a pre-flight for agents and CI cost checks) |
| `--set <SET>` | no | — | — | Run only the sensors in this development signal set |
| `--changed` | no | — | — | Run only sensors applicable to the working-tree change |
| `--since <REF>` | no | — | — | Run only sensors applicable to the committed range `merge-base(<REF>, HEAD)..HEAD`; combine with `--changed` to union committed and uncommitted paths |
| `--only <SENSOR>` (repeatable) | no | — | — | Run only the named sensor (repeatable or comma-separated) |
| `--exclude <SENSOR>` (repeatable) | no | — | — | Exclude named sensors from the run |
| `--jobs <N>` | no | — | — | Maximum workspace concurrency with `--workspaces`; otherwise the maximum sensors in flight (overrides `jobs` in do-harness.toml) |
| `--workspaces <GLOB>` | no | — | — | Select workspace directories or configs matching this root-relative glob |
| `--unchanged <MODE>` | no | `warn` | `warn`, `skip`, `run` | Reuse recorded passing beats for sensors whose declared inputs are unchanged: `warn` (default) executes and advises, `skip` reuses without executing (requires --record), `run` always executes |
| `--record` | no | — | — | Persist beats and error signatures into the state database |
| `--task <ID>` | no | — | — | Scope records and fail-fast strikes to this task id (or 'global') |
| `--global` | no | — | — | Record unscoped beats in the global namespace |
| `--evidence <FILE>` | no | — | — | Write a machine-readable evidence artifact to path |
| `--strict` | no | — | — | Enforce strong evidence: exit non-zero on skips or missing timing/exit codes |
| `--bless` | no | — | — | Lower or initialize blessed findings baselines from this run (requires --record; a bless never raises a baseline) |
| `--approver <NAME>` | no | — | — | Approver identity recorded with `--bless` (defaults to `DO_HARNESS_APPROVER` or the git user email) |
<!-- END GENERATED: cli-contract verify -->

### `migrate`
<!-- BEGIN GENERATED: cli-contract migrate -->
`do-harness migrate [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--diff` | no | — | — | Preview the required changes without writing (the default) |
| `--write` | no | — | — | Apply the changes; refuses conflicts it cannot resolve |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract migrate -->

### `list`
<!-- BEGIN GENERATED: cli-contract list -->
`do-harness list [OPTIONS]`

Aliases: `ls`.

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--sets` | no | — | — | List development signal-set names instead of sensors |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract list -->

### `revalidate`
<!-- BEGIN GENERATED: cli-contract revalidate -->
`do-harness revalidate [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--set <SET>` | no | — | — | Report scope for this development signal set (default: all sensors) |
| `--input <FILE>` | no | — | — | Typed revalidation input file (JSON, schema version 1): paths an external trigger observed as changed, and whether that inventory is provably complete |
| `--changed` | no | — | — | Observe working-tree changes |
| `--since <REF>` | no | — | — | Observe the committed range `merge-base(<REF>, HEAD)..HEAD` |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract revalidate -->

### `explain`
<!-- BEGIN GENERATED: cli-contract explain -->
`do-harness explain [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--set <SET>` | no | — | — | Explain this development signal set (default: all sensors) |
| `--changed` | no | — | — | Select by working-tree change instead of listing everything |
| `--since <REF>` | no | — | — | Select by the committed range `merge-base(<REF>, HEAD)..HEAD` |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract explain -->

### `lint`
<!-- BEGIN GENERATED: cli-contract lint -->
`do-harness lint [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--only <CHECK>` (repeatable) | no | — | — | Report only this check; repeatable. An unknown name is a usage error that lists the valid checks, so this help does not repeat them and cannot drift from the linter's own table |
| `--max-warnings <N>` | no | — | — | Fail when the warning count exceeds this budget |
| `--strict` | no | — | — | Fail on any warning (a zero warning budget) |
<!-- END GENERATED: cli-contract lint -->

### `status`
<!-- BEGIN GENERATED: cli-contract status -->
`do-harness status [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--set <SET>` | no | — | — | Check evidence for this development signal set |
| `--evidence <FILE>` | no | — | — | Read evidence from this file instead of the default artifact |
| `--since <REF>` | no | — | — | Require evidence for the committed range `merge-base(<REF>, HEAD)..HEAD` |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract status -->

### `sync`
<!-- BEGIN GENERATED: cli-contract sync -->
`do-harness sync [OPTIONS]`

Aliases: `latest-main`.

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--switch` | no | — | — | Check out `main` first when the current branch is clean |
| `--read-only` | no | — | — | Query the advertised `origin/main` without fetching or switching |
| `--reset-diverged` | no | — | — | Back up and hard-reset a diverged `main` onto `origin/main` (implies switching to `main`; refuses a dirty worktree) |
| `--status` | no | — | — | Include verification evidence freshness (no sensors run) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract sync -->

### `pr`
<!-- BEGIN GENERATED: cli-contract pr -->
`do-harness pr [OPTIONS] <COMMAND>`

Subcommands: `no-effect`, `review`, `ready`, `approve-runs`, `checks`, `waivers`, `disposition`, `findings`, `sweep`, `update-base`.
<!-- END GENERATED: cli-contract pr -->

#### `pr no-effect`
<!-- BEGIN GENERATED: cli-contract pr no-effect -->
`do-harness pr no-effect [OPTIONS] [PR]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `[PR]` | no | — | — | Pull request number; resolves base and head through `gh` |
| `--base <REV>` | no | — | — | Base revision (local mode; requires --head) |
| `--head <REV>` | no | — | — | Head revision (local mode; requires --base) |
| `--no-fetch` | no | — | — | Do not fetch the commits the proof needs |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr no-effect -->

#### `pr review`
<!-- BEGIN GENERATED: cli-contract pr review -->
`do-harness pr review [OPTIONS] [PR]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `[PR]` | no | — | — | Pull request number; resolves base and head through `gh` |
| `--base <REV>` | no | — | — | Base revision (local mode; requires --head) |
| `--head <REV>` | no | — | — | Head revision (local mode; requires --base) |
| `--recompute` | no | — | — | Ignore the cached report and recompute from scratch |
| `--view <VIEW>` | no | `audit` | `audit`, `agent` | Review payload view |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr review -->

#### `pr ready`
<!-- BEGIN GENERATED: cli-contract pr ready -->
`do-harness pr ready [OPTIONS] <PR>`

Aliases: `readiness`, `check`.

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<PR>` | yes | — | — | Pull request number |
| `--expected-receipt <FILE>` | no | — | — | Re-validate a previously issued authorization receipt (the full `pr ready --format json` report file). The snapshot is recomputed |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr ready -->

#### `pr approve-runs`
<!-- BEGIN GENERATED: cli-contract pr approve-runs -->
`do-harness pr approve-runs [OPTIONS] --branch <BRANCH>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--branch <BRANCH>` | yes | — | — | Release branch to approve (must match `release/*`) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr approve-runs -->

#### `pr checks`
<!-- BEGIN GENERATED: cli-contract pr checks -->
`do-harness pr checks [OPTIONS] <PR>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<PR>` | yes | — | — | Pull request number |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr checks -->

#### `pr waivers`
<!-- BEGIN GENERATED: cli-contract pr waivers -->
`do-harness pr waivers [OPTIONS] --lcov <PATH> [PR]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `[PR]` | no | — | — | Pull request number; resolves base and head through `gh` |
| `--base <REV>` | no | — | — | Base revision (local mode; requires --head) |
| `--head <REV>` | no | — | — | Head revision (local mode; requires --base) |
| `--patch <PATH>` | no | — | — | Patch file (unified diff) instead of a revision range |
| `--lcov <PATH>` | yes | — | — | Measured lcov report to classify |
| `--since <PATH>` | no | — | — | Previous lcov report: also report the changed lines covered since |
| `--strip-prefix <PREFIX>` | no | — | — | Prefix stripped from `SF:` paths (a CI checkout path) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format; `text` prints the paste-ready review comment |
<!-- END GENERATED: cli-contract pr waivers -->

#### `pr disposition`
<!-- BEGIN GENERATED: cli-contract pr disposition -->
`do-harness pr disposition [OPTIONS] --decision <DECISION> --head <HEAD> --reason <REASON> <PR> <ITEM_REF>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<PR>` | yes | — | — | Pull request number |
| `<ITEM_REF>` | yes | — | — | Item reference (e.g. `issue-comment:123`, `review-thread:PRRT_...`, `review:PRR_...`, `finding:...`) |
| `--decision <DECISION>` | yes | — | `fixed`, `non-actionable`, `waived` | Decision for the item (fixed, non-actionable, or waived) |
| `--head <HEAD>` | yes | — | — | Full head commit SHA to bind the disposition to |
| `--reason <REASON>` | yes | — | — | Concrete rationale for the decision |
| `--evidence <EVIDENCE>` | no | — | — | Optional evidence SHA (required if decision is fixed) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr disposition -->

#### `pr findings`
<!-- BEGIN GENERATED: cli-contract pr findings -->
`do-harness pr findings [OPTIONS] <PR>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<PR>` | yes | — | — | Pull request number |
| `--issues <ISSUES>` | no | `plan` | `plan`, `create` | Issue creation mode: `plan` (preview only) or `create` |
| `--format <FORMAT>` | no | `json` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr findings -->

#### `pr sweep`
<!-- BEGIN GENERATED: cli-contract pr sweep -->
`do-harness pr sweep [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--all` | no | — | — | Sweep every open pull request |
| `--pr <PR>` | no | — | — | Sweep only this pull request number |
| `--execute` | no | — | — | Authorize owned/bot branch updates and auto-merge disarm |
| `--merge` | no | — | — | Also authorize eligible merges and closures (requires --execute) |
| `--wait <SECONDS>` | no | `1200` | — | Wait bound (seconds) for CI and post-merge verification |
| `--author-policy <POLICY>` | no | — | `owned`, `owned-or-external-green` | Who this sweep may merge: `owned` (default) or `owned-or-external-green`. Overrides `[pr] author_policy` |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr sweep -->

#### `pr update-base`
<!-- BEGIN GENERATED: cli-contract pr update-base -->
`do-harness pr update-base [OPTIONS] <PR>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<PR>` | yes | — | — | Pull request number |
| `--execute` | no | — | — | Execute the update (default is a read-only report) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract pr update-base -->

### `skills`
<!-- BEGIN GENERATED: cli-contract skills -->
`do-harness skills [OPTIONS] <COMMAND>`

Subcommands: `suggest`, `drift`, `docs`, `refresh-validator`.
<!-- END GENERATED: cli-contract skills -->

#### `skills suggest`
<!-- BEGIN GENERATED: cli-contract skills suggest -->
`do-harness skills suggest [OPTIONS] --query <TEXT>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--query <TEXT>` | yes | — | — | Task description to match against skill metadata |
| `--limit <N>` | no | `5` | — | Maximum number of candidates to return |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract skills suggest -->

#### `skills drift`
<!-- BEGIN GENERATED: cli-contract skills drift -->
`do-harness skills drift [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--manifest <FILE>` | no | — | — | Manifest to read; defaults to `.agents/skills-manifest.toml` |
| `--strict` | no | — | — | Fail (exit 2) when no manifest exists instead of passing with "nothing to check" |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract skills drift -->

#### `skills docs`
<!-- BEGIN GENERATED: cli-contract skills docs -->
`do-harness skills docs [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--fix` | no | — | — | Rebuild the catalog table from skill frontmatter, keeping stated purposes and leaving new rows empty for the author to fill |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract skills docs -->

#### `skills refresh-validator`
<!-- BEGIN GENERATED: cli-contract skills refresh-validator -->
`do-harness skills refresh-validator [OPTIONS]`
<!-- END GENERATED: cli-contract skills refresh-validator -->

### `init-db`
<!-- BEGIN GENERATED: cli-contract init-db -->
`do-harness init-db [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--check` | no | — | — | Report pending migrations and exit non-zero when any are pending |
| `-y, --yes` | no | — | — | Skip the interactive confirmation prompt |
<!-- END GENERATED: cli-contract init-db -->

### `seed`
<!-- BEGIN GENERATED: cli-contract seed -->
`do-harness seed [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--prune` | no | — | — | Delete invariants no longer present in plans/invariants.json |
<!-- END GENERATED: cli-contract seed -->

### `init`
<!-- BEGIN GENERATED: cli-contract init -->
`do-harness init [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--language <LANG>` | no | — | `rust`, `generic`, `web`, `node`, `python`, `go` | Language pack to scaffold (default: detect from the repository) |
| `--force` | no | — | — | Overwrite existing files |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--no-seed` | no | — | — | Do not seed invariants |
| `--minimal` | no | — | — | Minimal setup without extra skills |
| `--no-gitignore` | no | — | — | Skip creating/modifying .gitignore |
| `--inspect` | no | — | — | Inspect repository and report candidate signals without writing files |
<!-- END GENERATED: cli-contract init -->

### `setup`
<!-- BEGIN GENERATED: cli-contract setup -->
`do-harness setup [OPTIONS] <COMMAND>`

Subcommands: `web`.
<!-- END GENERATED: cli-contract setup -->

#### `setup web`
<!-- BEGIN GENERATED: cli-contract setup web -->
`do-harness setup web [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `-y, --yes` | no | — | — | Skip the interactive install prompt and install missing dependencies |
<!-- END GENERATED: cli-contract setup web -->

### `task`
<!-- BEGIN GENERATED: cli-contract task -->
`do-harness task [OPTIONS] <COMMAND>`

Subcommands: `export`, `import`, `list`, `show`, `context`, `add`, `advance`, `done`, `fail`, `remove`.
<!-- END GENERATED: cli-contract task -->

#### `task export`
<!-- BEGIN GENERATED: cli-contract task export -->
`do-harness task export [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--stdout` | no | — | — | Write directly to stdout instead of file |
| `--format <FORMAT>` | no | `json` | `text`, `json` | Output format (json/text) |
<!-- END GENERATED: cli-contract task export -->

#### `task import`
<!-- BEGIN GENERATED: cli-contract task import -->
`do-harness task import [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--file <FILE>` | no | — | — | Snapshot file (defaults to plans/tasks.json under the root) |
| `--check` | no | — | — | Exit non-zero when the snapshot and database drift |
<!-- END GENERATED: cli-contract task import -->

#### `task list`
<!-- BEGIN GENERATED: cli-contract task list -->
`do-harness task list [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--status <STATUS>` | no | — | — | Filter tasks by status (pending, `in_progress`, completed, failed) |
| `--method <METHOD>` | no | — | — | Filter tasks by method name |
| `--parent <ID>` | no | — | — | Filter tasks by parent ID |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract task list -->

#### `task show`
<!-- BEGIN GENERATED: cli-contract task show -->
`do-harness task show [OPTIONS] <ID>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<ID>` | yes | — | — | Task id |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract task show -->

#### `task context`
<!-- BEGIN GENERATED: cli-contract task context -->
`do-harness task context [OPTIONS] <ID>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<ID>` | yes | — | — | Task id |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--max-bytes <N>` | no | `8192` | — | Maximum rendered bytes; task identity and the next action always survive, so a very small budget is a floor, not a truncation |
<!-- END GENERATED: cli-contract task context -->

#### `task add`
<!-- BEGIN GENERATED: cli-contract task add -->
`do-harness task add [OPTIONS] <TITLE>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<TITLE>` | yes | — | — | Human-readable task title |
| `--method <METHOD>` | no | — | — | Name of HTN method defined in plans/methods.json |
| `--parent <ID>` | no | — | — | Parent task id |
| `--precondition <PRECONDITION>` | no | — | — | Recorded precondition guard |
<!-- END GENERATED: cli-contract task add -->

#### `task advance`
<!-- BEGIN GENERATED: cli-contract task advance -->
`do-harness task advance [OPTIONS] <ID>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<ID>` | yes | — | — | Task id |
<!-- END GENERATED: cli-contract task advance -->

#### `task done`
<!-- BEGIN GENERATED: cli-contract task done -->
`do-harness task done [OPTIONS] <ID>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<ID>` | yes | — | — | Task id |
<!-- END GENERATED: cli-contract task done -->

#### `task fail`
<!-- BEGIN GENERATED: cli-contract task fail -->
`do-harness task fail [OPTIONS] <ID>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<ID>` | yes | — | — | Task id |
<!-- END GENERATED: cli-contract task fail -->

#### `task remove`
<!-- BEGIN GENERATED: cli-contract task remove -->
`do-harness task remove [OPTIONS] <ID>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<ID>` | yes | — | — | Task id |
<!-- END GENERATED: cli-contract task remove -->

### `trace`
<!-- BEGIN GENERATED: cli-contract trace -->
`do-harness trace [OPTIONS] <COMMAND>`

Subcommands: `add`, `list`, `find`, `sessions`.
<!-- END GENERATED: cli-contract trace -->

#### `trace add`
<!-- BEGIN GENERATED: cli-contract trace add -->
`do-harness trace add [OPTIONS] --session <SESSION>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--session <SESSION>` | yes | — | — | Session identifier grouping related traces |
| `--task <ID>` | no | — | — | Owning task id |
| `--command <COMMAND>` | no | — | — | The command that was executed |
| `--error-diff <ERROR_DIFF>` | no | — | — | Error diff or failure output captured |
| `--resolution-steps <RESOLUTION_STEPS>` | no | — | — | Steps taken to resolve the failure |
<!-- END GENERATED: cli-contract trace add -->

#### `trace list`
<!-- BEGIN GENERATED: cli-contract trace list -->
`do-harness trace list [OPTIONS] --session <SESSION>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--session <SESSION>` | yes | — | — | Session identifier |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract trace list -->

#### `trace find`
<!-- BEGIN GENERATED: cli-contract trace find -->
`do-harness trace find [OPTIONS] --query <TEXT>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--query <TEXT>` | yes | — | — | Literal text to match; `%` and `_` are matched literally |
| `--limit <N>` | no | — | — | Maximum number of matches |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract trace find -->

#### `trace sessions`
<!-- BEGIN GENERATED: cli-contract trace sessions -->
`do-harness trace sessions [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract trace sessions -->

### `distill`
<!-- BEGIN GENERATED: cli-contract distill -->
`do-harness distill [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--skill <SKILL>` | no | — | — | Skill the heuristic belongs to |
| `--pattern <PATTERN>` | no | — | — | Generalized pattern to record |
| `--description <DESCRIPTION>` | no | — | — | When the pattern applies |
| `--from-trace <ID>` | no | — | — | Source trace id; required as evidence of a resolved fix |
| `--from-strikes` | no | — | — | Generate a starter skill scaffold from recorded sensor strikes (AGENTS.md §6 steering loop) instead of distilling from a trace |
| `--min-strikes <N>` | no | — | — | Strike count at or above which a signature sculpts a scaffold (default: the fail-fast threshold) |
| `--task <ID>` | no | — | — | Scope strike lookup to this task id |
| `--to-fixture` | no | — | — | Raise the skill's pass-rate bar after this recovery (review ticks anti-AI-slop checklist first) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract distill -->

### `errors`
<!-- BEGIN GENERATED: cli-contract errors -->
`do-harness errors [OPTIONS] <COMMAND>`

Subcommands: `list`, `clear`.
<!-- END GENERATED: cli-contract errors -->

#### `errors list`
<!-- BEGIN GENERATED: cli-contract errors list -->
`do-harness errors list [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--task <ID>` | no | — | — | Scope to one task id |
| `--scope <SCOPE>` | no | — | — | Filter by workstream scope (`branch:<name>`, `task:<id>`, `global`, or `all` for every workstream) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract errors list -->

#### `errors clear`
<!-- BEGIN GENERATED: cli-contract errors clear -->
`do-harness errors clear [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--sensor <SENSOR>` | no | — | — | Only clear this signature key (e.g. `sensor:<name>`) |
| `--task <ID>` | no | — | — | Only clear signatures for this task id |
| `--scope <SCOPE>` | no | — | — | Only clear signatures for this workstream scope (`branch:<name>`, `task:<id>`, `global`, or `all` for every workstream) |
| `--force` | no | — | — | Allow clearing every workstream without a filter |
<!-- END GENERATED: cli-contract errors clear -->

### `loc`
<!-- BEGIN GENERATED: cli-contract loc -->
`do-harness loc [OPTIONS] [PATH]...`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--dir <DIR>` (repeatable) | no | — | — | Scan directory, relative to workspace root (repeatable or comma-separated) |
| `--ext <EXT>` (repeatable) | no | — | — | Scan extension (repeatable or comma-separated, e.g. rs, ts, tsx) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--warn` | no | — | — | Show only files at or above the 450-line decomposition threshold |
| `--strict` | no | — | — | Fail (exit 1) when any measured file exceeds the 500-line ceiling, or when the resolved scope matches no file at all. This is the gate the `loc` sensor runs; without it the command only reports |
| `--test-globs <GLOB>` (repeatable) | no | — | — | Glob for a file the ceiling does not gate (repeatable or comma-separated). Defaults to the conventional test paths (`tests/**`, `**/tests/**`, `**/*_test.*`, `**/*_tests.*`, `**/tests.*`); pass an empty value to gate every measured file |
| `[PATH]` (repeatable) | no | — | — | Files or directories to measure (default: scan workspace roots) |
<!-- END GENERATED: cli-contract loc -->

### `split`
<!-- BEGIN GENERATED: cli-contract split -->
`do-harness split [OPTIONS] <FILE>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<FILE>` | yes | — | — | Source file to decompose |
| `--target <NAME>` | no | — | — | Name the sibling module instead of deriving it from the item |
<!-- END GENERATED: cli-contract split -->

### `helpers`
<!-- BEGIN GENERATED: cli-contract helpers -->
`do-harness helpers [OPTIONS] <COMMAND>`

Subcommands: `commitlint`, `deps`, `ci-workflow-costs`, `audit`, `privacy`, `promotions`, `untrusted-ingest`, `repo-links`, `magic-numbers`.
<!-- END GENERATED: cli-contract helpers -->

#### `helpers commitlint`
<!-- BEGIN GENERATED: cli-contract helpers commitlint -->
`do-harness helpers commitlint [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--message <FILE>` | no | — | — | Lint the single subject in FILE (git commit-msg hook) |
| `--count <N>` | no | — | — | History window size (default 1; env: `DO_HARNESS_COMMITLINT_COUNT`) |
| `--range <REV-RANGE>` | no | — | — | Lint every subject in a git rev-list range |
<!-- END GENERATED: cli-contract helpers commitlint -->

#### `helpers deps`
<!-- BEGIN GENERATED: cli-contract helpers deps -->
`do-harness helpers deps [OPTIONS]`
<!-- END GENERATED: cli-contract helpers deps -->

#### `helpers ci-workflow-costs`
<!-- BEGIN GENERATED: cli-contract helpers ci-workflow-costs -->
`do-harness helpers ci-workflow-costs [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--baseline <FILE>` | no | — | — | Baseline metrics dataset (default: `plans/ci-workflow-costs.json` under the workspace root) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--check` | no | — | — | Validate the dataset and print the verdict instead of the report |
<!-- END GENERATED: cli-contract helpers ci-workflow-costs -->

#### `helpers audit`
<!-- BEGIN GENERATED: cli-contract helpers audit -->
`do-harness helpers audit [OPTIONS] [-- <ARGS>...]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `[ARGS]` (repeatable) | no | — | — | Extra arguments passed through to cargo audit |
<!-- END GENERATED: cli-contract helpers audit -->

#### `helpers privacy`
<!-- BEGIN GENERATED: cli-contract helpers privacy -->
`do-harness helpers privacy [OPTIONS]`
<!-- END GENERATED: cli-contract helpers privacy -->

#### `helpers promotions`
<!-- BEGIN GENERATED: cli-contract helpers promotions -->
`do-harness helpers promotions [OPTIONS]`
<!-- END GENERATED: cli-contract helpers promotions -->

#### `helpers untrusted-ingest`
<!-- BEGIN GENERATED: cli-contract helpers untrusted-ingest -->
`do-harness helpers untrusted-ingest [OPTIONS]`
<!-- END GENERATED: cli-contract helpers untrusted-ingest -->

#### `helpers repo-links`
<!-- BEGIN GENERATED: cli-contract helpers repo-links -->
`do-harness helpers repo-links [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--self-test` | no | — | — | Prove both directions over a synthetic tree instead of scanning |
<!-- END GENERATED: cli-contract helpers repo-links -->

#### `helpers magic-numbers`
<!-- BEGIN GENERATED: cli-contract helpers magic-numbers -->
`do-harness helpers magic-numbers [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--limit <N>` | no | — | — | Findings printed before the count; `0` prints every finding |
<!-- END GENERATED: cli-contract helpers magic-numbers -->

### `eval`
<!-- BEGIN GENERATED: cli-contract eval -->
`do-harness eval [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--skill <SKILL>` | no | — | — | Restrict evaluation to this skill directory name |
| `--bless` | no | — | — | Re-baseline graders and update pass-rate floor on green run |
| `--list-skills` | no | — | — | List available skills |
| `--fail-fast` | no | — | — | Halt on first failing evaluation |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--approver <NAME>` | no | — | — | Approver identity recorded with `--bless` (defaults to `DO_HARNESS_APPROVER` or the git user email) |
| `--no-lift` | no | — | — | Skip the without-skill baseline run (no Skill Lift measured) |
| `--agent-cmd <COMMAND>` | no | — | — | Run once per eval case instead of the deterministic walkthrough. cwd is the sandbox root; the prompt is in `$DO_HARNESS_PROMPT` and on stdin. Captured output is redacted and bounded; stdout is saved to `agent_stdout.txt` for assertions |
| `--agent-timeout <SECS>` | no | `600` | — | Kill an agent run after this many seconds |
| `--strict-fixtures` | no | — | — | Fail skills whose fixture has dataset-quality gaps (thin cases, no negative out-of-scope case) |
| `--trials <N>` | no | `1` | — | Repeated trials per eval arm, each in a fresh sandbox (default: 1) |
<!-- END GENERATED: cli-contract eval -->

### `hook`
<!-- BEGIN GENERATED: cli-contract hook -->
`do-harness hook [OPTIONS] <COMMAND>`

Subcommands: `install`, `uninstall`, `status`, `diff`, `guard`.
<!-- END GENERATED: cli-contract hook -->

#### `hook install`
<!-- BEGIN GENERATED: cli-contract hook install -->
`do-harness hook install [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--force` | no | — | — | Overwrite foreign (unmanaged) hook files |
<!-- END GENERATED: cli-contract hook install -->

#### `hook uninstall`
<!-- BEGIN GENERATED: cli-contract hook uninstall -->
`do-harness hook uninstall [OPTIONS]`
<!-- END GENERATED: cli-contract hook uninstall -->

#### `hook status`
<!-- BEGIN GENERATED: cli-contract hook status -->
`do-harness hook status [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract hook status -->

#### `hook diff`
<!-- BEGIN GENERATED: cli-contract hook diff -->
`do-harness hook diff [OPTIONS]`
<!-- END GENERATED: cli-contract hook diff -->

#### `hook guard`
<!-- BEGIN GENERATED: cli-contract hook guard -->
`do-harness hook guard [OPTIONS]`
<!-- END GENERATED: cli-contract hook guard -->

### `doctor`
<!-- BEGIN GENERATED: cli-contract doctor -->
`do-harness doctor [OPTIONS] [COMMAND]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--strict` | no | — | — | Strictly enforce warning checks as failures |
| `--client-profile <FILE>` | no | — | — | Opt-in client capability profile (JSON). Default diagnostics are unchanged when it is omitted |
| `--client-probe` | no | — | — | Run the profile's pinned observation adapter instead of reading recorded observations. Requires `--client-profile` |


Subcommands: `pr-policy`.
<!-- END GENERATED: cli-contract doctor -->

#### `doctor pr-policy`
<!-- BEGIN GENERATED: cli-contract doctor pr-policy -->
`do-harness doctor pr-policy [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | — | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract doctor pr-policy -->

### `metrics`
<!-- BEGIN GENERATED: cli-contract metrics -->
`do-harness metrics [OPTIONS] [COMMAND]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--sensor <SENSOR>` | no | — | — | Filter by sensor name |
| `--skill <SKILL>` | no | — | — | Filter by skill name |
| `--since <UNIX_SECONDS>` | no | — | — | Filter metrics since a Unix timestamp in seconds |
| `--scope <SCOPE>` | no | — | — | Filter by workstream scope (e.g. `branch:main`, `task:1`, `global`, or `all`). Defaults to the current git branch |
| `--task <ID>` | no | — | — | Filter by task id (equivalent to `--scope task:<ID>`) |
| `--branch <BRANCH>` | no | — | — | Filter by branch name (equivalent to `--scope branch:<NAME>`) |
| `--all` | no | — | — | Aggregate across all workstreams and scopes |


Subcommands: `pr`, `tokens`.
<!-- END GENERATED: cli-contract metrics -->

#### `metrics pr`
<!-- BEGIN GENERATED: cli-contract metrics pr -->
`do-harness metrics pr [OPTIONS] --repo <OWNER/NAME>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--repo <OWNER/NAME>` | yes | — | — | Repository as OWNER/NAME (any repository the caller can read) |
| `--since <WINDOW>` | no | `30d` | — | Window: a duration (`30d`, `12h`, `2w`) or a date (`YYYY-MM-DD`) |
| `--limit <N>` | no | `30` | — | Maximum pull requests measured, newest first |
| `--recompute` | no | — | — | Ignore the cached snapshot and refetch |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract metrics pr -->

#### `metrics tokens`
<!-- BEGIN GENERATED: cli-contract metrics tokens -->
`do-harness metrics tokens [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--source <SOURCE>` | no | `opencode` | `opencode`, `vibe` | Which CLI's counters to read |
| `--store <PATH>` | no | — | — | Session store: the `OpenCode` database (default `$XDG_DATA_HOME/opencode/opencode.db`) or the `Vibe` session logs directory (default `$VIBE_HOME/logs/session`) |
| `--session <ID>` (repeatable) | no | — | — | Restrict to these session ids (repeatable). Explicit ids work across directories and bypass the limit; every one must exist, or the run fails naming the missing id and writes no event |
| `--all` | no | — | — | Report every session in the directory, newest first |
| `--limit <N>` | no | — | — | Cap the number of sessions (default 1, or 20 with --all) |
| `--directory <DIR>` | no | — | — | Directory to scope the session selection to (default: the current directory). The scope is applied before the newest implicit session is chosen and before the limit, so another project's session is never attributed to this one |
| `--out <FILE>` | no | — | — | Event file path (default: the dated events directory) |
| `--report` | no | — | — | Print the report only; write no event file |
<!-- END GENERATED: cli-contract metrics tokens -->

### `report`
<!-- BEGIN GENERATED: cli-contract report -->
`do-harness report [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json`, `prometheus` | Output format |
| `--sensor <SENSOR>` | no | — | — | Filter by sensor name |
| `--since <UNIX_SECONDS>` | no | — | — | Inclusive window start as a Unix timestamp in seconds |
| `--until <UNIX_SECONDS>` | no | — | — | Inclusive window end as a Unix timestamp in seconds |
| `--scope <SCOPE>` | no | — | — | Filter by workstream scope (e.g. `branch:main`, `task:1`, `global`, or `all`). Defaults to the current git branch |
| `--task <ID>` | no | — | — | Filter by task id (equivalent to `--scope task:<ID>`) |
| `--branch <BRANCH>` | no | — | — | Filter by branch name (equivalent to `--scope branch:<NAME>`) |
| `--all` | no | — | — | Aggregate across all workstreams and scopes |
<!-- END GENERATED: cli-contract report -->

### `timeline`
<!-- BEGIN GENERATED: cli-contract timeline -->
`do-harness timeline [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--evidence <FILE>` (repeatable) | no | — | — | Saved evidence artifact, in attempt order (repeat once per attempt) |
| `--status <FILE>` (repeatable) | no | — | — | Captured `status --format json` snapshot (repeat once per observation) |
| `--out <FILE>` | no | — | — | Write the rendered timeline here; `-` writes to stdout (default: timeline.html for HTML, stdout for JSON) |
| `--format <FORMAT>` | no | `html` | `html`, `json` | Output format |
| `--capture` | no | — | — | Capture one attempt for an explicit agent session instead of rendering |
| `--client <NAMESPACE>` | no | — | — | Client namespace the capturing agent identifies itself with |
| `--session <ID>` | no | — | — | Caller-chosen session id; resumed runs reuse it |
| `--set <SET>` | no | — | — | Signal set to capture (`verify --set <SET>`) |
| `--task <ID>` | no | — | — | Task to attribute the attempt to; recording stays off, so no beat is written |
<!-- END GENERATED: cli-contract timeline -->

### `sensor`
<!-- BEGIN GENERATED: cli-contract sensor -->
`do-harness sensor [OPTIONS] <COMMAND>`

Subcommands: `new`.
<!-- END GENERATED: cli-contract sensor -->

#### `sensor new`
<!-- BEGIN GENERATED: cli-contract sensor new -->
`do-harness sensor new [OPTIONS] --arg <ARG> <NAME>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<NAME>` | yes | — | — | New sensor name (lowercase ASCII letters, digits, '-' and '_') |
| `--arg <ARG>` (repeatable) | yes | — | — | One argv element; repeat once for the program and once per argument |
| `--when-changed <GLOB>` (repeatable) | no | — | — | Restrict the sensor to changes matching this glob; repeatable |
| `--set <SET>` | no | — | — | Add the sensor to this already-declared signal set |
| `--script <PATH>` | no | — | — | Scaffold an executable stub script at this path (never overwrites) |
<!-- END GENERATED: cli-contract sensor new -->

### `learn`
<!-- BEGIN GENERATED: cli-contract learn -->
`do-harness learn [OPTIONS] --draft`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--draft` | yes | — | — | Draft the steering actions without applying anything (required: `learn` writes nothing) |
| `--days <DAYS>` | no | `30` | — | Window in days the fires are counted over |
| `--min-fires <N>` | no | `3` | — | Fires a sensor needs to appear in the draft |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract learn -->

### `overlap`
<!-- BEGIN GENERATED: cli-contract overlap -->
`do-harness overlap [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--threshold <THRESHOLD>` | no | `0.45` | — | Cosine similarity at or above which a pair prints as WARN |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract overlap -->

### `maintenance`
<!-- BEGIN GENERATED: cli-contract maintenance -->
`do-harness maintenance [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--prune-beats <DAYS>` | no | — | — | Delete beats older than this many days (keeps the most recent per task) |
| `--keep-per-task <N>` | no | `20` | — | Minimum most-recent beats kept per task when pruning |
<!-- END GENERATED: cli-contract maintenance -->

### `cleanup`
<!-- BEGIN GENERATED: cli-contract cleanup -->
`do-harness cleanup [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--worktrees` | no | — | — | Checkout pass: reclaim provably-landed worktree checkouts instead of build output (dry run by default; `--apply` acts on landed work) |
| `--orphans` | no | — | — | Checkout pass: reclaim checkout directories of this repository that the worktree registry no longer lists (dry run by default; `--apply` acts) |
| `--scan-root <PATH>` (repeatable) | no | — | — | `--orphans` only: extra directory to scan for orphaned checkouts (repeatable) |
| `--rescue <PATH>` | no | — | — | `--orphans` only: directory that receives each removed checkout's rescue pack |
| `--apply` | no | — | — | Checkout passes only: act on the reported verdicts |
| `--unmerged-checkouts` | no | — | — | Checkout passes only: also drop the checkouts of clean, local-only branches, keeping every branch ref |
| `--base <REF>` | no | — | — | `--worktrees` only: comparison ref for the landed-work evidence (default `origin/main`) |
| `--keep <N>` | no | — | — | Build cleanup only: retain the N most recently used eligible build trees |
| `--worktree <PATH>` (repeatable) | no | — | — | Build cleanup only: restrict to this worktree (repeatable); default: every linked worktree |
| `--target-dir <PATH>` (repeatable) | no | — | — | Build cleanup only: a redirected build tree to consider alongside `<worktree>/target` |
| `--include-shared` | no | — | — | Build cleanup only: permit a build tree outside the worktree it belongs to |
| `--optimistic` | no | — | — | Build cleanup only: clean even when the merge proof is unavailable (documented risk) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract cleanup -->

### `release`
<!-- BEGIN GENERATED: cli-contract release -->
`do-harness release [OPTIONS] <COMMAND>`

Subcommands: `status`, `next`, `eligible`, `prepare`, `self-test`, `notes`.
<!-- END GENERATED: cli-contract release -->

#### `release status`
<!-- BEGIN GENERATED: cli-contract release status -->
`do-harness release status [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--ref <REV>` | no | `HEAD` | — | Revision to derive from |
| `--published <TAG[,TAG]>` | no | — | — | Tags that have a published release, comma-separated. A basis tag missing from this list derives `bump=pending-release` and proposes no new version. Absent means "not told", which leaves the derivation as it was |
<!-- END GENERATED: cli-contract release status -->

#### `release next`
<!-- BEGIN GENERATED: cli-contract release next -->
`do-harness release next [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--ref <REV>` | no | `HEAD` | — | Revision to derive from |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--published <TAG[,TAG]>` | no | — | — | Tags that have a published release, comma-separated |
<!-- END GENERATED: cli-contract release next -->

#### `release eligible`
<!-- BEGIN GENERATED: cli-contract release eligible -->
`do-harness release eligible [OPTIONS] <RELEASE_WORTHY> <BUMP>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<RELEASE_WORTHY>` | yes | — | — | Commits that count toward the batch threshold (`release_worthy` in `release next`) |
| `<BUMP>` | yes | — | — | The derived bump: `major`, `minor`, or `patch` |
| `--force` | no | — | — | Bypass the batch threshold |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract release eligible -->

#### `release prepare`
<!-- BEGIN GENERATED: cli-contract release prepare -->
`do-harness release prepare [OPTIONS] <VERSION>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<VERSION>` | yes | — | — | The version to apply (`MAJOR.MINOR.PATCH`) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--no-lock` | no | — | — | Skip the declared lockfile step |
| `--no-man` | no | — | — | Skip the declared generated-artifact step |
<!-- END GENERATED: cli-contract release prepare -->

#### `release self-test`
<!-- BEGIN GENERATED: cli-contract release self-test -->
`do-harness release self-test [OPTIONS]`
<!-- END GENERATED: cli-contract release self-test -->

#### `release notes`
<!-- BEGIN GENERATED: cli-contract release notes -->
`do-harness release notes [OPTIONS] <COMMAND>`

Subcommands: `compose`, `check`, `seed`, `self-test`.
<!-- END GENERATED: cli-contract release notes -->

##### `release notes compose`
<!-- BEGIN GENERATED: cli-contract release notes compose -->
`do-harness release notes compose [OPTIONS] --tag <TAG> --generated <FILE> --out <FILE>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--tag <TAG>` | yes | — | — | Release tag (e.g. `v1.2.3`) |
| `--generated <FILE>` | yes | — | — | `GitHub`'s generated release notes for the range |
| `--out <FILE>` | yes | — | — | Composed output file |
| `--curated <FILE>` | no | — | — | Curated header (default: `docs/releases/<tag>.md`, then `.github/release-notes-template.md`, then the embedded template) |
| `--impact <FILE>` | no | — | — | Consumer Impact Matrix section, heading included |
| `--artifacts <FILE>` | no | — | — | Artifact-version rows as a JSON array of `{ "name": ..., "version": ... }` |
<!-- END GENERATED: cli-contract release notes compose -->

##### `release notes check`
<!-- BEGIN GENERATED: cli-contract release notes check -->
`do-harness release notes check [OPTIONS] --tag <TAG> --file <FILE>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--tag <TAG>` | yes | — | — | Release tag (e.g. `v1.2.3`) |
| `--file <FILE>` | yes | — | — | Composed release notes to validate |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract release notes check -->

##### `release notes seed`
<!-- BEGIN GENERATED: cli-contract release notes seed -->
`do-harness release notes seed [OPTIONS] <TAG> [FILE]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<TAG>` | yes | — | — | Release tag (e.g. `v1.2.3`) |
| `[FILE]` | no | — | — | Stub destination (default: `docs/releases/<tag>.md`) |
<!-- END GENERATED: cli-contract release notes seed -->

##### `release notes self-test`
<!-- BEGIN GENERATED: cli-contract release notes self-test -->
`do-harness release notes self-test [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract release notes self-test -->

### `docs`
<!-- BEGIN GENERATED: cli-contract docs -->
`do-harness docs [OPTIONS] <COMMAND>`

Subcommands: `sync`, `init`, `links`, `examples`, `pins`.
<!-- END GENERATED: cli-contract docs -->

#### `docs sync`
<!-- BEGIN GENERATED: cli-contract docs sync -->
`do-harness docs sync [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--check` | no | — | — | Compare and report; the default, and the sensor's mode |
| `--write` | no | — | — | Rewrite the out-of-date blocks in place, then re-verify. Refused while `CI` is set; never inserts or deletes a marker pair |
<!-- END GENERATED: cli-contract docs sync -->

#### `docs init`
<!-- BEGIN GENERATED: cli-contract docs init -->
`do-harness docs init [OPTIONS]`
<!-- END GENERATED: cli-contract docs init -->

#### `docs links`
<!-- BEGIN GENERATED: cli-contract docs links -->
`do-harness docs links [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--contracts <FILE>` | no | — | — | Policy file (default: `docs/contracts.toml`) |
| `--mode <MODE>` | no | `local` | `local`, `ci` | Discovery mode: `local` also reads non-ignored untracked files, `ci` reads the index only |
<!-- END GENERATED: cli-contract docs links -->

#### `docs examples`
<!-- BEGIN GENERATED: cli-contract docs examples -->
`do-harness docs examples [OPTIONS]`
<!-- END GENERATED: cli-contract docs examples -->

#### `docs pins`
<!-- BEGIN GENERATED: cli-contract docs pins -->
`do-harness docs pins [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--contracts <FILE>` | no | — | — | Policy file (default: `docs/contracts.toml`) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract docs pins -->

### `invariants`
<!-- BEGIN GENERATED: cli-contract invariants -->
`do-harness invariants [OPTIONS] <COMMAND>`

Subcommands: `check`.
<!-- END GENERATED: cli-contract invariants -->

#### `invariants check`
<!-- BEGIN GENERATED: cli-contract invariants check -->
`do-harness invariants check [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract invariants check -->

### `compliance`
<!-- BEGIN GENERATED: cli-contract compliance -->
`do-harness compliance [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--framework <FRAMEWORK>` | no | — | — | Filter framework (owasp, nist, eu, soc; hyphenated ids accepted) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract compliance -->

### `audit-chain`
<!-- BEGIN GENERATED: cli-contract audit-chain -->
`do-harness audit-chain [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract audit-chain -->

### `dora`
<!-- BEGIN GENERATED: cli-contract dora -->
`do-harness dora [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--days <DAYS>` | no | — | — | Rolling window in days (overrides the pinned policy for this run) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
| `--record` | no | — | — | Persist the snapshot into the state database |
| `--source <SOURCE>` | no | `git` | `git`, `gh` | Where the numbers come from |
| `--now <UNIX_SECONDS>` | no | — | — | Measurement clock as Unix seconds (default: system clock) |
<!-- END GENERATED: cli-contract dora -->

### `ci-explain`
<!-- BEGIN GENERATED: cli-contract ci-explain -->
`do-harness ci-explain [OPTIONS] <RUN_ID>`

Aliases: `ci`.

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<RUN_ID>` | yes | — | — | Workflow run ID or the run's URL |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract ci-explain -->

### `completions`
<!-- BEGIN GENERATED: cli-contract completions -->
`do-harness completions [OPTIONS] <SHELL>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<SHELL>` | yes | — | `bash`, `elvish`, `fish`, `powershell`, `zsh` | Target shell (bash, zsh, fish, powershell, elvish) |
<!-- END GENERATED: cli-contract completions -->

### `man`
<!-- BEGIN GENERATED: cli-contract man -->
`do-harness man [OPTIONS] <DIR>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `<DIR>` | yes | — | — | Output directory for man pages |
<!-- END GENERATED: cli-contract man -->

### `feedback`
<!-- BEGIN GENERATED: cli-contract feedback -->
`do-harness feedback [OPTIONS] <COMMAND>`

Subcommands: `draft`, `submit`, `auto`, `report`.
<!-- END GENERATED: cli-contract feedback -->

#### `feedback draft`
<!-- BEGIN GENERATED: cli-contract feedback draft -->
`do-harness feedback draft [OPTIONS] --repo <OWNER/REPO>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--repo <OWNER/REPO>` | yes | — | — | Target repository (`OWNER/REPO`) |
| `--days <DAYS>` | no | — | — | Historical search window in days (default: 30) |
| `--min-fires <N>` | no | — | — | Minimum independent attributable fires required (default: 3) |
| `--out <FILE>` | no | — | — | Write draft to specific file path |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract feedback draft -->

#### `feedback submit`
<!-- BEGIN GENERATED: cli-contract feedback submit -->
`do-harness feedback submit [OPTIONS] --draft <FILE>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--draft <FILE>` | yes | — | — | Path to the prepared draft JSON file |
| `--repo <OWNER/REPO>` | no | — | — | Target repository override |
| `--yes` | no | — | — | Skip interactive confirmation (unattended mode) |
<!-- END GENERATED: cli-contract feedback submit -->

#### `feedback auto`
<!-- BEGIN GENERATED: cli-contract feedback auto -->
`do-harness feedback auto [OPTIONS] --repo <OWNER/REPO>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--repo <OWNER/REPO>` | yes | — | — | Target repository (`OWNER/REPO`) |
| `--days <DAYS>` | no | — | — | Historical search window in days (default: 30) |
| `--min-fires <N>` | no | — | — | Minimum independent attributable fires required (default: 3) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract feedback auto -->

#### `feedback report`
<!-- BEGIN GENERATED: cli-contract feedback report -->
`do-harness feedback report [OPTIONS] --error <TEXT>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--repo <OWNER/REPO>` | no | — | — | Target repository override (default: the tool's own repository) |
| `--error <TEXT>` | yes | — | — | Failure message to report |
| `--log <FILE>` | no | — | — | Log file whose tail is attached to the report |
| `--warning` | no | — | — | Classify the report as a warning rather than an error |
| `--yes` | no | — | — | Skip interactive confirmation (unattended mode) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract feedback report -->

### `job`
<!-- BEGIN GENERATED: cli-contract job -->
`do-harness job [OPTIONS] <COMMAND>`

Subcommands: `run`, `status`.
<!-- END GENERATED: cli-contract job -->

#### `job run`
<!-- BEGIN GENERATED: cli-contract job run -->
`do-harness job run [OPTIONS] --spec <FILE>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--spec <FILE>` | yes | — | — | Job spec (TOML) naming the task, revision, executor, and limits |
| `--resume` | no | — | — | Continue an interrupted job with its remaining budget |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract job run -->

#### `job status`
<!-- BEGIN GENERATED: cli-contract job status -->
`do-harness job status [OPTIONS]`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--id <ID>` | no | — | — | Job id (default: every recorded job) |
| `--format <FORMAT>` | no | `text` | `text`, `json` | Output format |
<!-- END GENERATED: cli-contract job status -->

### `design-review`
<!-- BEGIN GENERATED: cli-contract design-review -->
`do-harness design-review [OPTIONS] <COMMAND>`

Subcommands: `run`, `dispose`, `bridge`.
<!-- END GENERATED: cli-contract design-review -->

#### `design-review run`
<!-- BEGIN GENERATED: cli-contract design-review run -->
`do-harness design-review run [OPTIONS] --design-doc <FILE> --record-out <FILE> --objective <TEXT> --proposed-contract <TEXT>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--design-doc <FILE>` | yes | — | — | Frozen design document (repository-relative path) |
| `--revision <REV>` | no | `HEAD` | — | Revision every packet path is pinned to |
| `--record-out <FILE>` | yes | — | — | Write the sanitized record here (canonical JSON) |
| `--review-id <ID>` | no | — | — | Opaque review identifier (default: record-out file stem) |
| `--packet-out <FILE>` | no | — | — | Write the assembled packet here (canonical JSON) |
| `--objective <TEXT>` | yes | — | — | The concrete design risk in one or two sentences |
| `--intended-behavior <TEXT>` | no | — | — | Expected observable behavior |
| `--constraint <TEXT>` (repeatable) | no | — | — | Explicit constraint (repeatable) |
| `--proposed-contract <TEXT>` | yes | — | — | The candidate contract (signatures, schemas, semantics) |
| `--open-question <TEXT>` (repeatable) | no | — | — | Open question the author has genuinely not decided (repeatable) |
| `--source-path <PATH>` (repeatable) | no | — | — | Repository-relative source path (repeatable) |
| `--test-path <PATH>` (repeatable) | no | — | — | Repository-relative test path (repeatable) |
| `--doc-path <PATH>` (repeatable) | no | — | — | Repository-relative document path (repeatable) |
| `--reviewer-command-json <JSON>` | no | — | — | Reviewer process argv (JSON string array) that receives the packet on stdin. Explicit opt-in: without it nothing launches and the record says `not_run` |
| `--parent-marker <MARKER>` | no | — | — | Parent-only isolation marker probed in the captured reviewer output; a leaked marker fails the review |
| `--limit-timeout <SECS>` | no | — | — | Reviewer deadline in seconds (default 300) |
| `--limit-findings <N>` | no | — | — | Material-findings cap (default 5) |
| `--limit-output <BYTES>` | no | — | — | Reviewer output cap in bytes (default 65536) |
| `--meta <JSON>` | no | `{}` | — | Host/client/model provenance recorded with the record (JSON object) |
<!-- END GENERATED: cli-contract design-review run -->

#### `design-review dispose`
<!-- BEGIN GENERATED: cli-contract design-review dispose -->
`do-harness design-review dispose [OPTIONS] --record <FILE> --finding-id <ID> --status <STATUS>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--record <FILE>` | yes | — | — | Record file to update |
| `--finding-id <ID>` | yes | — | — | Finding id to disposition |
| `--status <STATUS>` | yes | — | `confirmed`, `rejected`, `unresolved` | Disposition verdict |
| `--note <TEXT>` | no | — | — | Evidence-backed note recorded with the disposition |
<!-- END GENERATED: cli-contract design-review dispose -->

#### `design-review bridge`
<!-- BEGIN GENERATED: cli-contract design-review bridge -->
`do-harness design-review bridge [OPTIONS] --handoff-dir <DIR>`

| Argument | Required | Default | Possible values | Description |
| --- | --- | --- | --- | --- |
| `--handoff-dir <DIR>` | yes | — | — | Handoff directory for `packet.json` and `findings.json` |
| `--max-wait-s <SECS>` | no | `570` | — | Seconds to wait for the findings file before reporting the capability unavailable |
<!-- END GENERATED: cli-contract design-review bridge -->
