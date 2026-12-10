# GOAP Goals Index

- **Last Updated**: 2026-12-10
- **Workspace**: `0.2.1` (post-release bump) · **Latest published tag**: `v0.2.0` (`725136fe`)
- **Status**: post-`v0.2.0` development (`0.2.1`). The released-CLI dist feature fix is the
  only open code-side goal; `gh pr list` / `gh issue list` are the live tracker sources.
  Remaining: upstream-blocked advisories (ACT-404).
- **Plan**: `ACTIONS.md` + `ROADMAPS/ROADMAP_ACTIVE.md`
- **Archive**: `plans/archive/2026-11-consolidation/`

## Active goals (2026-12-10)

| Goal | Priority | Acceptance | Status |
|------|----------|------------|--------|
| G-C1 one measured harness version across binary, pin, prose, gate contract and CI matrix | P2 | both probes green against published 0.10.0 | ✅ 2026-11-15 |
| G-C2 compact active plans; archive completed registers and stale trackers | P3 | `validate-plans.sh --all` green; dated root files ≤5 | ✅ 2026-11-15 |
| G-C3 single agent contract | P3 | `.jules/` and `GEMINI.md` removed; CI no longer lists them | ✅ 2026-11-15 |
| G-C4 keep the product backlog honest | P2 | authoritative R-F artifact is schema-valid and `NO-GO` | ✅ 2026-11-15 |
| G-C5 clear upstream dependency advisories when (and only when) the chains move | P1 | `cargo tree` proves the move; no no-op bump | ⏸ upstream |
| G-C6 accept ADR-080 / ADR-081 (and ADR-082) | P2 | maintainer lifecycle decision recorded with test evidence | ✅ 2026-11-16 |
| G-C7 ship and dogfood `v0.1.50`, then bump the workspace | P0 | release + publish green, four crates on crates.io, CLI dogfood, `0.1.51` bump | ✅ 2026-11-16 |
| G-C9 ship `v0.2.0` and dogfood the released CLI | P0 | release + publish green, four crates on crates.io, released-CLI dogfood | ⛔ shipped 2026-12-09; dogfood blocked (redb-only assets), fix tracked as ACT-425 |
| G-C8 end-to-end episode summary persistence & retention cleanup across storage, wrappers, sync, CLI, and MCP | P2 | `episode_summary_persistence`, `capability_attribution_test`, CLI `cleanup`, and MCP `tool_contract_parity` / `episode_lifecycle_test` pass | ✅ 2026-11-24 |

## Completed goals (pointer)

All earlier G-A / G-B / Wave A goals are recorded in the archived registers and in
`plans/STATUS/archive/2026/`. The high-level outcome:

| Series | Outcome |
|--------|---------|
| Audit-backlog wave (2026-10-04) | 22 findings closed; W1–W6 + Wave A merged |
| Release closeout (2026-10-16) | publish guard, readiness ordering, schema sensor, ADR-079 stage 4 |
| Dogfood follow-ups (2026-10-30) | `storage stats` pattern count, context sub-signal budget, lockfile hygiene, toolchain pin |
| Release chain | `v0.1.44` … `v0.1.49` shipped; crates.io publish verified for the registered crates |
| Feature work | R-F8/R-F9/R-F10 shipped; R-F1…R-F7 gated `NO-GO` |

Do not re-list completed W/G tables here. Add a new goal only with an owner, an
acceptance command, and a place in the roadmap.
