# Harness Engineering

> Agent = Model + Harness. This is the harness map for rust-self-learning-memory.
> Based on: https://martinfowler.com/articles/harness-engineering.html

## Mental Model

Two axes:
- **Feedforward (guides):** What to read *before* writing code
- **Feedback (sensors):** What fires *after* writing code

Two modes:
- **Computational:** Deterministic (clippy, tests, deny) — always trust output
- **Inferential:** LLM-based (skill docs, agent context) — direction, not commands

## Feedforward Guides

### Inferential (read before coding)

| Guide | Path | Purpose |
|---|---|---|
| Agent contract | `AGENTS.md` | Coding conventions, change workflow, quality gates |
| Skills index | `.agents/SKILLS.md` | Available executable task knowledge |
| Harness overview | `HARNESS.md` (this file) | How guides and sensors connect |
| Clippy intent | `.clippy.toml` | Linting philosophy and allowed exceptions |
| Dependency rules | `deny.toml` | Crate layering: `memory-types → memory-core → memory-storage-* → memory-mcp/memory-cli` |
| Architecture | `plans/adr/` | Architecture Decision Records |
| Perf-PR review gate | `.agents/skills/perf-pr-guardrails/` | Verify perf claims against before-code, demand benchmark evidence, check heuristic branch coverage + commitlint before approving perf PRs |

### Computational (structural constraints)

| Constraint | File | Enforced by |
|---|---|---|
| Crate layering | `deny.toml` | `cargo deny check` |
| No unsafe code | `Cargo.toml` `[workspace.lints.rust]` | `rustc` |
| No `#[allow(...)]` | `Cargo.toml` `allow_attributes = "deny"` | `clippy` |
| Conventional commits | `commitlint.config.cjs` | `commitlint` pre-commit hook |

## Feedback Sensors

Signal sets are defined in `do-harness.toml` (pinned harness version `v0.12.0`, the
newest upstream release and the number tracked in `scripts/do-harness-version.txt`):
- `feedback`: `fmt`, `loc`, `check`, `commit-ci-tokens`, `agents-md-ids` (fast local edit loop)
- `verification`: `fmt`, `check`, `clippy`, `loc`, `deny`, `lockfile-sync`, `changelog-headings`, `shell-counters`, `lesson-distillation`, `commit-ci-tokens`, `agents-md-ids`, `merge-method`, `release-blockers`, `harness-compat`, `harness-doctrine`, `docs`, `test`, `csm-feature`, `ignored-tests`, `lint-suppressions`, `yaml-frontmatter`, `storage-backend-capabilities`, `quality-gates`, `test-fixture-duplication` (canonical local evidence boundary)

A sensor that declares no `timeout` inherits 600 s, and a fresh worktree pays the compile
inside that budget: `test` and `quality-gates` therefore declare measured budgets (2400 s and
1800 s). A `timed out` result is a sentinel, not a failing assertion — check which one you are
looking at before debugging the code (LESSON-099).

The same two probes are measured green against that published release, which is what
`pin` and `validated_through` in `scripts/do-harness-version.txt` both record: only the
latest upstream release is used here, so the two numbers stay the same. The
prose above is not a claim: `scripts/check-do-harness-compat.sh` compares the version
each routing doc states against the tracked reference and goes red on disagreement, so
raising the number is a deliberate change that has to carry a recorded compat run.

Local evidence boundary command:
```bash
do-harness verify --set verification --strict --record && do-harness status --set verification
```

### Computational (deterministic — always trust)

| Sensor | Trigger | Config | LLM Fix Hint |
|---|---|---|---|
| `cargo fmt --check` | feedback/verification | `do-harness.toml` | Run `cargo fmt --all` |
| `cargo clippy -D warnings` | verification + CI | `.clippy.toml` | Fix all warnings; see `.clippy.toml` for exceptions |
| `cargo deny check` | verification + CI | `deny.toml` | Check crate layering diagram in `Cargo.toml` comments |
| `check-lockfile-sync.sh` (`lockfile-sync`) | verification | `scripts/check-lockfile-sync.sh` | Stale `Cargo.lock`/`fuzz/Cargo.lock`: re-resolve that graph with `cargo metadata`; a 2-version `libsql` means the workspace drifted off `chaotic_semantic_memory`'s constraint. Both lockfiles are declared inputs of the sensors that read them (`deny` audits both graphs, `lockfile-sync` compares both): root `Cargo.lock` is additionally fingerprinted as a harness policy input (`policy:Cargo.lock` in `input_manifest.declarations`, which invalidates every beat), `fuzz/Cargo.lock` is not, so a fuzz-lock-only edit must not reuse an older audit beat |
| `check-changelog-headings.sh` (`changelog-headings`) | verification | `scripts/check-changelog-headings.sh` | Duplicate `## [x.y.z]` heading or a non-descending order: parse-changelog rejects the file, so merge the sections under one heading |
| `check-shell-counters.sh` (`shell-counters`) | verification | `scripts/shell-counters-baseline.txt` | New bare `((i++))`: write `i=$((i + 1))`; a 0-valued increment exits 1 and truncates the script under `set -e` |
| `check-lesson-distillation.sh` (`lesson-distillation`) | verification | `scripts/lesson-distillation-baseline.txt` | Cite the new lesson id from the file that carries the rule (AGENTS.md, a skill, or the enforcing script); never reuse an existing id |
| `check-commit-ci-tokens.sh` (`commit-ci-tokens`) | feedback + verification + commit-msg hook | `scripts/check-commit-ci-tokens.sh` | Reword the message so the bracketed token never appears, `git commit --amend -F <file>`, prove it with `git rev-parse 'HEAD^{tree}'` |
| `check-agents-md-ids.sh` (`agents-md-ids`) | feedback + verification | `scripts/check-agents-md-ids.sh` | Move the raw API id to `agent_docs/LESSONS.md` and cite the CI run number in `AGENTS.md`; never add `.codacy.yml` to silence it |
| `check-merge-method.sh` (`merge-method`) | verification | `scripts/check-merge-method.sh` | `merge-pr.sh` defaults to a method the base ruleset refuses, dropped its async stacked-PR path or its `$HEAD_SHA` pin, dropped the `--method merge` refusal, or requests `bypass_rules`: `main-protection` has `required_linear_history`, so keep `squash` and never bypass (LESSON-081) |
| `check-release-blockers.sh --self-test` (`release-blockers`) | verification | `scripts/check-release-blockers.sh` | Offline fixtures only: this proves the blocker classifier still fires. The live read runs inside `release-manager.sh ship`, which refuses while any pull request or issue is open; the auto-maintained `release-drift` issue is excluded by label so the gate cannot deadlock |
| `check-do-harness-compat.sh` (`harness-compat`) | verification (`--offline`) + CI (`harness-compat` job in `skill-evals.yml`) | `scripts/do-harness-version.txt` | Resolves the binary independently of PATH (a second `do-harness` on PATH is a violation), then checks the stated version against the tracked reference, the prose pin in every routing doc, the subcommands and flags this repo's own commands cite, `do-harness.toml` set/sensor parity, and that each script-backed sensor's path exists. Exit 2 means nothing was verified — an absent binary is never a pass. Fix: install the tracked release, or raise the pin in a PR that carries a recorded compat run |
| `check-do-harness-doctrine.sh` (`harness-doctrine`) | verification | `scripts/check-do-harness-doctrine.sh` | Runs the status contract against throwaway fixture sensors in a temp root, so a real green run is exercised rather than asserted: 0 = ran and passed, 1 = a sensor failed (a mixed run stays 1), 2 = nothing ran or every selected sensor was unrunnable; an unspawnable sensor must report `exit_code: null` and be named in `unrunnable`, `--strict` must refuse that weak evidence with 2, and `--record` then `status --set` must report green. Repo-independent, so it also works on a fresh clone. Its pack input contract then asserts this workspace's own `do-harness.toml`: every sensor must declare a non-empty `inputs` list, and every declared glob must match at least one non-ignored file. Three routes record a **null** digest — omitting `inputs`, passing `inputs = []` (upstream treats an empty list as the omitted case and keeps the `input:git-index-and-nonignored-untracked` declaration), or declaring a glob that matches nothing — and a fourth does the same even when the pattern matches thousands of regular files: a pattern whose resolution also includes a tracked symlink (this workspace has three). Measured on 0.4.1 in a throwaway worktree with a stub sensor declaring `**/*.json`: `None` while `.antigravitycli/48353faa-….json` was tracked, `sha256:ff88c649...` after removing that one entry from the index and worktree, nothing else changed. A null digest makes `do-harness status --set <set>` report `stale (inputs_changed_or_unknown)` for every change, including a no-op on a clean tree, so the local evidence boundary line below could never confirm green; these reproduce on 0.4.1 against this workspace but not against a small fixture repo, where the fallback resolves to a real digest. Do not read a null digest as "the sensor never ran": three consecutive failures halt a sensor until `do-harness errors clear`, and a halted sensor still records its manifest digest (observed while bisecting this pack). Fix: declare the sensor's real input surface — a sensor that reads commit messages still names the checker script that encodes its rules, and a pattern must resolve to regular files. It also requires that a sensor declaring Rust sources covers every file those sources embed with `include_str!`/`include_bytes!`: such a file is a compiled input no `*.rs` glob covers, and `verify --unchanged=skip` reuses a recorded pass on the declared digests alone, so an edited embedded asset could otherwise reuse a stale pass (`memory-core/src/retrieval/cascade/ontology.json`, embedded by `concept_graph.rs`, is the workspace's one case). Because that rule reads every Rust source, the sensor that runs the probe declares `**/*.rs` and the embedded asset too — otherwise a source-only `include_str!` addition could not invalidate the contract's own recorded pass. It also requires that every entry running `scripts/check-dependency-audit.sh` declares `.cargo/audit.toml`, cargo-audit's waiver list: the script hands cargo-audit a lockfile and nothing else, and that file is not a policy input (a probe edit left `policy_fingerprint` unchanged), so a removed waiver — deleting one ignore entry took the counted vulnerabilities from 3 to 4 — would otherwise reuse the recorded pass. It also requires every sensor to declare `.cargo/config.toml`, which sets this workspace's rustflags and profiles: the harness fingerprints the same knobs as policy *environment* (`RUSTFLAGS`, `RUSTC`, `CARGO_BUILD_TARGET`, `CARGO_ENCODED_RUSTFLAGS`) but not the file, so an undeclared change would reuse the recorded pass of a sensor whose build configuration moved. The declaration is uniform rather than derived from "this argv reaches cargo", which was measured wrong in both directions: `quality-gates` runs its script through a `bash -c` string (whose line 354 is `RUSTFLAGS="-D warnings" cargo test --test quality_gates`), which a path-based read can only open as a filename and so misses, and reading every argv-named script made the contract's own validity depend on files no sensor declared — so a uniform rule needs no shell parsing, reads nothing new, and merely costs a re-run when that file changes (it stands down for a workspace with no such file, which keeps the throwaway fixture packs valid). It also requires the sensor that runs the probe to declare the pack's whole pattern union (51 patterns here), because the match-a-file rule resolves every declared pattern against the repository and a change to any pattern's match set flips the verdict — deleting the last file a pattern matches, say. One `**/*` cannot stand in for that union: it also matches this workspace's tracked symlinks (`.antigravitycli/<uuid>.json`, `.claude/skills`), and a pattern whose resolution includes a symlink records a null digest even when it also matches thousands of regular files — measured on 0.4.1 with a stub sensor declaring `**/*.json`: `None` while that symlink was tracked, `sha256:ff88c649...` after removing the one entry from the index and worktree, nothing else changed; a pattern matching nothing nulls the same way |
| `check-ignored-tests.sh` (`ignored-tests`) | verification | `scripts/check-ignored-tests.sh` | An added `#[ignore]` needs its reason recorded; run the ignored set per feature (`--run-ignored only` force-runs only ignored tests) |
| `check-lint-suppressions.sh` (`lint-suppressions`) | verification | `scripts/lint-suppressions-baseline.txt` | New crate-root `#![allow]`: prefer a per-site `#[expect]` with a reason; run `--update` only after review |
| `check-yaml-frontmatter.sh` (`yaml-frontmatter`) | verification | `scripts/check-yaml-frontmatter.sh` | Give the skill/doc its required `---` frontmatter block |
| `check-storage-backend-capabilities.sh` (`storage-backend-capabilities`) | verification | `scripts/check-storage-backend-capabilities.sh --check` | Keep declared backend capabilities and the feature-gated implementations in sync |
| `quality-gates.sh` (`quality-gates`) | verification | `scripts/quality-gates.sh` | Runs the consolidated gate suite; doctests and LOC are skipped here because `docs` and `loc` own them |
| `check-test-fixture-duplication.sh` (`test-fixture-duplication`) | verification | `scripts/check-test-fixture-duplication.sh` | Pre-push copy-paste guard for Rust test fixtures, the failure class that reddened SonarCloud “Duplication on New Code” on three PRs in a row (#1358, #1360, #1361). It normalises the way the vendored detector does — comments stripped, whitespace collapsed, string/char/numeric literals replaced by placeholders — and reports maximal runs of ≥30 normalised lines shared by two **different** files, so a literal-only “rewrite” (a reworded panic message, a changed expected value) cannot read clean here while Sonar still fails it (measured the wrong way round on #1361: 163 → 199 duplicated lines after rewording). The total ratchets against `scripts/test-fixture-duplication-baseline.txt` (1 185 lines over 34 blocks today — mostly repeated `StorageBackend` test doubles; the baseline may only go down — remove the copy, then re-run `--write`). The window is 30 lines rather than 40 on purpose: after #1361's shared-fixture refactor the block Sonar still flagged measured 34 normalised lines, so a 40-line window modelled the gate but could not see what it reported. `--self-test` runs four throwaway fixture trees (literal-only copy detected, genuine rewrite ignored, under-threshold ignored, same-file copy ignored). Exit `0` at or below the baseline, `1` above it or a missing/malformed baseline, `2` nothing could be checked (no `python3`, not a git work tree) — never read `2` as a pass |
| `cargo test --doc` / `doc` (`docs`) | verification + CI | `scripts/check-doctests.sh` | Wrap URLs in `<...>`, re-export public types, fix broken doctests |
| `cargo nextest run` (`test`) | verification + CI | `.config/nextest.toml` | Fix failing unit/integration tests before opening PR |
| `csm` feature tests (`csm-feature`) | verification + CI | `do-memory-core` | Fix failing CSM cascade/rerank/evidence tests |
| `check-loc.sh` (`loc`) | feedback/verification | `scripts/check-loc.sh` | Keep Rust source files <=500 LOC |
| `cargo mutants` | CI weekly (`mutants.yml`) | `Cargo.toml` metadata | If score < threshold, add targeted unit tests |
| `shellcheck` | pre-commit | `.pre-commit-config.yaml` | Fix shell script issues at severity=warning |
| `gitleaks` | CI (`security.yml`) | `.gitleaks.toml` | Remove secrets; use env vars |
| Architecture fitness | `tests/arch_fitness.rs` | dev-deps | HARNESS VIOLATION message includes fix instructions |
| Snapshot/behaviour | `tests/behaviour_harness.rs` | `insta` | Run `cargo insta review` to approve new baselines |

### Inferential (LLM-based — use for direction)

| Sensor | Path | Purpose |
|---|---|---|
| Codacy quality review | CI | Code quality suggestions |
| Codecov coverage | `codecov.yml`, CI | Coverage regression detection |
| AI slop detector | `.github/workflows/ai-slop-detector.yml` | Detect low-quality AI-generated code patterns |
| Perf-claim accuracy | `.agents/skills/perf-pr-guardrails/` (PR review swarm) | Catch overstated complexity/memory claims, dead-code tests, and commitlint failures on auto-generated perf PRs |

## CLI Map (every subcommand, by workflow phase)

`do-harness` is the workflow's executor, not just a sensor runner. This is the
whole command surface routed by phase; [`docs/cli.md`](docs/cli.md) is the
generated reference for usage, flags and defaults of each one.

| Phase | Command | When to run it |
|---|---|---|
| Prime | `sync` (`latest-main`) | Step 0 of every top-level task: refresh `origin/main` and reconcile `main` |
| Prime | `status` | Evidence freshness for a set, without running sensors |
| Prime | `skills` (`suggest`, `drift`, `docs`, `refresh-validator`) | Progressive-disclosure selection of the skill a task needs, plus catalog and digest checks |
| Prime | `init-db`, `migrate`, `seed` | State-DB migrations, `do-harness.toml` schema migration, invariant seeding |
| Design | `lint` | Lint the feedforward guides (AGENTS.md + skills) against the sensors |
| Design | `explain`, `revalidate` | Which sensors this change selects / invalidates — without running them |
| Design | `design-review` | Opt-in fresh-context review of a design doc |
| Design | `invariants` (`check`) | Guard `plans/invariants.json`: required fields, referenced scripts, invariant text |
| Implement | `loc`, `split` | 500-LOC invariant report and extraction of an oversized item |
| Implement | `sensor` | Scaffold or validate a sensor entry |
| Verify | `verify` (`check`) | Run a sensor set: `--set`, `--only`, `--changed`, `--since`, `--simulate`, `--strict`, `--record` |
| Verify | `report`, `metrics`, `timeline` | Recorded executions, harness trends, offline verification timeline |
| Verify | `errors` | Fail-fast error signatures and how to clear them |
| Distill | `trace`, `distill` | Record an interaction trace, then extract a heuristic from a resolved one |
| Distill | `learn`, `overlap`, `eval` | Draft guide updates from repeat-firing sensors, rank skill overlap, benchmark skill evals |
| PR | `pr` | Deterministic, read-only PR analysis (any git repo) |
| PR | `ci-explain` (`ci`) | Explain a CI run's failures and cancellations with local repro commands |
| PR | `helpers` | Native sensors: `commitlint`, `deps`, `audit`, `ci-workflow-costs`, `privacy`, `promotions`, `untrusted-ingest`, `repo-links`, `magic-numbers` |
| Release | `release status`, `next`, `eligible` | Report the derived bump, the same derivation as JSON, and whether it clears the batch threshold |
| Release | `release prepare`, `self-test` | Apply a version to every declared file; hermetic can-fail proofs of the derivation and batch gate |
| Release | `release notes` | Compose and validate the release body |
| Release | `audit-chain`, `dora`, `compliance` | Event hash chain, DORA metrics, OWASP/NIST/EU-AI-Act mapping |
| Maintain | `doctor` | Binary resolution, hook health, helper portability, state DB |
| Maintain | `cleanup`, `maintenance` | Reclaim build output/checkouts; prune beats and compact the state DB |
| Docs | `docs sync|init|links|examples|pins` | Generated blocks (the sibling reference), the documentation contract, links, examples and install pins |
| Docs | `completions`, `man`, `version` | Shell completions, man page, version |
| Other | `init`, `setup`, `feedback`, `job`, `hook` | Scaffold another repo, optional pack setup, impact-gated feedback, unattended jobs, git hooks |

`docs links` and `docs pins` read a `docs/contracts.toml` policy file that this
repository does not ship, so they report a missing policy rather than a
violation; `docs sync` — the block contract CI enforces — needs no such file.

`hook install` stays forbidden here: `.pre-commit-config.yaml` owns the hooks
(`./scripts/install-hooks.sh`), and `do-harness doctor` reports what is missing.

## Steering Loop

When any sensor fires **repeatedly** (>2 times in one sprint):
1. Identify the root cause category (maintainability / architecture / behaviour)
2. Update the corresponding **feedforward guide** to prevent recurrence
3. If no guide exists, create one in `.agents/skills/`
4. Document the update in `CHANGELOG.md`

Perf-claim inaccuracy counts as a sensor: a perf PR whose stated complexity/
memory impact does not hold against the pre-change code (e.g. PR #925, whose
O(N·M)→O(min(N,M)) claim was already true before) must be routed through
`.agents/skills/perf-pr-guardrails/` before approve/merge/close.

## Self-Correction Protocol for Agents

When a computational sensor fires:
1. Read the full error message — it includes a fix hint
2. Identify the sensor by its `do-harness.toml` name (`fmt`, `clippy`, `test`,
   `lockfile-sync`, …) — `arch` and `security` are diagnostics, not sensors
3. Apply the minimal fix (do not refactor unrelated code)
4. Re-run that sensor: `do-harness verify --only <sensor> --strict`
5. Only commit when the sensor is green

## Harness Check Script (a shim, not a second harness)

`scripts/harness-check.sh` exists so older agent docs and muscle memory keep working.
Every subcommand delegates, so there is exactly one definition of green:

```bash
bash scripts/harness-check.sh <fmt|clippy|deny|test|arch|security|all>
```

| Subcommand | What actually runs |
|---|---|
| `fmt`, `clippy`, `deny`, `test` | `do-harness verify --only <sensor> --strict` — the same sensors CI and the completion set use |
| `all` | `do-harness verify --set verification --strict --record` — the canonical completion contract |
| `arch` | `cargo nextest run -p e2e-tests --test arch_fitness` — a focused subset of the `test` sensor |
| `security` | `gitleaks detect --config .gitleaks.toml …` — a local diagnostic; the `Security` workflow owns the authoritative scan |

Three tiers exist, and only one is completion evidence:

| Tier | Command | Meaning |
|---|---|---|
| feedback | `do-harness verify --set feedback` | cheap edit loop; never completion |
| **verification** | `do-harness verify --set verification --strict --record` then `do-harness status --set verification` | **the completion contract** |
| diagnostics | `harness-check.sh arch`, `harness-check.sh security`, `./scripts/quality-gates.sh` | a focused look at one property; a pass here is not a merge verdict |

Exit codes are `0` the delegated check passed, `1` it ran and failed, `2` it could not run
at all (CLI or tool absent). The `2` is deliberate: this script used to print `deny: PASS`
with no `cargo-deny` installed and `security: PASS` with no `gitleaks`, and its `clippy`
was a private `cargo clippy --lib --tests` under 27 suppressions while the `clippy` sensor
runs `scripts/code-quality.sh clippy --workspace` under three. Two notions of green was the
bug (issue #1246) — `harness-check.sh clippy` could be green while CI's clippy was red, on
scope (`--lib` per package vs `--workspace`) and strictness at the same time. The
suppression lists were not merged; the weaker command was removed, so nothing can report it.

`scripts/test-harness-entrypoint.sh` pins this contract with stub binaries on a private
PATH (47 cases: the exact delegated argv, propagated failures, absent CLI, absent
gitleaks, the `arch` package name, and doc↔handler parity for the subcommand list). It
needs no Rust compile and runs in CI under `.github/workflows/skill-evals.yml`.
