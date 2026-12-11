# Active Development Roadmap

**Last Updated**: 2026-12-10
**Released Version**: v0.2.0 (`725136fe`, GitHub Release 2026-12-09T20:05:31Z, 37 assets; all
four registered crates verified at `0.2.0` on crates.io)
**Workspace Version**: 0.2.1 (post-release development bump)
**Branch**: `main` @ `725136fe`
**Open PRs / issues**: `gh pr list` / `gh issue list` are the live sources; only this
post-release bump PR was open when it was written

## Active forward work

| Priority | Area | Item | Acceptance | Status |
|----------|------|------|------------|--------|
| P1 | Security | Track the four upstream-blocked advisory families; re-test only when a pinning chain moves | `cargo tree` on both graphs proves the chain moved; no no-op bump PR | ⏸ upstream (ACT-404) |
| P2 | Governance | ADR-080 / ADR-081 / ADR-082 lifecycle acceptance | maintainer flips `Proposed` → `Accepted` with recorded evidence | ✅ 2026-11-16 |
| P2 | Harness | Keep the pin, prose, gate contract and skill-evals matrix on one measured version | both probes green against the published binary | ✅ `v0.10.0` (newest upstream release) |
| P2 | Product | External-consumer example: episodic memory drives adaptive web/source discovery (#1281 + candidate window) | deterministic fixture run + restart fingerprint + self-checking expectations | ✅ 2026-11-24 |
| P2 | Product | Durable `EpisodeSummary` & retention cleanup (`WG-075`) across core, Turso/redb/wrappers, sync, CLI, and MCP | summaries round-trip and sync; `episode cleanup` CLI and `cleanup_episodes` MCP tool verified | ✅ 2026-11-24 |
| P1 | Release | Released-CLI dogfood for `v0.2.0` — published assets were redb-only (no Turso backend, no embedding provider), so durability/parity could not be verified | package-local dist config builds `do-memory-cli` with `full`; a `dist build` artifact passes the dogfood, and the published asset repeats at the next release | ✅ fixed 2026-12-11 (ACT-425); `v0.2.0` assets stay immutable |
| P3 | Release | `v0.2.0` shipped; bump the workspace to `0.2.1` in the post-release PR | release + publish chains green; four crates at `0.2.0` | ✅ 2026-12-09 |
| P3 | Plans | Keep this active set compact; archive completed waves | `validate-plans.sh --all` green; dated root files ≤5 | ✅ 2026-11-24 |

## Gated product backlog (R-F)

The 2026-07-20 register is archived; its completed tracks are evidence, not backlog.
The authoritative gate is
`plans/STATUS/spikes/R-F-product-backlog-2026-11-15.json`, which holds R-F1 and
R-F3…R-F7 at `NO-GO` for this cycle. R-F2 was promoted only after the measured
spike `plans/STATUS/spikes/R-F2-otel-2026-11-17.json` passed its pre-approved
thresholds and named an owner, an ADR, and a release slot.
An item moves back into "active forward work" only on the same evidence.

| ID | Epic | Status | Gate / next evidence |
|----|------|--------|----------------------|
| R-F1 | Distributed sync via Turso embedded replicas | ⏸ `NO-GO` | needs R-F3 tenant partition + transport ADR |
| R-F2 | OpenTelemetry / OTLP tracing | ✅ shipped | ADR-084; `otel` feature pinned to `opentelemetry` 0.33.x, inert unless configured |
| R-F3 | Multi-tenancy (`tenant_id`, `CacheKey`) | ⏸ `NO-GO` | schema + cache-key ADR; four-PR estimate in the archived register |
| R-F4 | Portable SIMD cosine | ⏸ `NO-GO` | `std::simd` is still nightly-only; keep the 8-way unrolled auto-vectorized loop |
| R-F5 | Episode versioning / retention | ⏸ `NO-GO` (versioning) | retention cleanup (`WG-075`) shipped across storage/CLI/MCP; multi-version episode schema remains gated |
| R-F6 | Mixture-of-Experts embedding routing | ⏸ `NO-GO` | ADR above ADR-077 exact-provider model; no silent substitution |
| R-F7 | Federated HDC | ⏸ `NO-GO` | depends on R-F1 + R-F3; highest complexity |
| R-F8 | CLI relationship panel | ✅ shipped | #893 |
| R-F9 | HNSW persistence + capacity eviction | ✅ shipped | #893 |
| R-F10 | crates.io trusted publishing (OIDC) | ✅ shipped | ADR-078; four publishers, `v*` environment, no token |

## Standing product decisions (do not reopen casually)

| Topic | Decision |
|-------|----------|
| Agent code execution | **Fail-closed**; Wasmtime/WASI **NO-GO** |
| Batch MCP tools | Explicitly deferred |
| Release creation | Automated only: `release-manager.sh ship` → tag → `release.yml` |
| Serialization | Postcard required; no internally-tagged enums on stored types |
| ADR-075 durable complete | All-or-nothing; backend failures are hard errors |
| ADR-076 pattern list | Empty diagnostics in human mode; JSON/YAML machine-stable |
| Spike promotion | A `GO` artifact is approval to implement, not evidence that code exists |

## Next release checklist (when scheduled)

1. Confirm cadence and a clean tracker: `./scripts/check-release-drift.sh`,
   `./scripts/check-release-blockers.sh`.
2. Confirm `dist-workspace.toml` builds `do-memory-cli` with `turso` and the embedding
   features; the `v0.2.0` assets shipped with the CLI's default `redb` feature only.
3. Land the release-prep PR: CHANGELOG `## [0.2.1]`, `Released Version` docs, version
   references.
4. `./scripts/release-manager.sh ship --execute` (never `gh release create`).
5. Dogfood the exact released CLI artifact and record the digest/version/parity in
   `STATUS/VALIDATION_LATEST.md`.
6. Bump the workspace to `0.2.2` in a follow-up PR.

## History

Completed sprint tables were archived on 2026-11-15 and are not re-expanded here
(ADR-039). See `plans/archive/2026-11-consolidation/` and `plans/STATUS/archive/2026/`.
The long-term vision remains `ROADMAP_V030_VISION.md`; it is aspirational and does not
commit sprint work.
