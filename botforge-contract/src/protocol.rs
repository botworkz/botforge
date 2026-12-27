//! A job, as the builder and those who ask it speak of one.

use serde::{Deserialize, Serialize};

use crate::JobId;

/// A request longer than this is refused unread.
pub const MAX_LINE: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Build,
    Test,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Build => "build",
            Kind::Test => "test",
        }
    }
}

/// A commit of a repository that the builder knows.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub repo: String,
    /// In full: 40 hex digits.
    pub commit: String,
}

/// Something built before, for a job to use.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Use {
    /// All that a job of the caller's own made, which succeeded.
    Job(JobId),
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
}

impl State {
    pub fn is_done(self) -> bool {
        !matches!(self, State::Queued | State::Running)
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct JobInfo {
    pub id: JobId,
    pub kind: Kind,
    pub target: String,
    /// Its owner's to see, and nobody else's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<Use>,
    /// What it is, in its owner's words, which others are shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The issue it is for, which others are shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    pub state: State,
    pub cpu_milli: u64,
    pub memory: u64,
    pub disk: u64,
    pub duration_secs: u64,
    /// Unix seconds.
    pub queued_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub exit_code: Option<i32>,
    /// The build node that it runs or ran on, once that is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// What it waits for, as of this answer: queued, for its place; running, once it has passed, for room
    /// in the store. Not kept in its record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<String>,
    /// What its owner had better know: as it is queued, in that one answer alone; and once it has ended,
    /// which older jobs went to make room for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What another client's job is called if it has no issue.
pub const OTHER: &str = "other work";

/// Another client's job that hasn't ended, as `list` shows it to everyone: who runs what, and since
/// when. Its commit, its log and its files stay its owner's.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
pub struct Seen {
    pub id: JobId,
    pub owner: String,
    pub kind: Kind,
    /// The issue that its owner gave for it, or else OTHER.
    pub target: String,
    /// What it is, in its owner's words, if they gave any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub state: State,
    /// What it asks for, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<u64>,
    /// Unix seconds: when it started, or was queued if it hasn't.
    pub since: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Queued: what it waits for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<String>,
}

/// What the build nodes have for jobs, what the running ones were given of it, and the rest.
#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
pub struct Capacity {
    pub capacity_cpu_milli: u64,
    pub capacity_memory: u64,
    pub committed_cpu_milli: u64,
    pub committed_memory: u64,
    pub free_cpu_milli: u64,
    pub free_memory: u64,
    pub running: u64,
    pub queued: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states() {
        assert!(!State::Queued.is_done() && !State::Running.is_done());
        assert!(State::TimedOut.is_done() && State::Cancelled.is_done());
    }
}
