use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

use super::{HASH, Repo, TOOL, assert_refused};
use crate::pre_push_checks::push::{Run, finished, spawn_with_input, which};
use crate::restart::executable;

#[test]
fn a_tree_with_no_manifest_is_judged_by_its_paths() {
    let repo = Repo::new("no-manifest");
    repo.git(&["rm", "-q", "--", "Cargo.toml", "crates/demo/Cargo.toml"]);
    repo.git(&["commit", "-q", "-m", "no manifest"]);
    repo.commit(&[("crates/late/benches/hot.rs", "\n")]);
    repo.refused(&["benches-path:crates/late/benches/hot.rs lies under a benches directory"]);
}

#[test]
fn a_byte_that_is_no_utf8_prints_escaped_in_a_quoted_path_that_sorts_by_its_surrogate() {
    let repo = Repo::new("bytes");
    let line = repo.blob(b"\n");
    for path in [&b"bad\xff.folded"[..], b"benches/\xff.rs"] {
        repo.stage("100644", &line, path);
    }
    repo.commit(&[("benches/\u{1f600}.rs", "\n")]);
    repo.refused(&[
        "benches-path:'benches/\\udcff.rs' lies under a benches directory",
        "benches-path:benches/\u{1f600}.rs lies under a benches directory",
        "profile-output:'bad\\udcff.folded' is named as folded stacks",
    ]);
}

#[test]
fn a_unit_separator_spaces_an_attribute_line_that_git_grep_selects() {
    let repo = Repo::new("separator");
    let hot = format!("{HASH}\u{1f}[bench]\nfn hot() {{}}\n");
    let gated = format!("{HASH}![feature(\u{1f}test)]\n");
    repo.commit(&[
        ("crates/demo/src/hot.rs", &hot),
        ("crates/demo/src/gated.rs", &gated),
    ]);
    repo.refused(&[
        "bench-line:crates/demo/src/gated.rs line 1 holds #![feature(test)]",
        "bench-line:crates/demo/src/hot.rs line 1 holds #[bench]",
    ]);
}

#[test]
fn an_annotated_tag_is_scanned_as_its_commit_and_a_negated_head_gives_no_verdict() {
    let repo = Repo::new("tag");
    let commit = repo.commit(&[("a.folded", "\n")]);
    repo.git(&["tag", "-a", "-m", "tagged", "v1"]);
    assert_ne!(repo.git(&["rev-parse", "v1"]), commit);
    let run = repo.scan(&["--head", "v1"]);
    let lines = ["profile-output:a.folded is named as folded stacks"];
    assert_refused(&run, &commit, &lines, "v1");
    let run = repo.scan(&["--head", "^HEAD"]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(2),
            "",
            format!(
                "{TOOL}: git ls-tree -r -z -l --full-tree ^{commit}: fatal: Not a valid object name \
                 ^{commit}\n"
            )
        )
    );
}

/// The file `crates/demo/src/lib.rs` holds a bench line at line 1 in the named commit, a feature
/// attribute in the index and a bench line at line 2 in the work tree, so each source gives its own
/// detail.
#[test]
fn the_named_commit_s_tree_is_judged_and_not_the_worktree_or_the_index() {
    let repo = Repo::new("named");
    let bench = format!("{HASH}[bench]\n");
    let planted = repo.commit(&[
        ("a.folded", "\n"),
        ("crates/demo/src/lib.rs", bench.as_str()),
    ]);
    repo.git(&["rm", "-q", "--", "a.folded"]);
    repo.commit(&[("crates/demo/src/lib.rs", "\n")]);
    let feature = format!("{HASH}![feature(test)]\n");
    repo.write(b"crates/demo/src/lib.rs", feature.as_bytes());
    repo.git(&["add", "--", "crates/demo/src/lib.rs"]);
    repo.write(b"crates/demo/src/lib.rs", format!("\n{bench}").as_bytes());
    repo.write(b"crates/demo/benches/hot.rs", b"fn main() {}\n");
    repo.write(b"staged.folded", b"\n");
    repo.git(&["add", "--", "staged.folded"]);
    repo.passes();
    let run = repo.scan(&["--head", &planted]);
    let lines = [
        "bench-line:crates/demo/src/lib.rs line 1 holds #[bench]",
        "profile-output:a.folded is named as folded stacks",
    ];
    assert_refused(&run, &planted, &lines, "the named commit");
}

#[test]
fn a_replaced_head_is_judged_by_its_own_tree() {
    let repo = Repo::new("replaced");
    let bench = format!("{HASH}[bench]\n");
    let planted = repo.commit(&[
        ("a.folded", "\n"),
        ("crates/demo/src/hot.rs", bench.as_str()),
    ]);
    repo.git(&["replace", &planted, &repo.base]);
    assert_eq!(
        repo.git(&["ls-tree", "--name-only", "HEAD", "a.folded"]),
        ""
    );
    repo.refused(&[
        "bench-line:crates/demo/src/hot.rs line 1 holds #[bench]",
        "profile-output:a.folded is named as folded stacks",
    ]);
}

#[test]
fn git_that_cannot_start_exits_1_with_one_line() {
    let repo = Repo::new("no-git");
    repo.commit(&[("a.folded", "\n")]);
    let empty = repo.temp.join("empty");
    DirBuilder::new()
        .mode(0o700)
        .create(&empty)
        .expect("the empty directory is made");
    let mut command = repo.tool(&[], &repo.repo);
    command.env("PATH", &empty);
    let run = finished(spawn_with_input(&mut command, ""));
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(1),
            "",
            format!("{TOOL}: git: No such file or directory (os error 2)\n")
        )
    );
    repo.refused(&["profile-output:a.folded is named as folded stacks"]);
}

/// `git grep` runs under `LC_ALL=C`, so selections and verdicts stay the same across caller locales.
/// `git grep` selects the lines beginning with a space, a tab, U+3000, U+0085, U+001F or `0xff`, and
/// both lines of `near.rs`. The scanner reports the five bench attributes behind white space and the
/// bench attribute on line 2 of `near.rs`. `git grep` skips the `x`-prefixed line in `letter.rs`.
#[test]
fn a_bench_line_opened_by_any_space_is_refused_whatever_the_caller_s_locale() {
    let repo = Repo::new("locale");
    let line =
        |space: &[u8]| [space, format!("{HASH}[bench]\nfn hot() {{}}\n").as_bytes()].concat();
    let near = format!("{HASH}[cfg(feature = \"x\")]\n{HASH}[bench]\n");
    let head = repo.commit(&[
        ("crates/demo/src/space.rs", line(b" ")),
        ("crates/demo/src/tab.rs", line(b"\t")),
        ("crates/demo/src/wide.rs", line("\u{3000}".as_bytes())),
        ("crates/demo/src/next.rs", line("\u{85}".as_bytes())),
        ("crates/demo/src/unit.rs", line(b"\x1f")),
        ("crates/demo/src/byte.rs", line(b"\xff")),
        ("crates/demo/src/letter.rs", line(b"x")),
        ("crates/demo/src/near.rs", near.into_bytes()),
    ]);
    let lines = [
        "bench-line:crates/demo/src/near.rs line 2 holds #[bench]",
        "bench-line:crates/demo/src/next.rs line 1 holds #[bench]",
        "bench-line:crates/demo/src/space.rs line 1 holds #[bench]",
        "bench-line:crates/demo/src/tab.rs line 1 holds #[bench]",
        "bench-line:crates/demo/src/unit.rs line 1 holds #[bench]",
        "bench-line:crates/demo/src/wide.rs line 1 holds #[bench]",
    ];
    let selected: Vec<String> = [
        "byte.rs 1",
        "near.rs 1",
        "near.rs 2",
        "next.rs 1",
        "space.rs 1",
        "tab.rs 1",
        "unit.rs 1",
        "wide.rs 1",
    ]
    .iter()
    .map(|record| format!("crates/demo/src/{record}"))
    .collect();
    let path = stand_in(&repo);
    for locale in [
        &[("LC_ALL", "C")][..],
        &[("LC_ALL", "C.UTF-8")][..],
        &[][..],
    ] {
        let records = repo.temp.join("records");
        let mut command = repo.tool(&[], &repo.repo);
        for name in ["LANG", "LC_ALL", "LC_CTYPE"] {
            command.env_remove(name);
        }
        command
            .envs(locale.iter().copied())
            .env("PATH", &path)
            .env("REAL_GIT", which("git"))
            .env("STAND_IN_MODE", "tee")
            .env("STAND_IN_LOG", repo.temp.join("locale.log"))
            .env("STAND_IN_RECORDS", &records);
        let run = finished(spawn_with_input(&mut command, ""));
        assert_refused(&run, &head, &lines, &format!("{locale:?}"));
        let records = fs::read(&records).expect("the selected records read");
        assert_eq!(selections(&records, &head), selected, "{locale:?}");
    }
}

/// `selections` names each record of `git grep -z -n` output over the tree `head` by its path and its
/// line's number, sorted. A record's path ends at its first NUL and its line at the first line feed
/// behind the number, so a path that holds a line feed stays one record.
fn selections(records: &[u8], head: &str) -> Vec<String> {
    let mut named = Vec::new();
    let mut rest = records;
    while !rest.is_empty() {
        let mut fields = rest.splitn(3, |&byte| byte == 0);
        let path = fields.next().expect("a record holds a path");
        let number = fields.next().expect("a record holds a number");
        let tail = fields.next().expect("a record holds a line");
        let end = tail
            .iter()
            .position(|&byte| byte == b'\n')
            .expect("a record ends with a line feed");
        named.push(format!(
            "{} {}",
            String::from_utf8_lossy(&path[head.len() + 1..]),
            String::from_utf8_lossy(number)
        ));
        rest = &tail[end + 1..];
    }
    named.sort();
    named
}

/// The scanner accepts a line of `#` repeated 2^20 times. The pattern's `^` anchor and `LC_ALL=C` keep
/// `git grep`'s time linear in the line's length, so the run ends inside its bound.
#[test]
fn a_long_line_of_signs_is_searched_once() {
    let repo = Repo::new("long");
    let long = format!("{}\n", HASH.repeat(1 << 20));
    repo.commit(&[("crates/demo/src/long.rs", long)]);
    repo.passes();
}

/// The tree holds a link at `perf.data`, a submodule at `tools/bench`, a name that two rows of the
/// profiler table match and a Rust path that four classes refuse, with both `bench` and `benchmarks`
/// among its components; each match gives its own line.
#[test]
fn a_link_a_submodule_and_a_path_of_several_classes_are_refused_by_each_class() {
    let repo = Repo::new("links");
    let target = repo.blob(b"target");
    repo.stage("120000", &target, b"perf.data");
    repo.stage("160000", &repo.base, b"tools/bench");
    let bench = format!("{HASH}[bench]\n");
    repo.commit(&[
        (
            "src/bench/benchmarks/benches/callgrind.out.rs",
            bench.as_str(),
        ),
        ("callgrind.out.folded", "\n"),
    ]);
    let modes = repo.git(&["ls-tree", "-r", "HEAD", "perf.data", "tools/bench"]);
    assert!(modes.starts_with("120000 blob "), "{modes}");
    assert!(modes.contains("\n160000 commit "), "{modes}");
    let several = "src/bench/benchmarks/benches/callgrind.out.rs";
    repo.refused(&[
        &format!("bench-line:{several} line 1 holds #[bench]"),
        &format!("bench-path:{several} has a component named bench"),
        &format!("bench-path:{several} has a component named benchmarks"),
        "bench-path:tools/bench has a component named bench",
        &format!("benches-path:{several} lies under a benches directory"),
        "profile-output:callgrind.out.folded is named as Callgrind output",
        "profile-output:callgrind.out.folded is named as folded stacks",
        "profile-output:perf.data is named as perf data",
        &format!("profile-output:{several} is named as Callgrind output"),
    ]);
}

/// `object_id` returns `reply` where it is a full SHA-1 or SHA-256 object id in lower-case hexadecimal,
/// so a test can form a loose object's path from the first two digits and the remaining digits.
fn object_id(reply: String) -> String {
    assert!(
        matches!(reply.len(), 40 | 64)
            && reply
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{reply:?} is no object id"
    );
    reply
}

/// A defect the scan shares with the script: where `git grep` exits 0 or 1 beside an error for a blob it
/// cannot read, only the blob's path contributes to the verdict, and a tree whose one refusal stood in
/// that blob's bench line passes.
#[test]
fn a_blob_git_cannot_read_is_judged_by_its_path_alone() {
    let bench = format!("{HASH}[bench]\n");
    let readable = format!("{bench}fn readable() {{}}\n");
    for alone in [false, true] {
        let repo = Repo::new("missing");
        let mut files = vec![("crates/demo/src/missing.rs", bench.as_str())];
        if !alone {
            files.push(("crates/demo/src/readable.rs", readable.as_str()));
        }
        repo.commit(&files);
        let mut lines = vec!["bench-line:crates/demo/src/missing.rs line 1 holds #[bench]"];
        if !alone {
            lines.push("bench-line:crates/demo/src/readable.rs line 1 holds #[bench]");
        }
        repo.refused(&lines);
        let blob = object_id(repo.git(&["rev-parse", "HEAD:crates/demo/src/missing.rs"]));
        let (fan, rest) = blob.split_at(2);
        fs::remove_file(repo.repo.join(".git/objects").join(fan).join(rest))
            .expect("the loose blob is removed");
        let read = repo
            .command("git")
            .args(["cat-file", "-e", &blob])
            .output()
            .expect("git starts");
        assert!(!read.status.success(), "{blob} is still readable");
        if alone {
            repo.passes();
        } else {
            repo.refused(&lines[1..]);
        }
    }
}

/// `git grep` takes the commit ahead of `--`, so a top-level work tree entry named after the commit's
/// full id leaves the commit a revision. The scan gives the tree's verdict beside such an entry as
/// it does in a checkout without one: a clean tree passes, and a tree with refusals is refused, the
/// line `git grep` selects among them.
#[test]
fn a_top_level_entry_named_as_the_commit_s_id_leaves_the_scan_its_verdict() {
    let repo = Repo::new("named-as-commit");
    let clean = object_id(repo.git(&["rev-parse", "HEAD"]));
    repo.passes();
    repo.write(clean.as_bytes(), b"\n");
    repo.passes();
    fs::remove_file(repo.repo.join(&clean)).expect("the entry is removed");
    let bench = format!("{HASH}[bench]\n");
    let head = object_id(repo.commit(&[
        ("a.folded", "\n"),
        ("crates/demo/src/hot.rs", bench.as_str()),
    ]));
    let lines = [
        "bench-line:crates/demo/src/hot.rs line 1 holds #[bench]",
        "profile-output:a.folded is named as folded stacks",
    ];
    repo.refused(&lines);
    repo.write(head.as_bytes(), b"\n");
    repo.refused(&lines);
}

/// The environments that name a work tree above the checkout, or a pathspec mode, for a scan of
/// `repo`: `GIT_WORK_TREE` absolute and as `..`, each without `GIT_DIR` and with it, and
/// `GIT_LITERAL_PATHSPECS`.
fn named(repo: &Repo) -> [Vec<(&'static str, OsString)>; 5] {
    let above = repo.temp.clone().into_os_string();
    let held = ("GIT_DIR", repo.repo.join(".git").into_os_string());
    let tree = |place: &OsStr| ("GIT_WORK_TREE", place.to_os_string());
    [
        vec![tree(&above)],
        vec![tree(OsStr::new(".."))],
        vec![held.clone(), tree(&above)],
        vec![held, tree(OsStr::new(".."))],
        vec![("GIT_LITERAL_PATHSPECS", OsString::from("1"))],
    ]
}

/// `scans` runs the scan of `repo` under `named` from the checkout's top and from `crates/demo`, and
/// returns each run with a line that names it.
fn scans(repo: &Repo, named: &[(&str, OsString)], context: &str) -> Vec<(Run, String)> {
    [repo.repo.clone(), repo.repo.join("crates/demo")]
        .into_iter()
        .map(|cwd| {
            let mut command = repo.tool(&[], &cwd);
            command.envs(named.iter().cloned());
            let run = finished(spawn_with_input(&mut command, ""));
            (run, format!("{context} in {}", cwd.display()))
        })
        .collect()
}

/// `git grep` reads a tree below the place its directory has in the work tree, and under
/// `GIT_LITERAL_PATHSPECS` a pathspec loses its magic. The scan names the top of the tree as its
/// pathspec and keeps the magic, so it gives the tree's verdict from the checkout's top and from a
/// subdirectory under a work tree above the checkout, as `GIT_WORK_TREE` names one absolute or
/// relative, with `GIT_DIR` and without it, and as `core.worktree` names one, and under
/// `GIT_LITERAL_PATHSPECS`: it refuses a bench line outside the directory it runs in, and it passes
/// a clean tree. With `GIT_GLOB_PATHSPECS` and `GIT_NOGLOB_PATHSPECS` both set, Git refuses every
/// pathspec, `git grep` ends 128 and the scan exits 2 on either tree.
#[test]
fn a_bench_line_is_read_whatever_work_tree_and_pathspec_mode_the_caller_names() {
    let refusing = Repo::new("work-tree");
    let bench = format!("{HASH}[bench]\nfn hot() {{}}\n");
    let head = refusing.commit(&[("tools/own/src/hot.rs", bench.as_str())]);
    let lines = ["bench-line:tools/own/src/hot.rs line 1 holds #[bench]"];
    let clean = Repo::new("work-tree-clean");
    let judged = |named: [&[(&str, OsString)]; 2], context: &str| {
        for (run, context) in scans(&refusing, named[0], context) {
            assert_refused(&run, &head, &lines, &context);
        }
        for (run, context) in scans(&clean, named[1], context) {
            assert_eq!(
                (run.code, run.stdout.as_str(), run.stderr.as_str()),
                (Some(0), "", ""),
                "{context}"
            );
        }
    };
    for (refusing, clean) in named(&refusing).iter().zip(&named(&clean)) {
        judged([refusing, clean], &format!("{refusing:?}"));
    }
    for repo in [&refusing, &clean] {
        let above = repo.temp.clone().into_os_string();
        repo.git(&[OsStr::new("config"), OsStr::new("core.worktree"), &above]);
    }
    judged([&[], &[]], "core.worktree");
    for repo in [&refusing, &clean] {
        repo.git(&["config", "--unset", "core.worktree"]);
    }
    let both = [
        ("GIT_GLOB_PATHSPECS", OsString::from("1")),
        ("GIT_NOGLOB_PATHSPECS", OsString::from("1")),
    ];
    for (repo, commit) in [(&refusing, &head), (&clean, &clean.base)] {
        let failed = format!(
            "{TOOL}: git --no-literal-pathspecs grep --threads=1 --no-color --no-column --text --full-name \
             -z -n -E -e {PATTERN} {commit} -- :(top): fatal: global 'glob' and 'noglob' pathspec \
             settings are incompatible\n"
        );
        for (run, context) in scans(repo, &both, "both pathspec modes") {
            assert_eq!(
                (run.code, run.stdout.as_str()),
                (Some(2), ""),
                "{context}: {}",
                run.stderr
            );
            assert!(run.stderr.starts_with(&failed), "{context}: {}", run.stderr);
        }
    }
}

/// The scan's `git grep` takes its count of threads from the scan's own word and not from
/// `grep.threads`. Each child starts with its soft address-space limit at 805,306,368 bytes and its
/// soft stack limit at 8 MiB, each lowered to an inherited limit below it, and the repository's
/// configuration names one thread more than the address-space limit holds stacks of that size. Under
/// glibc each thread Git starts maps a stack of the soft stack limit's size, so a `git grep` that
/// takes the configured count cannot start its threads. The case first holds that premise: `git grep`
/// with no count ends 128 at a thread's start under the two limits, so the case fails on a host where
/// the configured count fits. The scan then refuses the tree's one bench line, where a scan that left
/// the count to the configuration would exit 2. The case holds the count to no value: a count whose
/// stacks do not fit beside Git's other mappings fails it, and a count whose stacks fit there passes.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn a_bench_line_is_refused_within_a_memory_bound_under_a_grep_threads_whose_stacks_pass_the_bound()
{
    use std::os::unix::process::CommandExt;

    use crate::pre_push_checks::file_size::started;

    let repo = Repo::new("threads");
    let bench = format!("{HASH}[bench]\nfn hot() {{}}\n");
    let head = repo.commit(&[("crates/demo/src/hot.rs", bench.as_str())]);
    let mut space = libc::rlimit64 {
        rlim_cur: 0,
        rlim_max: 0,
    };
    let mut stack = space;
    // SAFETY: `space` and `stack` are each writable for one `rlimit64`, which `getrlimit64` fills.
    let read = unsafe {
        (
            libc::getrlimit64(libc::RLIMIT_AS, &mut space),
            libc::getrlimit64(libc::RLIMIT_STACK, &mut stack),
        )
    };
    assert_eq!(read, (0, 0), "{}", std::io::Error::last_os_error());
    space.rlim_cur = space.rlim_cur.min(805_306_368);
    stack.rlim_cur = stack.rlim_cur.min(8 << 20);
    let threads = space.rlim_cur / stack.rlim_cur + 1;
    repo.git(&["config", "grep.threads", &threads.to_string()]);
    let bounded = |command: &mut std::process::Command| {
        // SAFETY: The closure runs in the child between `fork` and `execve`. It calls
        // `setrlimit64`, a single system call in the C library that takes no lock and allocates
        // nothing, on its own copies of the two limits, and its error path reads `errno` into a value
        // that needs no allocation.
        unsafe {
            command.pre_exec(move || {
                if libc::setrlimit64(libc::RLIMIT_AS, &space) == 0
                    && libc::setrlimit64(libc::RLIMIT_STACK, &stack) == 0
                {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
    };
    let mut configured = repo.command("git");
    configured.args(["grep", "-e", "bench", &head]);
    bounded(&mut configured);
    let configured = configured.output().expect("git starts");
    let failure = String::from_utf8_lossy(&configured.stderr);
    assert_eq!(
        configured.status.code(),
        Some(128),
        "git grep with no count under grep.threads={threads}: {failure}"
    );
    assert!(
        failure.starts_with("fatal: grep: failed to create thread: "),
        "git grep with no count under grep.threads={threads}: {failure}"
    );
    let mut command = repo.tool(&[], &repo.repo);
    started(&mut command, libc::SIG_DFL, None);
    bounded(&mut command);
    let run = finished(spawn_with_input(&mut command, ""));
    let lines = ["bench-line:crates/demo/src/hot.rs line 1 holds #[bench]"];
    assert_refused(&run, &head, &lines, &format!("grep.threads={threads}"));
}

/// The scan reads the committed tree and no `.gitmodules` of the work tree. With `submodule.recurse`
/// true and an uncommitted `.gitmodules` that Git cannot parse, a clean commit with no gitlink passes
/// and a commit with a bench line is refused. With more than one search thread `git grep` parses the
/// work tree's `.gitmodules` ahead of its search and ends 128 at the bad line, so the case fails with
/// any count above one, and with no count on a host of two processors or more.
#[test]
fn a_malformed_gitmodules_in_the_work_tree_leaves_the_scan_both_verdicts_under_submodule_recurse() {
    let repo = Repo::new("gitmodules");
    let bench = format!("{HASH}[bench]\nfn hot() {{}}\n");
    let head = repo.commit(&[("crates/demo/src/hot.rs", bench.as_str())]);
    repo.git(&["config", "submodule.recurse", "true"]);
    repo.write(b".gitmodules", b"[submodule \"x\"\n");
    let run = repo.scan(&["--head", &repo.base]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), "", "")
    );
    let lines = ["bench-line:crates/demo/src/hot.rs line 1 holds #[bench]"];
    assert_refused(&repo.scan(&[]), &head, &lines, "a malformed .gitmodules");
}

/// The pattern the scan hands `git grep`, as its failure lines name it.
const PATTERN: &str = "^[^[:graph:]]*#.*(bench|feature)";

/// The Git stand-in logs its first argument and `LC_ALL` to `STAND_IN_LOG` on every start. For `grep`,
/// `tee` records and replays the output of `REAL_GIT`, and `malformed` appends a malformed record; the
/// mode `failed` gives a failure for `grep`, `cdup` fails each start whose words hold `--show-cdup`,
/// and `named` answers `rev-parse --verify` with a byte that is no UTF-8 and exit 0.
const STAND_IN: &str = "#!/bin/sh
printf '%s %s\\n' \"$1\" \"${LC_ALL-unset}\" >> \"$STAND_IN_LOG\"
for word in \"$@\"; do
  case \"$word\" in
    grep)
      case \"$STAND_IN_MODE\" in
        malformed) \"$REAL_GIT\" \"$@\"; status=$?; printf '%s:a.rs' \"$STAND_IN_HEAD\"; printf '\\000'; printf 1; exit \"$status\" ;;
        failed) echo 'fatal: stand-in' >&2; exit \"$STAND_IN_STATUS\" ;;
        tee) \"$REAL_GIT\" \"$@\" > \"$STAND_IN_RECORDS\"; status=$?; cat \"$STAND_IN_RECORDS\"; exit \"$status\" ;;
      esac ;;
    --show-cdup)
      if [ \"$STAND_IN_MODE\" = cdup ]; then echo 'fatal: stand-in' >&2; exit 128; fi ;;
    --verify)
      if [ \"$STAND_IN_MODE\" = named ]; then printf 'v\\377\\n'; exit 0; fi ;;
  esac
done
exec \"$REAL_GIT\" \"$@\"
";

/// `stand_in` writes [`STAND_IN`] as `git` in a directory of mode 0700 under `repo` and returns a
/// `PATH` that names that directory ahead of the test process's `PATH`.
fn stand_in(repo: &Repo) -> OsString {
    let bin = repo.temp.join("bin");
    DirBuilder::new()
        .mode(0o700)
        .create(&bin)
        .expect("the stand-in's directory is made");
    executable(&bin.join("git"), STAND_IN);
    std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .expect("the PATH joins")
}

/// Each start of Git takes `--no-replace-objects` first, and the `git grep` start alone, the last,
/// takes `LC_ALL=C` where the caller's is `POSIX`. A record of no form Git writes, first or behind a
/// complete record, gives exit 1 with its offset; a failed `git grep` gives exit 2.
#[test]
fn a_malformed_or_failed_git_grep_gives_no_verdict() {
    let repo = Repo::new("stand-in");
    let first = repo.commit(&[("a.folded", "\n")]);
    let bench = format!("{HASH}[bench]\n");
    let second = repo.commit(&[("crates/demo/src/hot.rs", bench.as_str())]);
    repo.refused(&[
        "bench-line:crates/demo/src/hot.rs line 1 holds #[bench]",
        "profile-output:a.folded is named as folded stacks",
    ]);
    let complete = format!("{second}:crates/demo/src/hot.rs\01\0{bench}").len();
    repo.git(&["tag", "v\u{fffd}", &repo.base]);
    let failed = |head: &str| {
        format!(
            "{TOOL}: git --no-literal-pathspecs grep --threads=1 --no-color --no-column --text --full-name \
             -z -n -E -e {PATTERN} {head} -- :(top): fatal: stand-in\n"
        )
    };
    let malformed =
        |at: usize| format!("{TOOL}: git grep: the record at byte {at} is of no form Git writes\n");
    let path = stand_in(&repo);
    let arms = [
        ("malformed", &first, "0", Some(1), malformed(0)),
        ("malformed", &second, "0", Some(1), malformed(complete)),
        ("failed", &first, "128", Some(2), failed(&first)),
        ("failed", &first, "2", Some(2), failed(&first)),
        (
            "named",
            &first,
            "0",
            Some(1),
            format!("{TOOL}: git rev-parse: the commit's name is no UTF-8\n"),
        ),
    ];
    for (index, (mode, head, status, code, line)) in arms.into_iter().enumerate() {
        let log = repo.temp.join(format!("{index}.log"));
        let mut command = repo.tool(&["--head", head], &repo.repo.join("crates/demo"));
        command
            .env("PATH", &path)
            .env("LC_ALL", "POSIX")
            .env("REAL_GIT", which("git"))
            .env("STAND_IN_MODE", mode)
            .env("STAND_IN_STATUS", status)
            .env("STAND_IN_LOG", &log)
            .env("STAND_IN_HEAD", head);
        let run = finished(spawn_with_input(&mut command, ""));
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (code, "", line),
            "{mode} {index}"
        );
        let starts = fs::read_to_string(&log).expect("the stand-in's log reads");
        let starts: Vec<&str> = starts.lines().collect();
        let (last, before) = starts.split_last().expect("Git started");
        if mode == "named" {
            assert_eq!(starts, ["--no-replace-objects POSIX"], "{mode} {index}");
            continue;
        }
        assert!(!before.is_empty(), "{mode} {index}: {starts:?}");
        assert!(
            before
                .iter()
                .all(|start| *start == "--no-replace-objects POSIX"),
            "{mode} {index}: {starts:?}"
        );
        assert_eq!(*last, "--no-replace-objects C", "{mode} {index}");
    }
}

/// The scan asks Git for no work tree's top, so a Git that fails each `rev-parse --show-cdup` leaves
/// it both verdicts: a clean tree passes and a tree with a refusal is refused. The stand-in fails
/// such a start wherever the words stand among its arguments, as its own start here shows.
#[test]
fn a_git_that_fails_rev_parse_show_cdup_leaves_the_scan_both_verdicts() {
    let repo = Repo::new("cdup");
    let path = stand_in(&repo);
    let log = repo.temp.join("cdup.log");
    let under = |command: &mut std::process::Command| {
        command
            .env("PATH", &path)
            .env("REAL_GIT", which("git"))
            .env("STAND_IN_MODE", "cdup")
            .env("STAND_IN_LOG", &log);
    };
    let mut asked = repo.command(repo.temp.join("bin/git"));
    asked.args(["--no-replace-objects", "rev-parse", "--show-cdup"]);
    under(&mut asked);
    let asked = asked.output().expect("the stand-in starts");
    assert_eq!(
        (asked.status.code(), asked.stderr.as_slice()),
        (Some(128), &b"fatal: stand-in\n"[..])
    );
    let scan = || {
        let mut command = repo.tool(&[], &repo.repo.join("crates/demo"));
        under(&mut command);
        finished(spawn_with_input(&mut command, ""))
    };
    let run = scan();
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), "", "")
    );
    let head = repo.commit(&[("a.folded", "\n")]);
    let lines = ["profile-output:a.folded is named as folded stacks"];
    assert_refused(&scan(), &head, &lines, "a Git that fails --show-cdup");
}

/// A caller outside the work tree, with `GIT_DIR` and `GIT_WORK_TREE` absolute, gets the verdict of
/// the commit's tree, which the scan reads through Git alone: under a work tree whose name holds `0xff`
/// and under one that names no directory, the scan refuses the tree, the line `git grep` selects
/// among its refusals.
#[test]
fn a_caller_outside_the_work_tree_gets_the_tree_s_verdict_whatever_work_tree_it_names() {
    let repo = Repo::new("top");
    let bench = format!("{HASH}[bench]\n");
    let head = repo.commit(&[
        ("a.folded", "\n"),
        ("crates/demo/src/hot.rs", bench.as_str()),
    ]);
    let outside = repo.temp.join("outside");
    let tree = repo.temp.join(OsStr::from_bytes(b"tree\xff"));
    for directory in [&outside, &tree] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the directory is made");
    }
    let scan = |top: &Path| {
        let mut command = repo.tool(&[], &outside);
        command
            .env("GIT_DIR", repo.repo.join(".git"))
            .env("GIT_WORK_TREE", top);
        finished(spawn_with_input(&mut command, ""))
    };
    let lines = [
        "bench-line:crates/demo/src/hot.rs line 1 holds #[bench]",
        "profile-output:a.folded is named as folded stacks",
    ];
    assert_refused(&scan(&tree), &head, &lines, "a top that holds 0xff");
    let missing = repo.temp.join("missing");
    assert_refused(&scan(&missing), &head, &lines, "a top that is missing");
}

#[test]
fn a_revision_whose_bytes_are_no_utf8_reaches_git_byte_for_byte() {
    let repo = Repo::new("revision");
    let refused = repo.commit(&[("a.folded", "\n")]);
    let tag = |name: &[u8]| repo.git(&[OsStr::new("tag"), OsStr::from_bytes(name)]);
    tag(b"v\xa4\x51");
    repo.git(&["rm", "-q", "--", "a.folded"]);
    repo.commit(&[("notes.txt", "\n")]);
    tag(b"v\xa2\xcc");
    let scan = |name: &[u8]| {
        let mut command = repo.tool(&[], &repo.repo);
        command.arg("--head").arg(OsStr::from_bytes(name));
        finished(spawn_with_input(&mut command, ""))
    };
    let run = scan(b"v\xa2\xcc");
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), "", "")
    );
    let lines = ["profile-output:a.folded is named as folded stacks"];
    assert_refused(
        &scan(b"v\xa4\x51"),
        &refused,
        &lines,
        "the refused commit's tag",
    );
}
