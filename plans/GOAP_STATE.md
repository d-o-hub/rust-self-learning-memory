# GOAP State Snapshot

- **Last Updated**: 2026-12-11
- **Version**: workspace `0.2.1` (post-release bump; latest published tag `v0.2.0`,
  `725136fe`, GitHub Release published 2026-12-09T20:05:31Z)
- **Branch**: `main` @ `388ff991` (post-release `0.2.1` development)
- **Open PRs / issues**: live sources `gh pr list --state open` / `gh issue list --state open`;
  Dependabot group PRs may be open
- **Active plan**: post-`v0.2.0` closeout. Durable `EpisodeSummary`
  persistence and policy-driven episode retention cleanup (`WG-075`) are wired across
  `do-memory-core`, `TursoStorage` (plus `ResilientStorage` and `CachedTursoStorage`),
  `RedbStorage`, `StorageSynchronizer`, `do-memory-cli` (`episode view`, `episode cleanup`,
  `storage sync`), and `do-memory-mcp` (`get_episode`, `cleanup_episodes`), alongside the
  adaptive-discovery candidate window expansion (`max(limit * 4, 64)`). The released-CLI dist
  feature fix landed (`memory-cli/Cargo.toml` package dist config, ACT-425), proven on a
  `dist build` artifact; the published-asset dogfood repeats at the next release. Open items
  are that repetition and the upstream-blocked Dependabot advisory set (ACT-404).
- **Register**: [`STATUS/GAP_ANALYSIS_LATEST.md`](STATUS/GAP_ANALYSIS_LATEST.md)
- **Release**: `v0.2.0` shipped and reached crates.io (core, redb, turso, mcp); its CLI
  assets were redb-only, so the released-CLI dogfood could not pass. The dist config now builds
  `full`, and `release-manager next` derives `0.2.1` from the five commits since the tag.
- **Harness**: pin `v0.10.0` (newest upstream release), measured green; both probes and the
  compat contract pass. `test` and `quality-gates` declare measured budgets (2400 s / 1800 s);
  the undeclared 600 s default read passing suites as `timed out` (LESSON-099).
- **Archive**: `plans/archive/2026-11-consolidation/`

---

## Next queue

- **Release**: no tag planned yet. The shipped CLI now builds with `full`, so the next ship
  (`0.2.1`) is the one that closes ACT-425 by dogfooding its published asset; when cadence or a
  feature justifies it, run `release-guard` + `./scripts/release-manager.sh ship --execute`.
- **Dependabot (ACT-404)**: four upstream families, two lockfiles. Re-test only when the
  pinning chain moves; see `STATUS/GAP_ANALYSIS_LATEST.md`.
- **ADR lifecycle**: ADR-080/081/082 are Accepted (2026-11-16); stale ADR-028/042/043
  were rebaselined and ADR-060 retired.
- **Product backlog**: R-F1/R-F3…R-F7 are `NO-GO` for this cycle; R-F5 is versioning-only
  now (its retention half shipped with `WG-075`); promote only on a measured
  spike (`STATUS/spikes/R-F-product-backlog-2026-11-15.json`).
- **Plans hygiene**: keep dated root files ≤5; archive completed waves under
  `plans/archive/<year>-<month>-consolidation/`.

## Current truth flags

```text
release_current                    = true   (v0.2.0 tagged 2026-12-09 on 725136fe; workspace 0.2.1)
crates_io_publish_truthful         = true   (0.2.0 published for core/redb/turso/mcp)
released_cli_dogfood               = false  (0.2.0 digest matched, --version 0.2.0, but the asset was redb-only; dist feature fix landed, the next published asset must pass)
required_ci_causal                 = true   (ruleset 9591004 requires Codacy + CI / Required; same-run aggregate)
audit_backlog_registered           = true   (all 22 findings closed; archived 2026-11-15)
ignored_test_inventory             = true   (159 entries matched; ceiling 200; isolated Turso suite)
storage_stats_pattern_count_truthful = true (#1225; 2 == 2 across processes)
context_subsignal_weights_preserved  = true (#1226; 5/5 Rust on top)
harness_pin_measured               = true   (v0.10.0; compat + doctrine contract cases)
plans_active_set_compact           = true   (2026-11-15; dated root files archived)
single_agent_contract              = true   (AGENTS.md; .jules/ and GEMINI.md removed)
product_backlog_gated              = true   (R-F2 promoted by measured spike; R-F1/R-F3…R-F7 NO-GO with R-F5 split at versioning; R-F8/R-F9/R-F10 shipped)
otel_tracing_opt_in                = true   (R-F2; ADR-084; inert unless configured)
adr_lifecycle_accepted             = true   (ADR-080/081/082 accepted 2026-11-16)
learning_orchestrator              = true   (reward + reflection + pattern dispatch unified)
external_consumer_example          = true   (#1281; bounded planner, endpoint redaction, candidate window, cross-process fingerprint)
durable_episode_summaries          = true   (#1289 + CLI/MCP/sync/wrapper parity; Turso + redb + playbook resolution)
episode_retention_cleanup          = true   (#1289 + CLI `episode cleanup` + MCP `cleanup_episodes` + wrapper cache eviction)
```

## Closed campaigns (pointer)

| Campaign | Result |
|----------|--------|
| v0.1.44…v0.1.50 release chain | ✅ shipped; publish chain verified from `0.1.46` onward; `0.1.50` dogfooded |
| Audit-backlog wave (2026-10-04) | ✅ all 22 findings closed; W1–W6 + Wave A merged |
| Release closeout (2026-10-16) | ✅ ACT-399…ACT-412 landed |
| ADR-079 CI trust | ✅ ruleset live; stage-4 merge-block proof 2026-10-30 (#1229) |
| Dogfood follow-ups (2026-10-30) | ✅ #1224…#1229 |
| Harness / plans hygiene (2026-11-15) | ✅ pin 0.7.0, compact plans, single agent contract |

Full history: `plans/archive/2026-11-consolidation/` and
`plans/archive/2026-07-consolidation/completed-sprints/`.
