//! List episodes command implementation

use super::types::{AppliedFilters, EpisodeListFiltered, EpisodeSortOrder, EpisodeSummary};
use crate::config::Config;
use crate::output::OutputFormat;
use chrono::Utc;
use do_memory_core::Episode;
use do_memory_core::SelfLearningMemory;
use do_memory_core::TaskOutcome as CoreTaskOutcome;

use super::types::TaskOutcome as CliTaskOutcome;

/// Maximum allowed limit for episode list operations
pub(super) const MAX_LIST_LIMIT: usize = 1000;

/// Minimum allowed limit for episode list operations
pub(super) const MIN_LIST_LIMIT: usize = 1;

/// Limit applied when neither the command line nor a saved filter names one.
pub(super) const DEFAULT_LIST_LIMIT: usize = 10;

/// Keep a requested limit inside the range the list pipeline supports.
pub(super) fn clamp_list_limit(limit: usize) -> usize {
    limit.clamp(MIN_LIST_LIMIT, MAX_LIST_LIMIT)
}

/// Lower-case label of the CLI outcome choice, matching the `--outcome` flag
/// spelling so the applied-filter echo and the filter itself cannot drift.
fn outcome_label(outcome: CliTaskOutcome) -> &'static str {
    match outcome {
        CliTaskOutcome::Success => "success",
        CliTaskOutcome::PartialSuccess => "partial_success",
        CliTaskOutcome::Failure => "failure",
    }
}

/// Variant-only match between a stored outcome and the requested CLI choice.
///
/// Payload text never participates: a failure reason mentioning "success" must
/// not match `--outcome success`, a partial success must not match it either,
/// and `Abstained` matches no choice at all (issue #1427). Episodes without an
/// outcome are filtered out by the caller.
fn outcome_matches(stored: &CoreTaskOutcome, requested: CliTaskOutcome) -> bool {
    matches!(
        (stored, requested),
        (CoreTaskOutcome::Success { .. }, CliTaskOutcome::Success)
            | (
                CoreTaskOutcome::PartialSuccess { .. },
                CliTaskOutcome::PartialSuccess
            )
            | (CoreTaskOutcome::Failure { .. }, CliTaskOutcome::Failure)
    )
}
/// Sort a fully filtered episode set using deterministic tie-breakers so
/// equal keys never reorder across pages.
fn sort_list_episodes(episodes: &mut [Episode], sort: EpisodeSortOrder) {
    match sort {
        EpisodeSortOrder::Newest => {
            episodes.sort_by(|a, b| {
                b.start_time
                    .cmp(&a.start_time)
                    .then_with(|| b.episode_id.cmp(&a.episode_id))
            });
        }
        EpisodeSortOrder::Oldest => {
            episodes.sort_by(|a, b| {
                a.start_time
                    .cmp(&b.start_time)
                    .then_with(|| a.episode_id.cmp(&b.episode_id))
            });
        }
        EpisodeSortOrder::Duration => {
            episodes.sort_by(|a, b| {
                let a_dur = a.end_time.map(|e| e - a.start_time);
                let b_dur = b.end_time.map(|e| e - b.start_time);
                b_dur
                    .cmp(&a_dur)
                    .then_with(|| b.start_time.cmp(&a.start_time))
                    .then_with(|| b.episode_id.cmp(&a.episode_id))
            });
        }
        EpisodeSortOrder::Relevance => {}
    }
}

/// Parse one explicit date bound, naming the flag and the offending value.
///
/// `None` means the operator omitted the bound, which stays unbounded; a value
/// that does not parse is an error rather than a silently widened query
/// (issue #1428).
fn parse_date_bound(
    flag: &str,
    value: Option<&str>,
) -> anyhow::Result<Option<chrono::DateTime<Utc>>> {
    match value {
        None => Ok(None),
        Some(raw) => chrono::DateTime::parse_from_rfc3339(raw)
            .map(|parsed| Some(parsed.with_timezone(&Utc)))
            .map_err(|e| {
                anyhow::anyhow!(
                    "Invalid {flag} value '{raw}': expected an RFC 3339 timestamp such as \
                     2026-01-31T12:00:00Z or 2026-01-31T13:00:00+01:00 ({e})"
                )
            }),
    }
}

/// Reject a range whose start is later than its end.
fn validate_date_range(
    since: Option<chrono::DateTime<Utc>>,
    until: Option<chrono::DateTime<Utc>>,
) -> anyhow::Result<()> {
    if let (Some(start), Some(end)) = (since, until) {
        if start > end {
            return Err(anyhow::anyhow!(
                "--since ({start}) must not be later than --until ({end})"
            ));
        }
    }
    Ok(())
}

#[expect(clippy::too_many_arguments)]
/// Fetch the complete matching set, apply every filter first, then sort and
/// paginate so ordering and offsets act on the full set rather than a window.
///
/// Shared with `episode filter apply`, so a saved filter returns exactly what
/// the equivalent `episode list` invocation returns (issue #1426).
pub(super) async fn prepare_list_results(
    task_type: Option<String>,
    status: Option<super::types::EpisodeStatus>,
    semantic_search: Option<String>,
    since: Option<String>,
    until: Option<String>,
    sort: EpisodeSortOrder,
    domain: Option<String>,
    tags: Option<String>,
    outcome: Option<super::types::TaskOutcome>,
    offset: usize,
    limit: usize,
    memory: &SelfLearningMemory,
    config: &Config,
) -> anyhow::Result<EpisodeListFiltered> {
    let completed_only = match &status {
        Some(super::types::EpisodeStatus::Completed) => Some(true),
        _ => None,
    };

    let mut episodes = match semantic_search {
        Some(semantic_query) => {
            crate::commands::embedding::activate_configured_semantic_service(memory, config)
                .await?;
            let semantic = memory
                .live_semantic_service()
                .await
                .ok_or_else(|| anyhow::anyhow!("Semantic service unavailable after activation"))?;
            let results = semantic
                .find_similar_episodes(
                    &semantic_query,
                    &do_memory_core::types::TaskContext::default(),
                    MAX_LIST_LIMIT,
                )
                .await?;
            results.into_iter().map(|result| result.item).collect()
        }
        None => memory
            .list_episodes(None, None, completed_only)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to list episodes: {}", e))?,
    };

    episodes.retain(|episode| match &status {
        Some(super::types::EpisodeStatus::InProgress) => !episode.is_complete(),
        Some(super::types::EpisodeStatus::Completed) => episode.is_complete(),
        None => true,
    });

    if let Some(tt) = &task_type {
        let tt_lower = tt.to_lowercase();
        episodes.retain(|episode| {
            episode
                .task_type
                .to_string()
                .to_lowercase()
                .contains(&tt_lower)
        });
    }

    let since_date = parse_date_bound("--since", since.as_deref())?;
    let until_date = parse_date_bound("--until", until.as_deref())?;
    validate_date_range(since_date, until_date)?;

    episodes.retain(|episode| {
        let episode_start = episode.start_time.with_timezone(&Utc);
        let after_since = since_date.map_or(true, |d| episode_start >= d);
        let before_until = until_date.map_or(true, |d| episode_start <= d);
        after_since && before_until
    });

    if let Some(dom) = &domain {
        let dom_lower = dom.to_lowercase();
        episodes.retain(move |episode| episode.context.domain.to_lowercase().contains(&dom_lower));
    }

    if let Some(tag_str) = &tags {
        let tag_list: Vec<String> = tag_str
            .split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        episodes.retain(|episode| {
            tag_list.iter().any(|tag| {
                episode
                    .context
                    .tags
                    .iter()
                    .chain(episode.tags.iter())
                    .any(|stored| stored.to_lowercase() == *tag)
            })
        });
    }

    if let Some(out) = &outcome {
        let requested = *out;
        episodes.retain(|episode| {
            episode
                .outcome
                .as_ref()
                .is_some_and(|stored| outcome_matches(stored, requested))
        });
    }

    sort_list_episodes(&mut episodes, sort.clone());

    let total_count = episodes.len();
    let episode_summaries: Vec<EpisodeSummary> = episodes
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|episode| {
            let ep_status = if episode.is_complete() {
                "completed"
            } else {
                "in_progress"
            };
            let duration_ms = episode
                .end_time
                .map(|end| (end - episode.start_time).num_milliseconds() as u64);

            EpisodeSummary {
                episode_id: episode.episode_id.to_string(),
                task_description: episode.task_description,
                status: ep_status.to_string(),
                created_at: episode.start_time.to_rfc3339(),
                duration_ms,
                steps_count: episode.steps.len(),
            }
        })
        .collect();

    let filtered_count = episode_summaries.len();
    let applied_filters = AppliedFilters {
        task_type,
        status: status.map(|s| format!("{:?}", s)),
        since,
        until,
        domain,
        tags,
        outcome: outcome.map(|o| outcome_label(o).to_string()),
        sort: format!("{:?}", sort),
        offset,
        limit,
    };

    Ok(EpisodeListFiltered {
        episodes: episode_summaries,
        total_count,
        filtered_count,
        applied_filters,
    })
}

#[expect(clippy::too_many_arguments)]
pub async fn list_episodes(
    task_type: Option<String>,
    mut limit: usize,
    status: Option<super::types::EpisodeStatus>,
    semantic_search: Option<String>,
    since: Option<String>,
    until: Option<String>,
    sort: EpisodeSortOrder,
    domain: Option<String>,
    tags: Option<String>,
    outcome: Option<super::types::TaskOutcome>,
    offset: usize,
    memory: &SelfLearningMemory,
    config: &Config,
    format: OutputFormat,
) -> anyhow::Result<()> {
    if let Some(ref task_type_str) = task_type {
        match task_type_str.as_str() {
            "code_generation" | "debugging" | "testing" | "analysis" | "documentation"
            | "refactoring" | "other" => {}
            _ => {
                return Err(anyhow::anyhow!(
                    "Invalid task type: '{}'.\n\
                 \nValid task types:\n\
                 • code_generation - Code generation tasks\n\
                 • debugging - Debugging and troubleshooting\n\
                 • testing - Test writing and execution\n\
                 • analysis - Code analysis and review\n\
                 • documentation - Documentation tasks\n\
                 • refactoring - Code refactoring\n\
                 • other - Other task types\n\
                 \nExample: memory-cli episode list --task-type debugging",
                    task_type_str
                ));
            }
        };
    }

    // Clamp limit to prevent resource exhaustion BEFORE any operations
    limit = clamp_list_limit(limit);

    let filtered_list = prepare_list_results(
        task_type,
        status,
        semantic_search,
        since,
        until,
        sort,
        domain,
        tags,
        outcome,
        offset,
        limit,
        memory,
        config,
    )
    .await?;

    #[cfg(feature = "turso")]
    {
        format.print_output(&filtered_list)
    }

    #[cfg(not(feature = "turso"))]
    {
        match format {
            OutputFormat::Json => {
                println!("{}", serde_json::to_string_pretty(&filtered_list)?);
            }
            OutputFormat::Yaml => {
                println!("{}", serde_yaml::to_string(&filtered_list)?);
            }
            OutputFormat::Human => {
                println!("Episodes ({} shown)", filtered_list.filtered_count);
                println!("Total count: {}", filtered_list.total_count);
                println!();
                for episode in &filtered_list.episodes {
                    println!("ID: {}", episode.episode_id);
                    println!("Task: {}", episode.task_description);
                    println!("Status: {}", episode.status);
                    println!("Created: {}", episode.created_at);
                    if let Some(duration) = episode.duration_ms {
                        println!("Duration: {}ms", duration);
                    }
                    println!("Steps: {}", episode.steps_count);
                    println!();
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "list_tests.rs"]
mod tests;
