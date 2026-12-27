//! The job itself: its files in place, the command that it is, and its end.

use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, pipe, Read, Seek, SeekFrom, Write},
    os::unix::fs::symlink,
    path::Path,
    process::{Command, Stdio},
    thread::{self, sleep},
    time::{Duration, Instant},
};

use botforge_contract::{
    pod,
    validate::{MIB, MIN_GUEST_MEMORY},
    End, Work,
};

use crate::{
    files::{self, at},
    procs::{self, Procs, Whose},
};

/// What qemu needs beside its guest's memory.
const QEMU: u64 = 1024 * MIB;
/// How long a job has to end by itself once its time is over.
const GRACE: Duration = Duration::from_secs(20);
/// In the image: a file with the one FROM line of the botforge that it is made from.
const BOTFORGE: &str = "/usr/local/share/botforge-job/botforge.Dockerfile";
/// What the pod's own processes have in memory, among the rest.
const MEMORY: &str = "/sys/fs/cgroup/memory.stat";

/// The log, and the container's own output beside it.
struct Log {
    file: File,
    /// How much of the job's output goes into it. What the program itself says always does.
    left: u64,
    most: u64,
    is_full: bool,
}

impl Log {
    fn new(file: File, most: u64) -> Log {
        Log {
            file,
            left: most,
            most,
            is_full: false,
        }
    }

    /// The job's own output, as far as there is room for it.
    fn output(&mut self, bytes: &[u8]) {
        let fits = bytes.len().min(self.left.try_into().unwrap_or(usize::MAX));
        self.write(&bytes[..fits]);
        self.left -= fits as u64;
        if fits < bytes.len() && !self.is_full {
            self.full();
        }
    }

    fn full(&mut self) {
        self.is_full = true;
        self.write(b"\n");
        let most = self.most / MIB;
        self.say(&format!(
            "the log has {most} MiB, and no more of the job's output is kept"
        ));
    }

    fn write(&mut self, bytes: &[u8]) {
        // A full disk doesn't end the job here: its own writes tell it.
        let _ = self.file.write_all(bytes);
        let mut out = io::stdout().lock();
        let _ = out.write_all(bytes).and_then(|()| out.flush());
    }

    fn say(&mut self, text: &str) {
        self.write(format!("botforge-job: {text}\n").as_bytes());
    }

    /// `files::own_out`, with a log that is no longer than it may be: the job can write to the file too.
    fn own_out(&mut self, work: &Path) -> io::Result<()> {
        // The program's own words come on top, and are few.
        if self.file.metadata()?.len() > self.most + MIB {
            self.file.set_len(self.most)?;
            self.file.seek(SeekFrom::End(0))?;
            self.full();
        }
        files::own_out(work, &mut self.file)
    }
}

/// Runs the one job of this pod, once it has come, and stays until the API has what it made.
pub fn run(work: &Path) -> io::Result<u8> {
    let procs = Procs::new()?;
    let job = at(work, pod::JOB);
    while !job.exists() {
        if procs.asked_to_end() {
            return Ok(143);
        }
        sleep(procs::LOOK);
    }
    fs::create_dir_all(work.join("out"))?;
    let log = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(at(work, pod::LOG))?;
    let mut log = Log::new(log, pod::LOG_MOST);
    let end = match ran(work, &procs, &mut log) {
        Ok(Some(end)) => end,
        Ok(None) => return Ok(143),
        Err(e) => {
            log.say(&e.to_string());
            End {
                exit_code: Some(1),
                timed_out: false,
            }
        }
    };
    log.own_out(work)?;
    files::end(work, &serde_json::to_vec(&end)?)?;
    while !work.join(files::LEFT).exists() && !procs.asked_to_end() {
        sleep(procs::LOOK);
    }
    Ok(0)
}

/// None if the pod is to end before the job has.
fn ran(work: &Path, procs: &Procs, log: &mut Log) -> io::Result<Option<End>> {
    let job: Work = serde_json::from_slice(&fs::read(at(work, pod::JOB))?)?;
    let limits = Limits {
        until: Instant::now() + Duration::from_secs(job.timeout_secs),
        work,
        disk: job.disk,
        memory: Cell::new(0),
        written: Cell::new(0),
    };
    log.say(&format!("{} at {}", job.repo, job.commit));
    let tree = at(work, pod::TREE);
    fs::create_dir(&tree)?;
    let tar = at(work, files::TREE_TAR);
    let mut unpack = Command::new("tar");
    unpack.arg("-xf").arg(&tar).arg("-C").arg(&tree);
    let Some(mut ended) = run_to_its_end(unpack, Whose::Ours, procs, log, &limits)? else {
        return Ok(None);
    };
    if ended == Ended::By(Some(0)) {
        fs::remove_file(tar)?;
        let before = files::uses(work)?;
        let command = command(work, &tree, &job, log)?;
        match run_to_its_end(command, Whose::Jobs, procs, log, &limits)? {
            Some(end) => ended = end,
            None => return Ok(None),
        }
        log.own_out(work)?;
        match files::made(work, &before) {
            Ok(took) => {
                if took.others > 0 {
                    log.say(&format!(
                        "{} links or other things in build/artifact aren't kept",
                        took.others
                    ));
                }
                for (path, size) in took.undone {
                    log.say(&format!(
                        "the disk of a VM whose build didn't end well isn't kept: {path}, {} MiB",
                        size >> 20
                    ));
                }
            }
            Err(e) => log.say(&format!("what it made isn't kept, or not all: {e}")),
        }
    }
    // So that the next one like it asks for what it needs.
    let peak = limits.memory.get();
    if peak > 0 {
        // A guest fills what it has with its files' cache, and from outside that is all in use.
        log.say(&format!(
            "memory: {} MiB at the most, its VM's file cache in it, of the {} that it asked for; disk: {} MiB, of the {} set aside for it",
            peak.div_ceil(MIB),
            job.memory / MIB,
            limits.written.get().div_ceil(MIB),
            job.disk / MIB
        ));
    }
    let (exit_code, timed_out) = match ended {
        Ended::By(code) => (code, false),
        Ended::Time => {
            log.say(&format!("ended: its {} seconds are over", job.timeout_secs));
            (None, true)
        }
        Ended::Disk(used) => {
            let (used, may) = (used.div_ceil(MIB), job.disk / MIB);
            log.say(&format!(
                "ended: it has {used} MiB on disk, and asked for {may}"
            ));
            (None, false)
        }
    };
    Ok(Some(End {
        exit_code,
        timed_out,
    }))
}

fn command(work: &Path, tree: &Path, job: &Work, log: &mut Log) -> io::Result<Command> {
    let home = work.join("home");
    fs::create_dir_all(&home)?;
    let cpus = job.cpu_milli.div_ceil(1000).max(1).to_string();
    let memory = job.memory.saturating_sub(QEMU).max(MIN_GUEST_MEMORY) / MIB;
    let memory = memory.to_string();
    // The variable is for the tests, which have no image.
    let own = std::env::var("BOTFORGE_JOB_BOTFORGE").unwrap_or_else(|_| BOTFORGE.into());
    let pin = std::env::var(pod::PIN).ok();
    log.say(&pinned(tree, pin.as_deref(), Path::new(&own))?);
    // Where botforge puts its downloads.
    let assets = at(work, pod::ASSETS);
    fs::create_dir_all(&assets)?;
    let _ = symlink(&assets, tree.join(".shasset-cache"));
    let mut command = Command::new("sh");
    command
        .args(["-c", PREPARED, "sh", job.kind.as_str(), &job.target])
        .args(["--memory", &memory, "--cpus", &cpus])
        .env("SHASSET_CACHE", assets)
        .current_dir(tree);
    command
        .env("HOME", home)
        .env("USER", "botforge")
        .env("LANG", "C.UTF-8");
    Ok(command)
}

/// The repo's own .botforge.prepare first, if it has one, and then botforge.
const PREPARED: &str = r#"
if [ -x .botforge.prepare ]; then ./.botforge.prepare "$1" "$2" || exit; fi
exec botforge "$@"
"#;

/// The one image that a file of FROM lines names, NAME:VERSION@sha256:DIGEST, or None.
fn from(text: &str) -> Option<&str> {
    let mut images = text.lines().filter_map(|l| {
        let mut words = l.split_whitespace();
        words.next().filter(|w| w.eq_ignore_ascii_case("from"))?;
        words.next()
    });
    let image = images.next().filter(|_| images.next().is_none())?;
    let (_, digest) = image.split_once("@sha256:")?;
    (digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit())).then_some(image)
}

/// If the operator names a file in which a repository pins its botforge image, another botforge doesn't
/// run its jobs.
fn pinned(tree: &Path, pin: Option<&str>, own: &Path) -> io::Result<String> {
    let Some(pin) = pin else {
        return Ok("the builder names no file that pins botforge".into());
    };
    let own = fs::read_to_string(own)
        .map_err(|e| io::Error::other(format!("this image doesn't say its botforge: {e}")))?;
    let own = from(&own).ok_or_else(|| io::Error::other("this image doesn't say its botforge"))?;
    let digest = |image: &str| image.rsplit('@').next().map(str::to_string);
    match fs::read_to_string(tree.join(pin)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(format!(
            "botforge is {own}; the commit has no {pin}, so no pin to hold it to"
        )),
        Err(e) => Err(e),
        Ok(text) => match from(&text) {
            Some(want) if digest(want) == digest(own) => {
                Ok(format!("botforge is {own}, as the commit pins it"))
            }
            Some(want) => Err(io::Error::other(format!(
                "refused: the commit pins {want}, and here is {own}"
            ))),
            None => Err(io::Error::other(format!(
                "refused: {pin} doesn't pin one botforge image by its sha256; here is {own}"
            ))),
        },
    }
}

struct Limits<'a> {
    until: Instant,
    work: &'a Path,
    disk: u64,
    /// The most seen, in the looks that there were.
    memory: Cell<u64>,
    written: Cell<u64>,
}

impl Limits<'_> {
    /// What the job has on disk now, which counts for the most.
    fn on_disk(&self) -> u64 {
        let used = files::on_disk(self.work) + procs::nameless(self.work);
        self.written.set(self.written.get().max(used));
        used
    }
}

/// The bytes in memory that aren't a file's: those the kernel can't take back, a guest's among them.
fn in_memory(stat: &str) -> u64 {
    let of = |l: &str| {
        let (what, bytes) = l.split_once(' ')?;
        bytes
            .parse::<u64>()
            .ok()
            .filter(|_| matches!(what, "anon" | "shmem"))
    };
    stat.lines().filter_map(of).sum()
}

#[derive(Debug, PartialEq)]
enum Ended {
    /// By itself, with this code, or by a signal.
    By(Option<i32>),
    Time,
    /// With so many bytes written.
    Disk(u64),
}

/// Runs it until it ends or is over a limit, and nothing that it started is left. None if the pod
/// is to end.
fn run_to_its_end(
    mut c: Command,
    whose: Whose,
    procs: &Procs,
    log: &mut Log,
    limits: &Limits,
) -> io::Result<Option<Ended>> {
    let (mut output, to) = pipe()?;
    c.stdin(Stdio::null()).stdout(to.try_clone()?).stderr(to);
    let name = c.get_program().to_string_lossy().into_owned();
    let child = c
        .spawn()
        .map_err(|e| io::Error::other(format!("{name} can't be started: {e}")))?
        .id();
    // It holds the pipe's other end, which has to be closed for the output to end.
    drop(c);
    thread::scope(|s| {
        s.spawn(move || {
            let mut bytes = [0; 64 * 1024];
            while let Ok(n @ 1..) = output.read(&mut bytes) {
                log.output(&bytes[..n]);
            }
        });
        let stat = std::env::var("BOTFORGE_JOB_MEMORY").unwrap_or_else(|_| MEMORY.into());
        let mut look = Instant::now();
        let ended = loop {
            if let Some(status) = procs.reap(child) {
                break Ended::By(status.code());
            }
            if procs.asked_to_end() {
                procs.end(Duration::from_secs(5), whose);
                return Ok(None);
            }
            let now = Instant::now();
            if now >= limits.until {
                procs.end(GRACE, whose);
                break Ended::Time;
            }
            if now >= look {
                let there = fs::read_to_string(&stat).map_or(0, |s| in_memory(&s));
                limits.memory.set(limits.memory.get().max(there));
                let used = limits.on_disk();
                if used > limits.disk {
                    // Not asked: it would write on.
                    break Ended::Disk(used);
                }
                // A tenth of the time at most, where there are very many files.
                look = now + (now.elapsed() * 10).max(Duration::from_secs(1));
            }
            sleep(procs::LOOK);
        };
        // What it left in the background would hold the output open too.
        procs.end(Duration::ZERO, whose);
        // One that was quick may have written since the last look.
        limits.on_disk();
        Ok(Some(ended))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_has_an_end_whoever_writes_it() {
        let work = std::env::temp_dir().join(format!("botforge-job-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(work.join("out")).expect("out");
        let path = at(&work, pod::LOG);
        let mut open = File::options();
        let file = open.read(true).write(true).create_new(true).open(&path);
        let mut log = Log::new(file.expect("a log"), 2 * MIB);
        let full = "\nbotforge-job: the log has 2 MiB, and no more of the job's output is kept\n";
        let half = vec![b'x'; MIB as usize];
        for _ in 0..5 {
            log.output(&half);
        }
        log.say("ended");
        let end = format!("{full}botforge-job: ended\n");
        let text = fs::read_to_string(&path).expect("the log");
        assert_eq!(text.len(), 2 * half.len() + end.len());
        assert!(text.ends_with(&end));

        // As long as its owner likes, and with nothing in it.
        let job = File::options().write(true).open(&path).expect("the file");
        job.set_len(1 << 40).expect("longer");
        log.own_out(&work).expect("own");
        log.say("ended");
        let text = fs::read_to_string(&path).expect("the log");
        assert_eq!(text.len(), 2 * half.len() + end.len());
        assert!(text.ends_with(&end));
        fs::remove_dir_all(work).expect("removed");
    }
}
