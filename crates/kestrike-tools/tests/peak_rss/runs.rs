//! The peak belongs to the invocation whose exit or signal the row names.

use super::*;
use std::os::unix::{fs::PermissionsExt, process::ExitStatusExt};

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
        assert!(rows[i].2 >= 64 << 10 && rows[i].2 > rows[1].2);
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
    let mut cmd = launcher(&dir.0, "/usr/bin/setsid");
    cmd.args(["./runner", "run", "./cargo"]);
    outcome(&group::session(&dir.0, &mut cmd), 5, b"67108864\n");
    let rows = record(&dir.0);
    assert_eq!(rows.len(), 1);
    assert_eq!((&*rows[0].0, &*rows[0].1), ("cargo", "exit 5"));
    assert!(rows[0].2 >= 64 << 10);
}

#[test]
fn the_runner_defaults_a_fatal_signal_and_returns_its_number_plus_128_when_blocked() {
    for (mode, code, signal) in [
        ("--ignore-signal=TERM", None, Some(15)),
        ("--block-signal=TERM", Some(143), None),
    ] {
        let dir = files();
        let mut cmd = launcher(&dir.0, "/usr/bin/env");
        cmd.args([
            "--default-signal=TERM",
            "/usr/bin/env",
            mode,
            "./runner",
            "run",
        ])
        .args(["/usr/bin/env", "--default-signal=TERM"])
        .args(["/bin/sh", "-c", "kill -TERM $$"]);
        let out = run(cmd);
        assert_eq!(
            (out.status.code(), out.status.signal()),
            (code, signal),
            "{out:?}"
        );
        assert_eq!(record(&dir.0)[0].1, "signal 15");
    }
}

#[test]
fn the_child_uses_all_three_streams_and_new_records_use_the_callers_umask() {
    for (mask, mode) in [("000", 0o666), ("027", 0o640)] {
        let dir = files();
        use std::os::fd::AsRawFd;
        let parent = fs::File::open(&dir.0).unwrap();
        // SAFETY: the open directory owns the descriptor and the attribute name is NUL-terminated.
        if unsafe { libc::fremovexattr(parent.as_raw_fd(), c"system.posix_acl_default".as_ptr()) }
            != 0
        {
            let error = std::io::Error::last_os_error();
            assert!(
                matches!(error.raw_os_error(), Some(libc::ENODATA | libc::ENOTSUP)),
                "{error}"
            );
        }
        fs::write(dir.0.join("input"), b"payload\n").unwrap();
        let mut cmd = launcher(&dir.0, "/bin/sh");
        cmd.args(["-c", "umask \"$1\"; exec ./runner run /bin/sh -c 'read line && printf \"out %s\\n\" \"$line\" && printf \"err %s\\n\" \"$line\" >&2; exit 7' <input", "sh", mask]);
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(7));
        assert_eq!(out.stdout, b"out payload\n");
        assert_eq!(out.stderr, b"err payload\n");
        assert_eq!(record(&dir.0)[0].1, "exit 7");
        assert_eq!(
            fs::metadata(dir.0.join("peak-rss.txt"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            mode
        );
    }
}

#[test]
fn only_the_measured_child_supplies_the_peak_and_exit() {
    let dir = files();
    let mut peaks = Vec::new();
    for (binary, args, code) in [
        (
            "/usr/bin/awk",
            &["/^VmHWM:/{print $2}", "/proc/self/status"][..],
            0,
        ),
        ("kestrike-0123abcd", &["sample"], 3),
    ] {
        let mut cmd = command(&dir.0, &["run", binary]);
        cmd.env("PEAK_CASE_SIBLING", "1").args(args);
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        let sample: u64 = str::from_utf8(&out.stdout).unwrap().trim().parse().unwrap();
        let (name, end, peak) = record(&dir.0).pop().unwrap();
        assert_eq!(Path::new(binary).file_name().unwrap(), name.as_str());
        assert_eq!(end, format!("exit {code}"));
        assert!(
            sample > 0 && peak.abs_diff(sample) < 32 << 10,
            "sample {sample}, wait {peak}"
        );
        peaks.push(peak);
    }
    assert!(peaks[1] >= 64 << 10 && peaks[1] > peaks[0]);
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
