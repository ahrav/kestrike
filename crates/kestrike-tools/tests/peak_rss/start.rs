//! Controls start the same observer directly, with the runner's input environment and descriptors.

use super::*;
use std::{collections::BTreeSet, ffi::OsStr};

#[test]
fn binary_receives_every_environment_entry_except_the_runner_s_and_this_runner_s_file_and_id() {
    let dir = files();
    let mut cmd = command(&dir.0, &["run", "/usr/bin/env", "-0"]);
    cmd.env("PEAK_RSS_HOLD", "")
        .env("PEAK_RSS_OWN", "an outer runner's file")
        .env("PEAK_RSS_RUNNER", "1")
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
        b"PEAK_RSS_OWN=an outer runner's file\0",
        b"PEAK_RSS_RUNNER=1\0",
    ] {
        assert!(before.remove(name));
    }
    let mut after = vars(&out.stdout);
    let handed = |after: &mut BTreeSet<Vec<u8>>, name: &str| {
        let entry = after
            .iter()
            .find(|entry| entry.starts_with(name.as_bytes()))
            .cloned()
            .unwrap_or_else(|| panic!("the binary receives {name}"));
        assert!(after.remove(&entry));
        String::from_utf8(entry[name.len()..entry.len() - 1].to_vec()).unwrap()
    };
    let own = handed(&mut after, "PEAK_RSS_OWN=");
    let runner = handed(&mut after, "PEAK_RSS_RUNNER=");
    assert_eq!(after, before);
    let directory = own.strip_suffix("/own").unwrap();
    let letters = directory.strip_prefix("/tmp/peak-rss-own-").unwrap();
    assert_eq!(letters.len(), 8, "{own}");
    assert!(
        !Path::new(directory).exists(),
        "the runner removes {directory}"
    );
    assert!(runner.parse::<u32>().is_ok_and(|id| id > 1), "{runner}");
    let asked = command(
        &dir.0,
        &[
            "run",
            "/bin/sh",
            "-c",
            "printf %s \"$PPID $PEAK_RSS_RUNNER\"",
        ],
    );
    let out = run(asked);
    let ids = String::from_utf8(out.stdout).unwrap();
    let (parent, named) = ids.split_once(' ').unwrap();
    assert_eq!(parent, named, "{ids}");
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
    for (name, reason) in [
        ("a\tb", "'a\\tb': binary name contains a record separator"),
        ("a\nb", "'a\\nb': binary name contains a record separator"),
    ] {
        let dir = files();
        executable(&dir.0.join("probe"), "#!/bin/sh\nprintf started > marker\n");
        symlink("probe", dir.0.join(name)).unwrap();
        let mut cmd = command(&dir.0, &["run", name]);
        cmd.env("PEAK_RSS_HOLD", "");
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

#[test]
fn a_temporary_directory_that_takes_no_file_leaves_the_binary_its_end_and_a_row_of_three_fields() {
    let dir = files();
    let mut cmd = command(
        &dir.0,
        &[
            "run",
            "/bin/sh",
            "-c",
            "printf '%s %s' \"${PEAK_RSS_OWN-unset}\" \"${PEAK_RSS_RUNNER-unset}\"; exit 7",
        ],
    );
    let absent = dir.0.join("absent");
    cmd.env("TMPDIR", &absent)
        .env("PEAK_RSS_OWN", "an outer runner's file")
        .env("PEAK_RSS_RUNNER", "1");
    let out = run(cmd);
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert_eq!(out.stdout, b"unset unset");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        format!(
            "peak-rss: no file for the binary's own peak: '{}': No such file or directory\n",
            absent.display()
        )
    );
    let rows = own_record(&dir.0);
    assert_eq!(rows.len(), 1);
    assert_eq!((&*rows[0].1, rows[0].3), ("exit 7", None));
}

#[test]
fn a_relative_an_empty_and_a_process_relative_temporary_directory_name_the_binary_one_directory() {
    let dir = files();
    fs::create_dir(dir.0.join("scratch")).unwrap();
    let writer = "#!/bin/sh\ncd / || exit 9\nmade=${PEAK_RSS_OWN%/own}\nprintf '%s\\n' \"${made%/*}\"\n\
                  /usr/bin/awk '/^VmHWM:/{print $2}' \"/proc/$$/status\" > \"$PEAK_RSS_OWN\"\n";
    executable(&dir.0.join("net_unit-0123abcd"), writer);
    let scratch = fs::canonicalize(&dir.0).unwrap().join("scratch");
    let default = fs::canonicalize("/tmp").unwrap();
    for (named, used) in [
        ("scratch", &scratch),
        ("", &default),
        ("/proc/self/cwd/scratch", &scratch),
    ] {
        let mut cmd = command(&dir.0, &["run", "net_unit-0123abcd"]);
        cmd.env("TMPDIR", named);
        let mut line = used.as_os_str().as_bytes().to_vec();
        line.push(b'\n');
        outcome(&run(cmd), 0, &line);
    }
    let rows = own_record(&dir.0);
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.3.is_some()), "{rows:?}");
    assert_eq!(fs::read_dir(dir.0.join("scratch")).unwrap().count(), 0);
}
