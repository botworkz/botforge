//! The program in a job's pod (../botforge-contract/CONTRACT.md). The pod starts it without an
//! argument, to run its one job. The API calls it with a verb, by exec, in the same pod.
#![forbid(unsafe_code)]

mod files;
mod job;
mod procs;

use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Write},
    path::Path,
    process::ExitCode,
    thread::sleep,
    time::Duration,
};

use botforge_contract::{door::Part, pod};

/// Between two looks for a file that another process of the pod's writes.
const LOOK: Duration = Duration::from_millis(200);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    // For the tests, which have no /work.
    let work = std::env::var("BOTFORGE_JOB_WORK").unwrap_or_else(|_| pod::WORK.into());
    match call(Path::new(&work), &args) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("botforge-job: {e}");
            ExitCode::FAILURE
        }
    }
}

fn call(work: &Path, args: &[&str]) -> io::Result<u8> {
    procs::close_to_others()?;
    match args {
        [] => return job::run(work),
        [pod::PUT] => {
            if !files::put(work, BufReader::new(io::stdin().lock()))? {
                return Ok(pod::HAS as u8);
            }
        }
        [pod::LOG_OF, from, lines, search @ ..] if search.len() < 2 => {
            let number = |s: &str| s.parse::<u64>().map_err(io::Error::other);
            let from = Some(number(from)?).filter(|n| *n > 0);
            let search = search.first().map(|s| s.to_string());
            log(
                work,
                Part::new(from, Some(number(lines)? as usize), search),
                BufWriter::new(io::stdout()),
            )?;
        }
        [pod::WAIT] => {
            let end = files::at(work, pod::END);
            while !procs::has_ended() {
                sleep(LOOK);
            }
            io::copy(&mut files::open(&end)?, &mut io::stdout())?;
        }
        [pod::TAKE] if !procs::has_ended() => return Err(io::Error::other("the job hasn't ended")),
        [pod::TAKE] => files::take(work, BufWriter::new(io::stdout()))?,
        [pod::LEAVE] => drop(File::create(work.join(files::LEFT))?),
        _ => {
            return Err(io::Error::other(
                "the API calls it: put, log FROM LINES [SEARCH], wait, take or leave",
            ))
        }
    }
    Ok(0)
}

fn log(work: &Path, mut part: Part, mut out: impl Write) -> io::Result<()> {
    // Looked at first: a log read after its end has it all.
    let done = procs::has_ended();
    match files::open(&files::at(work, pod::LOG)) {
        Ok(f) => {
            let mut f = BufReader::new(f);
            let mut line = Vec::new();
            while f.read_until(b'\n', &mut line)? > 0 {
                let text = line.strip_suffix(b"\n").unwrap_or(&line);
                part.take(&String::from_utf8_lossy(text));
                line.clear();
            }
        }
        // A job that hasn't got its files yet.
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    serde_json::to_writer(&mut out, &part.answer(done))?;
    writeln!(out)
}
