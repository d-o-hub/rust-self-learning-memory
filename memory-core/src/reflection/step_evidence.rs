//! Step-evidence classification shared by the reflection analyzers.
//!
//! A step's recorded [`ExecutionResult`] is evidence about that step alone: an
//! `Error` or a `Timeout` is a confirmed failure, `Success` is a success, and a
//! missing result is *unknown* — never a failure. The episode outcome is kept
//! separate (it says whether the task succeeded, not what each step observed),
//! and only confirmed failures feed the failure counts, the problematic-tool
//! selection and the streak analysis.

use crate::episode::Episode;
use crate::types::ExecutionResult;

/// Recorded evidence for a single step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepEvidence {
    /// The step recorded a success.
    Success,
    /// The step recorded a confirmed failure (error or timeout).
    Failure,
    /// The step recorded no result at all.
    Unknown,
}

/// Classify one step's recorded result.
pub(super) fn classify(result: Option<&ExecutionResult>) -> StepEvidence {
    match result {
        Some(ExecutionResult::Success { .. }) => StepEvidence::Success,
        Some(ExecutionResult::Error { .. } | ExecutionResult::Timeout) => StepEvidence::Failure,
        None => StepEvidence::Unknown,
    }
}

/// Longest step list a diagnostic reports before eliding the rest.
const MAX_REPORTED_STEPS: usize = 5;

/// Confirmed-failure evidence for one tool, collected in execution order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ToolFailureEvidence {
    /// Tool name as recorded on the steps.
    pub tool: String,
    /// Confirmed failures, consecutive or not.
    pub total: usize,
    /// Longest run of consecutive same-tool failures.
    pub longest_streak: usize,
    /// Step numbers bounding that run; present only when `longest_streak > 0`.
    pub longest_streak_steps: Option<(usize, usize)>,
    /// Bounded step numbers of confirmed failures, in execution order.
    pub steps: Vec<usize>,
    /// Whether any confirmed failure was elided from `steps`.
    pub steps_elided: usize,
}

impl ToolFailureEvidence {
    /// Render the bounded step positions, e.g. `steps 1, 3, 5, … (7 total)`.
    #[must_use]
    pub fn step_positions(&self) -> String {
        let listed = self
            .steps
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        if self.steps_elided > 0 {
            format!("steps {listed}, … ({} total)", self.total)
        } else {
            format!("steps {listed}")
        }
    }
}

/// Evidence accumulation for one tool while walking the episode.
struct Accumulator {
    total: usize,
    longest_streak: usize,
    longest_streak_steps: Option<(usize, usize)>,
    steps: Vec<usize>,
    steps_elided: usize,
}

impl Accumulator {
    fn new() -> Self {
        Self {
            total: 0,
            longest_streak: 0,
            longest_streak_steps: None,
            steps: Vec::new(),
            steps_elided: 0,
        }
    }

    fn record_failure(&mut self, step_number: usize) {
        self.total += 1;
        if self.steps.len() < MAX_REPORTED_STEPS {
            self.steps.push(step_number);
        } else {
            self.steps_elided += 1;
        }
    }
}

/// Collect confirmed-failure evidence per tool, walking the steps in execution
/// order.
///
/// A same-tool streak grows only while consecutive steps are confirmed failures
/// on the same tool; a success, an unknown result or a tool change ends it. The
/// result is sorted by total failures, then by longest streak, then by tool
/// name, so equal counts produce identical output on repeated runs.
pub(super) fn tool_failure_evidence(episode: &Episode) -> Vec<ToolFailureEvidence> {
    let mut evidence: std::collections::HashMap<&str, Accumulator> =
        std::collections::HashMap::new();

    // Current run of consecutive same-tool confirmed failures.
    let mut run_tool: Option<&str> = None;
    let mut run_len = 0usize;
    let mut run_start = 0usize;

    for step in &episode.steps {
        let step_number = step.step_number;
        match classify(step.result.as_ref()) {
            StepEvidence::Failure => {
                let accumulator = evidence
                    .entry(step.tool.as_str())
                    .or_insert_with(Accumulator::new);
                accumulator.record_failure(step_number);

                if run_tool == Some(step.tool.as_str()) {
                    run_len += 1;
                } else {
                    run_tool = Some(step.tool.as_str());
                    run_len = 1;
                    run_start = step_number;
                }

                let accumulator = evidence
                    .get_mut(step.tool.as_str())
                    .expect("entry inserted above");
                if run_len > accumulator.longest_streak {
                    accumulator.longest_streak = run_len;
                    accumulator.longest_streak_steps = Some((run_start, step_number));
                }
            }
            StepEvidence::Success | StepEvidence::Unknown => {
                run_tool = None;
                run_len = 0;
            }
        }
    }

    let mut collected: Vec<ToolFailureEvidence> = evidence
        .into_iter()
        .map(|(tool, accumulator)| ToolFailureEvidence {
            tool: tool.to_string(),
            total: accumulator.total,
            longest_streak: accumulator.longest_streak,
            longest_streak_steps: accumulator.longest_streak_steps,
            steps: accumulator.steps,
            steps_elided: accumulator.steps_elided,
        })
        .collect();

    collected.sort_by(|a, b| {
        b.total
            .cmp(&a.total)
            .then_with(|| b.longest_streak.cmp(&a.longest_streak))
            .then_with(|| a.tool.cmp(&b.tool))
    });
    collected
}

/// Count confirmed failures across the episode.
pub(super) fn confirmed_failure_count(episode: &Episode) -> usize {
    episode
        .steps
        .iter()
        .filter(|step| classify(step.result.as_ref()) == StepEvidence::Failure)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_recorded_results_and_missing_evidence() {
        assert_eq!(
            classify(Some(&ExecutionResult::Success {
                output: "ok".to_string()
            })),
            StepEvidence::Success
        );
        assert_eq!(
            classify(Some(&ExecutionResult::Error {
                message: "boom".to_string()
            })),
            StepEvidence::Failure
        );
        assert_eq!(
            classify(Some(&ExecutionResult::Timeout)),
            StepEvidence::Failure
        );
        assert_eq!(classify(None), StepEvidence::Unknown);
    }
}
