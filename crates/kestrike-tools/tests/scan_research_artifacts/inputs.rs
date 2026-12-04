use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;

use super::{HASH, Repo, TOOL, summary};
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
    repo.commit(&[
        (&b"bad\xff.folded"[..], &b"\n"[..]),
        (&b"benches/\xff.rs"[..], &b"\n"[..]),
        ("benches/\u{1f600}.rs".as_bytes(), &b"\n"[..]),
    ]);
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
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(1),
            "refuses profile-output:a.folded is named as folded stacks\n",
            summary(&commit, 1)
        )
    );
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
    repo.write(b"crates/demo/src/lib.rs", bench.as_bytes());
    repo.write(b"crates/demo/benches/hot.rs", b"fn main() {}\n");
    repo.write(b"staged.folded", b"\n");
    repo.git(&["add", "--", "staged.folded"]);
    repo.passes();
    let run = repo.scan(&["--head", &planted]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr),
        (
            Some(1),
            "refuses bench-line:crates/demo/src/lib.rs line 1 holds #[bench]\n\
             refuses profile-output:a.folded is named as folded stacks\n",
            summary(&planted, 2)
        )
    );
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

/// Git that cannot start ends the scan with exit 1 and the start's error; the control arm, the same
/// tree with the host's `PATH`, gives the verdict.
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
    let run = repo.scan(&[]);
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (
            Some(1),
            "refuses profile-output:a.folded is named as folded stacks\n"
        ),
        "{}",
        run.stderr
    );
}

fn under(repo: &Repo, locale: &[(&str, &str)]) -> Run {
    let mut command = repo.tool(&[], &repo.repo);
    for name in ["LANG", "LC_ALL", "LC_CTYPE"] {
        command.env_remove(name);
    }
    command.envs(locale.iter().copied());
    finished(spawn_with_input(&mut command, ""))
}

/// Where `LC_ALL` is unset or empty and the first nonempty of `LC_CTYPE` and `LANG` is `C`, `POSIX`,
/// absent or a name the C library cannot load, `git grep` reads `[[:space:]]` under a UTF-8 character
/// type and selects a line opened by U+3000. Under `LC_ALL=C`, and under a loadable single-byte
/// character type the host lists, Git reads that character type and the tree passes.
#[test]
fn a_line_opened_by_an_ideographic_space_is_refused_under_a_c_character_type() {
    let repo = Repo::new("locale");
    let wide = format!("\u{3000}{HASH}[bench]\nfn hot() {{}}\n");
    let head = repo.commit(&[("wide.rs", &wide)]);
    for locale in [
        &[("LC_CTYPE", "C")][..],
        &[][..],
        &[("LC_CTYPE", "POSIX")][..],
        &[("LC_CTYPE", "UTF-8")][..],
        &[("LANG", "xx_YY")][..],
        &[("LANG", "C")][..],
        &[("LC_CTYPE", "C.UTF-8")][..],
        &[("LC_ALL", ""), ("LC_CTYPE", "C")][..],
        &[("LC_CTYPE", ""), ("LANG", "C")][..],
        &[("LC_CTYPE", "C"), ("LANG", "C.UTF-8")][..],
    ] {
        let run = under(&repo, locale);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr),
            (
                Some(1),
                "refuses bench-line:wide.rs line 1 holds #[bench]\n",
                summary(&head, 1)
            ),
            "{locale:?}"
        );
    }
    let run = under(&repo, &[("LC_ALL", "C")]);
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (Some(0), "", "")
    );
    let listed = std::process::Command::new("locale")
        .arg("-a")
        .output()
        .expect("locale starts");
    let listed = String::from_utf8_lossy(&listed.stdout).into_owned();
    if let Some(latin) = listed.lines().find(|name| name.ends_with(".iso88591")) {
        let run = under(&repo, &[("LC_CTYPE", latin)]);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (Some(0), "", ""),
            "{latin}"
        );
    }
}
