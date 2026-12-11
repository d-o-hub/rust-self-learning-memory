# GOAP State Snapshot

- **Last Updated**: 2026-12-10
- **Version**: workspace `0.2.1` (post-release bump; latest published tag `v0.2.0`,
  `725136fe`, GitHub Release published 2026-12-09T20:05:31Z)
- **Branch**: `main` @ `725136fe` (post-release `0.2.1` development)
- **Open PRs / issues**: live sources `gh pr list --state open` / `gh issue list --state open`;
  Dependabot group PRs may be open
- **Active plan**: post-`v0.2.0` closeout. Durable `EpisodeSummary`
  persistence and policy-driven episode retention cleanup (`WG-075`) are wired across
  `do-memory-core`, `TursoStorage` (plus `ResilientStorage` and `CachedTursoStorage`),
  `RedbStorage`, `StorageSynchronizer`, `do-memory-cli` (`episode view`, `episode cleanup`,
  `storage sync`), and `do-memory-mcp` (`get_episode`, `cleanup_episodes`), alongside the
  adaptive-discovery candidate window expansion (`max(limit * 4, 64)`). Open items are the
  released-CLI dist feature fix (the `v0.2.0` assets are redb-only, so the mandatory dogfood
  could not pass) and the upstream-blocked Dependabot advisory set (ACT-404).
- **Register**: [`STATUS/GAP_ANALYSIS_LATEST.md`](STATUS/GAP_ANALYSIS_LATEST.md)
- **Release**: `v0.2.0` shipped and reached crates.io (core, redb, turso, mcp); the released
  CLI dogfood is blocked until the dist build enables the non-default features. Next release
  is not scheduled.
- **Harness**: pin `v0.10.0` (newest upstream release), measured green; both probes and the
  compat contract pass. The `test` sensor declares `timeout = 1200` because the suite needs
  ~10-11 minutes locally.
- **Archive**: `plans/archive/2026-11-consolidation/`

---

## Next queue

- **Release**: no tag planned. The shipped CLI must first be built with `turso` and the
  embedding features (the `v0.2.0` asset was not). When cadence or a feature justifies it,
  run `release-guard` + `./scripts/release-manager.sh ship --execute`; released-CLI dogfood
  remains mandatory.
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
released_cli_dogfood               = false  (0.2.0 digest matched, --version 0.2.0, but the binary is redb-only; dist feature fix outstanding)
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
