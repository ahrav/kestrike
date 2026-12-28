use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Output, Stdio};

use super::{CEILING, LEVEL, below, ceiling};
use crate::environ::Environ;
use crate::paths::tests::Scratch;

#[cfg(target_os = "linux")]
pub(crate) fn copy_below_a_repository(repository: &Scratch) -> std::path::PathBuf {
    use crate::measurement_frame::tracked_tree::{commit, tracked_tree};
    let copy = repository.0.join("copy");
    fs::create_dir_all(copy.join("scripts")).expect("the copy is made");
    fs::write(copy.join("tracked"), "a file of the copy\n").expect("the file is written");
    tracked_tree(&repository.0);
    commit(&repository.0, "the repository above the copy");
    copy
}

fn holding(value: &str) -> Environ {
    vec![(OsString::from(CEILING), OsString::from(value))]
}

fn printed(code: i32, stdout: &[u8]) -> Output {
    Output {
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.to_vec(),
        stderr: Vec::new(),
    }
}

#[test]
fn the_ceiling_is_the_directory_above_the_resolved_top_ahead_of_the_environment_s_entries() {
    let scratch = Scratch::new("top");
    let top = scratch.0.join("real/top");
    fs::create_dir_all(&top).expect("the top is made");
    let link = scratch.0.join("link");
    symlink(&top, &link).expect("the link is made");
    let above = scratch.0.join("real").into_os_string();
    assert_eq!(ceiling(&top, &Environ::new()), Ok(Some(above.clone())));
    assert_eq!(ceiling(&link, &holding("")), Ok(Some(above.clone())));
    let mut listed = above;
    listed.push(":/a:/b");
    assert_eq!(ceiling(&link, &holding("/a:/b")), Ok(Some(listed)));
    assert_eq!(ceiling(Path::new("/"), &holding("/a")), Ok(None));
}

#[test]
fn a_directory_above_the_top_whose_path_holds_a_colon_is_refused() {
    let scratch = Scratch::new("top");
    let above = scratch.0.join("a:b");
    let top = above.join("top");
    fs::create_dir_all(&top).expect("the top is made");
    assert_eq!(
        ceiling(&top, &Environ::new()),
        Err(format!(
            "{} holds a colon, so GIT_CEILING_DIRECTORIES cannot end Git's search at {}",
            above.display(),
            top.display()
        ))
    );
}

#[test]
fn a_top_level_other_than_the_resolved_top_is_a_mismatch_that_names_both() {
    let scratch = Scratch::new("top");
    let top = scratch.0.join("level/top");
    fs::create_dir_all(&top).expect("the top is made");
    let link = scratch.0.join("link");
    symlink(&top, &link).expect("the link is made");
    let line = |path: &Path| [path.as_os_str().as_encoded_bytes(), b"\n"].concat();
    let level = scratch.0.join("level");
    for named in [&top, &link] {
        assert_eq!(below(named, &printed(0, &line(&top))), None);
        assert_eq!(below(named, &printed(128, &line(&level))), None);
        assert_eq!(
            below(named, &printed(0, &line(&level))),
            Some(format!(
                "{} is not the top level of its repository, {}",
                named.display(),
                level.display()
            ))
        );
    }
    for (stdout, shown) in [(&b"top\n"[..], "top"), (b"", "")] {
        assert_eq!(
            below(&top, &printed(0, stdout)),
            Some(format!(
                "{} is not the top level of its repository, {shown}",
                top.display()
            )),
            "{shown:?}"
        );
    }
}

fn under(ceiling: Option<OsString>, at: &Path, args: &[&str]) -> ExitStatus {
    let mut git = Command::new("/usr/bin/git");
    git.arg("-C")
        .arg(at)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(ceiling) = ceiling {
        git.env(CEILING, ceiling);
    }
    git.status().expect("git starts")
}

#[test]
fn git_under_the_ceiling_reads_the_repository_at_the_top_and_none_above_it() {
    let scratch = Scratch::new("top");
    let top = scratch.0.join("top");
    let below = top.join("below");
    fs::create_dir_all(&below).expect("the directories are made");
    let own = Environ::new();
    let done = |at: &Path, args: &[&str]| {
        let ceiling = Some(scratch.0.clone().into_os_string());
        assert!(under(ceiling, at, args).success(), "git {args:?}");
    };
    done(&top, &["init", "--quiet", "--template="]);
    let commit = [
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
    ];
    let empty = ["commit", "--quiet", "--allow-empty", "-m", "one"];
    done(
        &top,
        &[&commit[..], &["-c", "commit.gpgsign=false"], &empty].concat(),
    );
    let linked = scratch.0.join("linked");
    let path = linked.to_str().expect("a UTF-8 scratch path");
    done(&top, &["worktree", "add", "--quiet", path]);
    let ceiling = |top: &Path| ceiling(top, &own).expect("the ceiling is made");
    let read = ["--work-tree=.", "status", "--porcelain"];
    assert!(under(ceiling(&top), &top, &read).success());
    assert!(
        under(ceiling(&top), &below, &read).success(),
        "a start below the top finds the top's repository"
    );
    assert!(
        under(ceiling(&linked), &linked, &read).success(),
        "a linked worktree's top holds its own entry"
    );
    assert_eq!(under(ceiling(&below), &below, &read).code(), Some(128));
    assert!(
        under(None, &below, &LEVEL).success(),
        "a search with no ceiling finds the repository above the directory"
    );
}
