# Complete Coding Workflow

The end-to-end, best-practice workflow for any change in this repository —
feature, fix, refactor, docs, CI. `AGENTS.md` is the entrypoint; this file is the
detail. Each step states the command, the evidence it must produce, and the
skill that owns it.

> Scope: the workflow below is the *how*. The *must never break* rules are in
> [`AGENTS.md#core-invariants-never-break`](../AGENTS.md#core-invariants-never-break);
> the command inventory is in [`AGENTS.md#quick-reference`](../AGENTS.md#quick-reference).

---

## 0. Prime

1. Refresh `origin/main` **before anything else**: `do-harness sync --format json`
   (fast-forwards a clean, strictly-behind `main`; fallback `git fetch origin`
   when the binary is unavailable). Record the fetched base SHA. A failed fetch
   is a blocked start, not a reason to reuse an old base — and a base of unknown
   age is never an acceptable starting point for planning, branching, or editing.
2. Read `AGENTS.md` (auto-loaded) and route the work through
   [`.agents/skills/skill-rules.json`](../.agents/skills/skill-rules.json); when a
   skill matches, read its `SKILL.md` **before** acting.
3. Read the live trackers: [`plans/ROADMAPS/ROADMAP_ACTIVE.md`](../plans/ROADMAPS/ROADMAP_ACTIVE.md),
   [`plans/STATUS/CURRENT.md`](../plans/STATUS/CURRENT.md).
4. Check [`plans/adr/`](../plans/adr/) for decisions that constrain the change.
5. If the harness is unfamiliar or stale: `do-harness doctor` (see
   [`AGENTS.md#dev-harness-do-harness`](../AGENTS.md#dev-harness-do-harness)).

**Evidence:** the fetched base SHA (in the PR body), the skill(s) you will use,
the ADR(s) that apply, the issue/ask that scopes the work.

**Why step 1 is first:** work built on a stale base is invisible until the PR
opens — a branch created five merges ago replays cleanly in isolation and then
needs conflict surgery against the tip, and a rescued diff stops applying
altogether (`git apply --check` fails, reverse-apply fails too). Three such
branches were stranded in one session (LESSON-093).

## 1. Scope and acceptance criteria

- Turn the ask into 2–5 **verifiable acceptance criteria** (observable
  behaviour, not "code changed").
- One atomic change per PR; split when the change has independent parts.
- 3+ steps or cross-crate work → plan with the `goap-agent` skill; parallelizable
  slices → `agent-coordination`.

**Evidence:** acceptance criteria written down (issue/PR body), plan or GOAP
decomposition for non-trivial work.

## 2. Branch and worktree hygiene

- `main` is protected: **never** commit or push to it; always a branch, and a
  dedicated worktree for parallel work:
  `git worktree add -b <branch> ../worktrees/<name> origin/main`.
- Keep local `main` fast-forwarded (`git pull --ff-only`) before branching.
- Remove worktrees and stale branches once the PR merges.

**Evidence:** branch name in conventional style (`feat/…`, `fix/…`, `docs/…`,
`ci/…`, `chore/…`).

## 3. Research before editing

- Read 3+ existing files in the touched area and **reuse the existing pattern**;
  do not introduce a second convention.
- Changing an exported symbol → run `xd://lsp` **references** first.
- External APIs / GitHub features / crates → confirm against **official docs**
  (and record the source in the PR body); never rely on memory.
- Tooling: `find` for unknown locations, `grep` for known symbols, `glob` for
  paths. See [`AGENTS.md#tool-selection-enforcement`](../AGENTS.md#tool-selection-enforcement).

**Evidence:** the pattern you copied, the references you checked, the docs/source
you cite.

## 4. Design

- Boring over clever; no speculative abstraction; delete dead weight.
- Compiled code: no avoidable allocation, copying, or computation.
- Files ≤ 500 LOC; split modules rather than grow them (this repo enforces the
  ceiling in CI).
- Architectural decisions → ADR in `plans/adr/` (before or with the change).
- Post-release and API contracts → update the owning ADR's follow-up section.

**Evidence:** the decision record (ADR or PR body section) and the invariants the
design preserves.

## 5. Implement

- Small, atomic, conventional commits (`feat(module): …`, `fix(module): …`) —
  one logical change per commit, message describes exactly what changed.
- Tests follow [`agent_docs/running_tests.md`](running_tests.md): `#[tokio::test]`
  for async, AAA structure, deterministic and isolated, full-suite safe.
- Test only what carries risk: behaviour, boundaries, invariants, transitions,
  precedence, error paths. No wiring/copy/echo tests, no tautologies.
- A bug fix starts with a reproducer that fails before the fix.

**Evidence:** the diff, the new/updated tests, and the reproducer for fixes.

## 6. Verify locally (do not skip)

- Run the **specific** path you changed (`cargo nextest run -p <crate>`,
  `--test <target>`, the binary/CLI/web surface) and observe the result — tests
  alone are not proof.
- Then the full gate set in [`AGENTS.md#required-checks-before-commit`](../AGENTS.md#required-checks-before-commit):

  ```bash
  do-harness verify --set feedback                     # cheap edit loop
  do-harness verify --set verification --strict --record  # full pre-completion contract
  do-harness status --set verification                 # confirm green local evidence boundary
  git status                          # everything intended is staged
  ```

- Name the tier of any green you report. `feedback` is an edit loop, `verification`
  is the completion contract, and a **diagnostic** (`harness-check.sh arch`,
  `harness-check.sh security`, `quality-gates.sh`) inspects one property and is not a
  merge verdict. `scripts/harness-check.sh` adds no checks of its own: its sensor names
  delegate to `do-harness verify --only <sensor> --strict` and `all` runs the
  verification set, so exit `2` from it means the check never ran (CLI or tool absent) —
  a blocked result, never a pass (issue #1246; pinned by `scripts/test-harness-entrypoint.sh`).

- Dogfood the product when the change touches the CLI, storage, MCP surface, or a
  skill: `./scripts/dogfood-coding-workflow.sh` (add `--quick` to build debug
  binaries, `--skip-mcp`/`--skip-harness` for a narrower run). It creates a real
  episode, logs steps, completes it, checks cross-process pattern/storage parity,
  reads the durable SQLite sibling, exercises tags/journal, and handshakes the MCP
  server. A red dogfood run is a finding to fix, not a flaky test to rerun.
- On a loaded machine, the full `test` sensor can starve the CLI-wave e2e tests
  (`e2e-tests::cli_workflows::test_pattern_discovery`) past the `ci` profile cap
  while `quality_gate_pattern_accuracy` compiles a nested crate. Re-run
  `do-harness verify --only test --strict` once the machine is idle before treating
  that timeout as a regression (LESSON-028).

- CI is the second pair of eyes, not the first: reproduce CI's exact command
  (toolchain, feature set) when a gate disagrees with local results.
- The harness CLI is part of what is being verified, so it is verified too:
  `harness-compat` (`./scripts/check-do-harness-compat.sh`) pins the binary in
  `scripts/do-harness-version.txt`, requires every routing doc to state that same
  number, and checks the flags this file documents actually exist on the installed
  binary; `harness-doctrine` (`./scripts/check-do-harness-doctrine.sh`) proves the
  exit-code and JSON contract on fixture sensors in a temp root. Both are in the
  `verification` set, so they are already in the run above. An upgrade is a deliberate
  change: `./scripts/check-do-harness-compat.sh --bin <new binary> --expect-version
  <x.y.z>`, and only raise the pin once that is green (LESSON-063 — a documented
  invocation nobody ever executed is a phantom affordance).
- Changing a skill or `plans/GATE_CONTRACT.md`? Also run
  `./scripts/run-evals.sh --fixtures` and
  `./scripts/validate-gate-contract.sh --ci-parity` locally — the Skill Evals
  workflow enforces both on PRs.
- Two eval traps (LESSON-058): `run-evals.sh --changed` diffs
  `origin/main...HEAD`, so **uncommitted** skill edits are silently excluded and a
  local green run can be vacuous — pass the skill name explicitly while iterating
  (`./scripts/run-evals.sh <skill>`). And a "does not teach X" fixture written as
  `! rg -q 'X'` is **presence-only**: adding the prohibition in prose ("never run
  `gh release create`") reddens it. Write it as require-the-canonical-command **and**
  reject unguarded mentions:
  `rg -q '<canonical command>' SKILL.md && ! (rg -n 'X' SKILL.md | rg -vi 'never|no t|do not|don.t|avoid|forbid|instead')`.

**Evidence:** command + observed output (counts, exit codes) recorded in the PR
body. "Should pass" is not evidence.

## 7. Document

- User-visible behaviour → `CHANGELOG.md` (Keep a Changelog sections, issue
  references).
- Docs that name behaviour → update the docs (`agent_docs/`, `docs/`, ADRs).
- Sprint/priority changes → the trackers together:
  `plans/ROADMAPS/ROADMAP_ACTIVE.md`, `plans/STATUS/CURRENT.md`,
  `plans/GOAP_STATE.md`, `GOALS.md`, `ACTIONS.md`.
- New public types → re-export from `lib.rs`; URLs in docs wrapped in `<…>`.

**Evidence:** docs diff; `./scripts/check-docs-integrity.sh` passes.

## 8. Open the PR and validate the health check

- Follow [`agent_docs/git_workflow.md`](git_workflow.md) for commit/branch rules.
- Run the readiness gate before declaring anything ready:

  ```bash
  ./scripts/check-pr-readiness.sh <PR>       # merge state + CI + comments
  gh pr checks <PR> --required --watch       # `ci-poll` skill: block until terminal
  ```

- The checks that matter: `mergeable=MERGEABLE`, `mergeStateStatus=CLEAN`,
  required checks terminal and green, **every** comment (human and bot —
  Codacy/Codecov included) addressed or waived with evidence on the thread.
- Coverage finding you are waiving? Classify it with the `coverage-waivers` skill,
  reply on the thread, and pass `--accept-codecov-waiver` to the merge command.
  Know what the readiness script's `⚠️ Codecov reports missing coverage` line can and
  cannot do: `check-pr-readiness.sh:107` derives it from **`codecov[bot]` comments
  only**, so answering the thread never clears it — and once every other gate is
  `✅ READY`, `:207-211` converts it into a counted issue with exit 1
  (`Verdict: ⚠️ CODECOV FEEDBACK`). The two legitimate ways forward are a later head
  that Codecov reports as "All modified and coverable lines are covered by tests",
  or `merge-pr.sh --accept-codecov-waiver`, which relaxes exactly this heuristic
  and nothing else — it proceeds only when the residual `⚠️`/`❌` set, after the
  Codecov family and the aggregate count line are removed, is empty, and every hard
  gate is re-checked against the live head. That guard had been unreachable before
  its fix (LESSON-082), so verify it fires rather than assuming the flag is wired up.
  Editing the heuristic to go quiet is a gate bypass.
- Skill: `.agents/skills/pr-readiness/SKILL.md` (supersedes the short summary in
  [`AGENTS.md#pr-health-check`](../AGENTS.md#pr-health-check)).

**Evidence:** readiness output + a reply on each addressed thread.

## 9. Adversarial review of risky changes

For security-relevant, concurrency, release-pipeline, storage, or otherwise
risky changes, get an **independent** opinion before merge:

- `reviewer` / `security-reviewer` subagents on the final diff, or the
  `analysis-swarm` skill for competing designs.
- Treat agent findings as claims: verify each with primary evidence (source,
  empirical command) before acting; refuting a finding with evidence is a valid
  outcome, and the evidence goes in the PR. The same discipline applies to
  *spec* prose: check a test against the production path it pins, not against
  the issue text that asked for it — LESSON-075 had a tracker demanding a
  `(updated_at, episode_id)` cursor while `episodes/query.rs` orders by
  `modified_at_ms`, so "fixing" the test to the tracker would have
  desynchronised it from the code.
- Apply accepted findings, re-run the gates, then merge.

**Evidence:** findings list (severity, location), disposition per finding, and
the re-run gate output.

## 10. Merge (gated)

```bash
./scripts/merge-pr.sh <PR> --execute     # readiness gate + independent re-check
```

- **Merge as soon as the gate is green.** When every required check and Codacy pass,
  `mergeable=MERGEABLE`, `mergeStateStatus=CLEAN`, and comments are addressed, run the
  command above; do not stop at "ready to merge" and wait for a separate prompt. A red
  or pending check means wait/fix — never bypass it.
- Never `--admin`, never force, never bypass a red check. Never send
  `bypass_rules=true` to the merge API either.
- **The method is `squash`, not `merge`.** Ruleset `main-protection` carries an active
  `required_linear_history`, so GitHub refuses a merge commit — but it refuses it *while
  executing* an asynchronous request, which is why the failure surfaces as
  `Repository rule violations found / This branch must not contain merge commits` on the
  returned uuid long after `✅ Gates passed`. `merge-pr.sh` therefore refuses
  `--method merge` outright (exit 2, before any API call) and advertises only
  `squash|rebase`; `rebase` is linear too yet drops the merge commits that
  `update_method=merge` puts on a `BEHIND` branch, so it is only safe once you have
  confirmed the branch has none (LESSON-081).
  The `merge-method` sensor (`scripts/check-merge-method.sh`, in the
  `verification` set) checks this statically against `merge-pr.sh` — default
  method, the refusal, the async path and its head pin, and the absence of any
  bypass — and, when a token is present, against the live ruleset, so it fails
  before a merge is attempted rather than on the uuid.
- **A stacked PR cannot use the two endpoints this workflow otherwise assumes.**
  `update-branch` answers `403 Updating a stacked PR's branch via this endpoint is not
  supported` and `gh pr edit --base` refuses while the PR is in a stack; discover
  membership and order with `GET /repos/{owner}/{repo}/stacks` (the `stack.number` on a PR
  is the stack's number, not a PR). Bring such a branch up to date with git — back up the
  local tip, prove the remote supersedes it with `git range-diff`, reset, merge `main`,
  push — then merge through `merge-pr.sh`, which falls back to
  `PUT /pulls/{n}/merge-async` pinned to the verified head (LESSON-081, LESSON-082).
- "The request returned 202/`pending`" is not merged. Poll the uuid and confirm
  `state`/`mergedAt`; a `failed` status there is a ruleset rejection, not CI noise.
- After merge: delete the branch/worktree, sync local `main`.

**Evidence:** the landing commit SHA (a squash commit on `main`) and a clean
`check-pr-readiness.sh` run on the merged head.

## 11. Release (when drift or intent demands it)

- One path only: `.agents/skills/release-guard/SKILL.md` +
  `./scripts/release-manager.sh ship --execute`; the tag push builds and
  publishes the GitHub Release (`release.yml`, draft-first + attested).
- Empty tracker first: `./scripts/check-release-blockers.sh` runs at the head of
  `ship` and again before `publish` pushes the tag, so every open pull request
  and every open issue must be merged or explicitly closed beforehand. It is a
  list of work, not a warning to re-read — and it deliberately has no bypass
  flag, with the auto-maintained `release-drift` issue excluded by label so the
  gate cannot deadlock on its own bookkeeping.
- Drift detected (`version_not_advanced`, `commit_limit`, `age_limit`) →
  `.agents/skills/release-cadence-manager/SKILL.md` +
  `./scripts/release-cadence-manager.sh`.
- After the tag: post-release workspace bump PR, then verify the release notes
  and artifacts (`gh release view`).

**Evidence:** shipped tag, release URL/notes, drift issue state, bump PR.

## 12. Cleanup and record

Cleanup starts at the merge, not at the end of the sprint. **As soon as a PR reads
`MERGED`, remove its worktree and delete its branch — same session, no prompt.**
A merged PR whose worktree is still on disk is unfinished work, and it is exactly
how a stale worktree gets reused for the next branch (LESSON-094).

```bash
gh pr view <n> --json state,mergedAt      # MERGED is the only signal that counts
git worktree remove ../wt-<slug>          # clean tree removes with no flag
git branch -D <branch>                    # already squashed into main by the merge
git worktree prune
git worktree list                         # must show main (plus still-open PRs) only
```

Do **not** gate this on `git merge-base --is-ancestor` or `git rev-list --count
main..branch`: a squash merge leaves the branch tip outside `main`'s history, so
both report "unmerged" for fully shipped work, and `--force` on that false signal
either discards work or removes nothing (LESSON-094). `git worktree remove
--force` is only for a tree you have proved is reproducible (`git diff --stat
origin/main...HEAD` empty or every hunk already on `main`) — and after a merge,
that diff shows the change because it landed, so read the PR state instead.

- Remove scaffolds, throwaway scripts, temporary files; prefer
  `./scripts/clean-artifacts.sh` for disk (see [`disk_hygiene.md`](disk_hygiene.md)).
- Record non-obvious friction as a LESSON in [`LESSONS.md`](LESSONS.md) and, when
  it is a recurring class, extend the owning skill or harness sensor (protocol:
  [`.agents/skills/harness/SKILL.md` § Steering Loop](../.agents/skills/harness/SKILL.md)).
- Update the status trackers if the sprint scope changed.

**Evidence:** clean `git status`, `git worktree list` without the merged branch,
tracker/LESSONS diff where applicable.

---

## When blocked

Stop and report — do not silently narrow the task:

1. State the exact missing input or failing precondition, and what you already
   tried (commands + observed output).
2. If it can be unblocked by another party, say precisely what they must do.
3. Keep everything reachable complete and committed; never leave half-finished
   scaffolds behind.

## Definition of done

- [ ] Acceptance criteria demonstrably met (evidence, not assertions).
- [ ] All gates in `AGENTS.md#required-checks-before-commit` pass locally.
- [ ] CI green on the PR head; all review/bot comments addressed or waived with evidence.
- [ ] Docs/CHANGELOG/trackers updated where behaviour or priority changed.
- [ ] Merged via `merge-pr.sh`; branch and worktree cleaned up.
- [ ] For releases: shipped via `release-guard`, release verified, drift resolved.

## References

- `AGENTS.md` — invariants, gates, routing, release rules.
- `agent_docs/running_tests.md` — test/validation commands and coverage.
- `agent_docs/git_workflow.md` — commits, branches, PRs.
- `agent_docs/ci_guidance.md` — CI parity and troubleshooting.
- `agent_docs/github_actions_patterns.md` — workflow patterns, CI optimization,
  publish pipeline.
- `agent_docs/common_friction_points.md`, `agent_docs/LESSONS.md` — failure
  patterns to avoid.
- `.agents/skills/` — one skill per recurring operation (`build-rust`,
  `code-quality`, `test-runner`, `pr-readiness`, `release-guard`, `harness`,
  `goap-agent`, `agent-coordination`, …).
