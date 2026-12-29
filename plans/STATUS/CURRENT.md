# Project Status — Self-Learning Memory System

**Last Updated**: 2026-12-29
**Released Version**: v0.2.2 (released 2026-12-29; tag `v0.2.2` at `9fc59aaa`, 37 assets)
**Workspace Version**: 0.2.3 (development)
**Edition**: Rust 2024 (toolchain pinned `1.99.1`)
**Active plan**: post-`v0.2.2` development (`0.2.3`). `v0.2.0` shipped durable
`EpisodeSummary` persistence and policy-driven retention cleanup (`WG-075`) across
`do-memory-core`, `TursoStorage` (plus `ResilientStorage` and `CachedTursoStorage`),
`RedbStorage`, `StorageSynchronizer`, `do-memory-cli` (`episode view`, `episode cleanup`,
`storage sync`), and `do-memory-mcp` (`get_episode`, `cleanup_episodes`), plus the
adaptive-discovery candidate window (`max(limit * 4, 64)`). `v0.2.2` closed the
released-CLI dist feature gap (ACT-425) and shipped the checkpoint-scoped handoff
reference prototype (#1469) plus the backup staging-archive fix (#1485). Remaining:
upstream-blocked advisories (ACT-404).

## Open tracker (live)

| Kind | Items |
|------|--------|
| Open PRs | `gh pr list --state open` is the live source; Dependabot group PRs may be open |
| Open issues | `gh issue list --state open` is the live source; open issues are not restated here |
| Dependency audit | Remaining Dependabot rows are upstream-blocked (ACT-404); consult the security workflow's latest run |
| Feature backlog | R-F1…R-F7 are `NO-GO` for this cycle (`STATUS/spikes/R-F-product-backlog-2026-11-15.json`) |

## Active plan — post-`v0.2.0` closeout

| Area | State | Evidence |
|------|-------|----------|
| Release | ✅ `v0.2.2` tagged on `9fc59aaa` and published 2026-12-29; release workflow green after two hosted-runner retries; 37 assets; release notes non-empty | release workflow attempt 4 + `gh release view v0.2.2` |
| crates.io | ✅ all four registered crates at `0.2.2` via the OIDC `publish-crates.yml` dispatch; `do-memory-cli` / `do-memory-examples` remain unregistered by policy | sparse index per crate + `dispatch-publish` job |
| Released-CLI dogfood | ✅ `v0.2.2` asset digest `sha256:a3e3421f…c69594a7` matched and `--version` = 0.2.2; the binary carries the Turso handle, and two runs of `dogfood-coding-workflow.sh --skip-mcp --skip-harness` passed 22/22 with pattern parity (`pattern list` 2 == `storage stats.patterns.total_count` 2) | `plans/STATUS/VALIDATION_LATEST.md` + asset digest from the release API |
| Development bump | ✅ workspace `0.2.3`; drift `severity=clean` after the `v0.2.2` tag | `check-release-drift.sh` |
| Harness contract | ✅ pin 0.10.0 measured green; doctrine updated to the 0.10.0 exit tiers | `check-do-harness-compat.sh`, `check-do-harness-doctrine.sh` |
| Plans tree | ✅ compacted; completed registers and prior snapshots archived | `plans/archive/2026-11-consolidation/` |
| Agent contract | ✅ `.jules/` and the `GEMINI.md` shim removed; `AGENTS.md` is the single contract | root listing, file-structure workflow |

## Recent closes (pointer)

| Window | Result |
|--------|--------|
| 2026-12-29 | `v0.2.2` release published (37 assets) and the four crates on crates.io; released-CLI dogfood green with the Turso handle; checkpoint-scoped handoff references (#1469) and the backup staging-archive fix (#1485) merged into it; `0.2.3` development bump |
| 2026-12-09 | `v0.2.0` release and publish chain green (four crates on crates.io); released-CLI dogfood blocked — the published assets are redb-only |
| 2026-11-24 | CLI `episode cleanup` & `episode view` summary, MCP `cleanup_episodes` & `get_episode` summary, `ResilientStorage` / `CachedTursoStorage` summary+cleanup parity, `StorageSynchronizer` summary sync, adaptive-discovery candidate window |
| 2026-11-22 | Durable `EpisodeSummary` persistence and `EpisodeRetentionPolicy` cleanup across `do-memory-core`, `TursoStorage`, and `RedbStorage` (#1289) |
| 2026-11-17 | R-F2 opt-in OTLP tracing (#1284), `LearningOrchestrator` (#1283), adaptive source-discovery example (#1285/#1286) |
| 2026-11-16 | `v0.1.50` release, publish chain green, released-CLI dogfood, `0.1.51` bump, ADR-080/081/082 lifecycle acceptance (#1282) |
| 2026-11-15 | plans compaction (#1274), harness 0.7.0 pin (#1273), release-prep CHANGELOG/docs (#1275) |
| 2026-11-13 | `0.1.50` bump (#1267), Dependabot libsql pin policy (#1268), harness inputs for all sensors (#1269), dependency/action group bumps (#1270…#1272) |
| 2026-11-12 | `v0.1.49` release, publish chain green, released-CLI dogfood |
| 2026-11-04 | `v0.1.48` release and dogfood |
| 2026-10-28 | `v0.1.47` release, ADR-079 stage-4 proof, toolchain pin 1.99.1 |
| 2026-10-16 | Release closeout ACT-399…ACT-412 (publish guard, readiness ordering, schema sensor) |
| 2026-10-09 | Audit-backlog wave W1–W6 and Wave A (all 22 findings closed) |

Full evidence for those windows: `plans/STATUS/archive/2026/` and
`plans/archive/2026-11-consolidation/`.

## Snapshot (current)

| Area | State |
|------|-------|
| First-party merge gate | ✅ ruleset `9591004` requires `Codacy Static Code Analysis` + `CI / Required`; same-run, fail-closed aggregate |
| Serialization | Postcard required (no internally-tagged enums on stored types) |
| Code execution | Fail-closed; Wasmtime/WASI `NO-GO` |
| Storage | Turso durable + redb cache; parameterized SQL, short transactions |
| Nightly | Turso native suite isolated and fail-visible; last recorded scheduled run green (20/20, 0 skipped) |
| Skill evals / routes | ✅ full route validation and schema fixtures pass |
| Harness | ✅ `v0.10.0` pinned; feedback set, compat/doctrine probes and the fast verification sensors are green |

## Immediate priorities

| Priority | Item | ID | State |
|----------|------|----|-------|
| P1 | Upstream dependency advisories (named pinning chains, no no-op bump) | ACT-404 | ⏸ upstream |
| P2 | ADR-080 / ADR-081 / ADR-082 lifecycle acceptance | ACT-425 | ✅ accepted 2026-11-16 |
| P2 | Promote an R-F epic only after a measured spike passes its thresholds | R-F* | ⏸ `NO-GO` (R-F2 shipped) |
| P3 | Prepare the next release when cadence or a feature justifies it; use `release-guard` + `release-manager.sh ship --execute` | release | not scheduled |

## Canonical companions

- Roadmap: `plans/ROADMAPS/ROADMAP_ACTIVE.md`
- Goals / actions / GOAP: `plans/GOALS.md`, `plans/ACTIONS.md`, `plans/GOAP_STATE.md`
- Gaps: `plans/STATUS/GAP_ANALYSIS_LATEST.md`
- Validation: `plans/STATUS/VALIDATION_LATEST.md`
- Archive: `plans/archive/2026-11-consolidation/`
