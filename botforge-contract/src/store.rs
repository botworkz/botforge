//! The names in the store. All of a job's files are in the bucket RESULTS. The bucket's own rule removes
//! each of them some days after it was written, whatever else is there or isn't.

use crate::{JobId, Record};

pub const RESULTS: &str = "botforge-results";

/// The directory with all of a job's files.
pub fn job(id: JobId) -> String {
    format!("jobs/{id}/")
}

/// Written last: as far as the store knows, a job without it hasn't ended.
pub fn record(id: JobId) -> String {
    format!("jobs/{id}/record.json")
}

pub fn log(id: JobId) -> String {
    format!("jobs/{id}/log")
}

/// The highest number that a job had when one was dropped, so that no number is given twice while
/// anything is left of its job. It goes by its age like the rest.
pub const LAST: &str = "jobs/last";

/// The commit's files, from the queueing until the job has them. The name says whose they are: a number may have been given to a job that the API then lost sight
/// of, and that one must not find another's files.
pub fn tree(r: &Record) -> String {
    let commit = r.job.source.as_ref().map_or("none", |s| &s.commit);
    format!(
        "jobs/{}/tree/{}/{}/{commit}.tar",
        r.job.id, r.owner, r.request
    )
}

/// A file that the job made, by its path under `out/made/`, or None if that isn't one.
pub fn made(id: JobId, path: &str) -> Option<String> {
    is_path(path).then(|| format!("jobs/{id}/made/{path}"))
}

/// A relative path in one line, each of its names a name.
pub fn is_path(path: &str) -> bool {
    path.len() <= 900
        && !path.chars().any(char::is_control)
        && path.split('/').all(|n| !matches!(n, "" | "." | ".."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stays_under_its_job() {
        assert_eq!(
            made(12, "disk/disk.qcow2").as_deref(),
            Some("jobs/12/made/disk/disk.qcow2")
        );
        for path in ["", "/etc", "a//b", "../13/log", "a/..", "a\nb", "a/"] {
            assert_eq!(made(12, path), None, "{path:?}");
        }
    }
}
