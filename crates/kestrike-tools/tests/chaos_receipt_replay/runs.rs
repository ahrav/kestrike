use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;

use super::{COPY, Judge, Run, Tree, finished, receipt, started};

fn place(tree: &Tree) -> PathBuf {
    let written = fs::read_to_string(tree.marked(".where")).expect("the judge wrote its place");
    fs::remove_file(tree.marked(".where")).expect("the place is removed");
    PathBuf::from(written.trim_end())
}

/// A ledger judge whose first word names a tool of the binary starts that binary's judge when the
/// replay's `argv[0]` is the binary's own path: the receipt records the tool's name as its command.
/// The control arm names a judge word that no judge tool holds, and the replay refuses it before it
/// starts a judge.
#[test]
fn a_judge_word_that_names_a_tool_starts_the_binary_s_own_judge() {
    for (word, written) in [
        ("chaos-judge-invariant", true),
        ("chaos-judge-nothing", false),
    ] {
        let tree = Tree::new(COPY);
        tree.write(
            "chaos/ledger.json",
            &format!(
                r#"{{"invariants": [{{"id": "row-a", "judge": "{word} row-a"}}], "scenarios": []}}"#
            ),
        );
        let mut command = tree.command();
        command.arg0(super::BINARY);
        let run = finished(started(&mut command));
        assert_eq!(run.code, Some(1), "{word}: {}", run.stderr);
        let differs = "differs in key.command, ";
        assert_eq!(
            run.stdout.contains(differs),
            written,
            "{word}: {}",
            run.stdout
        );
        if written {
            assert!(
                run.stdout
                    .contains("the judge exits 2 with 'row-a: invalid: run.json "),
                "{}",
                run.stdout
            );
        } else {
            assert!(
                run.stdout.contains("names no judge tool of this binary"),
                "{}",
                run.stdout
            );
        }
        assert!(tree.left().is_empty(), "{:?}", tree.left());
    }
}

#[test]
fn an_accepted_tree_prints_no_line_exits_0_and_removes_the_scratch_tree_its_judge_ran_in() {
    let tree = Tree::new(COPY);
    let tmp = fs::canonicalize(&tree.tmp).expect("the scratch parent resolves");
    for args in [&[][..], &["--help", "x"]] {
        let run = tree.run(args);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (Some(0), "", ""),
            "{args:?}"
        );
        let place = place(&tree);
        assert_eq!(place.parent(), Some(tmp.as_path()), "{args:?}");
        let name = place
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a UTF-8 name");
        assert!(name.starts_with("chaos-replay-"), "{name}");
        assert!(!place.exists(), "{} is removed", place.display());
        assert!(tree.left().is_empty(), "{:?}", tree.left());
    }
}

#[test]
fn a_umask_that_withholds_the_owner_s_read_bit_leaves_an_accepted_tree_at_exit_0() {
    // SAFETY: `geteuid` takes no argument and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("the umask case is passed over: root opens a directory without its read bit");
        return;
    }
    super::adopting();
    let tree = Tree::new(&format!(
        "umask 022\nread -r stat < /proc/$$/stat\n\
         printf '%s\\n' \"$stat\" > \"$MARK.tmp\" && /bin/mv \"$MARK.tmp\" \"$MARK\"\n\
         read -r line < \"$MARK.gate\" && [ \"$line\" = go ] || exit 9\n{COPY}"
    ));
    let mut command = tree.command();
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `umask`, which takes
    // one integer and always succeeds.
    unsafe {
        command.pre_exec(|| {
            libc::umask(0o400);
            Ok(())
        });
    }
    let gate = super::Gate::at(&tree.marked(".gate"));
    let _judge;
    let child = started(&mut command);
    _judge = Judge::published(&tree.mark);
    let tops = tree.left();
    assert_eq!(tops.len(), 1, "{tops:?}");
    let status = fs::symlink_metadata(&tops[0]).expect("the top's status");
    assert_eq!(status.permissions().mode() & 0o7777, 0o300);
    let top = fs::canonicalize(&tops[0]).expect("the top resolves");
    let held: Vec<u32> = fs::read_dir(format!("/proc/{}/fd", child.id()))
        .expect("the tool's descriptors list")
        .filter_map(|entry| {
            let entry = entry.expect("an entry");
            (fs::read_link(entry.path()).ok()? == top).then(|| {
                let number = entry.file_name().to_string_lossy().into_owned();
                let info = fs::read_to_string(format!("/proc/{}/fdinfo/{number}", child.id()))
                    .expect("the descriptor's record reads");
                let flags = info
                    .lines()
                    .find_map(|line| line.strip_prefix("flags:"))
                    .expect("a record holds its flags");
                u32::from_str_radix(flags.trim(), 8).expect("octal flags")
            })
        })
        .collect();
    assert!(!held.is_empty(), "the tool holds its top open");
    let path = u32::try_from(libc::O_PATH).expect("a flag fits u32");
    assert!(
        held.iter().all(|flags| flags & path != 0),
        "each descriptor of the top is opened with O_PATH: {held:?}"
    );
    gate.release();
    let run = finished(child);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), "", "")
    );
    assert!(tree.marked(".where").exists(), "the judge ran");
    assert!(tree.left().is_empty(), "{:?}", tree.left());
}

#[test]
fn refusals_are_lines_on_standard_output_behind_the_prefix_with_exit_1() {
    let tree = Tree::new(COPY);
    tree.write("chaos/stored.json", &receipt("e"));
    tree.write("chaos/runs/run-a/run.json", "{\"system_build\": \"x\"}\n");
    let expected = "chaos-receipt-replay: chaos/receipts/run-a/row-a.json differs in key.detail from the \
                    receipt its judge writes on chaos/runs/run-a; the judge exits 0 with ''\n\
                    chaos-receipt-replay: chaos/runs/run-a/run.json has system_build 'x', not 64 \
                    lowercase hexadecimal digits\n";
    for args in [&[][..], &["x", "-I"]] {
        let run = tree.run(args);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (Some(1), expected, ""),
            "{args:?}"
        );
        assert!(!place(&tree).exists());
        assert!(tree.left().is_empty(), "{:?}", tree.left());
    }
}

fn run_with(tree: &Tree, extra: &[(&str, &OsString)]) -> Run {
    let mut command = tree.command();
    for (name, value) in extra {
        command.env(name, value);
    }
    finished(started(&mut command))
}

#[test]
fn the_judges_start_with_the_tools_own_environment() {
    let tree = Tree::new(COPY);
    tree.starter(
        "#!/bin/sh\n/bin/cat \"/proc/$$/environ\" > \"$MARK.env\" || exit 9\nshift\nexec /bin/sh \"$@\"\n",
    );
    let mut command = tree.command();
    command.envs([
        ("ODD", "a b\nc=d"),
        ("EMPTY", ""),
        ("PWD", "/a/place"),
        ("OLDPWD", "/another/place"),
        ("SHLVL", "7"),
        ("_", "/a/program"),
    ]);
    let run = finished(started(&mut command));
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (Some(0), ""),
        "{}",
        run.stdout
    );
    let written = fs::read(tree.marked(".env")).expect("the stand-in wrote its environment");
    let mut seen: Vec<(Vec<u8>, Vec<u8>)> = written
        .split(|&byte| byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let at = entry
                .iter()
                .position(|&byte| byte == b'=')
                .expect("NAME=VALUE");
            (entry[..at].to_vec(), entry[at + 1..].to_vec())
        })
        .collect();
    seen.sort();
    let mut given: Vec<(Vec<u8>, Vec<u8>)> = command
        .get_envs()
        .map(|(name, value)| {
            let value = value.expect("each variable is set");
            (
                name.as_encoded_bytes().to_vec(),
                value.as_encoded_bytes().to_vec(),
            )
        })
        .collect();
    given.sort();
    let shown = |pairs: &[(Vec<u8>, Vec<u8>)]| -> Vec<String> {
        pairs
            .iter()
            .map(|(name, value)| {
                format!(
                    "{}={}",
                    String::from_utf8_lossy(name),
                    String::from_utf8_lossy(value)
                )
            })
            .collect()
    };
    assert!(
        seen == given,
        "the tool starts its judge with {:?} and was itself started with {:?}",
        shown(&seen),
        shown(&given)
    );
}

/// `host_tmp_takes_a_scratch_tree` reads the owner and the mode of the host's resolved `/tmp` by the
/// replay's rule for a scratch parent: the effective user or root owns it, and its group and other
/// users cannot write it unless it is sticky. The `Err` is the reason the replay gives for a parent it
/// refuses.
fn host_tmp_takes_a_scratch_tree() -> Result<(), &'static str> {
    let tmp = fs::canonicalize("/tmp").expect("/tmp resolves");
    let status = fs::metadata(tmp).expect("the status of /tmp reads");
    // SAFETY: `geteuid` takes no argument and cannot fail.
    let user = unsafe { libc::geteuid() };
    if ![user, 0].contains(&status.uid()) {
        Err("it belongs to another account than the effective user and root")
    } else if status.mode() & 0o022 != 0 && status.mode() & 0o1000 == 0 {
        Err("group or others can write it and it has no sticky bit")
    } else {
        Ok(())
    }
}

/// `own_trees_in_tmp` lists the entries of the host's `/tmp` that are named as the replay names its
/// scratch tree and that the effective user owns, in name order. It is `None` where `/tmp` or one
/// of its entries does not list.
fn own_trees_in_tmp() -> Option<Vec<PathBuf>> {
    // SAFETY: `geteuid` takes no argument and cannot fail.
    let user = unsafe { libc::geteuid() };
    let mut found = Vec::new();
    for entry in fs::read_dir("/tmp").ok()? {
        let path = entry.ok()?.path();
        let named = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("chaos-replay-"));
        if named && fs::symlink_metadata(&path).is_ok_and(|status| status.uid() == user) {
            found.push(path);
        }
    }
    found.sort();
    Some(found)
}

/// With `TMPDIR` unset or empty the replay makes its scratch tree under `/tmp`. Where
/// `host_tmp_takes_a_scratch_tree` reads that the replay's rule refuses that `/tmp`, each round
/// holds the replay to the refusal: exit 1, nothing on standard output, the one line with the rule's
/// reason on standard error, no mark of a judge's start, no scratch tree in the fixture's own
/// scratch parent, and no scratch tree of the effective user's in `/tmp` that did not stand there
/// ahead of the round. That last look is not made where `/tmp` does not list. The placement cannot
/// run on such a host, so the arm fails where `KESTRIKE_REQUIRE_BODY` is set. On every other
/// `/tmp` the replay has to place its scratch tree there and remove it. The starter and the judge's
/// stand-in each write the mark `.entered` as their first act, the starter ahead of its test of its
/// first word and the stand-in ahead of the checks of its place.
#[test]
fn an_unset_or_empty_tmpdir_puts_the_scratch_tree_under_tmp() {
    let tree = Tree::new(&format!(": > \"$MARK.entered\"\n{COPY}"));
    tree.starter(
        "#!/bin/sh\n: > \"$MARK.entered\"\nif [ \"$1\" != . ]; then exit 9; fi\nshift\nexec /bin/sh \"$@\"\n",
    );
    let taken = host_tmp_takes_a_scratch_tree();
    for set in [false, true] {
        let mut command = tree.command();
        command.env("UNDER", fs::canonicalize("/tmp").expect("/tmp resolves"));
        if set {
            command.env("TMPDIR", "");
        } else {
            command.env_remove("TMPDIR");
        }
        let stood = taken.err().and_then(|_| own_trees_in_tmp());
        let run = finished(started(&mut command));
        if let Err(reason) = taken {
            let refusal = format!(
                "chaos-receipt-replay: the scratch tree cannot be made under /tmp: {reason}\n"
            );
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(1), "", refusal.as_str()),
                "{set}"
            );
            assert!(
                !tree.marked(".entered").exists(),
                "{set}: a judge was started"
            );
            assert!(tree.left().is_empty(), "{set}: {:?}", tree.left());
            if let (Some(stood), Some(stand)) = (stood, own_trees_in_tmp()) {
                let made: Vec<&PathBuf> =
                    stand.iter().filter(|tree| !stood.contains(tree)).collect();
                assert!(made.is_empty(), "{set}: the replay left {made:?}");
            }
            assert!(
                std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                "{set}: a case whose body cannot run on the host gives no verdict under \
                 KESTRIKE_REQUIRE_BODY: the replay has to refuse this host's /tmp, since {reason}"
            );
            continue;
        }
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (Some(0), ""),
            "{}",
            run.stdout
        );
        let place = place(&tree);
        let tmp = fs::canonicalize("/tmp").expect("/tmp resolves");
        assert_eq!(place.parent(), Some(tmp.as_path()), "{set}");
        assert!(!place.exists(), "{} is removed", place.display());
    }
}

#[test]
fn a_scratch_parent_others_can_write_is_refused_on_standard_error_unless_it_is_sticky() {
    for (mode, refused) in [(0o777, true), (0o1777, false)] {
        let tree = Tree::new(COPY);
        fs::set_permissions(&tree.tmp, fs::Permissions::from_mode(mode)).expect("the mode is set");
        let run = tree.run(&[]);
        fs::set_permissions(&tree.tmp, fs::Permissions::from_mode(0o700)).expect("set to 0700");
        if refused {
            let expected = format!(
                "chaos-receipt-replay: the scratch tree cannot be made under {}: group or others \
                 can write it and it has no sticky bit\n",
                tree.tmp.display()
            );
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(1), "", expected.as_str())
            );
            assert!(!tree.marked(".where").exists(), "a judge reached its place");
        } else {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(0), "", "")
            );
            assert!(tree.marked(".where").exists(), "the judge runs");
        }
        assert!(tree.left().is_empty(), "{:?}", tree.left());
    }
}

#[test]
fn a_missing_scratch_parent_is_one_line_on_standard_error_with_exit_1_and_no_judge() {
    let tree = Tree::new(COPY);
    let missing = tree.tmp.join("missing");
    let run = run_with(&tree, &[("TMPDIR", &missing.clone().into_os_string())]);
    let expected = format!(
        "chaos-receipt-replay: the scratch tree cannot be made under {}: No such file or directory \
         (os error 2)\n",
        missing.display()
    );
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(1), "", expected.as_str())
    );
    assert!(!tree.marked(".where").exists());
    let run = tree.run(&[]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(tree.marked(".where").exists());
}

#[test]
fn an_ignored_sigchld_is_refused_on_standard_error_before_the_first_judge() {
    let tree = Tree::new(COPY);
    for (disposition, code, stderr) in [
        ("--default-signal=CHLD", 0, ""),
        (
            "--ignore-signal=CHLD",
            1,
            "chaos-receipt-replay: SIGCHLD is ignored, so the child's exit cannot be read\n",
        ),
    ] {
        let shown = tree.command();
        let mut command = std::process::Command::new("/usr/bin/env");
        command
            .arg(disposition)
            .args(["/bin/bash", "-c", "exec -a \"$0\" \"$@\""])
            .arg(std::path::Path::new(shown.get_args().next().expect("the top")).join("starter"))
            .arg(shown.get_program())
            .args(shown.get_args())
            .current_dir(&tree.root)
            .env_clear()
            .envs(
                shown
                    .get_envs()
                    .filter_map(|(name, value)| value.map(|value| (name, value))),
            )
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let run = finished(started(&mut command));
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (Some(code), "", stderr),
            "{disposition}"
        );
        assert_eq!(tree.marked(".where").exists(), code == 0, "{disposition}");
        let _ = fs::remove_file(tree.marked(".where"));
        assert!(tree.left().is_empty(), "{:?}", tree.left());
    }
}

#[test]
fn a_failed_write_to_standard_output_exits_1_with_nothing_on_standard_error() {
    let tree = Tree::new(COPY);
    tree.write("chaos/runs/run-a/run.json", "{\"system_build\": \"x\"}\n");
    for full in [false, true] {
        let mut command = tree.command();
        if full {
            command.stdout(fs::File::create("/dev/full").expect("/dev/full opens"));
        }
        let run = finished(started(&mut command));
        assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{full}");
        assert_eq!(run.stdout.is_empty(), full, "{}", run.stdout);
        assert!(tree.left().is_empty(), "{:?}", tree.left());
    }
}
