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

fn no_default_acl(directory: &Path) {
    use std::os::fd::AsRawFd;
    let parent = fs::File::open(directory).unwrap();
    // SAFETY: the open directory owns the descriptor and the attribute name is NUL-terminated.
    if unsafe { libc::fremovexattr(parent.as_raw_fd(), c"system.posix_acl_default".as_ptr()) } != 0
    {
        let error = std::io::Error::last_os_error();
        assert!(
            matches!(error.raw_os_error(), Some(libc::ENODATA | libc::ENOTSUP)),
            "{error}"
        );
    }
}

#[test]
fn the_child_uses_all_three_streams_and_new_records_use_the_callers_umask() {
    for (mask, mode) in [("000", 0o666), ("027", 0o640)] {
        let dir = files();
        no_default_acl(&dir.0);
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

const OWN_WRITER: &str = "#!/bin/sh\n[ \"$PPID\" = \"$PEAK_RSS_RUNNER\" ] || exit 8\n/usr/bin/awk '/^VmHWM:/{print $2}' \"/proc/$$/status\" > \"$PEAK_RSS_OWN\" || exit 9\n";

fn judged(dir: &Path, name: &str, bounds: [&str; 2]) -> Output {
    run(command(
        dir,
        &["own", "peak-rss.txt", name, bounds[0], bounds[1]],
    ))
}

#[test]
fn a_binary_that_holds_little_and_waits_for_a_larger_child_passes_with_both_peaks_stated() {
    let dir = files();
    executable(
        &dir.0.join("net_unit-0123abcd"),
        &format!("{OWN_WRITER}./memory own\n"),
    );
    outcome(&run(command(&dir.0, &["run", "net_unit-0123abcd"])), 0, b"");
    let rows = own_record(&dir.0);
    assert_eq!(rows.len(), 1);
    let (name, end, tree, own) = &rows[0];
    assert_eq!((&**name, &**end), ("net_unit-0123abcd", "exit 0"));
    let own = own.expect("the binary left its own peak");
    assert!(
        *tree >= 64 << 10 && own < 16 << 10,
        "tree {tree}, own {own}"
    );
    let (own, tree) = (own.div_ceil(1024), tree.div_ceil(1024));
    let stated = |relation: &str, bound: u32| {
        format!(
            "the library's test process net_unit-0123abcd (exit 0) peaked at {own} MiB resident, \
             within its bound of 32 MiB, and the largest process of its tree at {tree} MiB \
             resident, {relation} that tree's bound of {bound} MiB\n"
        )
    };
    let name = "net_unit-[0-9a-f]+";
    outcome(
        &judged(&dir.0, name, ["32", "128"]),
        0,
        stated("within", 128).as_bytes(),
    );
    outcome(
        &judged(&dir.0, name, ["32", "48"]),
        1,
        stated("above", 48).as_bytes(),
    );
}

#[test]
fn a_binary_that_holds_more_than_its_bound_is_refused_on_its_own_peak() {
    let dir = files();
    outcome(
        &run(command(&dir.0, &["run", "kestrike-0123abcd", "own"])),
        0,
        b"",
    );
    let rows = own_record(&dir.0);
    assert_eq!(rows.len(), 1);
    let (_, end, tree, own) = &rows[0];
    let own = own.expect("the binary left its own peak");
    assert_eq!(end, "exit 0");
    assert!(own >= 64 << 10 && own <= *tree, "tree {tree}, own {own}");
    let line = format!(
        "the library's test process kestrike-0123abcd (exit 0) peaked at {} MiB resident, above \
         its bound of 32 MiB, and the largest process of its tree at {} MiB resident, within that \
         tree's bound of 128 MiB\n",
        own.div_ceil(1024),
        tree.div_ceil(1024)
    );
    outcome(
        &judged(&dir.0, "kestrike-[0-9a-f]+", ["32", "128"]),
        1,
        line.as_bytes(),
    );
}

#[test]
fn a_binary_that_leaves_no_own_peak_is_refused_by_name() {
    let dir = files();
    executable(&dir.0.join("net_unit-4567"), "#!/bin/sh\nkill -KILL $$\n");
    executable(
        &dir.0.join("storage_unit-cdef"),
        &format!("{OWN_WRITER}kill -KILL $$\n"),
    );
    executable(
        &dir.0.join("cell_unit-89ab"),
        "#!/bin/sh\nprintf '12x\\n' > \"$PEAK_RSS_OWN\"\n",
    );
    outcome(&run(command(&dir.0, &["run", "kestrike-0123abcd"])), 0, b"");
    let killed = run(command(&dir.0, &["run", "net_unit-4567"]));
    assert_eq!(killed.status.signal(), Some(libc::SIGKILL), "{killed:?}");
    let refused = run(command(&dir.0, &["run", "cell_unit-89ab"]));
    assert_eq!(refused.status.code(), Some(0), "{refused:?}");
    let said = String::from_utf8(refused.stderr).unwrap();
    let place = said
        .strip_prefix("peak-rss: no own peak read from '/tmp/peak-rss-own-")
        .and_then(|rest| rest.strip_suffix("/own': holds '12x\\n'\n"))
        .unwrap_or_else(|| panic!("{said}"));
    assert_eq!(place.len(), 8, "{said}");
    let written = run(command(&dir.0, &["run", "storage_unit-cdef"]));
    assert_eq!(written.status.signal(), Some(libc::SIGKILL), "{written:?}");
    let rows = own_record(&dir.0);
    let ends: Vec<_> = rows
        .iter()
        .map(|(name, end, _, own)| (&**name, &**end, *own))
        .collect();
    assert_eq!(
        ends,
        [
            ("kestrike-0123abcd", "exit 0", None),
            ("net_unit-4567", "signal 9", None),
            ("cell_unit-89ab", "exit 0", None),
            ("storage_unit-cdef", "signal 9", None),
        ]
    );
    for ((name, end, tree, _), pattern) in rows.iter().zip([
        "kestrike-[0-9a-f]+",
        "net_unit-[0-9a-f]+",
        "cell_unit-[0-9a-f]+",
        "storage_unit-[0-9a-f]+",
    ]) {
        let line = format!(
            "the library's test process {name} ({end}) has no own peak in its row beside the {} \
             MiB resident of its tree's largest process; the runner records none for a process \
             that a signal ended or that ran no exit handler, or where it made or read no file \
             for the figure\n",
            tree.div_ceil(1024)
        );
        outcome(
            &judged(&dir.0, pattern, ["4096", "4096"]),
            1,
            line.as_bytes(),
        );
    }
}

#[test]
fn an_own_peak_above_the_wait_s_is_no_figure_and_leaves_the_other_rows_judged() {
    let dir = files();
    executable(
        &dir.0.join("net_unit-4567"),
        "#!/bin/sh\nprintf '99999999999\\n' > \"$PEAK_RSS_OWN\"\n",
    );
    executable(&dir.0.join("cell_unit-89ab"), OWN_WRITER);
    let refused = run(command(&dir.0, &["run", "net_unit-4567"]));
    assert_eq!(refused.status.code(), Some(0), "{refused:?}");
    let said = String::from_utf8(refused.stderr).unwrap();
    assert!(
        said.contains("/own': holds 99999999999 KiB, above the wait's ")
            && said.ends_with(" KiB\n"),
        "{said}"
    );
    outcome(&run(command(&dir.0, &["run", "cell_unit-89ab"])), 0, b"");
    let rows = own_record(&dir.0);
    assert_eq!(rows[0].3, None);
    assert!(rows[1].3.is_some());
    assert_eq!(
        judged(&dir.0, "cell_unit-[0-9a-f]+", ["64", "64"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(
        judged(&dir.0, "net_unit-[0-9a-f]+", ["64", "64"])
            .status
            .code(),
        Some(1)
    );
}

#[test]
fn the_binary_s_file_is_its_user_s_alone_in_a_directory_of_its_own_under_a_narrow_umask() {
    let dir = files();
    fs::write(dir.0.join("runner.args"), b"").unwrap();
    fs::create_dir(dir.0.join("made")).unwrap();
    no_default_acl(&dir.0.join("made"));
    executable(
        &dir.0.join("net_unit-0123abcd"),
        &format!(
            "#!/bin/sh\n/usr/bin/stat -c '%a %n' \"$PEAK_RSS_OWN\" \"${{PEAK_RSS_OWN%/own}}\" | /usr/bin/sed 's| .*/made/peak-rss-own-........| D|'\n{}",
            OWN_WRITER.strip_prefix("#!/bin/sh\n").unwrap()
        ),
    );
    let mut cmd = launcher(&dir.0, "/bin/sh");
    cmd.env("TMPDIR", "made")
        .args(["-c", "umask 0277; exec ./runner run ./net_unit-0123abcd"]);
    outcome(&run(cmd), 0, b"600 D/own\n700 D\n");
    let rows = own_record(&dir.0);
    assert!(rows[0].3.is_some(), "{rows:?}");
}
