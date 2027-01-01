//! `launch` blocks SIGUSR1 in the child and leaves SIGUSR1 unblocked in the calling thread.

use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::measure::fio;
use kestrike_tools::measure::workload::Workload;
use kestrike_tools::tools::measure_judge::launch;

use super::{Bench, golden, read};
use crate::process_support::Pinned;

const RELEASE: &[u8] = b"fio-3.32\n";
const SPAN: u64 = 1 << 30;
const SIZE: u64 = 1_044_480;
const WHOLE: u64 = SPAN / SIZE * SIZE;
const LENGTH: u64 = SPAN + SIZE;
const MARK: u8 = 0xff;
const TOKEN: &str = "KESTRIKE_MEASURE_STORM";
const PAUSE: Duration = Duration::from_millis(1);
const LIMIT: Duration = Duration::from_secs(120);

/// SIGUSR1 is signal 10, and bit N - 1 of a `SigBlk` mask holds signal N.
const SIGUSR1_MASK: u64 = 1 << 9;

/// Prints the shell's own `SigBlk` mask. One `read` takes the whole text. A `read` of one line seeks
/// back to that line's end and the kernel renders the text again. The line `SigQ` ahead of the masks
/// counts the signals queued for every process of the user, and where that count has changed its
/// length the next line is cut or missed. Under `-p` Bash runs no file that `BASH_ENV` names.
const MASK_PRINTER: &str = r#"#!/bin/bash -p
IFS=$'\n' read -r -d '' -a lines < /proc/self/status
for line in "${lines[@]}"; do
  case $line in SigBlk:*) printf '%s\n' "${line#SigBlk:?}";; esac
done
"#;

#[test]
fn launch_starts_its_program_with_sigusr1_blocked_and_refuses_a_path_env_reads_otherwise() {
    let scratch = Bench::new();
    let printer = scratch.path().join("printer");
    crate::stand_in::executable(&printer, MASK_PRINTER);
    let printer = printer.to_str().expect("UTF-8");
    let mut command = launch(printer, &[]).expect("an absolute path with no '=' is taken");
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let run = crate::restart::bounded(command, Duration::from_secs(30));
    let shown = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{}: {shown}", run.status);
    let text = String::from_utf8(run.stdout).expect("UTF-8");
    let mask = u64::from_str_radix(text.trim_end(), 16).expect("one hexadecimal mask");
    assert_eq!(mask & SIGUSR1_MASK, SIGUSR1_MASK, "SigBlk is {text}");
    assert_eq!(libc::SIGUSR1, 10);
    let own = fs::read_to_string("/proc/thread-self/status").expect("the thread's status reads");
    let own = own.lines().find_map(|line| line.strip_prefix("SigBlk:\t"));
    let own = u64::from_str_radix(own.expect("a SigBlk line"), 16).expect("a hexadecimal mask");
    assert_eq!(
        own & SIGUSR1_MASK,
        0,
        "the case itself runs with SIGUSR1 open"
    );
    for refused in ["fio", "./fio", "/opt/a=b/fio", "/opt/fio=", ""] {
        let refusal = launch(refused, &[]).expect_err("the path is refused");
        let said = format!(
            "--fio {refused:?} is no absolute path with no '=', which /usr/bin/env takes as the \
             program"
        );
        assert_eq!(refusal, said);
    }
}

fn installed() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    let runs = |fio: &String| {
        let found = fs::metadata(fio);
        found.is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o100 != 0)
    };
    std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .filter_map(|directory| directory.join("fio").to_str().map(str::to_owned))
        .filter(|fio| !fio.contains('=') && runs(fio))
        .find(|fio| {
            let mut version = Command::new(fio);
            version.arg("--version").stdin(Stdio::null());
            let run = crate::restart::bounded(version, Duration::from_secs(30));
            run.status.success() && run.stdout == RELEASE
        })
}

fn derived_job() -> String {
    let mut text = String::from_utf8(read(&golden("workload.json"))).expect("UTF-8");
    for (from, to) in [
        ("[4096, 1048576]", "[1044480, 1048576]"),
        ("[0, 1]", "[1, 1]"),
        ("\"steady_s\": 2", "\"steady_s\": 20"),
    ] {
        assert_eq!(text.matches(from).count(), 1, "{from}");
        text = text.replacen(from, to, 1);
    }
    let workload = Workload::read(text.as_bytes()).expect("the workload reads");
    assert_eq!(workload.volume_gib() << 30, SPAN);
    let file = fio::job_file(&workload).expect("the workload is fit");
    let sized = format!("bs={SIZE}");
    let holds = |section: &str, line: &str| section.lines().any(|held| held == line);
    let rated = |section: &str| section.lines().any(|line| line.starts_with("rate="));
    let jobs: Vec<&str> = file
        .split("\n\n")
        .filter(|job| holds(job, "rw=write") && holds(job, &sized) && rated(job))
        .collect();
    let [job] = jobs[..] else {
        panic!("the job file holds one rated write job of {SIZE} bytes: {file}");
    };
    assert!(
        holds(job, "runtime=20") && holds(job, "time_based=1"),
        "{job}"
    );
    format!("{}\n", job.trim_end())
}

fn job_of(fio: u32, token: &OsStr) -> Option<Pinned> {
    let children = fs::read_to_string(format!("/proc/{fio}/task/{fio}/children")).ok()?;
    let mut ids = children.split_whitespace().filter_map(|id| id.parse().ok());
    ids.find_map(|id| Pinned::carrying(id, TOKEN, token).ok())
}

#[test]
fn a_run_of_sigusr1_moves_no_write_of_a_launched_job_past_its_last_whole_block_and_a_host_without_fio_skips_by_name()
 {
    let Some(program) = installed() else {
        println!("skip: no fio on PATH prints the release fio-3.32, so no job is run");
        return;
    };
    const { assert!(WHOLE < SPAN && WHOLE + SIZE > SPAN && WHOLE + SIZE <= LENGTH) };
    let scratch = Bench::new();
    let job = scratch.file("job.fio", derived_job().as_bytes());
    let device = scratch.sparse("device.img", LENGTH);
    let mut held = fs::OpenOptions::new();
    let mut held = held.read(true).write(true).open(&device).expect("it opens");
    let tail = usize::try_from(LENGTH - WHOLE).expect("the tail fits");
    held.seek(SeekFrom::Start(WHOLE)).expect("the file seeks");
    held.write_all(&vec![MARK; tail])
        .expect("the tail is marked");
    held.sync_all().expect("the marks are synced");
    let output = scratch.path().join("out.json");
    let arguments = [
        format!(
            "--filename={}",
            fio::device_word(&device).expect("one word")
        ),
        format!("--size={SPAN}"),
        "--output-format=json".to_owned(),
        format!("--output={}", output.to_str().expect("UTF-8")),
        job,
    ];
    let said = scratch.path().join("fio.err");
    let mut errors = fs::OpenOptions::new();
    let errors = errors.write(true).create_new(true).open(&said);
    let mut command = launch(&program, &arguments).expect("the path of fio is taken");
    command
        .env(TOKEN, scratch.path())
        .stdout(Stdio::null())
        .stderr(errors.expect("the file of fio's standard error is made"));
    let mut child = command.spawn().expect("env starts");
    let main = Pinned::child(&child);
    let begun = Instant::now();
    let (mut job, mut sent) = (None, 0_u64);
    let status = loop {
        if let Some(status) = child.try_wait().expect("fio is waited for") {
            break status;
        }
        assert!(begun.elapsed() < LIMIT, "fio ran past {LIMIT:?}");
        if job.is_none() {
            job = job_of(child.id(), scratch.path().as_os_str());
        }
        let taken = job.as_ref().map(|job: &Pinned| job.signal(libc::SIGUSR1));
        sent += u64::from(taken.is_some_and(|taken| taken.expect("the signal is sent")));
        std::thread::sleep(PAUSE);
    };
    main.released();
    if let Some(job) = job {
        job.released();
    }
    let said = fs::read_to_string(&said).expect("fio's standard error reads");
    let mut bytes = Vec::new();
    held.seek(SeekFrom::Start(WHOLE)).expect("the file seeks");
    held.read_to_end(&mut bytes).expect("the tail reads");
    assert_eq!(bytes.len(), tail, "the file keeps its length");
    let changed = bytes.iter().position(|&byte| byte != MARK);
    let changed = changed.map(|at| WHOLE + at as u64);
    assert_eq!(changed, None, "a byte at or past {WHOLE} changed: {said}");
    assert!(status.success(), "fio ended with {status}: {said}");
    assert!(
        sent > SPAN / SIZE,
        "{sent} signals reached the job, and a pass holds {} writes",
        SPAN / SIZE
    );
    let mut first = vec![0; usize::try_from(SIZE).expect("a block fits")];
    held.seek(SeekFrom::Start(0)).expect("the file seeks");
    held.read_exact(&mut first).expect("the first block reads");
    assert!(
        first.iter().any(|&byte| byte != 0),
        "the job wrote its first block"
    );
}
