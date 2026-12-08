---
name: git-worktree-manager
description: "Manage git worktrees for efficient multi-branch development. Use when creating worktrees for feature branches, organizing worktree directories, cleaning up unused worktrees, or implementing worktree-based workflows."
---

# Git Worktree Manager

Manage git worktrees to enable parallel multi-branch development while keeping the main working directory clean.

## Recommended Directory Structure

```
project/
├── main-repo/          # Main working directory
└── worktrees/          # All worktrees here
    ├── feature/name/
    ├── bugfix/name/
    └── experiment/name/
```

## Core Commands

### Create Worktree

**Precondition — refresh first.** Never branch from a local `main` of unknown
age. Run `do-harness sync --format json` (fallback `git fetch origin`), then base
the new worktree on the fetched `origin/main`. Worktrees share one object
database and one set of refs, so a worktree created before the fetch is stale
for every later command too. Record the base SHA in the PR body.

```bash
do-harness sync --format json
git worktree add -b feature/new ../worktrees/new-feature origin/main
```

```bash
# From existing branch (rebase or merge origin/main before opening a PR)
git worktree add ../worktrees/feature-name feature-branch

# Create new branch
git worktree add -b feature/new ../worktrees/new-feature

# Detached HEAD (specific commit)
git worktree add ../worktrees/temp HEAD~5
```

### List Worktrees
```bash
git worktree list
git worktree list --porcelain  # Machine-readable
```

### Remove Worktree
```bash
git worktree remove ../worktrees/name        # Safe (clean only)
git worktree remove --force ../worktrees/name  # Force removal
git worktree prune                           # Clean administrative data
```

### Lock/Unlock
```bash
git worktree lock ../worktrees/name    # Prevent operations
git worktree unlock ../worktrees/name
```

## Workflow Patterns

### Feature Development
```bash
git worktree add -b feature/new ../worktrees/feature/new
cd ../worktrees/feature/new
# ... develop ...
cargo test  # Test in isolation
git push
cd /path/to/main && git merge feature/new
git worktree remove ../worktrees/feature/new
```

### Parallel Testing
```bash
for branch in feature/a feature/b; do
  git worktree add ../worktrees/$branch $branch
  cd ../worktrees/$branch && cargo test &
done
wait
```

### Code Review
```bash
git worktree add ../worktrees/review/pr-123 origin/pr-123
cd ../worktrees/review/pr-123
cargo test
git worktree remove ../worktrees/review/pr-123
```

## Cleanup Is Mandatory on Merge, and Decided by PR State Not Ancestry

**The moment a PR reads `MERGED`, remove its worktree and delete its branch in the
same session, without waiting to be asked.** A merged PR whose worktree is still on
disk is unfinished work: it wastes GBs and it is how the next branch gets created on
top of stale state.

```bash
gh pr view <n> --json state,mergedAt   # MERGED is the only signal that counts
git worktree remove ../wt-<slug>
git branch -D <branch>
git worktree prune
```

A squash-merged PR leaves its branch tip **not** an ancestor of `main`, so
`git merge-base --is-ancestor` is false and `git rev-list --count main..branch`
stays nonzero for work that is fully shipped. Both checks read as "unmerged", and
a worktree removed on that signal either refuses (`contains modified or untracked
files`) or, forced, discards work you believed was landed (LESSON-094). Decide from
the PR: `gh pr view <n> --json state,mergedAt` -> `MERGED` means the worktree is
done regardless of what the graph says. Prove the branch added nothing before
`git worktree remove --force`: `git diff --stat origin/main...HEAD` empty (or every
hunk present on `main` under another commit) is the evidence, and a non-empty diff
means the branch carried real work.

## Find Orphaned Worktrees
```bash
git worktree list | while read path commit branch; do
  if ! git show-ref --verify --quiet "refs/heads/${branch#*/}"; then
    echo "Orphaned: $path"
  fi
done
```

## Best Practices

### DO
- Organize in `../worktrees/` directory
- Use descriptive branch-based names
- Clean up after merging
- Test before merging to main
- Prune regularly to remove orphaned data

### DON'T
- Create in random locations
- Leave with uncommitted changes
- Forget to prune administrative data
- Create conflicting branches
- Mix worktree/non-worktree workflows
