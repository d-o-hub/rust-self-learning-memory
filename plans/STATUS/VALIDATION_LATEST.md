# Validation Latest — 2026-12-29 (`v0.2.2` release + 0.2.3 development)

**Workspace**: `0.2.3` (post-release development bump) · **Released tag**: `v0.2.2`
(`9fc59aaa`, published 2026-12-29T00:37:36Z, 37 assets) · **Main baseline**: `9fc59aaa`
**Scope**: `v0.2.2` release and crates.io publication, the released-CLI dogfood that closed
the ACT-425 feature gap, the checkpoint-scoped handoff reference prototype (#1469) with its
recorded byte measurement, the backup staging-archive fix (#1485), and the `0.2.3`
development bump.
**Previous full record**: [`archive/2026/VALIDATION_2026-11-01.md`](archive/2026/VALIDATION_2026-11-01.md)

## `v0.2.2` release, crates.io chain and released-CLI dogfood — 2026-12-29

Release-drift issue #1472 drove this cycle; the release-preparation docs had already landed
in #1481, so the work below is what shipped *after* them.

| Check | Command / evidence | Result |
|-------|--------------------|--------|
| Tracker clear before tagging | `./scripts/check-release-blockers.sh` | ✅ no open PRs; only the self-maintaining `release-drift` issue excluded |
| Tag state | `git ls-remote --tags origin 'refs/tags/v0.2.2*'` | ✅ annotated `v0.2.2` (`9575ff4f`) peeling to `9fc59aaa` = `origin/main` |
| Main CI on the release commit | `./scripts/release-manager.sh status` | ✅ 0 pending, 0 failed gating runs on `9fc59aaa` |
| Ship | `./scripts/release-manager.sh ship --execute --skip-local-tests` | ✅ blocker gate + version docs + ci-check green, tag pushed; local Phase 1 skipped because the sandbox has no `cargo-nextest` and no OpenSSL dev headers, so the identical gates ran in CI on the same commit |
| Tag-time workflow | Release run 52354272132 | ⚠️ attempts 1–2 cancelled: `build-local-artifacts (aarch64-apple-darwin)` never acquired a `macos-15` hosted runner ("not acquired by Runner of type hosted", macOS arm64 capacity notice) |
| Tag-time workflow retry | same run, attempt 4 | ✅ all jobs green: five artifact builds, `build-global-artifacts`, `host`, `dispatch-publish`, `announce` |
| Published release | `gh release view v0.2.2` | ✅ published (not draft, not prerelease), 37 assets, generated notes non-empty |
| crates.io chain | sparse index per crate; `dispatch-publish` job | ✅ `do-memory-core`, `do-memory-storage-turso`, `do-memory-storage-redb`, `do-memory-mcp` all at `0.2.2` |
| Dogfooded asset | `do-memory-cli-x86_64-unknown-linux-gnu.tar.xz`, 5,621,724 B | ✅ `sha256:a3e3421f29d295e1700d33684033e96c0ba59cf9aabba64450b99644c69594a7` equals GitHub's published asset digest |
| Provenance | asset binary, `--version` | ✅ `do-memory-cli 0.2.2` |
| Capability probe (LESSON-098) | `storage --help`; `storage sync` present, durable SQLite sibling written | ✅ Turso handle compiled in — the feature gap that blocked the `v0.2.0` dogfood is closed |
| Shipped-CLI end-to-end | `DO_MEMORY_CLI=<asset> ./scripts/dogfood-coding-workflow.sh --skip-mcp --skip-harness --db /tmp/dogfood022/dogfood-022.db` | ✅ two consecutive runs, 22 passed / 0 failed each; episodes `39dc996c-5cb7-45cb-ba73-952266e159d2` and `6126e6f7-ee1c-458d-9992-d4e8d8e658dc` |
| Pattern parity | same run: `pattern list` vs `storage stats` | ✅ 2 patterns listed == `patterns.total_count` 2, with `episodes`/`patterns` tables present in the SQLite sibling |
| Drift after the tag | `./scripts/check-release-drift.sh` | ✅ `severity=clean`, 0 unreleased commits; the drift workflow closed #1472 |
| Development bump | this PR: workspace `0.2.3`, both lockfiles, trackers | ✅ `check-release-drift.sh` clean (workspace ahead of the tag); `check-docs-integrity.sh`, `check-changelog-headings.sh`, `check-loc.sh`, `validate-plans.sh --all`, `check-lockfile-sync.sh` green. `verify-release-state.sh --check-unreleased` is a *release-time* gate and reports the expected dev-bump mismatch until the next release-prep PR adds `## [0.2.3]` |

## Episode summaries, retention cleanup CLI/MCP/wrapper parity & discovery candidate window — 2026-11-24

| Check | Command | Result |
|-------|---------|--------|
| Core summary & retention persistence | `cargo nextest run -p do-memory-core --test episode_summary_persistence` | ✅ passed |
| Turso + wrapper capabilities & cache eviction | `cargo nextest run -p do-memory-storage-turso --test capability_attribution_test` | ✅ 10 passed |
| redb summary & cleanup capabilities | `cargo nextest run -p do-memory-storage-redb --test capability_attribution_test` | ✅ 6 passed |
| CLI `episode cleanup` unit & policy tests | `cargo nextest run -p do-memory-cli --lib cleanup` | ✅ 3 passed |
| MCP contract parity & lifecycle (`get_episode` summary + `cleanup_episodes`) | `cargo nextest run -p do-memory-mcp --test tool_contract_parity --test episode_lifecycle_test` | ✅ 21 passed |
| Adaptive discovery candidate window | `cargo test -p do-memory-examples --example adaptive_source_discovery` | ✅ 23 passed |
| LOC & plan validation | `./scripts/check-loc.sh`; `./scripts/validate-plans.sh --all`; `./scripts/check-docs-integrity.sh` | ✅ clean |
| Full workspace tests | `NEXTEST_EXPERIMENTAL_LIBTEST_JSON=1 cargo nextest run --all` | ✅ 4,474 passed; 149 skipped |
| Doctests | `cargo test --doc` | ✅ 230 passed; 5 ignored |
| Workspace Clippy | `./scripts/code-quality.sh clippy --workspace` | ✅ no warnings |
| Dependency gates | `do-harness verify --only lockfile-sync --strict`; `do-harness verify --only deny --strict` | ✅ both passed |
| CLI cleanup confirmation | `cleanup_is_preview_only_until_explicit_confirmation` in workspace suite | ✅ preview preserves episode; confirmation deletes it |
| Summary mirroring in single/batch synchronizer + CLI reconciliation | `cargo nextest run -p do-memory-core --test storage_sync`; `cargo nextest run -p do-memory-cli sync_storage_reconciles_episodes_between_backends` | ✅ 17 core sync tests and 2 CLI sync tests passed |
| End-to-end workflow dogfood | `cargo build -p do-memory-cli --features turso`; `./scripts/dogfood-coding-workflow.sh` | ✅ 25 passed; durable SQLite sibling and MCP handshake verified |
| MCP CRUD + direct SQLite inspection | MCP stdio `create_episode`/`get_episode`/`update_episode`/`delete_episode` against temporary SQLite DB; query `episodes` by id | ✅ create/read/update persisted across cold-cache restart; delete removed row |

## Adaptive source-discovery example (#1281) — 2026-11-17

| Check | Command | Result |
|-------|---------|--------|
| Lints (examples included) | `cargo clippy -p do-memory-examples --all-targets -- -D warnings` | ✅ clean |
| Example unit tests | `cargo test -p do-memory-examples --example adaptive_source_discovery` | ✅ 22 passed |
| End-to-end run | `./scripts/run-adaptive-discovery-example.sh` | ✅ 20 attempts seeded; expectations passed |
| Measured comparison | same runner, `report-recommend.json` | ✅ recall 0.33 → 0.87, precision 0.23 → 0.70, diversity 0.60 → 1.80, latency 3130 ms → 2560 ms, cost $0.0090 → $0.0140 |
| Restart check | `--phase verify --expect report-recommend.json` | ✅ fingerprint `56e59a953ba85e6f` identical across processes |
| Memory-harness replay | `replay-trace.sh` on an emitted trace | ✅ replayed through `do-memory-cli` |
| Fail-loud contract | rewrote a trace outcome to `in_progress` | ✅ replay rejected it |
| Post-merge dogfood | same runner from `main` @ `f02d81f9` | ✅ identical totals and fingerprint `56e59a953ba85e6f`; replay accepted, incomplete trace rejected |
| Formatting / size | `cargo fmt --all -- --check`; `./scripts/check-loc.sh` | ✅ clean; no file over 500 LOC |

Guide: [`../../docs/ADAPTIVE_SOURCE_DISCOVERY.md`](../../docs/ADAPTIVE_SOURCE_DISCOVERY.md).

## R-F2 opt-in OTLP tracing — 2026-11-17

| Check | Command | Result |
|-------|---------|--------|
| Feature compiles | `cargo check -p do-memory-core --features otel` | ✅ clean |
| Lints | `cargo clippy -p do-memory-core --all-targets --features otel-testing -- -D warnings` | ✅ clean |
| Zero-overhead / redaction / sampler / export | `cargo nextest run -p do-memory-core --features otel-testing -E 'test(observability)'` | ✅ 4 passed |
| Formatting | `cargo fmt --all -- --check` | ✅ clean |

Spike artifact: `plans/STATUS/spikes/R-F2-otel-2026-11-17.json`; decision record:
`plans/adr/ADR-084-Opt-In-OpenTelemetry-OTLP-Tracing.md`.

## ADR lifecycle closeout — 2026-11-16

| Check | Command | Result |
|-------|---------|--------|
| Attribution/ranking evidence | `cargo nextest run -p do-memory-core --test ranking_adaptation_e2e --test attribution_receipt_matrix --test attribution_feedback_restart --test attribution_property_tests` | ✅ 48 passed, 0 skipped |
| Turso capability truth | `cargo nextest run -p do-memory-storage-turso --test capability_attribution_test` | ✅ 8 passed |
| redb capability truth | `cargo nextest run -p do-memory-storage-redb --test capability_attribution_test` | ✅ 5 passed |
| ADR-060 suppression removal | `cargo check -p do-memory-mcp` | ✅ clean |
| Formatting | `cargo fmt --all -- --check` | ✅ clean |
| Plans / docs | `./scripts/validate-plans.sh --all`; `./scripts/check-docs-integrity.sh` | ✅ green; tracker drift 0 |
| ACT-404 revalidation | `cargo tree --locked -i rustls`; `cargo tree --locked -i lru@0.9.0`; `cargo tree --locked -i lru@0.12.5`; scratch `libsql 0.10.0` tree | ✅ no chain moved; no bump justified |

## Release evidence — v0.1.50

| Artifact | Evidence |
|----------|----------|
| Tag | `v0.1.50` → `0fe1b89d`, pushed by `release-manager.sh ship --execute` |
| Release workflow | run `43829111481` — preflight, plan, all five build targets, host, SBOMs, attestations and publish all succeeded |
| GitHub Release | published 2026-11-16T08:45:18Z, **37 assets**, not a draft, not a prerelease; body contains `## Release Notes` from `parse-changelog` |
| crates.io | `do-memory-core`, `do-memory-storage-redb`, `do-memory-storage-turso`, `do-memory-mcp` all report `0.1.50` in version membership |
| Publish workflow | run `43833847807` green; `Verify publish landed` in the publishing jobs |
| Released-CLI dogfood | asset `do-memory-cli-x86_64-unknown-linux-gnu.tar.xz` digest `ea2da8eddec492f04211cf598449a0dfdda64646f06880cb6495999344d4087d` matched `sha256sum`; `--version` = `0.1.50` |
| Dogfood database | fresh `/tmp/opencode/dogfood-0.1.50/memory.redb`; episode `e982decc-1618-4965-ba74-0e7b547bc975`, 3 successful steps, outcome `success` |
| Cross-process parity | fresh processes: `episode list` = 1, `pattern list` = 2, `pattern search "release dogfood"` = 2, `storage stats.patterns.total_count` = 2 → `2 == 2` |

No mismatch blocked closeout. The release notes were generated, not empty.

## Post-release bump checks

| Check | Command | Result |
|-------|---------|--------|
| Workspace version | `cargo metadata --format-version 1` | ✅ all 9 packages at `0.1.51` |
| Lockfiles | `./scripts/check-lockfile-sync.sh` | ✅ root and fuzz locks satisfy their manifests; `libsql` single-version holds in both |
| Release drift | `./scripts/check-release-drift.sh` | ✅ workspace `0.1.51` ahead of tag `v0.1.50`; `severity=clean` |
| Plan hygiene | `./scripts/validate-plans.sh --all` | ✅ `dated_root=0`, `cargo=0.1.51 tag=0.1.50` |
| Docs integrity | `./scripts/check-docs-integrity.sh` | ✅ links, scripts, version consistency, fail-closed contract |
| Changelog headings | `./scripts/check-changelog-headings.sh` | ✅ unique, ordered, one `Unreleased` section |
| Harness | `do-harness verify --set verification --strict --record` | ✅ 23/23 sensors; `status --set verification` green |

## Earlier verification (2026-11-15)

Plans compaction, the single agent contract, the harness `0.7.0` doctrine and the R-F
backlog truth were verified in that change: `validate-plans.sh --all`,
`check-docs-integrity.sh`, `validate-gate-contract.sh --ci-parity`, 31 harness contract
cases, 17 spike artifacts, and 23/23 verification sensors. Full history:
[`archive/2026/`](archive/2026/).

## Method

- Release claims come from the tag, the workflow run, the GitHub Release object and the
  crates.io version-membership API — not from the release job's green conclusion alone.
- Dogfood uses the published asset from this tag, never a local build.
- A version bump is not a release: `0.1.51` stays a development version until its own
  release-prep PR and `ship`.
