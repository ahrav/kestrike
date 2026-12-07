//! Controls start the same observer directly, with the runner's input environment and descriptors.

use super::*;
use crate::restart::executable;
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
    for measured in [false, true] {
        let observe = |words: &[&str]| {
            let mut cmd = Command::new("/bin/sh");
            cmd.env_clear().current_dir(&dir.0).env("PEAK_RSS_RECORD","peak-rss.txt").env("KEEP_DISPOSITION","1").args(["-c","exec 9</dev/null; exec /usr/bin/env --ignore-signal=PIPE,XFSZ --block-signal=USR1 \"$@\"","sh"]);
            if measured {
                cmd.args(["./runner", "run"]);
            }
            let out = run({
                cmd.args(words);
                cmd
            });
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
            u64::from_str_radix(
                status
                    .lines()
                    .find_map(|s| s.strip_prefix(key))
                    .unwrap()
                    .trim(),
                16,
            )
            .unwrap()
        };
        let bits = (1u64 << (libc::SIGPIPE - 1)) | (1u64 << (libc::SIGXFSZ - 1));
        assert_eq!(mask("SigIgn:") & bits, if measured { 0 } else { bits });
        assert_eq!(mask("SigCgt:") & bits, 0);
        assert_eq!(mask("SigBlk:"), 1u64 << (libc::SIGUSR1 - 1));
    }
}

#[test]
fn hold_and_ambiguous_names_are_refused_before_the_binary_starts() {
    for (name, hold, reason) in [
        ("probe", "held", "PEAK_RSS_HOLD is not supported"),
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
