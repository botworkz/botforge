//! What goes into the job and what comes out of it. All under the work directory, which is the
//! job's own to write too: so what is taken out is looked at as anybody's.

use std::{
    collections::HashMap,
    fs::{self, File, Metadata, Permissions},
    io::{self, BufRead, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use nix::fcntl::OFlag;

use botforge_contract::{
    parcel::{self, Next},
    pod,
    store::is_path,
};

use crate::procs;

/// The API has all that it wants, and the pod may end.
pub const LEFT: &str = "left";

/// The commit's files as they came, for `job` to unpack.
pub const TREE_TAR: &str = "/work/in/tree.tar";

/// One of `pod`'s paths, in this work directory.
pub fn at(work: &Path, path: &str) -> PathBuf {
    let under = path.strip_prefix(pod::WORK).expect("it is in WORK");
    work.join(under.trim_start_matches('/'))
}

/// Takes the job's files, and puts all of them in place at once: that starts it. False if it has
/// them already.
pub fn put(work: &Path, from: impl BufRead) -> io::Result<bool> {
    let into = work.join("in");
    if into.exists() {
        return Ok(false);
    }
    // A name of its own, so that two at once don't mix.
    let new = work.join(format!("in.{}", std::process::id()));
    fs::create_dir(&new)?;
    let put = parcel::unpack(from, |path, _, bytes| {
        let to = new.join(path);
        fs::create_dir_all(to.parent().expect("it is in new"))?;
        io::copy(bytes, &mut File::create_new(&to)?)?;
        if path.starts_with("uses/") {
            fs::set_permissions(&to, Permissions::from_mode(0o755))?;
        }
        Ok(())
    })
    .and_then(|()| match new.join("job.json").exists() {
        true => fs::rename(&new, &into),
        false => Err(io::Error::other("there is no job.json in it")),
    });
    if put.is_err() {
        fs::remove_dir_all(&new)?;
    }
    match put {
        // Another was first: a directory isn't put over one with files.
        Err(_) if into.exists() => Ok(false),
        put => put.map(|()| true),
    }
}

/// To read, if it is a regular file: a job could have put a link there, or a pipe, whose opening
/// has no end.
pub fn open(file: &Path) -> io::Result<File> {
    let flags = OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK;
    let file = File::options()
        .read(true)
        .custom_flags(flags.bits())
        .open(file)?;
    match file.metadata()?.is_file() {
        true => Ok(file),
        false => Err(io::Error::other(
            "the job has put something else in a file's place",
        )),
    }
}

/// The regular files under a directory, by their paths in it, and how many other things there
/// were. No link is followed.
fn regular(dir: &Path) -> io::Result<(Vec<String>, usize)> {
    let (mut found, mut others) = (Vec::new(), 0);
    let mut dirs = vec![String::new()];
    while let Some(under) = dirs.pop() {
        let here = dir.join(&under);
        // One that a build closed to itself.
        let _ = fs::set_permissions(&here, Permissions::from_mode(0o755));
        for entry in fs::read_dir(here)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let name = entry.file_name().into_string();
            match name.map(|n| format!("{under}{n}")) {
                Ok(path) if is_path(&path) && kind.is_dir() => dirs.push(path + "/"),
                Ok(path) if is_path(&path) && kind.is_file() => found.push(path),
                _ => others += 1,
            }
        }
    }
    found.sort();
    Ok((found, others))
}

/// What is written in there, in bytes, as far as it can be read while a job goes on writing.
pub fn on_disk(dir: &Path) -> u64 {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter_map(|e| Some((e.path(), e.metadata().ok()?)))
        .map(|(path, m)| {
            // A file with several names counts once.
            let own = m.blocks() * 512 / m.nlink().max(1);
            match m.is_dir() {
                true => m.blocks() * 512 + on_disk(&path),
                false => own,
            }
        })
        .sum()
}

/// The files that were in `build/artifact` before the job, each as it was then.
pub type Before = HashMap<String, (u64, u64, i64, i64)>;

fn as_it_is(file: &Path) -> io::Result<(u64, u64, i64, i64)> {
    let m = fs::symlink_metadata(file)?;
    Ok((m.ino(), m.size(), m.mtime(), m.mtime_nsec()))
}

/// Puts what the job uses under the tree's `build/artifact`.
pub fn uses(work: &Path) -> io::Result<Before> {
    let (from, artifact) = (at(work, pod::USES), artifact(work));
    if !from.exists() {
        return Ok(Before::new());
    }
    let (found, _) = regular(&from)?;
    for path in &found {
        let to = artifact.join(path);
        fs::create_dir_all(to.parent().expect("it is in artifact"))?;
        if to.exists() {
            let said = format!("the commit has a build/artifact/{path} of its own");
            return Err(io::Error::other(said));
        }
        fs::rename(from.join(path), to)?;
    }
    let mut before = Before::new();
    for path in regular(&artifact)?.0 {
        let was = as_it_is(&artifact.join(&path))?;
        before.insert(path, was);
    }
    Ok(before)
}

pub fn artifact(work: &Path) -> PathBuf {
    at(work, pod::TREE).join("build/artifact")
}

/// What botforge calls the disk of a VM while it builds, and once the build has failed: gigabytes that nobody
/// asked for. One that is killed, as for its disk, has no time to rename it.
const UNDONE: [&str; 2] = [".partial", ".partial.failed"];

/// What a job made: how many files were moved, how many things that are no files were left, and the
/// disks of builds that didn't end well, which were left too, with their bytes.
#[derive(Debug, Default, PartialEq)]
pub struct Took {
    pub files: usize,
    pub others: usize,
    pub undone: Vec<(String, u64)>,
}

/// Moves what the job made to `out/made`: the files of `build/artifact` that weren't there before,
/// or not as they are now.
pub fn made(work: &Path, before: &Before) -> io::Result<Took> {
    let (artifact, made) = (artifact(work), at(work, pod::MADE));
    fs::create_dir_all(&made)?;
    // The commit's own, or a link that the job put there: what that leads to it didn't make here.
    let real = at(work, pod::TREE).canonicalize()?.join("build/artifact");
    if artifact.symlink_metadata().is_err() {
        return Ok(Took::default());
    }
    if !artifact.is_dir() || artifact.canonicalize()? != real {
        return Err(io::Error::other(
            "build/artifact is no directory of its own",
        ));
    }
    let (found, others) = regular(&artifact)?;
    let mut took = Took {
        others,
        ..Took::default()
    };
    for path in found {
        let file = artifact.join(&path);
        if before.get(&path) == Some(&as_it_is(&file)?) {
            continue;
        }
        if UNDONE.iter().any(|end| path.ends_with(end)) {
            let size = file.symlink_metadata()?.len();
            took.undone.push((path, size));
            continue;
        }
        let to = made.join(&path);
        fs::create_dir_all(to.parent().expect("it is in made"))?;
        fs::rename(&file, &to)?;
        // One that a build closed to itself.
        fs::set_permissions(&to, Permissions::from_mode(0o644))?;
        took.files += 1;
    }
    Ok(took)
}

/// Takes away whatever a job has put there.
fn clear(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(m) if m.is_dir() => {
            // Some that it closed to itself: what is in those can't be removed.
            let mut dirs = vec![path.to_path_buf()];
            while let Some(dir) = dirs.pop() {
                fs::set_permissions(&dir, Permissions::from_mode(0o700))?;
                for entry in fs::read_dir(dir)? {
                    let entry = entry?;
                    if entry.file_type()?.is_dir() {
                        dirs.push(entry.path());
                    }
                }
            }
            fs::remove_dir_all(path)
        }
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// `out` as the program needs it, whatever the job has done to it, with its log in it: `log` is that
/// one, still open. Only once nothing of the job's runs.
pub fn own_out(work: &Path, log: &mut File) -> io::Result<()> {
    let (out, path) = (work.join("out"), at(work, pod::LOG));
    if !out.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        clear(&out)?;
        fs::create_dir(&out)?;
    }
    fs::set_permissions(&out, Permissions::from_mode(0o755))?;
    let id = |m: Metadata| (m.dev(), m.ino());
    if path.symlink_metadata().map(id).ok() != Some(id(log.metadata()?)) {
        clear(&path)?;
        let mut new = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        log.rewind()?;
        io::copy(log, &mut new)?;
        *log = new;
    }
    Ok(())
}

/// Writes the end, whole or not at all, and says it. Only once nothing of the job's runs.
pub fn end(work: &Path, end: &[u8]) -> io::Result<()> {
    let (new, to) = (work.join("out/end.new"), at(work, pod::END));
    // What the job put there: a pipe, whose opening has no end, or its own word for how it ended.
    for path in [&new, &to, &work.join(LEFT)] {
        clear(path)?;
    }
    File::create_new(&new)?.write_all(end)?;
    fs::rename(new, to)?;
    procs::say_ended()
}

/// The log and all that was made, as a parcel. It leaves them where they are.
pub fn take(work: &Path, mut to: impl Write) -> io::Result<()> {
    let mut pack = |name: &str, file: &Path| {
        // One that the job put there itself, and closed.
        let _ = fs::set_permissions(file, Permissions::from_mode(0o644));
        let file = open(file)?;
        parcel::pack(&mut to, name, file.metadata()?.len(), file)
    };
    pack("log", &at(work, pod::LOG))?;
    let made = at(work, pod::MADE);
    if made.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        for path in regular(&made)?.0 {
            pack(&format!("made/{path}"), &made.join(&path))?;
        }
    }
    to.write_all(Next::End.line().as_bytes())?;
    to.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("botforge-job-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).expect("a directory");
        d
    }

    fn parcel(files: &[(&str, &str)]) -> Vec<u8> {
        let mut p = Vec::new();
        for (path, text) in files {
            parcel::pack(&mut p, path, text.len() as u64, text.as_bytes()).expect("packed");
        }
        p.extend(Next::End.line().as_bytes());
        p
    }

    #[test]
    fn a_cut_parcel_starts_nothing_and_the_second_is_not_taken() {
        let work = dir("put");
        let whole = parcel(&[("job.json", "{}"), ("uses/a/b", "x")]);
        for cut in 0..whole.len() {
            assert!(put(&work, &whole[..cut]).is_err(), "{cut} bytes");
            assert_eq!(fs::read_dir(&work).expect("work").count(), 0);
        }
        assert!(put(&work, &parcel(&[("tree.tar", "")])[..]).is_err());
        assert!(put(&work, &whole[..]).expect("put"));
        let mode = fs::metadata(work.join("in/uses/a/b")).expect("b").mode();
        assert_eq!(mode & 0o777, 0o755);
        assert!(!put(&work, &parcel(&[("job.json", "other")])[..]).expect("no put"));
        assert_eq!(fs::read(at(&work, pod::JOB)).expect("job"), b"{}");
        fs::remove_dir_all(work).expect("removed");
    }

    #[test]
    fn only_what_is_new_was_made_and_no_link_is_followed() {
        let work = dir("made");
        put(&work, &parcel(&[("job.json", "{}"), ("uses/v/v", "v")])[..]).expect("put");
        let artifact = artifact(&work);
        fs::create_dir_all(at(&work, pod::TREE)).expect("tree");
        let before = uses(&work).expect("uses");
        fs::write(artifact.join("v/v"), "changed").expect("write");
        fs::create_dir(artifact.join("new")).expect("dir");
        fs::write(artifact.join("new/closed"), "n").expect("write");
        fs::set_permissions(artifact.join("new/closed"), Permissions::from_mode(0o0))
            .expect("mode");
        symlink("/etc/passwd", artifact.join("new/link")).expect("link");
        symlink("/etc", artifact.join("etc")).expect("link");
        fs::write(artifact.join("new/vm.qcow2.partial.failed"), "disk").expect("write");
        fs::write(artifact.join("v/killed.qcow2.partial"), "large").expect("write");
        let want = Took {
            files: 2,
            others: 2,
            undone: vec![
                ("new/vm.qcow2.partial.failed".into(), 4),
                ("v/killed.qcow2.partial".into(), 5),
            ],
        };
        assert_eq!(made(&work, &before).expect("made"), want);

        fs::write(at(&work, pod::LOG), "l\n").expect("log");
        for _ in 0..2 {
            let (mut out, mut got) = (Vec::new(), Vec::new());
            take(&work, &mut out).expect("take");
            parcel::unpack(&out[..], |path, _, bytes| {
                got.push((path.to_string(), io::read_to_string(bytes)?));
                Ok(())
            })
            .expect("a parcel");
            let want = [
                ("log", "l\n"),
                ("made/new/closed", "n"),
                ("made/v/v", "changed"),
            ];
            assert_eq!(got, want.map(|(p, t)| (p.to_string(), t.to_string())));
        }
        fs::remove_file(at(&work, pod::LOG)).expect("log");
        nix::unistd::mkfifo(&at(&work, pod::LOG), nix::sys::stat::Mode::S_IRWXU).expect("pipe");
        assert!(
            take(&work, Vec::new()).is_err(),
            "it doesn't wait for a pipe"
        );
        fs::remove_dir_all(work).expect("removed");
    }

    #[test]
    fn an_artifact_directory_that_is_a_link_is_refused() {
        let work = dir("link");
        let tree = at(&work, pod::TREE);
        fs::create_dir_all(tree.join("build")).expect("tree");
        fs::create_dir(work.join("else")).expect("else");
        fs::write(work.join("else/x"), "x").expect("x");
        symlink(work.join("else"), tree.join("build/artifact")).expect("link");
        assert!(made(&work, &Before::new()).is_err());
        fs::remove_file(tree.join("build/artifact")).expect("the link");
        assert_eq!(made(&work, &Before::new()).expect("made"), Took::default());
        fs::remove_dir_all(work).expect("removed");
    }
}
