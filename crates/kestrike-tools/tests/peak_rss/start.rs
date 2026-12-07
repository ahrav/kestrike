//! Controls start the same observer directly, with the runner's input environment and descriptors.

use super::*;
use std::{collections::BTreeSet, ffi::OsStr};

#[test]
fn binary_receives_every_environment_entry_except_the_two_runner_variables() {
    let dir = files();
    let mut cmd = command(&dir.0, &["run", "/usr/bin/env", "-0"]);
    cmd.env("PEAK_RSS_HOLD", "")
        .env("SNAPSHOT", "yes")
        .env("EMPTY", "")
        .env("BYTE", OsStr::from_bytes(b"\xff\xfe"));
    let out = run(cmd);
    assert!(out.status.success(), "{out:?}");
    let vars = |bytes: &[u8]| {
        bytes
            .split_inclusive(|&c| c == 0)
            .map(<[u8]>::to_vec)
            .collect::<BTreeSet<_>>()
    };
    let mut before = vars(&fs::read(dir.0.join("variables")).unwrap());
    for name in [
        b"PEAK_RSS_RECORD=peak-rss.txt\0".as_slice(),
        b"PEAK_RSS_HOLD=\0",
    ] {
        assert!(before.remove(name));
    }
    assert_eq!(vars(&out.stdout), before);
}

#[test]
fn exec_closes_high_descriptors_and_restores_dispositions_but_keeps_the_mask() {
    let dir = files();
    let [direct, measured] = [false, true].map(|measured| {
        let observe = |words: &[&str]| {
            let mut cmd = launcher(&dir.0, "/bin/sh");
            cmd.env("KEEP_DISPOSITION","1").args(["-c","exec 9</dev/null; exec /usr/bin/env --ignore-signal=PIPE,XFSZ --block-signal=USR1 \"$@\"","sh"]);
            if measured {
                cmd.args(["./runner", "run"]);
            }
            cmd.args(words);
            let out = run(cmd);
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        // The direct shell inherits the case's descriptors, including the planted descriptor 9.
        let fds = observe(&["/bin/sh", "-c", "/bin/ls -1 /proc/$$/fd; :"]);
        if measured {
            assert_eq!(fds, "0\n1\n2\n");
        } else {
            assert!(fds.lines().any(|fd| fd == "9"), "{fds}");
        }
        let status = observe(&["/bin/cat", "/proc/self/status"]);
        let mask = |key: &str| {
            let (_, value) = status.split_once(key).unwrap();
            u64::from_str_radix(value.split_ascii_whitespace().next().unwrap(), 16).unwrap()
        };
        let bits = (1u64 << (libc::SIGPIPE - 1)) | (1u64 << (libc::SIGXFSZ - 1));
        assert_eq!(mask("SigIgn:") & bits, if measured { 0 } else { bits });
        mask("SigBlk:")
    });
    assert_ne!(direct & (1 << (libc::SIGUSR1 - 1)), 0);
    assert_eq!(measured, direct);
}

#[test]
fn ambiguous_names_are_refused_before_the_binary_starts() {
    for (name, hold, reason) in [
        (
            "a\tb",
            "",
            "'a\\tb': binary name contains a record separator",
        ),
        (
            "a\nb",
            "",
            "'a\\nb': binary name contains a record separator",
        ),
    ] {
        let dir = files();
        executable(&dir.0.join("probe"), "#!/bin/sh\nprintf started > marker\n");
        if name != "probe" {
            symlink("probe", dir.0.join(name)).unwrap();
        }
        let mut cmd = command(&dir.0, &["run", name]);
        cmd.env("PEAK_RSS_HOLD", hold);
        let out = run(cmd);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(out.stderr, format!("peak-rss: {reason}\n").as_bytes());
        assert!(!dir.0.join("marker").exists());
        assert!(!dir.0.join("peak-rss.txt").exists());
        let mut control = command(&dir.0, &["run", "probe"]);
        control.env("PEAK_RSS_HOLD", "");
        outcome(&run(control), 0, b"");
        assert_eq!(fs::read(dir.0.join("marker")).unwrap(), b"started");
        assert_eq!(record(&dir.0).len(), 1);
    }
}

/// A runner started with standard input closed hands BINARY the null device there, which the
/// Rust runtime opened at the runner's start, and records BINARY's end.
#[test]
fn a_closed_standard_input_reaches_the_binary_as_the_null_device() {
    let dir = files();
    let mut cmd = launcher(&dir.0, "/bin/sh");
    cmd.args([
        "-c",
        "exec ./runner run /bin/sh -c 'readlink /proc/$$/fd/0; exit 5' <&-",
    ]);
    outcome(&run(cmd), 5, b"/dev/null\n");
    let rows = record(&dir.0);
    assert_eq!((&*rows[0].0, &*rows[0].1), ("sh", "exit 5"));
}
