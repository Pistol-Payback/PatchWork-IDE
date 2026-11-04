//! A run's console and its one outcome (ADR 0025 decision 8, `docs/design/cross-repo-testing.md`
//! §5). A message has a severity, its source line and its job; its text is what `print` and
//! `report` always wrote. Counts are kept apart from the lines, so a line the cap dropped never
//! drops an error. The outcome is set from facts, never from text.
use serde::Serialize;

use crate::Diagnostic;

/// A message's severity. `print` and `report` are information.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// One line of a run's console.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub severity: Severity,
    pub text: String,
    /// The source line that wrote it (the entry script's or a function's).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// The job that wrote it: a block id in `Scope Block`, absent for a file's or a run's one job.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
}

/// What a run reported, whatever its line cap kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub info: u64,
    pub warnings: u64,
    pub errors: u64,
    /// Results a script said it wanted to go wrong (`run:expect`): not errors.
    pub expected: u64,
}

impl Counts {
    pub fn add(&mut self, other: Counts) {
        self.info += other.info;
        self.warnings += other.warnings;
        self.errors += other.errors;
        self.expected += other.expected;
    }
}

/// How a job, a document or a run ended. Only `Passed` exits 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// Finished, declared `pass()`, reported no error, and waited for every handle.
    Passed,
    /// Reported an error, or called `fail`.
    Failed,
    /// Finished with no verdict, or left a handle unwaited.
    Inconclusive,
    /// The VM, a budget or the host stopped it.
    Crashed,
    Cancelled,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Passed => "passed",
            Outcome::Failed => "failed",
            Outcome::Inconclusive => "inconclusive",
            Outcome::Crashed => "crashed",
            Outcome::Cancelled => "cancelled",
        }
    }

    /// Whether the job stopped its edits from counting: a failed, crashed or cancelled job's
    /// document publishes nothing. An inconclusive job still finished its work.
    pub fn stops_publication(self) -> bool {
        matches!(
            self,
            Outcome::Failed | Outcome::Crashed | Outcome::Cancelled
        )
    }

    fn rank(self) -> u8 {
        match self {
            Outcome::Passed => 0,
            Outcome::Inconclusive => 1,
            Outcome::Failed => 2,
            Outcome::Crashed => 3,
            Outcome::Cancelled => 4,
        }
    }

    /// The worse of two outcomes.
    pub fn worst(self, other: Outcome) -> Outcome {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }

    /// One outcome for many jobs: `Passed` only when there was a job and every one passed, so an
    /// uncaptured job, or one that never finished, can't count.
    pub fn merge(outcomes: impl IntoIterator<Item = Outcome>) -> Outcome {
        outcomes
            .into_iter()
            .reduce(Outcome::worst)
            .unwrap_or(Outcome::Inconclusive)
    }

    /// A job's outcome from what happened to it: what stopped it, the errors it reported,
    /// whether it declared a pass, and whether it left a handle unwaited. `conditional` means a
    /// preview skipped an `execute` call, so nothing after it can be a finding.
    pub(crate) fn of_job(
        stop: Option<&Diagnostic>,
        errors: u64,
        passed: bool,
        open_handles: usize,
        conditional: bool,
    ) -> Outcome {
        match stop {
            Some(d) if d.code == "script.cancelled" => Outcome::Cancelled,
            Some(_) if conditional => Outcome::Inconclusive,
            Some(d) if d.code == "script.failed" => Outcome::Failed,
            Some(_) => Outcome::Crashed,
            None if errors > 0 => Outcome::Failed,
            None if !passed || open_handles > 0 || conditional => Outcome::Inconclusive,
            None => Outcome::Passed,
        }
    }
}

/// One job's record in a run's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRecord {
    /// The block in `Scope Block`, empty for a file's or a run's one job.
    pub id: String,
    pub outcome: Outcome,
    pub steps: u32,
    pub counts: Counts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Diagnostic>,
}
