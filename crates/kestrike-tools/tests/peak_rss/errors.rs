//! An append failure is diagnostic. Start and wait failures provide no measurement.

use super::*;
use std::ffi::OsStr;

#[test]
fn failed_open_or_write_keeps_the_binary_exit_and_reports_the_record() {
    let dir = files();
    for (path, label, error) in [
        (None, "None", "No such file or directory"),
        (Some(""), "''", "No such file or directory"),
        (Some("."), "'.'", "Is a directory"),
        (Some("/dev/full"), "'/dev/full'", "not a regular file"),
        (
            Some("linked.txt"),
            "'linked.txt'",
            "Too many levels of symbolic links",
        ),
        (
            Some("absent-link.txt"),
            "'absent-link.txt'",
            "Too many levels of symbolic links",
        ),
        (Some("pipe.txt"), "'pipe.txt'", "No such device or address"),
    ] {
        let pipe = std::ffi::CString::new(dir.0.join("pipe.txt").to_str().unwrap()).unwrap();
        if fs::symlink_metadata(dir.0.join("pipe.txt")).is_err() {
            // SAFETY: `pipe` is a NUL-terminated path.
            assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        }
        fs::write(dir.0.join("target.txt"), b"").unwrap();
        for (link, target) in [
            ("linked.txt", "target.txt"),
            ("absent-link.txt", "absent.txt"),
        ] {
            if fs::symlink_metadata(dir.0.join(link)).is_err() {
                symlink(target, dir.0.join(link)).unwrap();
            }
        }
        let mut cmd = command(&dir.0, &["run", "/bin/sh", "-c", "printf measured; exit 3"]);
        if let Some(path) = path {
            cmd.env("PEAK_RSS_RECORD", path);
        } else {
            cmd.env_remove("PEAK_RSS_RECORD");
        }
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(out.stdout, b"measured");
        assert_eq!(
            out.stderr,
            format!("peak-rss: recording to PEAK_RSS_RECORD={label} failed: {error}\n").as_bytes()
        );
        assert_eq!(fs::read(dir.0.join("target.txt")).unwrap(), b"");
        assert!(fs::symlink_metadata(dir.0.join("absent.txt")).is_err());
    }
}

#[test]
fn a_record_at_the_null_device_takes_the_row_and_keeps_the_binary_exit() {
    let dir = files();
    let mut cmd = command(&dir.0, &["run", "/bin/sh", "-c", "exit 3"]);
    cmd.env("PEAK_RSS_RECORD", "/dev/null");
    let out = run(cmd);
    assert_eq!(
        (out.status.code(), out.stdout, out.stderr),
        (Some(3), Vec::new(), Vec::new())
    );
}

#[test]
fn a_positive_short_append_keeps_the_childs_exit_and_the_written_prefix() {
    let dir = files();
    let path = dir.0.join("peak-rss.txt");
    fs::write(&path, [b'x'; 8189]).unwrap();
    let mut cmd = launcher(&dir.0, "/usr/bin/prlimit");
    cmd.args(["--fsize=8192", "--", "./runner"])
        .args(["run", "/bin/sh", "-c", "exit 7"]);
    let out = run(cmd);
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(
        out.stderr,
        b"peak-rss: recording to PEAK_RSS_RECORD='peak-rss.txt' failed: short record write\n"
    );
    assert_eq!(&fs::read(path).unwrap()[8189..], b"sh\t");
}

#[test]
fn a_start_failure_is_distinct_from_a_binary_that_exits_one() {
    let dir = files();
    executable(&dir.0.join("plain"), "printf executed");
    for (word, error) in [
        ("missing", "No such file or directory"),
        ("plain", "Exec format error"),
        ("./plain/", "Not a directory"),
        ("./.", "Permission denied"),
        ("./..", "Permission denied"),
    ] {
        let mut cmd = command(&dir.0, &["run", word]);
        cmd.env("CHILD_REAP_MODE", "caught");
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(
            out.stderr,
            format!("peak-rss: '{word}': {error}\n").as_bytes()
        );
        assert_eq!(out.stdout, b"");
        assert!(!dir.0.join("peak-rss.txt").exists());
    }
    outcome(&run(command(&dir.0, &["run", "/bin/false"])), 1, b"");
    assert_eq!(record(&dir.0)[0].1, "exit 1");
}

#[test]
fn a_bare_name_stops_at_a_loop_before_a_runnable_candidate() {
    let dir = files();
    fs::create_dir(dir.0.join("later")).unwrap();
    symlink("probe", dir.0.join("probe")).unwrap();
    symlink("/bin/true", dir.0.join("later/probe")).unwrap();
    let invoke = || {
        let mut cmd = command(&dir.0, &["run", "probe"]);
        cmd.env("PATH", ".:later");
        run(cmd)
    };
    let failed = invoke();
    assert_eq!(failed.status.code(), Some(1));
    let message = std::io::Error::from_raw_os_error(libc::ELOOP).to_string();
    let reason = message.split(" (os error ").next().unwrap();
    assert_eq!(
        failed.stderr,
        format!("peak-rss: 'probe': {reason}\n").as_bytes()
    );
    assert!(!dir.0.join("peak-rss.txt").exists());
    fs::remove_file(dir.0.join("probe")).unwrap();
    outcome(&invoke(), 0, b"");
    assert_eq!(record(&dir.0)[0].0, "probe");
}

#[test]
fn an_unwaitable_child_has_no_row() {
    let dir = files();
    for (mode, reason) in [
        ("ignore", "SIGCHLD is ignored"),
        ("auto", "SIGCHLD carries SA_NOCLDWAIT"),
    ] {
        for args in [
            &["run", "/bin/echo", "started"][..],
            &["run", "./missing"],
            &["holds", "."],
        ] {
            let mut cmd = command(&dir.0, args);
            cmd.env("CHILD_REAP_MODE", mode);
            let out = run(cmd);
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            assert_eq!(out.stdout, b"");
            assert_eq!(
                out.stderr,
                format!("peak-rss: {reason}, so the child's exit cannot be read\n").as_bytes()
            );
            assert!(!dir.0.join("peak-rss.txt").exists());
        }
    }
    let mut cmd = command(&dir.0, &["run", "/bin/echo", "started"]);
    cmd.env("CHILD_REAP_MODE", "default");
    outcome(&run(cmd), 0, b"started\n");
    assert_eq!(record(&dir.0)[0].1, "exit 0");
}

#[test]
fn a_non_utf8_basename_is_refused_after_the_binary_runs() {
    let dir = files();
    let mut control = launcher(&dir.0, "/bin/sh");
    control.args([
        "-c",
        "exec 9</bin/echo; exec ./runner run /proc/self/fd/9 measured",
    ]);
    outcome(&run(control), 0, b"measured\n");
    let before = record(&dir.0);
    assert_eq!((&*before[0].0, &*before[0].1), ("9", "exit 0"));
    let name = OsStr::from_bytes(b"a\xff\r");
    symlink("/bin/echo", dir.0.join(name)).unwrap();
    let mut cmd = command(&dir.0, &["run"]);
    cmd.arg(name).arg("measured");
    let out = run(cmd);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"measured\n");
    assert_eq!(out.stderr, b"peak-rss: binary basename is not UTF-8\n");
    assert_eq!(record(&dir.0), before);
}

#[test]
fn a_non_utf8_basename_with_a_record_that_cannot_be_opened_keeps_the_binary_exit() {
    let name = OsStr::from_bytes(b"a\xff\r");
    for (path, label, error) in [
        (None, "None", "No such file or directory"),
        (
            Some("missing/r"),
            "'missing/r'",
            "No such file or directory",
        ),
        (Some("."), "'.'", "Is a directory"),
    ] {
        let dir = files();
        symlink("/bin/echo", dir.0.join(name)).unwrap();
        let mut cmd = command(&dir.0, &["run"]);
        cmd.arg(name).arg("measured");
        match path {
            Some(path) => cmd.env("PEAK_RSS_RECORD", path),
            None => cmd.env_remove("PEAK_RSS_RECORD"),
        };
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(out.stdout, b"measured\n");
        let line = format!("peak-rss: recording to PEAK_RSS_RECORD={label} failed: {error}\n");
        assert_eq!(out.stderr, line.as_bytes());
    }
}

#[test]
fn a_non_utf8_basename_with_an_absent_record_creates_it_empty_and_returns_1() {
    let dir = files();
    let name = OsStr::from_bytes(b"a\xff\r");
    symlink("/bin/echo", dir.0.join(name)).unwrap();
    let mut cmd = command(&dir.0, &["run"]);
    cmd.arg(name).arg("measured");
    let out = run(cmd);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(out.stdout, b"measured\n");
    assert_eq!(out.stderr, b"peak-rss: binary basename is not UTF-8\n");
    assert_eq!(fs::read(dir.0.join("peak-rss.txt")).unwrap(), b"");
}

#[test]
fn an_unwritable_verdict_stream_returns_120() {
    let dir = files();
    fs::write(dir.0.join("record"), b"a\texit 0\t1024\n").unwrap();
    for (bound, verdict) in [("1", 0), ("0", 1)] {
        for redirect in [">/dev/full", "1</dev/null"] {
            let mut cmd = launcher(&dir.0, "/bin/sh");
            cmd.arg("-c")
                .arg(format!("exec ./runner check record a {bound} {redirect}"));
            outcome(&run(cmd), 120, b"");
        }
        for (condition, code) in [("CHECK_BROKEN_PIPE", 120), ("CHECK_CLOSED_STDOUT", verdict)] {
            let mut cmd = command(&dir.0, &["check", "record", "a", bound]);
            cmd.env(condition, "yes");
            outcome(&run(cmd), code, b"");
        }
    }
    let output = dir.0.join("limited");
    fs::write(&output, [0; 8188]).unwrap();
    let mut cmd = launcher(&dir.0, "/usr/bin/prlimit");
    cmd.args([
        "--fsize=8192",
        "--",
        "/bin/sh",
        "-c",
        "exec ./runner check record a 1 >>limited",
    ]);
    outcome(&run(cmd), 120, b"");
    assert_eq!(&fs::read(output).unwrap()[8188..], b"the ");
    outcome(&run(command(&dir.0, &["check", "record", "a", "1"])), 0, b"the library's test process a (exit 0) peaked at 1 MiB resident, within its bound of 1 MiB\n");
}
