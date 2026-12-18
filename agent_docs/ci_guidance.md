# CI Monitoring Learnings

- Treat empty required-check rollup as a blocker, not as implicit success
- Avoid plans-only follow-up commits before remediation CI checks are attached
- If rollup remains empty, investigate workflow trigger/path conditions and use GH CLI monitoring evidence in `plans/STATUS/VALIDATION_LATEST.md`

## CI Parity (CRITICAL)
Local checks must match CI exactly to prevent "works locally, fails in CI".

| Check | Local Command | CI Workflow |
|-------|---------------|-------------|
| Format | `./scripts/code-quality.sh fmt` | `quick-check.yml` |
| Clippy | `./scripts/code-quality.sh clippy --workspace` | `quick-check.yml` |

Use `./scripts/code-quality.sh` wrappers for CI parity.

## Cancelled Legs Are Concurrency, Not Failure (LESSON-100)

`.github/workflows/ci.yml` sets `concurrency.cancel-in-progress: true` on a
per-branch group, so a second push cancels the run already in flight. The
cancelled job then carries the annotation
`Canceling since a higher priority waiting request for CI-<branch> exists`, next
to GitHub's macOS notice ("Due to capacity constraints, jobs targeting macOS
arm64 runners may experience longer queue times") — which is why the row's
duration looks like a slow suite rather than a cancel.

The same `CANCELLED` row also comes from capacity: a job that never started
carries `The job was not acquired by Runner of type hosted even after multiple
attempts` and an empty step list, which only a retry can clear. Neither cause is
a test result, so read the annotation before believing either one.

Diagnose before re-running:

```bash
# Which step died? A skipped `Run tests …` entry means nothing was exercised.
gh api repos/{owner}/{repo}/actions/runs/<run_id>/jobs \
  --jq '.jobs[] | {name, conclusion, steps: [.steps[] | "\(.name)=\(.conclusion)"]}'
# Why was it cancelled?
gh api repos/{owner}/{repo}/check-runs/<job_id>/annotations --jq '.[].message'
```

`gh run rerun <id> --failed` replays the same arm64 queue, so batch edits, push
once, and re-run only after the last push. A cancelled required check keeps
`mergeStateStatus` away from `CLEAN`; never merge past it.

## Benchmark Workflow Sync (CRITICAL)

The benchmark workflow (`benchmarks.yml`) **dynamically discovers** bench names from `benches/Cargo.toml` at runtime. No manual sync is needed when adding or removing benchmarks — just update `benches/Cargo.toml` and the workflow picks up changes automatically.

## Docs-Only PRs and CI Workflows

Workflows that run expensive operations (benchmarks, coverage) should use `paths-ignore` to skip for docs-only changes:

```yaml
paths-ignore:
  - 'docs/**'
  - 'plans/**'
  - '**/*.md'
  - '.agents/**'
  - 'agent_docs/**'
```

## Security Workflow Advisory Handling

**CRITICAL**: Never hardcode `--ignore RUSTSEC-XXXX-XXXX` in CI workflow commands.

| Tool | Config File | CI Command |
|------|-------------|------------|
| cargo-audit | `.cargo/audit.toml` | `cargo audit` (no flags) |
| cargo-deny | `deny.toml` | `cargo-deny check` (no flags) |

Config files are auto-discovered by the tools. They serve as the single source of truth and provide auditable documentation of why each advisory is ignored.
