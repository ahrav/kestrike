#![cfg(target_os = "linux")]

//! The built tool `baseline-executor` by its command line: the usage fault, and each refusal that needs
//! neither the kind's start commit nor a build. The cases of the tool's own directory hold the overlay,
//! the build's reads and the publication over a scratch checkout, which the built tool cannot take:
//! its one kind names a start commit that a scratch checkout does not hold. Two more cases start this
//! test executable again and no tool: they hold the fixture's own Git, which starts from a cleared
//! environment, and the part of the process they start, which it takes by its parent's token.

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

/// `git` runs Git in `top` with an identity for a commit, in an environment cleared as [`ran`]
/// clears its own: the test process's `PATH`, `top` as `HOME`, `GIT_CONFIG_NOSYSTEM=1` and no other
/// variable. A variable of the test process that names an index, a work tree or a repository
/// therefore reaches no Git of the fixture, and that Git reads no configuration of the host's.
fn git(top: &Path, args: &[&str]) {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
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
        .env_clear()
        .env("PATH", path)
        .env("HOME", top)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git starts");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "git {args:?}: {said}");
}

/// `initialized` makes `top` a checkout with no commit: the first of the fixture's three Git
/// commands.
fn initialized(top: &Path) {
    git(top, &["init", "--quiet", "--template="]);
}

/// `committed` gives the checkout at `top` one commit that holds the file `tracked`: the second
/// and the third of the fixture's three Git commands, `add` and `commit`.
fn committed(top: &Path) {
    fs::write(top.join("tracked"), "a file of the checkout\n").unwrap();
    git(top, &["add", "tracked"]);
    git(
        top,
        &["commit", "--quiet", "--message", "a commit of the case"],
    );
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

    initialized(&top);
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
    committed(&top);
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

    let outside = |file: &Path| {
        let file = file.display();
        refused(&format!(
            "{file} is a Cargo configuration file outside the start tree"
        ))
    };
    let configured = root.join(".cargo");
    fs::create_dir(&configured).unwrap();
    let file = configured.join("config.toml");
    fs::write(&file, "[profile.release]\nopt-level = 1\n").unwrap();
    assert_eq!(run([tree, into], &[]), outside(&file));
    fs::remove_dir_all(&configured).unwrap();

    // If an ancestor of `root` contains `.cargo/config.toml` or `.cargo/config`, `baseline-executor`
    // refuses that path before Git attempts to create the worktree.
    let above = root
        .ancestors()
        .flat_map(|directory| {
            ["config.toml", "config"].map(|name| directory.join(".cargo").join(name))
        })
        .find(|file| fs::symlink_metadata(file).is_ok());
    let startless = run([tree, into], &[]);
    assert_eq!((startless.0, startless.1.as_str()), (Some(1), ""));
    let worktree = "worktree add --detach";
    match above {
        Some(file) => assert_eq!(startless, outside(&file)),
        None => {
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
        }
    }

    assert!(fs::symlink_metadata(tree).is_err(), "no start tree");
    assert_eq!(
        fs::read_dir(into).unwrap().count(),
        0,
        "nothing is received"
    );
    symlink("nowhere", tree).unwrap();
    assert_eq!(run([tree, into], &[]), refused(&format!("{tree} stands")));
}

/// The variable under which the case below starts this test executable again: it names the
/// directory in which the started process runs the fixture's three Git commands. The variable
/// alone gives a process no such part: the started process takes it only where it claims the
/// token its parent left in that directory (`restart::started_again`), so a process that
/// inherits the variable from another caller runs the case's own rows in scratch space of its
/// own and writes nothing into the directory the variable names.
const FIXTURE: &str = "KESTRIKE_TOOLS_BASELINE_EXECUTOR_FIXTURE";

const INHERITED: &str =
    "the_fixture_s_git_leaves_an_index_that_the_test_process_inherits_byte_for_byte_as_it_stood";

/// The fixture's Git starts from a cleared environment, so a `GIT_INDEX_FILE` that the test process
/// inherits reaches none of its three commands. The sentinel is the index of a second scratch
/// repository, which names the one file of that repository's commit. A process that holds
/// `GIT_INDEX_FILE` at the sentinel runs the fixture's `init`, `add` and `commit` in another
/// directory; the sentinel then reads byte for byte as before, and the fixture's checkout holds an
/// index of its own. A Git that inherited the variable would write the entry of the fixture's file
/// into the sentinel. The cases of this crate are modules of one test executable, so the variable is
/// set for a child alone, this executable started again for this one case: set in this process,
/// the Git child of every other case would inherit it. The started process is the one that claims
/// the token this case leaves in the fixture's directory ahead of the start.
#[test]
fn the_fixture_s_git_leaves_an_index_that_the_test_process_inherits_byte_for_byte_as_it_stood() {
    if let Some(top) = crate::restart::started_again(FIXTURE) {
        initialized(&top);
        committed(&top);
        return;
    }
    let scratch = made();
    let root = fs::canonicalize(&scratch.0).unwrap();
    let [top, other] = ["top", "other"].map(|name| {
        let made = root.join(name);
        fs::create_dir(&made).unwrap();
        made
    });
    initialized(&other);
    fs::write(other.join("kept"), "a file of the second repository\n").unwrap();
    git(&other, &["add", "kept"]);
    git(
        &other,
        &["commit", "--quiet", "--message", "the sentinel's commit"],
    );
    let sentinel = other.join(".git/index");
    let before = fs::read(&sentinel).expect("the second repository holds an index");

    let case = crate::case_id(module_path!(), INHERITED);
    crate::restart::expect_child(&top);
    let ran = Command::new(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", &case, "--test-threads", "1"])
        .env(FIXTURE, &top)
        .env("GIT_INDEX_FILE", &sentinel)
        .output()
        .expect("the test executable starts");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(
        fs::read(&sentinel).unwrap() == before,
        "the fixture's Git wrote the inherited index:\n{said}"
    );
    assert!(
        ran.status.success() && said.contains("test result: ok. 1 passed;"),
        "the started process ran the fixture's three commands:\n{said}"
    );
    assert!(
        !crate::restart::unclaimed(&top),
        "the started process claimed the token of the fixture's directory:\n{said}"
    );
    assert!(
        top.join(".git/index").is_file(),
        "the fixture's checkout holds its own index"
    );
}

/// The directory [`FIXTURE`] names holds no token here, as the directory of a caller whose
/// environment holds the variable for another cause holds none. The started process then runs the
/// case's own rows, in scratch space of its own, and takes no part of a started child: `passed`
/// requires one passed test and an empty directory, and a process that ran the fixture's three
/// Git commands there would leave a repository and the fixture's file in it.
#[test]
fn the_fixture_variable_over_a_directory_without_a_token_runs_no_git_in_that_directory() {
    let case = crate::case_id(module_path!(), INHERITED);
    crate::restart::without_token(&case, &[FIXTURE]).passed();
}
