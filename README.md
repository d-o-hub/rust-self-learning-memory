# Rust Self-Learning Memory System

<div align="center">

A self-learning episodic memory system with semantic pattern search, embeddings, MCP server, and a full-featured CLI.

[Overview](#overview) • [Features](#features) • [Quick Start](#quick-start) • [Documentation](#documentation) • [Contributing](#contributing) • [Quality Gates](#quality-gates) • [License](#license)

</div>

## Overview

The Rust Self-Learning Memory System provides persistent memory across agent interactions through a comprehensive MCP (Model Context Protocol) server. It captures, stores, and learns from episodic experiences to improve future performance.

**Architecture:**
- **do-memory-core**: Core memory operations, pattern extraction, and reward scoring
- **do-memory-storage-turso**: Optional Turso database storage (libSQL)
- **do-memory-storage-redb**: Primary local cache layer (redb)
- **do-memory-mcp**: MCP server (lazy tool loading; code-exec fail-closed)
- **do-memory-cli**: Full-featured command-line interface (episode, pattern, storage, playbook, feedback, and more)
- **do-memory-test-utils**: Shared testing utilities
- **do-memory-benches**: Comprehensive benchmark suite
- **do-memory-examples**: Usage examples and demonstrations

**Tech Stack:** Rust 2024 edition / Tokio + Turso/libSQL + redb cache + optional embeddings (OpenAI, Mistral, local)

## Features

### 🧠 Episodic Memory
- Complete episode lifecycle (start → execute → score → learn → retrieve)
- Detailed execution step logging with tool usage tracking
- Intelligent reward scoring with efficiency and quality bonuses
- Automatic reflection generation for learning

### 📚 Multiple Storage Backends
- **Turso Cloud**: Remote libSQL database (optional)
- **redb Cache**: Fast embedded key-value storage (default)
- **Local SQLite**: Local file-based database (fallback)
- Automatic caching with TTL-based invalidation

### 🎯 Pattern Recognition & Semantic Search
- Four pattern types: ToolSequence, DecisionPoint, ErrorRecovery, ContextPattern

### Episode Checkpoints and Handoff
- Checkpoint episodes mid-task for long-running workflows
- Generate handoff packs to transfer state between agents or sessions
- Resume execution from saved checkpoints
- State preservation with findings and pending actions

### CSM Cascading Retrieval
- 100% CPU-local retrieval via Chaotic Semantic Memory (CSM)
- 4-tier cascade (BM25 -> HDC -> ConceptGraph -> API Embeddings)
- Hyperdimensional computing (HDC) binary vectors for zero-API similarity search
- 50-70% reduction in external API embedding calls
- Semantic pattern search with natural language queries
- Intelligent pattern recommendations for tasks using multi-signal ranking
- Cross-domain pattern discovery to find analogous patterns
- Async pattern extraction with queue-based workers
- Pattern effectiveness tracking with decay over time
- Multi-signal ranking: semantic similarity, context match, effectiveness, recency, success rate
- Minimum success rate filtering (default 70%)

### 🔒 Agent Code Execution (fail-closed)
- `execute_agent_code` is **not** a working execution backend; calls fail closed
- Prefer episode lifecycle tools and external runners for agent code
- Historical WASM/Javy sandbox paths are removed from the supported feature set

### 📊 Advanced Analysis
- Statistical analysis (ETS forecasting, MSTL decomposition)
- Anomaly detection and changepoint analysis
- Time series forecasting with configurable horizon
- Causal inference for pattern relationships

### 🔍 MCP Server
- MCP protocol implementation (v2025-11-25) with lazy tool loading
- **MCP tools** for memory operations, pattern search, episodes, and embeddings
- **`search_patterns`** - Semantic pattern search with configurable ranking
- **`recommend_patterns`** - Task-specific pattern recommendations
- **`recommend_playbook`** - Actionable step-by-step guidance
- **`checkpoint_episode`** - Mid-task progress snapshots
- **`cleanup_episodes`** - Retention-policy cleanup (dry-run by default)
- Embedding tools: configure, test, generate, search, provider-status
- Progressive tool disclosure based on usage
- Execution monitoring and metrics tracking

### 🛠️ Full-Featured CLI
- Top-level command groups include: episode, pattern, storage, config, health, backup, monitor, logs, eval, embedding, completion, tag, relationship, playbook, feedback
- Episode management (create, list, view, search, log-step, complete, **fail**, delete, cleanup, update, bulk, filter)
- Persisted semantic episode summaries appear in CLI `episode view` and MCP `get_episode` when available
- Pattern analysis and effectiveness tracking (list, view, search, analyze, decay, batch)
- Discoverable config (`config init` / `config show-template`) and documented precedence (flags → env → config → defaults)
- Tag management (add, remove, search, rename, stats)
- Relationship management (add, remove, list, graph, validate)
- Storage operations (stats, sync, vacuum, health, connections) — **sync** is Turso↔redb only, not pattern extraction
- Backup and restore capabilities
- Multiple output formats (human, JSON, YAML)

### 🌐 Multi-Provider Embeddings
- OpenAI embeddings integration (text-embedding-3-small, text-embedding-3-large, ada-002)
- Mistral AI embeddings integration
- Local CPU-based embeddings
- Semantic search with cosine similarity
- Automatic embedding caching and batch processing

### 🛡️ Quality Assurance
- Automated quality gates (`./scripts/quality-gates.sh`; see `plans/GATE_CONTRACT.md`)
- Large nextest suite across crates; doctests via `cargo test --doc`
- Property-based testing (proptest) and snapshot testing (insta)
- Mutation testing (cargo-mutants) in nightly CI
- Blocking advisory gate via `cargo deny`; semver checks in CI
- Zero clippy warnings policy (`-D warnings`)
- Skill eval contract: `./scripts/run-evals.sh` (strict non-noop tests)

## Quick Start

### 🔍 Pattern Search Example

```rust
use do_memory_core::{SelfLearningMemory, TaskContext, ComplexityLevel, TaskType};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let memory = SelfLearningMemory::new();

    // Search for patterns using natural language
    let context = TaskContext {
        domain: "web-api".to_string(),
        language: Some("rust".to_string()),
        framework: None,
        complexity: ComplexityLevel::Moderate,
        tags: vec!["rest".to_string(), "async".to_string()],
    };

    let results = memory.search_patterns_semantic(
        "How to handle API rate limiting with retries",
        context.clone(),
        5  // limit
    ).await?;

    for result in results {
        println!("Pattern: {:?}", result.pattern);
        println!("Relevance: {:.2}", result.relevance_score);
        println!("Success Rate: {:.1}%", result.pattern.success_rate() * 100.0);
    }

    // Get task-specific recommendations
    let recommendations = memory.recommend_patterns_for_task(
        "Build async HTTP client with connection pooling",
        context.clone(),
        3
    ).await?;

    for rec in recommendations {
        println!("Recommended: {:?}", rec.pattern);
    }

    // Generate an actionable playbook
    let playbooks = memory.retrieve_playbooks(
        "Implement user authentication",
        "security",
        TaskType::CodeGeneration,
        context,
        1, // max playbooks
        5  // max steps
    ).await;

    if let Some(playbook) = playbooks.first() {
        println!("Playbook ID: {}", playbook.playbook_id);
        for step in &playbook.ordered_steps {
            println!("{}. {}", step.order, step.action);
        }
    }

    Ok(())
}
```

**Documentation:** See `memory-core/PATTERN_SEARCH_FEATURE.md` for complete API reference and examples.

### Prerequisites
- Rust toolchain via [rustup](https://rustup.rs/) (stable, 2024 edition) — only needed if building from source
- SQLite (for local development)
- Optional: Turso CLI (for cloud database)

### Install Pre-Built Binary

Pre-built binaries are available for all major platforms from [GitHub Releases](https://github.com/d-o-hub/rust-self-learning-memory/releases). No Rust toolchain required.

| Platform | Download |
|----------|----------|
| Linux x64 | [do-memory-cli-x86_64-unknown-linux-gnu.tar.xz](https://github.com/d-o-hub/rust-self-learning-memory/releases/latest/download/do-memory-cli-x86_64-unknown-linux-gnu.tar.xz) |
| Linux ARM64 | [do-memory-cli-aarch64-unknown-linux-gnu.tar.xz](https://github.com/d-o-hub/rust-self-learning-memory/releases/latest/download/do-memory-cli-aarch64-unknown-linux-gnu.tar.xz) |
| macOS Intel | [do-memory-cli-x86_64-apple-darwin.tar.xz](https://github.com/d-o-hub/rust-self-learning-memory/releases/latest/download/do-memory-cli-x86_64-apple-darwin.tar.xz) |
| macOS Apple Silicon | [do-memory-cli-aarch64-apple-darwin.tar.xz](https://github.com/d-o-hub/rust-self-learning-memory/releases/latest/download/do-memory-cli-aarch64-apple-darwin.tar.xz) |
| Windows x64 | [do-memory-cli-x86_64-pc-windows-msvc.zip](https://github.com/d-o-hub/rust-self-learning-memory/releases/latest/download/do-memory-cli-x86_64-pc-windows-msvc.zip) |

```bash
# Example: Linux x64
curl -sSL https://github.com/d-o-hub/rust-self-learning-memory/releases/latest/download/do-memory-cli-x86_64-unknown-linux-gnu.tar.xz | tar -xJ
# cargo-dist extracts the binary into a versioned directory
export PATH="$PWD/do-memory-cli-x86_64-unknown-linux-gnu:$PATH"
do-memory-cli --version
```

### Build from Source

The following system packages are required to compile from source:

| Platform | Command |
|----------|---------|
| Ubuntu/Debian | `sudo apt-get install libssl-dev pkg-config` |
| Fedora/RHEL | `sudo dnf install openssl-devel pkg-config` |
| Arch Linux | `sudo pacman -S openssl pkg-config` |
| macOS | `brew install openssl pkg-config` (usually pre-installed with Xcode Command Line Tools) |

### Installation

```bash
# Clone the repository
git clone https://github.com/d-o-hub/rust-self-learning-memory.git
cd rust-self-learning-memory

# Build the project
cargo build --release

# Run tests (nextest recommended)
cargo nextest run --all
# Doctests separately
cargo test --doc

# Run quality gates
./scripts/quality-gates.sh
```

### Local Database Setup (Zero Credentials)

The system supports a first-class local-only mode that requires no Turso account or cloud credentials.

```bash
# Via CLI (using auto-detected OS data directory)
do-memory-cli --storage-mode local episode list

# Via CLI (specifying a custom database path)
do-memory-cli --storage-mode local --db-path ./data/memory.db episode list

# Via Environment Variables
export MEMORY_STORAGE_MODE=local
export MEMORY_DB_PATH=./data/memory.db
do-memory-cli episode list
```

> **Note on `--db-path` / `MEMORY_DB_PATH`**: these set the local database
> file path. For the default `local` (redb) backend they set the redb cache
> file; for Turso `remote` mode with a local file they set the Turso SQLite
> path. The config-file equivalent is `[database].redb_path` /
> `[database].db_path`. See [TOML Configuration](#toml-configuration).

For programmatic usage, see the [Local Development example](#local-offline-development).

### Basic Usage

#### Setup Configuration

```bash
# Run interactive configuration wizard
do-memory-cli config wizard

# Follow the prompts to configure:
# - Database (local SQLite or remote Turso)
# - Storage (cache size, TTL, connection pool)
# - CLI (output format, progress bars, batch size)

# Generate a starter config file
do-memory-cli config init

# Print a starter config template
do-memory-cli config show-template

# Validate configuration
do-memory-cli config validate

# Check configuration status
do-memory-cli config check
```

Configuration Wizard provides interactive step-by-step setup with sensible defaults and validation.

#### CLI Interaction

```bash
# Create an episode. --context takes a JSON or YAML file (not inline JSON).
cat > episode-context.json <<'JSON'
{
  "domain": "auth",
  "language": "rust",
  "framework": "axum",
  "complexity": "Moderate",
  "tags": ["http", "security"]
}
JSON
do-memory-cli episode create --task "Implement user authentication" --context episode-context.json

# Log steps (needed for tool-sequence pattern extraction); --success is a flag
do-memory-cli episode log-step <episode-id> --tool cargo --action "run tests" --success

# Complete with outcome (success | partial-success | failure)
do-memory-cli episode complete <episode-id> success

# Force-fail abandoned in_progress rows (operator path; ADR-075)
do-memory-cli episode fail <episode-id>

# Preview matching failed episodes without deleting
do-memory-cli episode cleanup --criterion failed-only --count-only

# Apply cleanup only after reviewing candidates; live deletion requires confirmation
do-memory-cli episode cleanup --criterion failed-only --confirm

# List / search episodes
do-memory-cli episode list --limit 10
do-memory-cli episode search "authentication" --limit 5

# Patterns (populated after complete with steps; empty list explains why)
do-memory-cli pattern list --min-confidence 0.8
do-memory-cli pattern search --query "How to build REST API" --limit 5

# Tag management
do-memory-cli tag add <episode-id> "important"
do-memory-cli tag search "important"

# Health check
do-memory-cli health check

# Playbook recommendation
do-memory-cli playbook recommend "Implement JWT auth" --domain security
```

#### MCP Server

```bash
# Start the MCP server
cargo run --bin do-memory-mcp

# Or run with custom config
cargo run --bin do-memory-mcp -- --config mcp-config-memory.json
```

#### Programmatic Usage

##### Local Offline Development

```rust
use do_memory_core::SelfLearningMemory;
use do_memory_storage_turso::SelfLearningMemoryExt; // Required for convenience constructors

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // 1. Local file-based storage
    let memory = SelfLearningMemory::with_local_storage("./data/memory.db").await?;

    // 2. Or in-memory storage (ephemeral)
    // let memory = SelfLearningMemory::with_in_memory_storage().await?;

    Ok(())
}
```

**Episode Recording**

```rust
use do_memory_core::{SelfLearningMemory, TaskContext, TaskType, ComplexityLevel};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let memory = SelfLearningMemory::new();

    let context = TaskContext {
        language: Some("rust".to_string()),
        framework: None,
        complexity: ComplexityLevel::Moderate,
        domain: "web".to_string(),
        tags: vec!["api".to_string()],
    };

    let episode_id = memory.start_episode(
        "Build REST API endpoint".to_string(),
        context,
        TaskType::CodeGeneration,
    ).await;

    Ok(())
}
```

## Documentation

| Document | Description |
|----------|-------------|
| [Configuration Wizard](docs/CONFIG_WIZARD.md) | Interactive setup guide |
| [API Reference](docs/API_REFERENCE.md) | Current MCP tool contract index |
| [Retrieval Observability](docs/RETRIEVAL_OBSERVABILITY.md) | Retrieval metrics, dashboards, and telemetry surfaces |
| [Configuration Guide](memory-cli/CONFIGURATION_GUIDE.md) | Complete configuration options |
| [Database Setup](docs/LOCAL_DATABASE_SETUP.md) | Local database configuration |
| [Quality Gates](docs/QUALITY_GATES.md) | Automated quality standards |
| [YAML Validation](docs/YAML_VALIDATION.md) | Configuration validation strategy |
| [Testing Guide](agent_docs/running_tests.md) | Testing infrastructure and strategies |
| [Contributing](CONTRIBUTING.md) | Development workflow |
| [Security](SECURITY.md) | Security policies and practices |
| [Deployment](DEPLOYMENT.md) | Deployment strategies |
| [Release Engineering](plans/adr/ADR-034-Release-Engineering-Modernization.md) | Release workflow and automation |
| [Playbooks & Checkpoints](docs/PLAYBOOKS_AND_CHECKPOINTS.md) | Actionable memory and handoff |

### Agent Documentation

| Document | Description |
|----------|-------------|
| [Building the Project](agent_docs/building_the_project.md) | Build commands and setup |
| [Running Tests](agent_docs/running_tests.md) | Testing strategies and coverage |
| [Code Conventions](agent_docs/code_conventions.md) | Rust idioms and patterns |
| [Service Architecture](agent_docs/service_architecture.md) | System design and components |
| [Database Schema](agent_docs/database_schema.md) | Data structures and relationships |
| [Communication Patterns](agent_docs/service_communication_patterns.md) | Inter-service communication |
| [Agent Docs Index](agent_docs/README.md) | Workflow docs and high-impact reference files |
| [do-harness CLI reference](docs/cli.md) | Every subcommand of the pinned harness CLI the coding workflow runs |

### Crate Documentation

| Crate | Description |
|-------|-------------|
| [do-memory-core](memory-core/README.md) | Core episodic learning system |
| [do-memory-mcp](memory-mcp/README.md) | MCP server with code execution fail-closed |
| [do-memory-cli](memory-cli/README.md) | Command-line interface |
| [do-memory-storage-turso](memory-storage-turso/README.md) | Turso/libSQL storage backend |
| [do-memory-storage-redb](memory-storage-redb/README.md) | redb cache backend |

## Harness CLI

`docs/cli.md` is the full reference for the pinned `do-harness` binary this
repository's workflow runs; it is generated from the CLI definitions, and the
table below is its command index.

<!-- BEGIN GENERATED: cli-commands -->
| Command | Description |
| --- | --- |
| `version [OPTIONS]` | Print CLI version information — flags: `--format <FORMAT>` |
| `verify [OPTIONS]` | Run computational sensors (alias: `check`) — flags: `--fail-fast`, `--format <FORMAT>`, `--simulate`, `--set <SET>`, `--changed`, `--since <REF>`, `--only <SENSOR>`, `--exclude <SENSOR>`, `--jobs <N>`, `--workspaces <GLOB>`, `--unchanged <MODE>`, `--record`, `--task <ID>`, `--global`, `--evidence <FILE>`, `--strict`, `--bless`, `--approver <NAME>` |
| `migrate [OPTIONS]` | Migrate do-harness.toml to the current configuration schema — flags: `--diff`, `--write`, `--format <FORMAT>` |
| `list [OPTIONS]` | List sensor names (alias: `ls`) — flags: `--sets`, `--format <FORMAT>` |
| `revalidate [OPTIONS]` | Report which scenarios, sensors, and checks an observed change invalidates, without running anything — flags: `--set <SET>`, `--input <FILE>`, `--changed`, `--since <REF>`, `--format <FORMAT>` |
| `explain [OPTIONS]` | Explain which sensors the current change selects, without running them — flags: `--set <SET>`, `--changed`, `--since <REF>`, `--format <FORMAT>` |
| `lint [OPTIONS]` | Lint the feedforward guides (AGENTS.md and skills) against the sensors — flags: `--format <FORMAT>`, `--only <CHECK>`, `--max-warnings <N>`, `--strict` |
| `status [OPTIONS]` | Report verification evidence freshness without running sensors — flags: `--set <SET>`, `--evidence <FILE>`, `--since <REF>`, `--format <FORMAT>` |
| `sync [OPTIONS]` | Refresh `origin/main` and reconcile the local `main` branch (alias: `latest-main`) — flags: `--switch`, `--read-only`, `--reset-diverged`, `--status`, `--format <FORMAT>` |
| `pr no-effect [OPTIONS] [PR]` | Report the prospective merge impact of a PR or revision range — flags: `--base <REV>`, `--head <REV>`, `--no-fetch`, `--format <FORMAT>` |
| `pr review [OPTIONS] [PR]` | Emit the semantic residual: changed units evidence could not prove — flags: `--base <REV>`, `--head <REV>`, `--recompute`, `--view <VIEW>`, `--format <FORMAT>` |
| `pr ready [OPTIONS] <PR>` | Check whether a pull request is ready to merge: merge state, CI checks, and review conversations (aliases: `readiness`, `check`) — flags: `--expected-receipt <FILE>`, `--format <FORMAT>` |
| `pr approve-runs [OPTIONS] --branch <BRANCH>` | Approve the held workflow runs of a release pull request; anything outside the release policy (branch, workflow, actor) is listed and left for human review — flags: `--branch <BRANCH>`, `--format <FORMAT>` |
| `pr checks [OPTIONS] <PR>` | Classify a pull request's CI checks and commit statuses; fail closed on unknown — flags: `--format <FORMAT>` |
| `pr waivers [OPTIONS] --lcov <PATH> [PR]` | Classify patch-coverage residue: waivable classes and lines needing tests — flags: `--base <REV>`, `--head <REV>`, `--patch <PATH>`, `--lcov <PATH>`, `--since <PATH>`, `--strip-prefix <PREFIX>`, `--format <FORMAT>` |
| `pr disposition [OPTIONS] --decision <DECISION> --head <HEAD> --reason <REASON> <PR> <ITEM_REF>` | Record a structured disposition for a review, thread, comment, or finding — flags: `--decision <DECISION>`, `--head <HEAD>`, `--reason <REASON>`, `--evidence <EVIDENCE>`, `--format <FORMAT>` |
| `pr findings [OPTIONS] <PR>` | Collect and classify findings (annotations, code scanning, artifacts) and track issues — flags: `--issues <ISSUES>`, `--format <FORMAT>` |
| `pr sweep [OPTIONS]` | Orchestrate a deterministic, sequential PR sweep (read-only by default) — flags: `--all`, `--pr <PR>`, `--execute`, `--merge`, `--wait <SECONDS>`, `--author-policy <POLICY>`, `--format <FORMAT>` |
| `pr update-base [OPTIONS] <PR>` | Update a pull request's branch to the latest base without overwriting author work (default is read-only; `--execute` acts only on an authorized own/known-bot head) — flags: `--execute`, `--format <FORMAT>` |
| `skills suggest [OPTIONS] --query <TEXT>` | Rank skills by relevance to a query using metadata only — flags: `--query <TEXT>`, `--limit <N>`, `--format <FORMAT>` |
| `skills drift [OPTIONS]` | Check manifest-managed shared skills against their pinned digests — flags: `--manifest <FILE>`, `--strict`, `--format <FORMAT>` |
| `skills docs [OPTIONS]` | Check that `docs/skills.md` documents exactly the skills in the tree; `--fix` rebuilds the catalog table — flags: `--fix`, `--format <FORMAT>` |
| `skills refresh-validator [OPTIONS]` | Replace only the installed skill-creator structure validator |
| `init-db [OPTIONS]` | Apply pending database migrations — flags: `--check`, `-y, --yes` |
| `seed [OPTIONS]` | Seed invariants from plans/invariants.json — flags: `--prune` |
| `init [OPTIONS]` | Scaffold a harness workspace in a target directory — flags: `--language <LANG>`, `--force`, `--format <FORMAT>`, `--no-seed`, `--minimal`, `--no-gitignore`, `--inspect` |
| `setup web [OPTIONS]` | Bootstrap the web audit pack: check the playwright/@axe-core/playwright/ lighthouse peer dependencies, install what is missing, and patch `do-harness.toml` with the `WEB_AUDIT_*` environment block — flags: `-y, --yes` |
| `task export [OPTIONS]` | Write the task list to plans/tasks.json or specified output — flags: `--stdout`, `--format <FORMAT>` |
| `task import [OPTIONS]` | Validate plans/tasks.json against the state database — flags: `--file <FILE>`, `--check` |
| `task list [OPTIONS]` | Print tasks from the state database — flags: `--status <STATUS>`, `--method <METHOD>`, `--parent <ID>`, `--format <FORMAT>` |
| `task show [OPTIONS] <ID>` | Show details for a specific task — flags: `--format <FORMAT>` |
| `task context [OPTIONS] <ID>` | Assemble a bounded, read-only resume context for a task — flags: `--format <FORMAT>`, `--max-bytes <N>` |
| `task add [OPTIONS] <TITLE>` | Add a task in `pending` state — flags: `--method <METHOD>`, `--parent <ID>`, `--precondition <PRECONDITION>` |
| `task advance [OPTIONS] <ID>` | Advance the task's subtask pointer |
| `task done [OPTIONS] <ID>` | Mark a task done once its sensor-gated subtasks have passed |
| `task fail [OPTIONS] <ID>` | Mark a task failed |
| `task remove [OPTIONS] <ID>` | Remove or cancel a task |
| `trace add [OPTIONS] --session <SESSION>` | Record a trace of an executed command and its resolution — flags: `--session <SESSION>`, `--task <ID>`, `--command <COMMAND>`, `--error-diff <ERROR_DIFF>`, `--resolution-steps <RESOLUTION_STEPS>` |
| `trace list [OPTIONS] --session <SESSION>` | Print traces for a session — flags: `--session <SESSION>`, `--format <FORMAT>` |
| `trace find [OPTIONS] --query <TEXT>` | Find recorded traces by a literal fragment of a command, error, or resolution — flags: `--query <TEXT>`, `--limit <N>`, `--format <FORMAT>` |
| `trace sessions [OPTIONS]` | List distinct trace session identifiers — flags: `--format <FORMAT>` |
| `distill [OPTIONS]` | Extract a heuristic from a resolved trace into a skill. Review output against the anti-AI-slop checklist (.agents/skills/skill-creator/references/anti_ai_slop.md) — flags: `--skill <SKILL>`, `--pattern <PATTERN>`, `--description <DESCRIPTION>`, `--from-trace <ID>`, `--from-strikes`, `--min-strikes <N>`, `--task <ID>`, `--to-fixture`, `--format <FORMAT>` |
| `errors list [OPTIONS]` | List fail-fast error signatures (prefixed with `sensor:`) — flags: `--task <ID>`, `--scope <SCOPE>`, `--format <FORMAT>` |
| `errors clear [OPTIONS]` | Clear fail-fast error signatures (`--sensor sensor:<name>`) — flags: `--sensor <SENSOR>`, `--task <ID>`, `--scope <SCOPE>`, `--force` |
| `loc [OPTIONS] [PATH]...` | Report line-of-code state for the 500-LOC invariant — flags: `--dir <DIR>`, `--ext <EXT>`, `--format <FORMAT>`, `--warn`, `--strict`, `--test-globs <GLOB>` |
| `split [OPTIONS] <FILE>` | Extract a large top-level item into a sibling module — flags: `--target <NAME>` |
| `helpers commitlint [OPTIONS]` | Enforce conventional commits with lowercase subjects (commitlint sensor) — flags: `--message <FILE>`, `--count <N>`, `--range <REV-RANGE>` |
| `helpers deps [OPTIONS]` | Dependency-direction and cargo-deny gate (deps sensor) |
| `helpers ci-workflow-costs [OPTIONS]` | Machine-readable CI workflow cost report and baseline validity check (ci-workflow-costs sensor) — flags: `--baseline <FILE>`, `--format <FORMAT>`, `--check` |
| `helpers audit [OPTIONS] [-- <ARGS>...]` | `RustSec` advisory scan via cargo-audit (audit sensor) |
| `helpers privacy [OPTIONS]` | Non-placeholder email addresses in the shipped templates, skills, or `AGENTS.md` (privacy sensor) |
| `helpers promotions [OPTIONS]` | Coherence gate for recorded `*-promotion` decisions against the shipped guardian-proxy default features (check-promotions sensor) |
| `helpers untrusted-ingest [OPTIONS]` | Prove the attacker-controlled ingest skills hold no dynamic-execution sink (untrusted-ingest sensor) |
| `helpers repo-links [OPTIONS]` | No shipped surface may name this repository where the current one is meant (repo-links sensor) — flags: `--self-test` |
| `helpers magic-numbers [OPTIONS]` | Numeric literals that carry meaning must be named constants (magic-numbers sensor) — flags: `--limit <N>` |
| `eval [OPTIONS]` | Validate skill structure and benchmark skill evals — flags: `--skill <SKILL>`, `--bless`, `--list-skills`, `--fail-fast`, `--format <FORMAT>`, `--approver <NAME>`, `--no-lift`, `--agent-cmd <COMMAND>`, `--agent-timeout <SECS>`, `--strict-fixtures`, `--trials <N>` |
| `hook install [OPTIONS]` | Write pre-commit and pre-push hooks into `.git/hooks/` — flags: `--force` |
| `hook uninstall [OPTIONS]` | Remove managed hooks, leaving foreign hook files untouched |
| `hook status [OPTIONS]` | Show whether the managed hooks and release binary are present — flags: `--format <FORMAT>` |
| `hook diff [OPTIONS]` | Show diff between installed hooks and current templates |
| `hook guard [OPTIONS]` | Refuse a commit on a protected branch (run by the pre-commit hook) |
| `doctor [OPTIONS] [COMMAND]` | Run diagnostic checks on binary resolution and git hook health — flags: `--format <FORMAT>`, `--strict`, `--client-profile <FILE>`, `--client-probe` |
| `doctor pr-policy [OPTIONS]` | Check repository PR merge policy against configured expectations — flags: `--format <FORMAT>` |
| `metrics [OPTIONS] [COMMAND]` | Report harness trends: sensor stats, strikes, eval pass-rate history — flags: `--format <FORMAT>`, `--sensor <SENSOR>`, `--skill <SKILL>`, `--since <UNIX_SECONDS>`, `--scope <SCOPE>`, `--task <ID>`, `--branch <BRANCH>`, `--all` |
| `metrics pr [OPTIONS] --repo <OWNER/NAME>` | PR-loop measures: time-to-green, pushes per green, waivers, comments, cancelled runs, reruns — flags: `--repo <OWNER/NAME>`, `--since <WINDOW>`, `--limit <N>`, `--recompute`, `--format <FORMAT>` |
| `metrics tokens [OPTIONS]` | Agent token usage: read one agent CLI's session counters read-only, print the report, and record a metrics event — flags: `--source <SOURCE>`, `--store <PATH>`, `--session <ID>`, `--all`, `--limit <N>`, `--directory <DIR>`, `--out <FILE>`, `--report` |
| `report [OPTIONS]` | Export recorded sensor executions (durations, exit codes, failures) — flags: `--format <FORMAT>`, `--sensor <SENSOR>`, `--since <UNIX_SECONDS>`, `--until <UNIX_SECONDS>`, `--scope <SCOPE>`, `--task <ID>`, `--branch <BRANCH>`, `--all` |
| `timeline [OPTIONS]` | Render an offline timeline of saved verification attempts (issue #647) — flags: `--evidence <FILE>`, `--status <FILE>`, `--out <FILE>`, `--format <FORMAT>`, `--capture`, `--client <NAMESPACE>`, `--session <ID>`, `--set <SET>`, `--task <ID>` |
| `sensor new [OPTIONS] --arg <ARG> <NAME>` | Add a validated `[[sensors]]` entry to do-harness.toml — flags: `--arg <ARG>`, `--when-changed <GLOB>`, `--set <SET>`, `--script <PATH>` |
| `learn [OPTIONS] --draft` | Draft skill/guide updates from sensors that keep firing (never applies them) — flags: `--draft`, `--days <DAYS>`, `--min-fires <N>`, `--format <FORMAT>` |
| `overlap [OPTIONS]` | Rank skill pairs by guidance overlap (Tier-2 distinctiveness advisory) — flags: `--threshold <THRESHOLD>`, `--format <FORMAT>` |
| `maintenance [OPTIONS]` | Prune old beats and compact the state database — flags: `--prune-beats <DAYS>`, `--keep-per-task <N>` |
| `cleanup [OPTIONS]` | Reclaim build output, checkout worktrees, or orphaned checkouts — flags: `--worktrees`, `--orphans`, `--scan-root <PATH>`, `--rescue <PATH>`, `--apply`, `--unmerged-checkouts`, `--base <REF>`, `--keep <N>`, `--worktree <PATH>`, `--target-dir <PATH>`, `--include-shared`, `--optimistic`, `--format <FORMAT>` |
| `release status [OPTIONS]` | Report the version, the newest reachable release tag, the commits since it, and the bump the policy table derives — flags: `--ref <REV>`, `--published <TAG[,TAG]>` |
| `release next [OPTIONS]` | The same derivation as `status`, as `--format text` (the default) or `--format json` for a caller that parses instead of reads — flags: `--ref <REV>`, `--format <FORMAT>`, `--published <TAG[,TAG]>` |
| `release eligible [OPTIONS] <RELEASE_WORTHY> <BUMP>` | Report whether a derived bump clears the batch threshold: the gate the release workflow consumes before it opens a proposal — flags: `--force`, `--format <FORMAT>` |
| `release prepare [OPTIONS] <VERSION>` | Apply a version to every file the `[release]` table declares: the workspace version, dependency pins, package manifests, install pins, and the declared lockfile and generated-artifact steps — flags: `--format <FORMAT>`, `--no-lock`, `--no-man` |
| `release self-test [OPTIONS]` | Hermetic can-fail proofs for the derivation, the batch gate, the version guard, and the sweep: run it in any repository to prove the policy this binary ships still answers that history. Nothing touches the network or the checkout |
| `release notes compose [OPTIONS] --tag <TAG> --generated <FILE> --out <FILE>` | Compose the release body: a curated header, the Consumer Impact Matrix, the artifact-version table, and the conventional-commit regrouped changelog. Hermetic: every input is a file — flags: `--tag <TAG>`, `--generated <FILE>`, `--out <FILE>`, `--curated <FILE>`, `--impact <FILE>`, `--artifacts <FILE>` |
| `release notes check [OPTIONS] --tag <TAG> --file <FILE>` | Fail unless the release body carries the sections a reader needs — flags: `--tag <TAG>`, `--file <FILE>`, `--format <FORMAT>` |
| `release notes seed [OPTIONS] <TAG> [FILE]` | Write the curated-header stub for one release, byte-identical to the template: the repository's `.github/release-notes-template.md` when it exists, otherwise the copy embedded in the binary. An existing file is never overwritten |
| `release notes self-test [OPTIONS]` | Hermetic can-fail proofs: composition, regrouping, and every refusal — flags: `--format <FORMAT>` |
| `docs sync [OPTIONS]` | Compare the generated documentation blocks with the CLI definitions; `--write` rewrites the fixable ones in place — flags: `--check`, `--write` |
| `docs init [OPTIONS]` | Create the documentation contract an adopting repository does not have: `docs/cli.md` with a marker pair per generated block, the README `cli-commands` region, the rendered `tests/fixtures/cli-contract.json`, and a starter `docs/contracts.toml`. Existing files are never rewritten |
| `docs links [OPTIONS]` | Check that every maintained document's local links and anchors resolve — flags: `--contracts <FILE>`, `--mode <MODE>` |
| `docs examples [OPTIONS]` | Verify every documented example against its fixture contract |
| `docs pins [OPTIONS]` | Check that every documented install pin matches the workspace version — flags: `--contracts <FILE>`, `--format <FORMAT>` |
| `invariants check [OPTIONS]` | Verify every decision header in `plans/invariants.json` — its required fields, its referenced scripts, and its invariant text — flags: `--format <FORMAT>` |
| `compliance [OPTIONS]` | Print compliance mapping to OWASP Agentic Top 10, NIST AI RMF, and EU AI Act — flags: `--framework <FRAMEWORK>`, `--format <FORMAT>` |
| `audit-chain [OPTIONS]` | Recompute workflow event hash chain and report first divergence — flags: `--format <FORMAT>` |
| `dora [OPTIONS]` | Derive DORA deployment metrics from git history (deterministic, read-only) — flags: `--days <DAYS>`, `--format <FORMAT>`, `--record`, `--source <SOURCE>`, `--now <UNIX_SECONDS>` |
| `ci-explain [OPTIONS] <RUN_ID>` | Explain a CI run's failures and cancellations with local repro commands (alias: `ci`) — flags: `--format <FORMAT>` |
| `completions [OPTIONS] <SHELL>` | Generate shell completions |
| `man [OPTIONS] <DIR>` | Generate man page documentation |
| `feedback draft [OPTIONS] --repo <OWNER/REPO>` | Generate a local feedback draft from recurring or severe failure evidence — flags: `--repo <OWNER/REPO>`, `--days <DAYS>`, `--min-fires <N>`, `--out <FILE>`, `--format <FORMAT>` |
| `feedback submit [OPTIONS] --draft <FILE>` | Explicitly submit a feedback draft — flags: `--draft <FILE>`, `--repo <OWNER/REPO>`, `--yes` |
| `feedback auto [OPTIONS] --repo <OWNER/REPO>` | Fully automated end-to-end feedback generation, deduplication, and submission — flags: `--repo <OWNER/REPO>`, `--days <DAYS>`, `--min-fires <N>`, `--format <FORMAT>` |
| `feedback report [OPTIONS] --error <TEXT>` | File a defect report against the tool's own repository — flags: `--repo <OWNER/REPO>`, `--error <TEXT>`, `--log <FILE>`, `--warning`, `--yes`, `--format <FORMAT>` |
| `job run [OPTIONS] --spec <FILE>` | Run an explicitly authorized unattended job from a spec — flags: `--spec <FILE>`, `--resume`, `--format <FORMAT>` |
| `job status [OPTIONS]` | Report durable job receipts without running anything — flags: `--id <ID>`, `--format <FORMAT>` |
| `design-review run [OPTIONS] --design-doc <FILE> --record-out <FILE> --objective <TEXT> --proposed-contract <TEXT>` | Assemble a frozen packet from a design document, launch one fresh reviewer process, and record the sanitized outcome — flags: `--design-doc <FILE>`, `--revision <REV>`, `--record-out <FILE>`, `--review-id <ID>`, `--packet-out <FILE>`, `--objective <TEXT>`, `--intended-behavior <TEXT>`, `--constraint <TEXT>`, `--proposed-contract <TEXT>`, `--open-question <TEXT>`, `--source-path <PATH>`, `--test-path <PATH>`, `--doc-path <PATH>`, `--reviewer-command-json <JSON>`, `--parent-marker <MARKER>`, `--limit-timeout <SECS>`, `--limit-findings <N>`, `--limit-output <BYTES>`, `--meta <JSON>` |
| `design-review dispose [OPTIONS] --record <FILE> --finding-id <ID> --status <STATUS>` | Disposition a recorded finding as confirmed, rejected, or unresolved — flags: `--record <FILE>`, `--finding-id <ID>`, `--status <STATUS>`, `--note <TEXT>` |
| `design-review bridge [OPTIONS] --handoff-dir <DIR>` | Act as a host file-handoff reviewer bridge: packet on stdin, findings on stdout. Exit 9 with `capability unavailable` on stderr when no findings file appears within the wait — flags: `--handoff-dir <DIR>`, `--max-wait-s <SECS>` |

Global flags: `--root <DIR>`, `--config <FILE>`, `-q, --quiet`, `--output <FILE>`, `--dry-run`.
<!-- END GENERATED: cli-commands -->

## Quality Gates

The project maintains high quality standards through automated quality gates:

| Gate | Threshold | Description |
|------|-----------|-------------|
| **Build** | 0 errors | `cargo build --all` |
| **Linting** | 0 warnings | `./scripts/code-quality.sh clippy --workspace` |
| **Formatting** | 100% | `./scripts/code-quality.sh fmt` |
| **Tests** | All pass | `cargo nextest run --all` |
| **File Size** | ≤500 LOC | Production source files only |
| **Security** | 0 vulns | `cargo audit` in CI |
| **Semver** | No breaks | `cargo semver-checks` in CI |

Run quality gates locally:
```bash
./scripts/quality-gates.sh
```

For more details, see [Quality Gates Documentation](docs/QUALITY_GATES.md).

## Feature Flags

Enable optional features via Cargo:

```bash
# Basic features (default)
cargo build

# All features
cargo build --all-features

# Specific features
cargo build --features openai
cargo build --features mistral
cargo build --features local-embeddings
cargo build --features embeddings-full
```

**Available Features:**
- `openai`: OpenAI API embeddings support (do-memory-core)
- `mistral`: Mistral AI embeddings support (do-memory-core)
- `local-embeddings`: CPU-based local embeddings (do-memory-core)
- `csm`: Chaotic Semantic Memory integration for cascading retrieval (do-memory-core)
- `embeddings-full`: All embedding providers (do-memory-core)
- `turso`: Turso cloud storage with keepalive pool (do-memory-cli)
- `redb`: redb local cache layer (do-memory-cli, default)
- `full`: All features combined (do-memory-cli)
- `oauth`: Optional OAuth authorization support (do-memory-mcp)
- `embeddings`: Optional embeddings configuration support (do-memory-mcp)
- `compression`: Network compression — lz4, zstd, gzip (do-memory-storage-turso)
- `hybrid_search`: FTS5 hybrid search (do-memory-storage-turso)

### Cascading Retrieval (with `csm` feature)

When the `csm` feature is enabled, semantic search uses a 4-tier cascade to minimize API calls:

| Tier | Method | CPU Cost | API Calls | When Used |
|------|--------|----------|-----------|-----------|
| 1 | BM25 exact match | O(n) Rayon scan | 0 | Keyword-heavy queries |
| 2 | HDC similarity | 10,240-bit SIMD | 0 | Semantic fallback |
| 3 | ConceptGraph expansion | Graph BFS | 0 | Known-domain synonyms |
| 4 | API embedding | Network call | 1 | Final fallback (CascadeRetriever makes decision) |

**Target**: 50-70% API call reduction for typical query workloads. See `agent_docs/csm_integration.md` for details.

Reranking is **not** a fifth tier: it is an optional post-retrieval stage over the
bounded local shortlist (`CascadeRetriever::with_semantic_rerank` + a
`RetrievalJudge` provider). It is disabled by default, never scans the corpus
with a model, and preserves the local order on any provider failure. See
`memory-core/src/retrieval/rerank.rs` and `docs/eval_benchmark_guide.md`
(`--rerank`) for the comparison mode.

## Configuration

### Configuration Precedence

Settings resolve highest-wins in this order (issue #846):

| Priority | Source | Examples |
|----------|--------|----------|
| 1 (highest) | CLI flags | `--db-path`, `--storage-mode` |
| 2 | Environment variables | `MEMORY_DB_PATH`, `MEMORY_STORAGE_MODE` |
| 3 | Explicit config file | `--config /path/to.toml` |
| 4 | Auto-discovered config in CWD | `do-memory-cli.toml`, `memory-cli.toml` (and `.memory-cli.toml` / JSON / YAML variants) |
| 5 (lowest) | Built-in defaults | XDG paths, local storage defaults |

`--db-path` / `MEMORY_DB_PATH` and `--storage-mode` / `MEMORY_STORAGE_MODE` are clap options with env fallbacks: a CLI flag always beats the env var for that option, and both beat values loaded from a config file. See [memory-cli/CONFIGURATION_GUIDE.md](memory-cli/CONFIGURATION_GUIDE.md) for the full reference.

### Environment Variables

```bash
# Turso Cloud (optional remote backend)
TURSO_URL=libsql://your-db.turso.io
TURSO_TOKEN=your-auth-token

# Local redb cache (default backend)
LOCAL_DATABASE_URL=sqlite:./data/memory.db
REDB_PATH=./data/memory.redb

# CLI path / mode overrides (precedence levels 1–2 above)
MEMORY_DB_PATH=./data/memory.db
MEMORY_STORAGE_MODE=local

# CLI config
MEMORY_CLI_CONFIG=./memory-cli.toml

# Embeddings (CLI/MCP)
EMBEDDING_PROVIDER=openai|mistral|azure|local
OPENAI_API_KEY=sk-your-key
MISTRAL_API_KEY=your-mistral-key
AZURE_OPENAI_API_KEY=your-azure-key
OPENAI_API_KEY_ENV=OPENAI_API_KEY
EMBEDDING_MODEL=text-embedding-3-small
EMBEDDING_SIMILARITY_THRESHOLD=0.7
EMBEDDING_BATCH_SIZE=32

# MCP OAuth (production HMAC verification)
# MCP_OAUTH_TOKEN_SECRET=...
```

### TOML Configuration

```toml
[database]
turso_url = "libsql://your-db.turso.io"
turso_token = "your-auth-token"
redb_path = "memory.redb"          # local (redb) cache file path
storage_mode = "local"             # "remote" | "local" | "memory"
db_path = "./data/memory.db"       # Turso local SQLite path (storage_mode = "local")

[storage]
max_episodes_cache = 1000
cache_ttl_seconds = 3600
pool_size = 10

[cli]
default_format = "human"
progress_bars = true
batch_size = 100
```

> Tip: generate a valid starter config with `do-memory-cli config init`
> (writes `do-memory-cli.toml`) or print one with `do-memory-cli config show-template`.

## Architecture

```
┌─────────────────────────────────────────────────────────────┐
│                 do-memory-cli                               │
│  ┌─────────────┐  ┌─────────────┐  ┌─────────────┐          │
│  │   Episode   │  │  Pattern    │  │   Storage   │          │
│  │ Management  │  │  Analysis   │  │ Operations  │          │
│  └─────────────┘  └─────────────┘  └─────────────┘          │
└─────────────────────────────────────────────────────────────┘
                               │
┌─────────────────────────────────────────────────────────────┐
│                 do-memory-mcp                               │
│  ┌─────────────┐  ┌─────────────┐  ┌─────────────┐          │
│  │  MCP Tools  │  │  Lazy Tool  │  │  Advanced   │          │
│  │  Interface  │  │  Loading    │  │  Analysis   │          │
│  └─────────────┘  └─────────────┘  └─────────────┘          │
└─────────────────────────────────────────────────────────────┘
                               │
┌─────────────────────────────────────────────────────────────┐
│                 do-memory-core                              │
│  ┌─────────────┐  ┌─────────────┐  ┌─────────────┐          │
│  │   Episode   │  │   Pattern   │  │   Reward    │          │
│  │ Management  │  │ Extraction  │  │   Scoring   │          │
│  └─────────────┘  └─────────────┘  └─────────────┘          │
└─────────────────────────────────────────────────────────────┘
                               │
            ┌──────────────────┴────────────────────────┐
            │                                           │
┌───────────▼───────────┐                   ┌───────────▼───────────┐
│do-memory-storage-turso│                   │do-memory-storage-redb │
│                       │                   │                       │
│ libSQL (remote/local) │                   │ Embedded cache (redb) │
└───────────────────────┘                   └───────────────────────┘
```

## MCP Server Tools

The MCP server exposes tools via lazy loading (ADR-024):

- **query_memory** — Query episodic memory for relevant past experiences
- **analyze_patterns** — Identify successful strategies and recommendations
- **search_patterns** — Semantic pattern search with multi-signal ranking
- **recommend_patterns** — Task-specific pattern recommendations
- **recommend_playbook** — Actionable step-by-step playbook retrieval
- **configure_embeddings** / **test_embeddings** / **generate_embedding** — Embedding management
- **search_by_embedding** / **embedding_provider_status** — Semantic search and provider monitoring
- **Episode lifecycle tools** — create, complete, log steps, get, timeline
- **Advanced analysis** — Statistical analysis, forecasting, anomaly detection, causal inference
- **Unavailable / fail-closed** — `execute_agent_code` (no working WASM execution backend)

## Performance

All operations meet or exceed performance targets:

| Operation | Target (P95) | Typical Performance |
|-----------|-------------|---------------------|
| Episode Creation | < 50ms | ~2.5 µs (19,531x faster) |
| Step Logging | < 20ms | ~1.1 µs (17,699x faster) |
| Episode Completion | < 500ms | ~3.8 µs (130,890x faster) |
| Pattern Extraction | < 1000ms | ~10.4 µs (95,880x faster) |
| Memory Retrieval | < 100ms | ~721 µs (138x faster) |

Typical performance numbers are from internal benchmarks on a warm cache; results vary by hardware and configuration. Run `cargo bench` for local measurements and see `docs/QUALITY_GATES.md` for the performance regression gate.

## Benchmarks

Run `cargo bench` for workspace benchmarks. CLI benchmarks live in `memory-cli/benches/cli_benchmarks.rs`; quality gate expectations and regression checks are documented in `docs/QUALITY_GATES.md`.

## Contributing

We welcome contributions! Please see our [Contributing Guide](CONTRIBUTING.md) for details.

### Development Workflow

1. Fork the repository
2. Create a feature branch: `git checkout -b feature-name`
3. Make your changes
4. Run quality gates: `./scripts/quality-gates.sh`
5. Submit a pull request

### Code Standards

- Follow [Rust idioms](agent_docs/code_conventions.md)
- Coverage: see [gate contract](plans/GATE_CONTRACT.md) (blocking floor vs aspirational target)
- Run `cargo fmt` and `cargo clippy` before committing
- Document public APIs
- Write descriptive commit messages

### Quality Requirements

Authoritative matrix: [`plans/GATE_CONTRACT.md`](plans/GATE_CONTRACT.md).

| Gate | Blocking floor | Aspirational target |
|------|----------------|---------------------|
| Tests | All pass (`cargo nextest run --all` + doctests) | — |
| Clippy | Zero warnings (`-D warnings`) | — |
| Coverage | **70%** local default (`QUALITY_GATE_COVERAGE_THRESHOLD`) | **90%** (AGENTS ratchet) |
| Security | `cargo deny` blocking | No unjustified ignores |
| Benchmarks | No fabricated soft-pass; >10% regression fails where configured | Stable baselines |

Do **not** claim “coverage passed at 90%” unless the blocking floor and measured report both show ≥90%.

## License

This project is licensed under the MIT License - see the [LICENSE](LICENSE) file for details.

## Support

- 📖 [Documentation](docs/)
- 🐛 [Issue Tracker](https://github.com/d-o-hub/rust-self-learning-memory/issues)
- 💬 [Discussions](https://github.com/d-o-hub/rust-self-learning-memory/discussions)

## Acknowledgments

- [libSQL](https://github.com/libsql/libsql) for the embedded database
- [redb](https://github.com/cberner/redb) for the embedded key-value store
- [tokio](https://github.com/tokio-rs/tokio) for asynchronous runtime
- [Turso](https://turso.tech/) for the cloud database service

---

<div align="center">

[Documentation](docs/) • [GitHub](https://github.com/d-o-hub/rust-self-learning-memory)

</div>
