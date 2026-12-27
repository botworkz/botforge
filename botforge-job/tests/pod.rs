//! The program as the pod and the API start it, on jobs of a line or two.

use std::{
    fs::{self, Permissions},
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};

use botforge_contract::{
    door::Answer,
    parcel::{self, Next},
    pod,
    protocol::Kind,
    End, Work,
};
use nix::{
    sys::signal::{kill, Signal},
    unistd::Pid,
};

struct Pod {
    work: PathBuf,
    first: Child,
}

impl Drop for Pod {
    fn drop(&mut self) {
        let _ = self.first.kill();
        let _ = self.first.wait();
        let _ = fs::remove_dir_all(&self.work);
    }
}

fn program(work: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_botforge-job"));
    let path = std::env::var("PATH").expect("PATH");
    c.env("BOTFORGE_JOB_WORK", work)
        .env("BOTFORGE_JOB_BOTFORGE", work.join("own/pin"))
        .env("BOTFORGE_JOB_MEMORY", work.join("own/memory.stat"))
        .env("BOTFORGE_JOB_PIN", "a/pin")
        .env_remove("APT_PROXY")
        .env("PATH", format!("{}:{path}", work.join("own").display()));
    c
}

const PIN: &str =
    "FROM b:1@sha256:0123456789012345678901234567890123456789012345678901234567890123\n";

impl Pod {
    fn new(name: &str) -> Pod {
        let work =
            std::env::temp_dir().join(format!("botforge-job-pod-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&work);
        // The image's botforge, which runs the commit's `job`; or, without one, says how it was called
        // and makes a file.
        fs::create_dir_all(work.join("own")).expect("own");
        fs::write(work.join("own/pin"), PIN).expect("pin");
        let botforge = work.join("own/botforge");
        let text = "#!/bin/sh\n[ ! -x job ] || exec ./job\necho \"botforge $*\"; cat prepared build/artifact/a/used\n\
                    mkdir -p build/artifact/v; echo it > build/artifact/v/v.qcow2\n";
        fs::write(&botforge, text).expect("botforge");
        fs::set_permissions(&botforge, Permissions::from_mode(0o755)).expect("mode");
        let first = program(&work)
            .stdout(Stdio::null())
            .spawn()
            .expect("the pod's process");
        Pod { work, first }
    }

    fn call(&self, args: &[&str], stdin: &[u8]) -> Output {
        let mut c = program(&self.work);
        c.args(args)
            .env("BOTFORGE_JOB_FIRST", self.first.id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut c = c.spawn().expect("a verb");
        // One that needs none of it may have ended already.
        match c.stdin.take().expect("stdin").write_all(stdin) {
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
            written => written.expect("written"),
        }
        c.wait_with_output().expect("its output")
    }

    /// Gives it a commit whose test is this script.
    fn run(&self, script: &str, work: Work) {
        let script = format!("#!/bin/sh\n{script}\n");
        assert_eq!(self.put(&[("job", &script)], work), Some(0));
    }

    /// Gives it a commit with these files, and a job.
    fn put(&self, files: &[(&str, &str)], work: Work) -> Option<i32> {
        let commit = self.work.join("commit");
        for (path, text) in files {
            let file = commit.join(path);
            fs::create_dir_all(file.parent().expect("a directory")).expect("made");
            fs::write(&file, text).expect("written");
            let mode = if text.starts_with("#!") { 0o755 } else { 0o644 };
            fs::set_permissions(&file, Permissions::from_mode(mode)).expect("mode");
        }
        let tar = Command::new("tar")
            .arg("-cC")
            .arg(&commit)
            .arg(".")
            .output()
            .expect("tar");
        let job = serde_json::to_vec(&work).expect("job");
        let mut p = Vec::new();
        let all: [(&str, &[u8]); 3] = [
            ("job.json", &job),
            ("tree.tar", &tar.stdout),
            ("uses/a/used", b"used\n"),
        ];
        for (path, bytes) in all {
            parcel::pack(&mut p, path, bytes.len() as u64, bytes).expect("packed");
        }
        p.extend(Next::End.line().as_bytes());
        self.call(&[pod::PUT], &p).status.code()
    }

    fn end(&self) -> End {
        serde_json::from_slice(&self.call(&[pod::WAIT], b"").stdout).expect("end.json")
    }

    /// None if it doesn't end within so many seconds.
    fn ends_within(&self, secs: u64) -> Option<End> {
        let mut c = program(&self.work);
        let mut c = c
            .arg(pod::WAIT)
            .env("BOTFORGE_JOB_FIRST", self.first.id().to_string())
            .stdout(Stdio::piped())
            .spawn()
            .expect("a wait");
        let until = Instant::now() + Duration::from_secs(secs);
        while c.try_wait().expect("the wait").is_none() {
            if Instant::now() > until {
                let _ = c.kill();
                let _ = c.wait();
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let said = c.wait_with_output().expect("its output").stdout;
        serde_json::from_slice(&said).ok()
    }

    fn log(&self, args: &[&str]) -> (Vec<String>, bool) {
        let args = [&[pod::LOG_OF], args].concat();
        match serde_json::from_slice(&self.call(&args, b"").stdout).expect("an answer") {
            Answer::Log { lines, done, .. } => (lines.into_iter().map(|l| l.text).collect(), done),
            other => panic!("{other:?}"),
        }
    }

    fn take(&self) -> Vec<(String, String)> {
        let mut got = Vec::new();
        parcel::unpack(
            &self.call(&[pod::TAKE], b"").stdout[..],
            |path, _, bytes| {
                got.push((path.to_string(), std::io::read_to_string(bytes)?));
                Ok(())
            },
        )
        .expect("a parcel");
        got
    }
}

fn work(kind: Kind) -> Work {
    Work {
        id: 12,
        kind,
        target: "v".into(),
        repo: "some-repo".into(),
        commit: "c0".into(),
        cpu_milli: 1500,
        memory: 5 << 30,
        disk: 1 << 30,
        timeout_secs: 60,
    }
}

fn exited(code: i32) -> End {
    End {
        exit_code: Some(code),
        timed_out: false,
    }
}

#[test]
fn a_job_from_its_files_to_its_leave() {
    let mut pod = Pod::new("whole");
    assert_eq!(pod.log(&["0", "50"]), (vec![], false));
    assert!(!pod.call(&[pod::TAKE], b"").status.success());
    pod.run(
        "echo first; sleep 300 & echo last; exit 7",
        work(Kind::Test),
    );
    let began = Instant::now();
    assert_eq!(pod.end(), exited(7));
    assert!(
        began.elapsed() < Duration::from_secs(30),
        "what it left running held it up"
    );
    assert_eq!(pod.put(&[], work(Kind::Test)), Some(pod::HAS));

    let its = PIN.trim_start_matches("FROM ").trim_end();
    let pin = format!(
        "botforge-job: botforge is {its}; the commit has no a/pin, so no pin to hold it to"
    );
    let log = ["botforge-job: some-repo at c0", &pin, "first", "last"];
    assert_eq!(
        pod.log(&["0", "50"]),
        (log.map(String::from).to_vec(), true)
    );
    assert_eq!(pod.log(&["3", "1"]).0, ["first"]);
    assert_eq!(pod.log(&["0", "9", "last"]).0, ["last"]);
    assert_eq!(pod.take(), [("log".to_string(), log.join("\n") + "\n")]);

    assert!(
        pod.first.try_wait().expect("the pod").is_none(),
        "it stays until it is told"
    );
    assert!(pod.call(&[pod::LEAVE], b"").status.success());
    assert!(pod.first.wait().expect("the pod").success());
}

#[test]
fn a_build_is_prepared_and_what_it_made_is_kept() {
    let pod = Pod::new("build");
    let files = [
        (
            ".botforge.prepare",
            "#!/bin/sh\necho \"prepared for $*\" > prepared\n",
        ),
        ("a/pin", PIN),
    ];
    assert_eq!(pod.put(&files, work(Kind::Build)), Some(0));
    assert_eq!(pod.end(), exited(0));
    let (log, _) = pod.log(&["3", "50"]);
    assert_eq!(
        log,
        [
            "botforge build v --memory 4096 --cpus 2",
            "prepared for build v",
            "used"
        ]
    );
    let took = pod.take();
    assert_eq!(
        took[1..],
        [("made/v/v.qcow2".to_string(), "it\n".to_string())]
    );
}

#[test]
fn a_commit_that_pins_another_botforge_is_refused() {
    let pod = Pod::new("pin");
    let other = PIN.replace("0123", "4567");
    assert_eq!(pod.put(&[("a/pin", &other)], work(Kind::Build)), Some(0));
    assert_eq!(pod.end(), exited(1));
    let (log, _) = pod.log(&["0", "1"]);
    assert!(log[0].contains("refused: the commit pins"), "{log:?}");
}

#[test]
fn a_job_whose_time_is_over_is_asked_to_end() {
    let pod = Pod::new("time");
    let job = Work {
        timeout_secs: 1,
        ..work(Kind::Test)
    };
    let began = Instant::now();
    pod.run("trap 'echo asked; exit 0' TERM; sleep 300 & wait", job);
    assert!(pod.end().timed_out);
    assert!(
        began.elapsed() < Duration::from_secs(15),
        "{:?}",
        began.elapsed()
    );
    let (log, _) = pod.log(&["3", "9"]);
    assert_eq!(
        log,
        ["asked", "botforge-job: ended: its 1 seconds are over"]
    );
}

#[test]
fn a_job_says_what_memory_and_disk_it_took() {
    let pod = Pod::new("memory");
    let stat = pod.work.join("own/memory.stat");
    let has = |anon: u64| format!("anon {anon}\nfile 99999999999\nshmem 1048576\nanon_thp 5\n");
    fs::write(&stat, has(300 << 20)).expect("written");
    let less = format!(
        "head -c 8M /dev/urandom > big; sleep 2; rm big; printf '{}' > '{}'; sleep 2",
        has(7),
        stat.display()
    );
    pod.run(&less, work(Kind::Test));
    assert_eq!(pod.end(), exited(0));
    let (log, _) = pod.log(&["3", "9"]);
    let said = "botforge-job: memory: 301 MiB at the most, its VM's file cache in it, of the 5120 that it asked for; disk: 8 MiB, of the ";
    // A few files of its own come on top.
    let said = log[0]
        .strip_prefix(said)
        .or(log[0].strip_prefix(&said.replace(": 8 M", ": 9 M")));
    assert!(
        said.is_some_and(|rest| rest.ends_with(" set aside for it")),
        "{log:?}"
    );
    assert_eq!(log.len(), 1);
}

#[test]
fn a_job_that_is_over_its_disk_is_ended_and_its_log_kept() {
    let pod = Pod::new("disk");
    let job = Work {
        disk: 4 << 20,
        ..work(Kind::Test)
    };
    pod.run("head -c 9000000 /dev/zero > z; exec sleep 300", job);
    assert_eq!(
        pod.end(),
        End {
            exit_code: None,
            timed_out: false
        }
    );
    let (log, _) = pod.log(&["3", "9"]);
    assert!(log[0].ends_with("MiB on disk, and asked for 4"), "{log:?}");
}

#[test]
fn a_file_without_a_name_counts_as_long_as_it_is_open() {
    let pod = Pod::new("nameless");
    let held = "exec 3> z; rm z; head -c 9000000 /dev/zero >&3; exec sleep 20";
    let job = Work {
        disk: 4 << 20,
        ..work(Kind::Test)
    };
    pod.run(held, job);
    let over = End {
        exit_code: None,
        timed_out: false,
    };
    assert_eq!(pod.ends_within(40), Some(over));
    let (log, _) = pod.log(&["3", "9"]);
    assert!(log[0].ends_with("MiB on disk, and asked for 4"), "{log:?}");
}

#[test]
fn a_log_that_the_job_removed_counts_too() {
    let pod = Pod::new("log-gone");
    let gone = "rm ../../out/log; yes | head -c 9000000; exec sleep 20";
    let job = Work {
        disk: 4 << 20,
        ..work(Kind::Test)
    };
    pod.run(gone, job);
    let over = End {
        exit_code: None,
        timed_out: false,
    };
    assert_eq!(pod.ends_within(40), Some(over));
    let (_, log) = &pod.take()[0];
    assert!(
        log.ends_with("MiB on disk, and asked for 4\n"),
        "{}",
        log.len()
    );
}

#[test]
fn a_job_has_no_say_in_how_or_when_it_ended() {
    let pod = Pod::new("word");
    let says = r#"
cd ../..; echo '{"exit_code":0,"timed_out":false}' > out/end.json; : > left; : > said
sleep 3; exit 7
"#;
    pod.run(says, work(Kind::Test));
    let began = Instant::now();
    while !pod.work.join("said").exists() {
        assert!(began.elapsed() < Duration::from_secs(20), "it never began");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!pod.log(&["0", "9"]).1, "it runs still");
    assert!(!pod.call(&[pod::TAKE], b"").status.success());
    assert_eq!(pod.ends_within(30), Some(exited(7)));
    assert_eq!(pod.take().len(), 1, "its log is still to be had");
}

#[test]
fn a_job_cannot_hold_up_its_end() {
    let pod = Pod::new("hold");
    let holds = "echo first; cd ../../out; mkfifo end.new; mkdir -p end.json/a/b; : > end.json/x; chmod 0 end.json/a\n\
                 rm log; mkfifo log; mkdir -p made; echo m > made/m; chmod 0 made/m; chmod 500 .";
    pod.run(holds, work(Kind::Test));
    assert_eq!(pod.ends_within(30), Some(exited(0)));
    let took = pod.take();
    assert!(took[0].1.contains("\nfirst\n"), "{took:?}");
    assert_eq!(took[1], ("made/m".to_string(), "m\n".to_string()));

    let pod = Pod::new("gone");
    let gone = "echo first; cd ../..; rm -r out; ln -s in out";
    pod.run(gone, work(Kind::Test));
    assert_eq!(pod.ends_within(30), Some(exited(0)));
    assert!(pod.take()[0].1.contains("\nfirst\n"));
}

/// What the API starts in the pod is no child of the job program, and a job of the same user can make
/// it work for itself.
#[test]
fn as_the_first_process_it_ends_all_the_others() {
    let mut apart = Command::new("unshare");
    apart.args(["--user", "--map-current-user", "--pid", "--mount-proc"]);
    apart.args(["--kill-child", "--"]);
    let may = Command::new(apart.get_program())
        .args(apart.get_args())
        .arg("true")
        .output();
    if !may.is_ok_and(|o| o.status.success()) {
        eprintln!("not tried: this machine gives a user no namespaces of its own");
        return;
    }
    let mut pod = Pod::new("others");
    let work_dir = pod.work.clone();
    let _ = pod.first.kill();
    let _ = pod.first.wait();
    apart.arg(env!("CARGO_BIN_EXE_botforge-job"));
    for (name, value) in program(&work_dir).get_envs() {
        match value {
            Some(value) => apart.env(name, value),
            None => apart.env_remove(name),
        };
    }
    let mut outer = apart.stdout(Stdio::null()).spawn().expect("unshare");
    let children = format!("/proc/{0}/task/{0}/children", outer.id());
    let first = loop {
        let said = fs::read_to_string(&children).unwrap_or_default();
        if let Some(pid) = said.split_whitespace().next() {
            break pid.to_string();
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // As the API does by exec.
    let mut other = Command::new("nsenter")
        .args(["-t", &first, "--user", "--preserve-credentials"])
        .args(["--pid", "--mount", "--", "sleep", "60"])
        .spawn()
        .expect("nsenter");
    std::thread::sleep(Duration::from_secs(1));
    assert!(other.try_wait().expect("the other").is_none(), "it runs");
    pod.run("true", work(Kind::Test));
    let until = Instant::now() + Duration::from_secs(20);
    let gone = loop {
        if other.try_wait().expect("the other").is_some() {
            break true;
        }
        if Instant::now() > until {
            break false;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = other.kill();
    let _ = outer.kill();
    let _ = outer.wait();
    assert!(gone, "it was let alone");
}

#[test]
fn a_pod_that_is_told_to_end_takes_its_job_with_it() {
    let mut pod = Pod::new("term");
    pod.run("echo $$ > pid; exec sleep 300", work(Kind::Test));
    let pid = pod.work.join("in/tree/pid");
    let began = Instant::now();
    while fs::read_to_string(&pid).unwrap_or_default().is_empty() {
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "it never started"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let job = fs::read_to_string(pid).expect("pid");
    let first = Pid::from_raw(pod.first.id() as i32);
    kill(first, Signal::SIGTERM).expect("told");
    assert_eq!(pod.first.wait().expect("the pod").code(), Some(143));
    assert!(
        !Path::new("/proc").join(job.trim()).exists(),
        "the job is still there"
    );
}

#[test]
fn a_build_whose_artifact_is_a_link_says_so() {
    let pod = Pod::new("link");
    let prepare =
        "#!/bin/sh\nmv build/artifact else; ln -s ../else build/artifact; echo x > prepared\n";
    let files = [(".botforge.prepare", prepare), ("a/pin", PIN)];
    assert_eq!(pod.put(&files, work(Kind::Build)), Some(0));
    let end = pod.end();
    let there = pod.work.join("in/tree/else/v/v.qcow2").exists();
    assert!(there, "the build made its file");
    let kept = pod.take().iter().any(|(path, _)| path == "made/v/v.qcow2");
    let (log, _) = pod.log(&["0", "50"]);
    let said = |l: &String| l.starts_with("botforge-job: ") && l.contains("build/artifact");
    assert!(
        kept || end != exited(0) || log.iter().any(said),
        "it succeeded, and nothing says that its file is lost: {log:?}"
    );
}
