//! The peak belongs to the invocation whose exit or signal the row names.

use super::*;
use crate::restart::executable;
use std::{os::unix::process::ExitStatusExt, process::Command};

#[test]
fn the_peak_runner_records_each_test_process_and_ends_as_it_ended() {
    let dir = files();
    let args = ["run", "kestrike-0123abcd", "--test-threads=4"];
    let large = |cmd| outcome(&run(cmd), 3, b"['--test-threads=4']\n");
    large(command(&dir.0, &args));
    executable(&dir.0.join("sim_worker-4567"), "#!/bin/sh\nkill -KILL $$\n");
    let out = run(command(&dir.0, &["run", "sim_worker-4567"]));
    assert_eq!(out.status.signal(), Some(libc::SIGKILL));
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
    let mut cmd = command(&dir.0, &args);
    cmd.env("PYTHONWARNINGS", "default");
    large(cmd);
    let rows = record(&dir.0);
    assert_eq!(rows.len(), 3);
    for i in [0, 2] {
        assert_eq!((&*rows[i].0, &*rows[i].1), ("kestrike-0123abcd", "exit 3"));
        assert!(rows[i].2 >= 64 << 10);
    }
    assert_eq!((&*rows[1].0, &*rows[1].1), ("sim_worker-4567", "signal 9"));
}

#[test]
fn the_peak_runner_that_leads_its_session_records_the_largest_process_its_binary_waited_for() {
    let dir = files();
    executable(
        &dir.0.join("cargo"),
        "#!/bin/sh\n/usr/bin/awk -v p=\"$PPID\" '$6 != p {exit 1}' /proc/self/stat || exit 7\n./memory length && exit 5\n",
    );
    let mut cmd = Command::new("/usr/bin/setsid");
    cmd.env_clear()
        .env("PEAK_RSS_RECORD", "peak-rss.txt")
        .current_dir(&dir.0)
        .args(["./runner", "run", "./cargo"]);
    outcome(&group::session(&dir.0, &mut cmd), 5, b"67108864\n");
    let rows = record(&dir.0);
    assert_eq!(rows.len(), 1);
    assert_eq!((&*rows[0].0, &*rows[0].1), ("cargo", "exit 5"));
    assert!(rows[0].2 >= 64 << 10);
}

#[test]
fn a_later_test_process_is_not_handed_the_peak_record_it_would_rewrite() {
    let dir = files();
    let observer = "#!/bin/sh\nexec /bin/sh -c 'printf \"record %s, beside %s\\n\" \"${PEAK_RSS_RECORD-None}\" \"$PEAK_RSS_BESIDE\"'\n";
    executable(&dir.0.join("sim_worker-4567"), observer);
    let mut control = Command::new(dir.0.join("sim_worker-4567"));
    control
        .env_clear()
        .env("PEAK_RSS_RECORD", "peak-rss.txt")
        .env("PEAK_RSS_BESIDE", "kept");
    outcome(&run(control), 0, b"record peak-rss.txt, beside kept\n");
    for (binary, stdout) in [
        ("kestrike-0123abcd", &b""[..]),
        ("sim_worker-4567", b"record None, beside kept\n"),
    ] {
        let mut cmd = command(&dir.0, &["run", binary]);
        cmd.env("PEAK_RSS_BESIDE", "kept");
        outcome(&run(cmd), 0, stdout);
    }
    let rows = record(&dir.0);
    assert_eq!(rows.len(), 2);
    assert_eq!((&*rows[0].0, &*rows[0].1), ("kestrike-0123abcd", "exit 0"));
    assert_eq!((&*rows[1].0, &*rows[1].1), ("sim_worker-4567", "exit 0"));
    assert!(rows[0].2 >= 64 << 10);
    let expected = format!(
        "the library's test process kestrike-0123abcd (exit 0) peaked at {} MiB resident, above its bound of 32 MiB\n",
        rows[0].2.div_ceil(1024)
    );
    outcome(
        &run(command(
            &dir.0,
            &["check", "peak-rss.txt", "kestrike-[0-9a-f]+", "32"],
        )),
        1,
        expected.as_bytes(),
    );
}
