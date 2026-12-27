//! What a request may name and how much it may ask for, checked from its text alone.

use crate::door::Queue;
use crate::pod::Size;
use crate::protocol::{Source, Use};

pub const MIB: u64 = 1 << 20;
pub const GIB: u64 = 1 << 30;

/// What qemu itself needs beside its guest's memory, and the least that a guest gets.
const MEMORY_OVERHEAD: u64 = GIB;
pub const MIN_GUEST_MEMORY: u64 = 512 * MIB;

/// How a job's issue is given. Everybody sees it, so it is of a form that can't say more.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Issues {
    /// By its number, as a forge's: 123 or #123.
    #[default]
    Number,
    /// By an id in hex, as git's or Radicle's: its first 7 digits or more.
    Id,
}

/// The most that one job may have.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub max_cpu_milli: u64,
    pub max_memory: u64,
    pub max_disk: u64,
    pub max_timeout_secs: u64,
    pub issues: Issues,
}

impl Policy {
    /// What a job gets: what it asks for, or the usual, and `disk` if it says none.
    fn size(&self, q: &Queue, disk: u64) -> Result<Size, String> {
        let floor = MEMORY_OVERHEAD + MIN_GUEST_MEMORY;
        let size = Size {
            cpu_milli: q.cpu_milli.unwrap_or(4000),
            memory: q.memory.unwrap_or(4 * GIB + MEMORY_OVERHEAD),
            disk: q.disk.unwrap_or(disk),
            timeout_secs: q.timeout_secs.unwrap_or(3600),
        };
        if size.cpu_milli == 0 || size.timeout_secs == 0 {
            return Err("CPUs and minutes must be above zero".into());
        }
        if size.memory < floor {
            return Err(format!(
                "memory request {} MiB under the floor {} MiB (a size takes a unit: 7168M, 7G)",
                size.memory / MIB,
                floor / MIB
            ));
        }
        if size.cpu_milli > self.max_cpu_milli {
            return Err(format!(
                "cpu request {} over the cap {}",
                cpus(size.cpu_milli),
                cpus(self.max_cpu_milli)
            ));
        }
        for (what, asked, most) in [
            ("memory", size.memory, self.max_memory),
            ("disk", size.disk, self.max_disk),
        ] {
            if asked > most {
                return Err(format!(
                    "{what} request {} MiB over the cap {} MiB",
                    asked / MIB,
                    most / MIB
                ));
            }
        }
        if size.timeout_secs > self.max_timeout_secs {
            return Err(format!(
                "timeout over the cap of {}s",
                self.max_timeout_secs
            ));
        }
        Ok(size)
    }
}

fn cpus(milli: u64) -> String {
    format!("{}", milli as f64 / 1000.0)
}

/// A botforge target: a plain name, nothing a shell or a path could read as
/// more.
pub fn target(t: &str) -> Result<(), String> {
    if t.is_empty() || t.len() > 128 {
        return Err("target must be 1 to 128 characters".into());
    }
    if t.starts_with('-') || t.starts_with('.') {
        return Err(format!("target {t:?} may not start with - or ."));
    }
    if !t
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(format!(
            "target {t:?}: letters, digits, '.', '_' and '-' only"
        ));
    }
    Ok(())
}

/// A source: a plain name, as it goes into a path, and a whole commit, as it goes to git.
pub fn source(s: &Source) -> Result<(), String> {
    let name = s.repo.len() <= 64
        && s.repo.starts_with(|c: char| c.is_ascii_lowercase())
        && s.repo
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !name {
        return Err(format!(
            "repo {:?}: a name of lower-case letters, digits and '-'",
            s.repo
        ));
    }
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    if s.commit.len() != 40 || !s.commit.bytes().all(hex) {
        return Err(format!(
            "commit {:?}: all 40 hex digits of it are needed",
            s.commit
        ));
    }
    Ok(())
}

pub fn uses(all: &[Use]) -> Result<(), String> {
    if all.len() > 8 {
        return Err("a job uses at most 8 others".into());
    }
    Ok(())
}

/// An issue, in the one form that it is given in here.
pub fn issue(i: &str, by: Issues) -> Result<(), String> {
    let (ok, form) = match by {
        Issues::Id => (
            (7..=40).contains(&i.len())
                && i.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "its id: 7 to 40 of 0-9a-f",
        ),
        Issues::Number => {
            let n = i.strip_prefix('#').unwrap_or(i);
            let ok = (1..=9).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
            (ok, "its number: 123 or #123")
        }
    };
    ok.then_some(())
        .ok_or_else(|| format!("an issue is given by {form}"))
}

/// What a job is, in words: plain ones, as a list, a page and a terminal show them. An id alone
/// says nothing to who reads those.
pub fn name(n: &str) -> Result<(), String> {
    let plain = n.bytes().all(|b| (b' '..=b'~').contains(&b));
    if plain && n.len() <= 60 && n.trim() == n && n.split_whitespace().count() > 1 {
        Ok(())
    } else {
        Err("a job's name is two words or more, in plain ASCII, 60 characters at most".into())
    }
}

/// The caller's name for its request.
pub fn request(r: &str) -> Result<(), String> {
    let ok =
        (8..=64).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err("request must be 8 to 64 letters, digits and '-'".into())
    }
}

/// The whole request against the policy: the size of the job that it asks for. `disk` is for one that says none.
pub fn queue(q: &Queue, disk: u64, policy: &Policy) -> Result<Size, String> {
    target(&q.target)?;
    source(&Source {
        repo: q.repo.clone(),
        commit: q.commit.clone(),
    })?;
    request(&q.request)?;
    if let Some(i) = &q.issue {
        issue(i, policy.issues)?;
    }
    q.name.as_deref().map(name).transpose()?;
    uses(&q.uses)?;
    policy.size(q, disk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Kind;

    const POLICY: Policy = Policy {
        max_cpu_milli: 8000,
        max_memory: 16 * GIB,
        max_disk: 40 * GIB,
        max_timeout_secs: 4 * 3600,
        issues: Issues::Id,
    };

    fn job(kind: Kind, target: &str) -> Queue {
        Queue {
            repo: "some-repo".into(),
            commit: "0a".repeat(20),
            request: "0f8b2c1e-7d".into(),
            kind,
            target: target.into(),
            uses: vec![],
            name: Some("the lint, whole".into()),
            issue: None,
            cpu_milli: None,
            memory: None,
            disk: None,
            timeout_secs: None,
        }
    }

    fn ask(q: &Queue) -> Result<Size, String> {
        queue(q, GIB, &POLICY)
    }

    #[test]
    fn a_job_that_names_no_size_has_the_usual_one() {
        for kind in [Kind::Build, Kind::Test] {
            let s = ask(&job(kind, "disk")).unwrap();
            assert_eq!((s.cpu_milli, s.disk), (4000, GIB), "{kind:?}");
            assert_eq!((s.memory, s.timeout_secs), (5 * GIB, 3600), "{kind:?}");
        }
    }

    #[test]
    fn a_size_has_a_floor_and_a_cap() {
        let with = |kind, set: fn(&mut Queue)| {
            let mut q = job(kind, "disk");
            set(&mut q);
            ask(&q)
        };
        with(Kind::Build, |q| q.memory = Some(GIB + 512 * MIB)).unwrap();
        with(Kind::Test, |q| q.disk = Some(40 * GIB)).unwrap();
        with(Kind::Test, |q| q.timeout_secs = Some(4 * 3600)).unwrap();
        for set in [
            (|q| q.memory = Some(GIB + 511 * MIB)) as fn(&mut Queue),
            |q| q.memory = Some(17 * GIB),
            |q| q.cpu_milli = Some(0),
            |q| q.cpu_milli = Some(9000),
            |q| q.disk = Some(41 * GIB),
            |q| q.disk = Some(u64::MAX),
            |q| q.timeout_secs = Some(0),
            |q| q.timeout_secs = Some(5 * 3600),
        ] {
            assert!(with(Kind::Test, set).is_err());
        }
        let e = with(Kind::Test, |q| q.cpu_milli = Some(8500)).unwrap_err();
        assert!(e.contains("8.5 over the cap 8"), "{e}");
    }

    #[test]
    fn a_job_needs_no_name_and_no_other_kind_is_known() {
        let q = Queue {
            name: None,
            uses: vec![Use::Job(1)],
            ..job(Kind::Test, "disk")
        };
        ask(&q).unwrap();
        assert!(ask(&job(Kind::Build, "a/b")).is_err());
        assert!(serde_json::from_str::<Kind>(r#""command""#).is_err());
    }

    #[test]
    fn targets() {
        for ok in ["disk", "botforge-vm", "k8s_node.2"] {
            target(ok).unwrap();
        }
        for bad in [
            "",
            "-x",
            ".x",
            "a/b",
            "a b",
            "a;b",
            "$(x)",
            "ä",
            &"x".repeat(129),
        ] {
            assert!(target(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn what_a_job_uses() {
        uses(&vec![Use::Job(1); 8]).expect("8 of them");
        assert!(uses(&vec![Use::Job(1); 9]).is_err());
    }

    #[test]
    fn sources() {
        let ok = Source {
            repo: "some-repo".into(),
            commit: "0a".repeat(20),
        };
        source(&ok).unwrap();
        for repo in [
            "",
            "-x",
            "../x",
            "a/b",
            "a.git",
            "A",
            "a b",
            &"x".repeat(65),
        ] {
            let bad = Source {
                repo: repo.into(),
                ..ok.clone()
            };
            assert!(source(&bad).is_err(), "{repo:?}");
        }
        for commit in ["", "HEAD", "0a0a0a0", &"0A".repeat(20), &"--".repeat(20)] {
            let bad = Source {
                commit: commit.into(),
                ..ok.clone()
            };
            assert!(source(&bad).is_err(), "{commit:?}");
        }
    }

    #[test]
    fn requests() {
        issue("0a1b2c3", Issues::Id).unwrap();
        for good in ["1", "#123"] {
            issue(good, Issues::Number).unwrap();
            assert!(issue(good, Issues::Id).is_err());
        }
        for bad in ["", "#", "0a1b2c3", "##1", "1 2", "1234567890"] {
            assert!(issue(bad, Issues::Number).is_err(), "{bad:?}");
        }
        for bad in ["", "0a1b2c", "0A1B2C3", "the-fix", &"a".repeat(41)] {
            assert!(issue(bad, Issues::Id).is_err(), "{bad:?}");
        }
        name("the installer: two VMs inside").unwrap();
        name(&"ab ".repeat(20)[..59]).unwrap();
        for bad in [
            "",
            "0a1b2c3",
            " two words",
            "two words ",
            "two\nwords",
            "two \u{1b}[1mwords",
            "two w\u{202e}ords",
            &"ab ".repeat(21)[..62],
        ] {
            assert!(name(bad).is_err(), "{bad:?}");
        }
        request("0f8b2c1e-7d").unwrap();
        for bad in ["", "short", "with space", "a/b/c/d/e", &"x".repeat(65)] {
            assert!(request(bad).is_err(), "{bad:?}");
        }
    }
}
