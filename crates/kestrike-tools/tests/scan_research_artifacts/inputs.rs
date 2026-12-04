use std::fs::{self, DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

use super::{HASH, Repo, TOOL, assert_refused};
use crate::pre_push_checks::push::{Run, finished, spawn_with_input};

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

/// `git grep` runs under `LC_ALL=C`, so the caller's locale changes no verdict: each run refuses the
/// three lines, opened by a space, a tab and U+3000, that the script refuses under a UTF-8 locale.
#[test]
fn a_bench_line_opened_by_any_space_is_refused_whatever_the_caller_s_locale() {
    let repo = Repo::new("locale");
    let line = |space: &str| format!("{space}{HASH}[bench]\nfn hot() {{}}\n");
    let head = repo.commit(&[
        ("crates/demo/src/space.rs", line(" ")),
        ("crates/demo/src/tab.rs", line("\t")),
        ("crates/demo/src/wide.rs", line("\u{3000}")),
    ]);
    let lines = [
        "bench-line:crates/demo/src/space.rs line 1 holds #[bench]",
        "bench-line:crates/demo/src/tab.rs line 1 holds #[bench]",
        "bench-line:crates/demo/src/wide.rs line 1 holds #[bench]",
    ];
    for locale in [
        &[("LC_ALL", "C")][..],
        &[("LC_ALL", "C.UTF-8")][..],
        &[][..],
    ] {
        let mut command = repo.tool(&[], &repo.repo);
        for name in ["LANG", "LC_ALL", "LC_CTYPE"] {
            command.env_remove(name);
        }
        command.envs(locale.iter().copied());
        let run = finished(spawn_with_input(&mut command, ""));
        assert_refused(&run, &head, &lines, &format!("{locale:?}"));
    }
}

/// The tree holds a link at `perf.data`, a submodule at `tools/bench`, a name that two rows of the
/// profiler table match and a Rust path that four classes refuse; each match gives its own line.
#[test]
fn a_link_a_submodule_and_a_path_of_several_classes_are_refused_by_each_class() {
    let repo = Repo::new("links");
    let target = repo.blob(b"target");
    repo.stage("120000", &target, b"perf.data");
    repo.stage("160000", &repo.base, b"tools/bench");
    let bench = format!("{HASH}[bench]\n");
    repo.commit(&[
        ("src/bench/benches/callgrind.out.rs", bench.as_str()),
        ("callgrind.out.folded", "\n"),
    ]);
    let modes = repo.git(&["ls-tree", "-r", "HEAD", "perf.data", "tools/bench"]);
    assert!(modes.starts_with("120000 blob "), "{modes}");
    assert!(modes.contains("\n160000 commit "), "{modes}");
    repo.refused(&[
        "bench-line:src/bench/benches/callgrind.out.rs line 1 holds #[bench]",
        "bench-path:src/bench/benches/callgrind.out.rs has a component named bench",
        "bench-path:tools/bench has a component named bench",
        "benches-path:src/bench/benches/callgrind.out.rs lies under a benches directory",
        "profile-output:callgrind.out.folded is named as Callgrind output",
        "profile-output:callgrind.out.folded is named as folded stacks",
        "profile-output:perf.data is named as perf data",
        "profile-output:src/bench/benches/callgrind.out.rs is named as Callgrind output",
    ]);
}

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
        let blob = repo.git(&["rev-parse", "HEAD:crates/demo/src/missing.rs"]);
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

#[test]
fn a_top_level_entry_named_as_the_commit_s_id_gives_no_verdict() {
    let repo = Repo::new("ambiguous");
    let head = repo.commit(&[("a.folded", "\n")]);
    repo.refused(&["profile-output:a.folded is named as folded stacks"]);
    repo.write(head.as_bytes(), b"\n");
    let run = repo.scan(&[]);
    let failed = format!(
        "{TOOL}: git grep --no-color --no-column --text -z -n -E -e #.*(bench|feature) {head}: \
         fatal: ambiguous argument '{head}': both revision and filename\n"
    );
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (Some(2), ""),
        "{}",
        run.stderr
    );
    assert!(run.stderr.starts_with(&failed), "{}", run.stderr);
}

const STAND_IN: &str = "#!/bin/sh
printf '%s\\n' \"$1\" >> \"$STAND_IN_LOG\"
for word in \"$@\"; do
  if [ \"$word\" = grep ]; then
    case \"$STAND_IN_MODE\" in
      malformed) \"$REAL_GIT\" \"$@\"; status=$?; printf '%s:a.rs' \"$STAND_IN_HEAD\"; printf '\\000'; printf 1; exit \"$status\" ;;
      failed) echo 'fatal: stand-in' >&2; exit 128 ;;
    esac
  fi
done
exec \"$REAL_GIT\" \"$@\"
";

fn host_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is set");
    std::env::split_paths(&path)
        .map(|directory| directory.join("git"))
        .find(|git| git.is_file())
        .and_then(|git| std::path::absolute(git).ok())
        .expect("git stands on PATH")
}

#[test]
fn a_malformed_or_failed_git_grep_gives_no_verdict() {
    let repo = Repo::new("stand-in");
    let head = repo.commit(&[("a.folded", "\n")]);
    repo.refused(&["profile-output:a.folded is named as folded stacks"]);
    let bin = repo.temp.join("bin");
    DirBuilder::new()
        .mode(0o700)
        .create(&bin)
        .expect("the stand-in's directory is made");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(bin.join("git"))
        .and_then(|mut file| file.write_all(STAND_IN.as_bytes()))
        .expect("the stand-in is written");
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .expect("the PATH joins");
    let lines = [
        (
            "malformed",
            Some(1),
            format!("{TOOL}: git grep: the record at byte 0 is of no form Git writes\n"),
        ),
        (
            "failed",
            Some(2),
            format!(
                "{TOOL}: git grep --no-color --no-column --text -z -n -E -e #.*(bench|feature) {head}: \
                 fatal: stand-in\n"
            ),
        ),
    ];
    for (mode, code, line) in lines {
        let log = repo.temp.join(format!("{mode}.log"));
        let mut command = repo.tool(&[], &repo.repo.join("crates/demo"));
        command
            .env("PATH", &path)
            .env("REAL_GIT", host_git())
            .env("STAND_IN_MODE", mode)
            .env("STAND_IN_LOG", &log)
            .env("STAND_IN_HEAD", &head);
        let run: Run = finished(spawn_with_input(&mut command, ""));
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (code, "", line),
            "{mode}"
        );
        let firsts = fs::read_to_string(&log).expect("the stand-in's log reads");
        assert_eq!(firsts, "--no-replace-objects\n".repeat(6), "{mode}");
    }
}
