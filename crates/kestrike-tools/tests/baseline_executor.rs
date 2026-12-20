#![cfg(target_os = "linux")]

//! The built tool `baseline-executor` by its command line: the usage fault, and each refusal that needs
//! neither the kind's start commit nor a build. The cases of the tool's own directory hold the overlay,
//! the build's reads and the publication over a scratch checkout, which the built tool cannot take:
//! its one kind names a start commit that a scratch checkout does not hold.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const USAGE: &str = "usage: baseline-executor KIND TREE INTO\n";

fn made() -> Scratch {
    Scratch::within(scratch_root(), "baseline-executor")
}

/// `ran` starts the built tool with `top` as its checkout, in an environment of the test process's
/// `PATH`, `top` as `HOME`, and `extra`.
fn ran(top: &Path, args: &[&str], extra: &[(&str, &str)]) -> (Option<i32>, String, String) {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let output = Command::new(BINARY)
        .arg(top)
        .arg("baseline-executor")
        .args(args)
        .env_clear()
        .env("PATH", path)
        .env("HOME", top)
        .envs(extra.iter().copied())
        .output()
        .expect("the tool starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn refused(line: &str) -> (Option<i32>, String, String) {
    (
        Some(1),
        String::new(),
        format!("baseline-executor: {line}\n"),
    )
}

/// `git` runs Git in `top` with an identity for a commit and no configuration of the host's.
fn git(top: &Path, args: &[&str]) {
    let ran = Command::new("git")
        .arg("-C")
        .arg(top)
        .args([
            "-c",
            "user.name=case",
            "-c",
            "user.email=case@example.invalid",
        ])
        .args(args)
        .env("HOME", top)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git starts");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "git {args:?}: {said}");
}

#[test]
fn a_command_line_of_another_form_or_another_kind_is_a_usage_fault_behind_exit_2() {
    let scratch = made();
    let rows: [&[&str]; 7] = [
        &[],
        &["io2"],
        &["io2", "/tree"],
        &["io2", "/tree", "/into", "/more"],
        &["ebs", "/tree", "/into"],
        &["IO2", "/tree", "/into"],
        &["", "/tree", "/into"],
    ];
    for args in rows {
        let usage = (Some(2), String::new(), USAGE.to_owned());
        assert_eq!(ran(&scratch.0, args, &[]), usage, "{args:?}");
    }
}

#[test]
fn each_refusal_ahead_of_the_start_tree_is_one_line_behind_exit_1_and_writes_nothing() {
    let scratch = made();
    let root = fs::canonicalize(&scratch.0).unwrap();
    let [top, into] = ["top", "into"].map(|name| {
        let made = root.join(name);
        fs::create_dir(&made).unwrap();
        made
    });
    let tree = root.join("tree");
    let (tree, into) = (tree.to_str().unwrap(), into.to_str().unwrap());
    let run =
        |args: [&str; 2], extra: &[(&str, &str)]| ran(&top, &["io2", args[0], args[1]], extra);

    let unset = refused("tree and into are not both set");
    assert_eq!(run(["", into], &[]), unset);
    assert_eq!(run([tree, ""], &[]), unset);
    let relative = refused("tree and into are not both absolute paths");
    assert_eq!(run(["tree", into], &[]), relative);
    assert_eq!(run([tree, "into"], &[]), relative);
    assert_eq!(run([into, into], &[]), refused(&format!("{into} stands")));
    let absent = root.join("absent");
    let absent = absent.to_str().unwrap();
    assert_eq!(
        run([tree, absent], &[]),
        refused(&format!("{absent} is no directory"))
    );

    let spaced = root.join("a directory\nof two lines");
    fs::create_dir(&spaced).unwrap();
    let escaped = format!("{}/a directory\\nof two lines", root.display());
    let outside = format!("{escaped} holds a character outside A-Z a-z 0-9 / . _ -");
    assert_eq!(
        run([tree, spaced.to_str().unwrap()], &[]),
        refused(&outside)
    );

    for name in [
        "RUSTFLAGS",
        "CARGO_TARGET_DIR",
        "CARGO_PROFILE_RELEASE_LTO",
        "GIT_DIR",
    ] {
        let held = refused(&format!("the environment holds {name}"));
        assert_eq!(run([tree, into], &[(name, "")]), held);
    }
    let rootless = refused(&format!("{} is no checkout's root", top.display()));
    assert_eq!(run([tree, into], &[]), rootless);

    git(&top, &["init", "--quiet", "--template="]);
    let unborn = run([tree, into], &[]);
    assert_eq!(
        (unborn.0, unborn.1.as_str()),
        (Some(1), ""),
        "a checkout with no commit"
    );
    assert!(
        unborn.2.starts_with("baseline-executor: git -C "),
        "{}",
        unborn.2
    );
    fs::write(top.join("tracked"), "a file of the checkout\n").unwrap();
    git(&top, &["add", "tracked"]);
    git(
        &top,
        &["commit", "--quiet", "--message", "a commit of the case"],
    );
    fs::write(top.join("untracked"), "a file Git does not track\n").unwrap();
    let unclean = run([tree, into], &[]);
    assert_eq!((unclean.0, unclean.1.as_str()), (Some(1), ""));
    let ending = " is not clean\n";
    assert!(
        unclean.2.starts_with("baseline-executor: the checkout of "),
        "{}",
        unclean.2
    );
    assert!(
        unclean.2.ends_with(ending) && unclean.2.lines().count() == 1,
        "{}",
        unclean.2
    );
    fs::remove_file(top.join("untracked")).unwrap();

    let startless = run([tree, into], &[]);
    assert_eq!((startless.0, startless.1.as_str()), (Some(1), ""));
    let worktree = "worktree add --detach";
    assert!(
        startless.2.starts_with("baseline-executor: git -C "),
        "{}",
        startless.2
    );
    assert!(
        startless.2.contains(worktree),
        "a checkout that lacks the start commit: {}",
        startless.2
    );

    assert!(fs::symlink_metadata(tree).is_err(), "no start tree");
    assert_eq!(
        fs::read_dir(into).unwrap().count(),
        0,
        "nothing is received"
    );
    symlink("nowhere", tree).unwrap();
    assert_eq!(run([tree, into], &[]), refused(&format!("{tree} stands")));
}
