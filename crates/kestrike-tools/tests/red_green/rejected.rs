//! Rejected input: each check that ends a run with exit 2 before any worktree or build, the checks of
//! the temporary directory's toolchain configuration, and a directory whose links loop.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;

use kestrike_tools::ownership::foreign_toolchain_paths_for;
use kestrike_tools::red_green::run::resolved_by;

use super::support::{
    Call, Fixture, MADE, RECORD, UID, at, chmod, me, private_dir, read, text, words, write,
};
use crate::main_ref_support::{LOOKALIKES, MAIN, READS, calls_of, link_main, other_width};

const NO_MAIN: &str =
    "red-green rejected: Git reads no ref refs/remotes/origin/main in this clone; name --base\n";

const NO_ID: &str = "red-green rejected: git show-ref --verify --hash -- refs/remotes/origin/main \
                     printed no object ID\n";

const FAILED_READ: &str = "red-green rejected: git show-ref --verify --hash -- refs/remotes/origin/main: fatal: refused\n";

/// The quiet read's shell text for [`failing`] that exits 128 with a standard error of its own.
const QUIET_FAILS: &str = "echo \"fatal: the quiet read refused\" >&2; exit 128";

/// `failing` is the body of a stand-in Git that records each call, exits 128 with `fatal: refused`
/// for the `show-ref` read with `--hash` and runs the shell text `quiet` for the quiet read.
fn failing(quiet: &str) -> String {
    format!(
        "{RECORD}case \"$*\" in\nshow-ref*--quiet*) {quiet};;\n\
         show-ref*) echo \"fatal: refused\" >&2; exit 128;;\nesac\nexec GIT \"$@\"\n"
    )
}

/// `default_base` is the fixture's call without `--base`, under `env` where one is given.
fn default_base(env: Option<Vec<(std::ffi::OsString, std::ffi::OsString)>>) -> Call {
    Call {
        base: Some(String::new()),
        env,
        ..Call::default()
    }
}

/// `rejected` runs `call` and asserts a rejection with nothing on standard output, no escape byte on
/// standard error, no build, no `target/`, and the refs and the checkout as they were. It returns
/// standard error.
fn rejected(fx: &Fixture, name: &str, call: &Call) -> String {
    let made = fx.state.join("made.txt");
    let mut call = call.clone();
    let mut env = call.env.take().unwrap_or_else(|| fx.env.clone());
    env.push((MADE.into(), made.clone().into_os_string()));
    call.env = Some(env);
    let refs = fx.refs();
    let done = fx.red_green(&call);
    assert!(!made.exists(), "{name}: the run made a temporary directory");
    assert_eq!(done.code, 2, "{name}: {}", done.shown());
    assert_eq!(done.stdout, "", "{name}");
    assert!(!done.stderr.contains('\u{1b}'), "{name}");
    assert!(fx.builds().is_empty(), "{name}");
    assert!(!fx.repo.join("target").exists(), "{name}");
    assert_eq!(fx.refs(), refs, "{name}");
    fx.assert_checkout_unchanged();
    done.stderr
}

fn rejects(fx: &Fixture, name: &str, call: &Call, reasons: &[&str]) {
    let stderr = rejected(fx, name, call);
    assert!(stderr.contains("red-green rejected: "), "{name}: {stderr}");
    assert!(
        reasons.iter().any(|reason| stderr.contains(reason)),
        "{name}: {stderr}"
    );
}

fn rejects_with(fx: &Fixture, name: &str, call: &Call, line: &str) {
    assert_eq!(rejected(fx, name, call), line, "{name}");
}

/// The words behind the list of a rejection by the temporary directory.
pub(super) const CONFIGURES: &str = ", and so can configure Cargo or rustup in the leg worktrees; \
                                     set TMPDIR to a directory only you control";

/// `reported_for` reads, from the entries themselves, what the tool is sure to report of the
/// temporary directory `tmp` for the judging user ID `uid`. First the directories of the resolved
/// path, from that path out to `/`, that neither root nor `uid` owns or that their group or other
/// users can write, a sticky directory too: the tool's list opens with exactly these, in this order.
/// Then the Cargo and rustup configuration entries in those directories that are a link with no
/// target, that `uid` does not own, whose target `uid` does not own, or whose target its group or
/// other users can write. The tool reports further entries, as one reached through a shared
/// directory, so its list holds each of these and may hold more.
pub(super) fn reported_for(tmp: &Path, uid: u32) -> (Vec<String>, Vec<String>) {
    let resolved = fs::canonicalize(tmp).expect("the temporary directory resolves");
    let text = |path: &Path| path.to_string_lossy().into_owned();
    let (mut directories, mut entries) = (Vec::new(), Vec::new());
    for directory in resolved.ancestors() {
        let status = fs::metadata(directory).expect("a directory of the resolved path reads");
        if ![0, uid].contains(&status.uid()) || status.mode() & 0o022 != 0 {
            directories.push(text(directory));
        }
        for name in [
            ".cargo",
            ".cargo/config.toml",
            ".cargo/config",
            "rust-toolchain",
            "rust-toolchain.toml",
        ] {
            let entry = directory.join(name);
            let Ok(link) = fs::symlink_metadata(&entry) else {
                continue;
            };
            let own = fs::metadata(&entry).is_ok_and(|target| {
                link.uid() == uid && target.uid() == uid && target.mode() & 0o022 == 0
            });
            if !own {
                entries.push(text(&entry));
            }
        }
    }
    (directories, entries)
}

/// `names` asserts that `stderr` is the one line of a rejection by the temporary directory, that
/// the line's list opens with the directories [`reported_for`] found, in their order, and that it
/// holds each entry found, each as a whole member of the list.
pub(super) fn names(stderr: &str, found: &(Vec<String>, Vec<String>), shown: &str) {
    let list = stderr
        .strip_prefix("red-green rejected: another user owns or can write ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .and_then(|rest| rest.strip_suffix(CONFIGURES))
        .unwrap_or_else(|| panic!("{shown}: no rejection by the temporary directory: {stderr}"));
    let named: Vec<&str> = list.split(", ").collect();
    let (directories, entries) = found;
    assert!(
        named.iter().take(directories.len()).eq(directories),
        "{shown}: {stderr}"
    );
    for entry in entries {
        assert!(
            named.contains(&entry.as_str()),
            "{shown}: {entry}: {stderr}"
        );
    }
}

/// Each rejected input ends the run with exit 2 before any worktree or build: an unknown revision; a
/// carried path the head holds as no regular file; a head that changes only carried paths, a swap of a
/// directory and a file at a carried path included; an empty, blank or test-ID `--expect`; a watchdog
/// out of its range; a base that is the head or not its ancestor; a receipt or build directory whose
/// links loop; an invoking directory outside a checkout; each set Git variable that points the legs at
/// another repository; a receipt directory that the announcement cannot name; an option with no value;
/// a temporary directory or build directory below one another user can write; a build directory another
/// user owns; and a default base with no merge base. The row of the build directory another user owns
/// judges by another user ID with `/` as its temporary directory. Where [`reported_for`] finds
/// nothing the tool reports of `/` for that user ID, the row `build-directory-owned` expects the
/// refusal of the build directory. Where it finds a path, the run ends at its temporary directory,
/// ahead of the build directory, and the row `temporary-directory-reported-ahead-of-the-build` holds
/// it to that rejection by [`names`]. The refusal of the build directory cannot run on such a host,
/// so that row fails where `KESTRIKE_REQUIRE_BODY` is set.
#[test]
fn rejected_input_starts_no_worktree_and_no_build() {
    let mut fx = Fixture::new();
    symlink("table_tests.rs", fx.repo.join("link.rs")).expect("the link is made");
    fx.git(&["add", "link.rs"]);
    fx.git(&["commit", "-q", "-m", "link"]);
    let linked = fx.git(&["rev-parse", "HEAD"]);
    let carried_only = fx.commit(&[(b"table_tests.rs", "#[test] again\n")]);
    fx.git(&["commit", "-q", "--allow-empty", "-m", "empty"]);
    let empty = fx.git(&["rev-parse", "HEAD"]);
    private_dir(&fx.repo.join("conf"));
    let swap_base = fx.commit(&[
        (b"conf/inner.rs", "a directory on the base\n"),
        (b"flat", "a file on the base\n"),
    ]);
    fx.git(&["rm", "-q", "-r", "conf"]);
    let file_for_directory = fx.commit(&[(b"conf", "a file on the head\n")]);
    fx.git(&["rm", "-q", "flat"]);
    private_dir(&fx.repo.join("flat"));
    let directory_for_file = fx.commit(&[(b"flat/inner.rs", "a directory on the head\n")]);
    fx.status = fx.git(&["status", "--porcelain"]);
    let root = fx.root.clone();
    let lp = root.join("loop");
    symlink(&lp, &lp).expect("the loop is made");
    let outside = root.join("outside");
    private_dir(&outside);
    let (shared, grouped) = (root.join("shared"), root.join("grouped"));
    for directory in [&shared, &shared.join("mine"), &grouped] {
        private_dir(directory);
    }
    chmod(&shared, 0o1707);
    chmod(&grouped, 0o770);
    let erasing = root.join("e\u{1b}[2Kx");
    private_dir(&erasing);
    chmod(&erasing, 0o770);
    let built = root.join("private/red-green");
    fs::create_dir_all(&built).expect("the build directory is made");
    chmod(&built, 0o775);
    let owned = root.join("owned");
    private_dir(&owned);
    let path = |path: &Path| path.as_os_str().to_os_string();
    let env = |vars: &[(&str, &OsStr)]| Some(fx.with_env(vars));
    let s = |text: &str| Some(text.to_owned());
    let other = (me() + 1).to_string();
    let mut cases: Vec<(String, Call, Vec<String>)> = Vec::new();
    let mut case = |name: &str, edit: &dyn Fn(&mut Call), reasons: &[&str]| {
        let mut call = Call::default();
        edit(&mut call);
        cases.push((
            name.to_owned(),
            call,
            reasons.iter().map(|r| (*r).to_owned()).collect(),
        ));
    };
    case(
        "revision",
        &|c| c.base = s("no-such-revision"),
        &["names no commit"],
    );
    case(
        "carry",
        &|c| c.carry = words(&["table_tests.rs", "missing.rs"]),
        &["holds no regular file 'missing.rs'"],
    );
    case(
        "directory",
        &|c| c.carry = words(&["."]),
        &["holds no regular file '.'"],
    );
    case(
        "subdirectory",
        &|c| c.carry = words(&["sub"]),
        &["holds no regular file 'sub'"],
    );
    case(
        "symlink",
        &|c| {
            c.head = Some(linked.clone());
            c.carry = words(&["table_tests.rs", "link.rs"]);
        },
        &["holds no regular file 'link.rs'"],
    );
    case(
        "carried-only",
        &|c| {
            c.base = Some(linked.clone());
            c.head = Some(carried_only.clone());
        },
        &["changes only carried paths"],
    );
    case(
        "empty-head",
        &|c| {
            c.base = Some(carried_only.clone());
            c.head = Some(empty.clone());
        },
        &["changes only carried paths"],
    );
    case(
        "file-for-directory",
        &|c| {
            c.base = Some(swap_base.clone());
            c.head = Some(file_for_directory.clone());
            c.carry = words(&["conf"]);
        },
        &["changes only carried paths"],
    );
    case(
        "directory-for-file",
        &|c| {
            c.base = Some(file_for_directory.clone());
            c.head = Some(directory_for_file.clone());
            c.carry = words(&["flat/inner.rs"]);
        },
        &["changes only carried paths"],
    );
    case(
        "empty",
        &|c| c.expect = String::new(),
        &["--expect is empty"],
    );
    case(
        "blank",
        &|c| c.expect = " \t ".to_owned(),
        &["--expect is empty"],
    );
    case(
        "test-id",
        &|c| c.expect = "table_tests::a_poll".to_owned(),
        &["is part of the test ID"],
    );
    case(
        "watchdog-zero",
        &|c| c.watchdog = "0".to_owned(),
        &["--watchdog must be a positive number"],
    );
    case(
        "watchdog-huge",
        &|c| c.watchdog = "1e10".to_owned(),
        &["--watchdog must be a positive number"],
    );
    case(
        "same",
        &|c| c.base = Some(fx.head.clone()),
        &["is not an ancestor"],
    );
    case(
        "swapped",
        &|c| {
            c.base = Some(fx.head.clone());
            c.head = Some(fx.base.clone());
            c.carry = words(&["table.rs"]);
        },
        &["is not an ancestor"],
    );
    case(
        "artifacts",
        &|c| c.extra = vec!["--artifacts".into(), path(&lp.join("receipts"))],
        &["cannot be resolved"],
    );
    case(
        "outside",
        &|c| c.cwd = Some(outside.clone()),
        &["not in a Git checkout"],
    );
    for (name, value) in [
        ("GIT_DIR", fx.repo.join(".git")),
        ("GIT_WORK_TREE", fx.repo.clone()),
        ("GIT_INDEX_FILE", fx.repo.join(".git/index")),
        ("GIT_COMMON_DIR", fx.repo.join(".git")),
        ("GIT_OBJECT_DIRECTORY", fx.repo.join(".git/objects")),
    ] {
        let reason = format!("{name} would point the leg worktrees");
        case(
            name,
            &|c| c.env = env(&[(name, value.as_os_str())]),
            &[&reason],
        );
    }
    case(
        "target-loop",
        &|c| c.env = env(&[("CARGO_TARGET_DIR", lp.as_os_str())]),
        &["cannot be resolved"],
    );
    let mut byte = root.clone().into_os_string();
    byte.push(OsStr::from_bytes(b"/\xffreceipts"));
    case(
        "artifacts-byte",
        &|c| c.extra = vec!["--artifacts".into(), byte.clone()],
        &["cannot appear"],
    );
    case(
        "artifacts-newline",
        &|c| c.extra = vec!["--artifacts".into(), path(&root.join("a\nb"))],
        &["cannot appear"],
    );
    case(
        "carry-only-dashes",
        &|c| {
            c.carry = Vec::new();
            c.extra = words(&["--carry=--"]);
        },
        &["names no path", "holds no regular"],
    );
    case(
        "carry-then-dashes",
        &|c| c.extra = words(&["--carry=--"]),
        &["names no path", "holds no regular"],
    );
    case(
        "expect-dashes",
        &|c| c.extra = words(&["--expect=--"]),
        &["has no value", "is part of the test ID"],
    );
    let reason = format!("can write {}, and so can configure", shared.display());
    case(
        "temp-below-all-writable",
        &|c| c.env = env(&[("TMPDIR", shared.join("mine").as_os_str())]),
        &[&reason],
    );
    let reason = format!("can write {}, and so can configure", grouped.display());
    case(
        "temp-group-writable",
        &|c| c.env = env(&[("TMPDIR", grouped.as_os_str())]),
        &[&reason],
    );
    case(
        "temp-control-characters",
        &|c| c.env = env(&[("TMPDIR", erasing.as_os_str())]),
        &["e\\x1b[2Kx, and so can"],
    );
    case(
        "package-empty",
        &|c| c.package = String::new(),
        &["an option has no value"],
    );
    case(
        "cargo-empty",
        &|c| c.extra = words(&["--cargo="]),
        &["an option has no value"],
    );
    case(
        "artifacts-empty",
        &|c| c.extra = words(&["--artifacts="]),
        &["an option has no value"],
    );
    let reason = format!("can write {}, and so can replace", shared.display());
    case(
        "build-below-all-writable",
        &|c| c.env = env(&[("CARGO_TARGET_DIR", shared.join("mine").as_os_str())]),
        &[&reason],
    );
    let reason = format!("can write {}, and so can replace", grouped.display());
    case(
        "build-group-writable",
        &|c| c.env = env(&[("CARGO_TARGET_DIR", grouped.as_os_str())]),
        &[&reason],
    );
    let reason = format!("can write {}, and so can replace", built.display());
    case(
        "build-directory-writable",
        &|c| {
            c.env = env(&[(
                "CARGO_TARGET_DIR",
                built.parent().expect("a parent").as_os_str(),
            )])
        },
        &[&reason],
    );
    // Root's directories pass whatever user ID judges them, so this row needs a test user other than
    // root. Its temporary directory is `/`. Where the tool reports nothing of `/` for the other user
    // ID, the run reaches the build directory, which that user ID does not own. Where it reports a
    // path, as `/` itself where the test's user owns it, the run ends at the temporary directory, so
    // no user ID reaches the refusal of the test's own build directory there: the row then has
    // another name and is run behind the table.
    let above_root = reported_for(Path::new("/"), me() + 1);
    let owned_call = |c: &mut Call| {
        c.env = env(&[
            ("CARGO_TARGET_DIR", owned.as_os_str()),
            ("TMPDIR", OsStr::new("/")),
            (UID, OsStr::new(&other)),
        ]);
    };
    let admitted = above_root.0.is_empty() && above_root.1.is_empty();
    if me() != 0 && admitted {
        let reason = format!("can write {}, {}, ", owned.display(), root.display());
        case("build-directory-owned", &owned_call, &[&reason]);
    }
    for (name, call, reasons) in &cases {
        let reasons: Vec<&str> = reasons.iter().map(String::as_str).collect();
        rejects(&fx, name, call, &reasons);
    }
    if me() != 0 && !admitted {
        let name = "temporary-directory-reported-ahead-of-the-build";
        let mut call = Call::default();
        owned_call(&mut call);
        names(&rejected(&fx, name, &call), &above_root, name);
        assert!(
            std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
            "{name}: a case whose body cannot run on the host gives no verdict under \
             KESTRIKE_REQUIRE_BODY: no run reaches the build directory where the tool reports \
             {above_root:?} of /"
        );
    }
    let tree = fx.git_os(&words(&["mktree"]), Some(""));
    let orphan = fx.git(&["commit-tree", &tree, "-m", "orphan"]);
    fx.git(&["update-ref", MAIN, &orphan]);
    let line = format!(
        "red-green rejected: the head {} has no merge base with {MAIN}; name --base\n",
        &fx.head[..12]
    );
    rejects_with(&fx, "no-merge-base", &default_base(None), &line);
    // The control of the row above: the same call with the ref back at the fixture's base.
    fx.git(&["update-ref", MAIN, &fx.base]);
    proves_from(&fx, &default_base(None));
    fx.clear_builds();
    // The control: the default call, from which each row differs in one input, builds both legs and
    // makes its temporary directory in the fixture's.
    let made = fx.state.join("made.txt");
    let done = fx.red_green(&Call {
        env: Some(fx.with_env(&[(MADE, made.as_os_str())])),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    assert_eq!(fx.build_legs(), ["base", "head"]);
    assert!(fx.repo.join("target").exists());
    assert_eq!(read(&made), format!("{}\n", fx.tmp.display()));
}

/// When the remote-tracking ref is missing and the caller omits `--base`, the tool rejects the call
/// and names the ref and `--base`, before any worktree or build, also where a ref of [`LOOKALIKES`]
/// stands at the fixture's base. Cleanup supplies the lookalike's original object ID, so Git refuses
/// deletion if the ID has changed. An explicit `--base` selects the fixture's base in the same clone
/// even when Git would reject `show-ref`. The control run puts the remote-tracking ref at the commit
/// the lookalikes stood at, which isolates the effect of the ref's name on the default base.
#[test]
fn a_clone_without_the_remote_tracking_ref_is_rejected_before_any_worktree_or_build() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "-d", MAIN, &fx.base]);
    let call = default_base(None);
    for lookalike in LOOKALIKES.map(Some).into_iter().chain([None]) {
        if let Some(lookalike) = lookalike {
            fx.git(&["update-ref", lookalike, &fx.base]);
        }
        rejects_with(&fx, lookalike.unwrap_or("no ref"), &call, NO_MAIN);
        if let Some(lookalike) = lookalike {
            fx.git(&["update-ref", "-d", lookalike, &fx.base]);
        }
    }
    let named = fx.red_green(&Call {
        env: Some(fx.git_wrapper(&failing(QUIET_FAILS))),
        ..Call::default()
    });
    assert_eq!(named.code, 0, "{}", named.shown());
    assert_eq!(text(at(&fx.receipt(&named).1, "base")), fx.base);
    fx.clear_builds();
    fx.git(&["update-ref", MAIN, &fx.base]);
    let done = fx.red_green(&call);
    assert_eq!(done.code, 0, "{}", done.shown());
    assert_eq!(text(at(&fx.receipt(&done).1, "base")), fx.base);
    assert_eq!(fx.build_legs(), ["base", "head"]);
}

/// The test requires Git to read the remote-tracking ref from its loose file. Git treats `text` as a
/// missing ref, so the tool reports the ref name and `--base` before any worktree or build. If Git
/// resolves the ref elsewhere, the run succeeds and the rejection assertion fails.
#[test]
fn a_remote_tracking_ref_file_that_holds_no_id_is_rejected_before_any_worktree_or_build() {
    let fx = Fixture::new();
    let file = fx.repo.join(".git").join(MAIN);
    fs::create_dir_all(file.parent().expect("a ref file has a directory")).expect("made");
    write(&file, "text\n");
    rejects_with(&fx, "malformed", &default_base(None), NO_MAIN);
    let kept = fs::symlink_metadata(&file).expect("the ref file stands");
    assert!(kept.is_file(), "the ref file is a regular file");
    assert_eq!(read(&file), "text\n");
}

/// The rejection names the read with `--hash` and carries its standard error, and the stand-in's
/// record holds that read and then the quiet read of the same ref, once each.
fn failed_read(name: &str, quiet: &str) {
    let fx = Fixture::new();
    let call = default_base(Some(fx.git_wrapper(&failing(quiet))));
    rejects_with(&fx, name, &call, FAILED_READ);
    let calls = read(&fx.state.join("git_calls"));
    assert_eq!(calls_of(&calls, "show-ref"), READS, "{calls}");
}

/// Distinct error messages let the test verify that the rejection reports the `--hash` failure when
/// both reads exit 128.
#[test]
fn a_failed_read_of_the_remote_tracking_ref_is_rejected_by_name() {
    failed_read("failed read", QUIET_FAILS);
}

/// The tool reports a missing ref only when the quiet read exits 1.
#[test]
fn a_failed_read_behind_which_the_quiet_read_exits_0_is_rejected_by_name() {
    failed_read("failed hash read", "exit 0");
}

/// The remote-tracking ref is a symbolic link to an absent branch, and then one of two symbolic refs
/// that name each other, a chain longer than any depth Git follows. Git reads no ref in either state,
/// so the tool reports the ref name and `--base` before any worktree or build.
#[test]
fn a_symbolic_ref_that_reaches_no_object_is_rejected_before_any_worktree_or_build() {
    let fx = Fixture::new();
    let git_dir = fx.repo.join(".git");
    fx.git(&["update-ref", "-d", MAIN, &fx.base]);
    link_main(&git_dir, "refs/heads/absent");
    rejects_with(&fx, "an absent target", &default_base(None), NO_MAIN);
    fs::remove_file(git_dir.join(MAIN)).expect("the link is removed");
    link_main(&git_dir, "refs/heads/back");
    write(&git_dir.join("refs/heads/back"), format!("ref: {MAIN}\n"));
    rejects_with(&fx, "a cycle", &default_base(None), NO_MAIN);
}

fn wrapped(fx: &Fixture, arm: &str) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    fx.git_wrapper(&format!("case \"$*\" in {arm};; esac\nexec GIT \"$@\"\n"))
}

/// `answering` is the fixture's call without `--base` under the stand-in of [`wrapped`].
fn answering(fx: &Fixture, arm: &str) -> Call {
    default_base(Some(wrapped(fx, arm)))
}

/// The stand-in Git answers `show-ref` with the line `origin/main`, and a tag of that name stands at
/// the head. The tool requires a full object ID before calling `git merge-base`, so the tag name
/// triggers rejection.
#[test]
fn a_reply_to_the_read_that_is_no_object_id_is_rejected() {
    let fx = Fixture::new();
    fx.git(&["update-ref", "refs/tags/origin/main", &fx.head]);
    let call = answering(&fx, "show-ref*) echo origin/main; exit 0");
    rejects_with(&fx, "named reply", &call, NO_ID);
}

fn proves_from(fx: &Fixture, call: &Call) {
    let done = fx.red_green(call);
    assert_eq!(done.code, 0, "{}", done.shown());
    assert_eq!(text(at(&fx.receipt(&done).1, "base")), fx.base);
    assert_eq!(fx.build_legs(), ["base", "head"]);
}

/// `misended` answers the read with the fixture's base ID followed by the `printf` escapes `end`,
/// where Git prints one line feed, and asserts the rejection. The remote-tracking ref stands at the
/// head, so the control, the same ID with its line feed, can obtain the fixture's base only from the
/// stand-in's answer.
fn misended(name: &str, end: &str) {
    let fx = Fixture::new();
    fx.git(&["update-ref", MAIN, &fx.head]);
    let reply = |end: &str| {
        let arm = format!("show-ref*) printf '%s{end}' {}; exit 0", fx.base);
        answering(&fx, &arm)
    };
    rejects_with(&fx, name, &reply(end), NO_ID);
    proves_from(&fx, &reply("\\n"));
}

#[test]
fn a_reply_to_the_read_that_lacks_its_line_feed_is_rejected() {
    misended("no line feed", "");
}

#[test]
fn a_reply_to_the_read_with_a_carriage_return_ahead_of_its_line_feed_is_rejected() {
    misended("a carriage return", "\\r\\n");
}

/// The stand-in Git answers `show-ref` with an object ID of the other Git hash width, and a tag of
/// that spelling stands at the head. Git reads an ID of the other width as a name, so the tool
/// requires the length of the head's ID before calling `git merge-base`. A head for which the
/// stand-in prints a name fails head validation before the tool checks the reply's width. The
/// remote-tracking ref stands at the head, so the control can obtain the fixture's base only from
/// the stand-in's answer.
fn other_width_rejected(format: &str, width: usize) {
    let fx = Fixture::hashed(format);
    assert_eq!(fx.head.len(), width, "the repository's object format");
    let other = other_width(&fx.head);
    fx.git(&["update-ref", MAIN, &fx.head]);
    fx.git(&["update-ref", &format!("refs/tags/{other}"), &fx.head]);
    let reply = |id: &str| answering(&fx, &format!("show-ref*) echo {id}; exit 0"));
    rejects_with(&fx, "the other width", &reply(&other), NO_ID);
    let named = answering(&fx, "rev-parse*--verify*) echo origin/main; exit 0");
    rejects_with(&fx, "a head that is a name", &named, &unresolved(&fx.head));
    proves_from(&fx, &reply(&fx.base));
}

fn unresolved(rev: &str) -> String {
    format!(
        "red-green rejected: git rev-parse --verify --quiet --end-of-options {rev}^{{commit}} printed \
         no object ID\n"
    )
}

/// The run names its head and its base. The stand-in Git answers the `rev-parse --verify` of one of
/// them with that commit's first 12 digits, which Git resolves to the same commit. The tool requires
/// a full object ID from each of the two calls, so it rejects the reply and names the call before
/// any worktree or build. In the control, neither lookup matches the stand-in's override, so Git
/// supplies both full IDs.
#[test]
fn a_short_reply_for_the_head_or_a_named_base_is_rejected() {
    let fx = Fixture::new();
    let under = |arm: &str| Call {
        env: Some(wrapped(&fx, arm)),
        ..Call::default()
    };
    for rev in [&fx.head, &fx.base] {
        let arm = format!(
            "rev-parse*--verify*{rev}^{{commit}}) echo {}; exit 0",
            &rev[..12]
        );
        rejects_with(&fx, rev, &under(&arm), &unresolved(rev));
    }
    proves_from(&fx, &under("rev-parse*--verify*neither) exit 1"));
}

/// The stand-in Git answers the named base's `rev-parse --verify` with a full object ID of the other
/// hash width, and a tag of that spelling stands at the fixture's base, so each later Git call
/// resolves the reply. The tool requires the head's length from the named base's reply, so it rejects
/// the reply and names the call before any worktree or build. The control answers with the base's
/// own ID.
#[test]
fn a_named_base_of_the_other_hash_width_is_rejected() {
    let fx = Fixture::new();
    let other = other_width(&fx.head);
    fx.git(&["update-ref", &format!("refs/tags/{other}"), &fx.base]);
    let reply = |id: &str| Call {
        env: Some(wrapped(
            &fx,
            &format!(
                "rev-parse*--verify*{}^{{commit}}) echo {id}; exit 0",
                fx.base
            ),
        )),
        ..Call::default()
    };
    rejects_with(
        &fx,
        "the other width",
        &reply(&other),
        &unresolved(&fx.base),
    );
    proves_from(&fx, &reply(&fx.base));
}

/// Git answers `rev-parse --verify` for a negated revision with a caret ahead of the full object
/// ID. The tool requires a full object ID alone from that call, so it rejects `--base ^ID` and
/// `--head ^ID` under the real Git and names the call before any worktree or build.
#[test]
fn a_negated_revision_is_rejected() {
    let fx = Fixture::new();
    let (base, head) = (format!("^{}", fx.base), format!("^{}", fx.head));
    let named = Call {
        base: Some(base.clone()),
        ..Call::default()
    };
    rejects_with(&fx, "the base", &named, &unresolved(&base));
    let named = Call {
        head: Some(head.clone()),
        ..Call::default()
    };
    rejects_with(&fx, "the head", &named, &unresolved(&head));
}

#[test]
fn a_reply_to_the_read_of_the_other_hash_width_is_rejected() {
    other_width_rejected("sha1", 40);
}

#[test]
fn a_reply_to_the_read_of_the_other_hash_width_is_rejected_in_a_sha256_repository() {
    other_width_rejected("sha256", 64);
}

/// The stand-in Git answers the `git merge-base` call that takes two object IDs with each reply in
/// turn: a tag's name, `0xff` followed by LF, the fixture's base ID alone, the base ID followed by
/// CRLF, and an ID of the other hash width that names a tag pointing to `fx.base`. The tool requires
/// one full object ID of the head's length and one line feed, so it rejects each reply and names the
/// call before any worktree or build. The remote-tracking ref stands at the head, so the control, the
/// base ID with its line feed, can obtain the fixture's base only from the stand-in's answer.
#[test]
fn a_reply_to_the_merge_base_that_is_no_object_id_is_rejected() {
    let fx = Fixture::new();
    let other = other_width(&fx.head);
    fx.git(&["update-ref", MAIN, &fx.head]);
    fx.git(&["update-ref", "refs/tags/origin/main", &fx.base]);
    fx.git(&["update-ref", &format!("refs/tags/{other}"), &fx.base]);
    let line = format!(
        "red-green rejected: git merge-base {} {} printed no object ID\n",
        &fx.head[..12],
        &fx.head[..12]
    );
    let reply = |text: &str| {
        let arm = format!("*merge-base\\ --is-ancestor*) ;; *merge-base*) {text}; exit 0");
        answering(&fx, &arm)
    };
    let (bare, ended, wide) = (
        format!("printf '%s' {}", fx.base),
        format!("printf '%s\\r\\n' {}", fx.base),
        format!("echo {other}"),
    );
    for (name, text) in [
        ("a name", "echo origin/main"),
        ("no UTF-8", "printf '\\377\\n'"),
        ("no line feed", bare.as_str()),
        ("a carriage return", ended.as_str()),
        ("the other width", wide.as_str()),
    ] {
        rejects_with(&fx, name, &reply(text), &line);
    }
    proves_from(&fx, &reply(&format!("echo {}", fx.base)));
}

/// `git merge-base` requires a commit, so it rejects the blob the remote-tracking ref names. The
/// rejection names the failed call, then gives a nonempty reason.
#[test]
fn a_remote_tracking_ref_at_a_blob_is_rejected_by_the_merge_base_call() {
    let fx = Fixture::new();
    let blob = fx.git(&["rev-parse", &format!("{}:table.rs", fx.base)]);
    fx.git(&["update-ref", MAIN, &blob]);
    let call = format!(
        "red-green rejected: git merge-base {} {}: ",
        &blob[..12],
        &fx.head[..12]
    );
    let stderr = rejected(&fx, "blob", &default_base(None));
    let reason = stderr.strip_prefix(&call);
    assert!(
        reason.is_some_and(|reason| !reason.trim().is_empty()),
        "{stderr}"
    );
}

/// The named base is a commit on a side branch, where its merge base with the head is the fixture's
/// base. The rejection names the side commit as no ancestor of the head, so the tool took the named
/// commit itself. The control run succeeds with the merge base as its named base.
#[test]
fn a_named_base_on_a_side_branch_is_taken_as_named() {
    let fx = Fixture::new();
    let tree = format!("{}^{{tree}}", fx.base);
    let side = fx.git(&["commit-tree", &tree, "-p", &fx.base, "-m", "side"]);
    assert_eq!(fx.git(&["merge-base", &side, &fx.head]), fx.base);
    let named = |base: &str| Call {
        base: Some(base.to_owned()),
        ..Call::default()
    };
    let line = format!(
        "red-green rejected: the base {} is not an ancestor of the head {} other than the head\n",
        &side[..12],
        &fx.head[..12]
    );
    rejects_with(&fx, "a side branch", &named(&side), &line);
    proves_from(&fx, &named(&fx.base));
}

/// `found` is `foreign_toolchain_paths_for(tmp, uid)` as texts.
fn found(tmp: &Path, uid: u32) -> Vec<String> {
    foreign_toolchain_paths_for(tmp, uid)
        .expect("the lineage reads")
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

/// A `.cargo` above the temporary directory that another user owns is reported, and so is the
/// temporary directory itself, which root alone would not have been. `/` stays trusted where root or
/// the judging user owns it and neither its group nor other users can write it, and is reported
/// otherwise: the case reads which from the root directory's own status, by [`reported_for`]. A run
/// whose checks judge by another user ID is rejected by that entry before the runner is copied
/// anywhere.
#[test]
fn toolchain_configuration_another_user_owns_or_can_add_above_the_temporary_directory_is_rejected()
{
    let fx = Fixture::new();
    private_dir(&fx.root.join(".cargo"));
    assert_eq!(found(&fx.tmp, me()), Vec::<String>::new());
    let other = me() + 1;
    let reported = found(&fx.tmp, other);
    let cargo = fx.root.join(".cargo").to_string_lossy().into_owned();
    assert!(reported.contains(&cargo), "{reported:?}");
    assert_eq!(
        reported.contains(&fx.tmp.to_string_lossy().into_owned()),
        me() != 0
    );
    assert_eq!(
        reported.contains(&"/".to_owned()),
        reported_for(Path::new("/"), other)
            .0
            .contains(&"/".to_owned()),
        "{reported:?}"
    );
    let uid = other.to_string();
    let made = fx.state.join("made.txt");
    let done = fx.red_green(&Call {
        env: Some(fx.with_env(&[(UID, OsStr::new(&uid)), (MADE, made.as_os_str())])),
        ..Call::default()
    });
    assert!(
        !made.exists(),
        "the rejected run made a temporary directory"
    );
    assert_eq!(
        (done.code, done.stdout.as_str()),
        (2, ""),
        "{}",
        done.shown()
    );
    assert!(done.stderr.contains(&cargo), "{}", done.stderr);
    assert!(
        done.stderr
            .contains("can configure Cargo or rustup in the leg worktrees")
    );
    assert!(fx.builds().is_empty());
    fx.assert_checkout_unchanged();
    // The control: the same run judged by the fixture's own user ID builds both legs and makes its
    // temporary directory.
    let done = fx.red_green(&Call {
        env: Some(fx.with_env(&[(MADE, made.as_os_str())])),
        ..Call::default()
    });
    assert_eq!(done.code, 0, "{}", done.shown());
    assert_eq!(fx.build_legs(), ["base", "head"]);
    assert_eq!(read(&made), format!("{}\n", fx.tmp.display()));
}

/// Toolchain configuration another user can write above the temporary directory is reported: a
/// `.cargo` or a configuration file writable by its group or all users, a link whose target is absent,
/// a link to a target another user can write, and a link that resolves through a directory another
/// user can write, directly or through a link met on the way. A run is rejected by such an entry.
#[test]
fn toolchain_configuration_another_user_can_write_above_the_temporary_directory_is_rejected() {
    let fx = Fixture::new();
    let (entry, shared) = (fx.root.join(".cargo"), fx.root.join("shared"));
    private_dir(&entry);
    private_dir(&shared);
    let me = me();
    let shown = |path: &Path| vec![path.to_string_lossy().into_owned()];
    let none = Vec::<String>::new();
    assert_eq!(found(&fx.tmp, me), none);
    for mode in [0o775, 0o757] {
        chmod(&entry, mode);
        assert_eq!(found(&fx.tmp, me), shown(&entry), "{mode:o}");
    }
    chmod(&entry, 0o755);
    for name in ["config.toml", "config"] {
        let (config, target) = (entry.join(name), shared.join(name));
        fs::write(&config, "").expect("written");
        chmod(&config, 0o644);
        assert_eq!(found(&fx.tmp, me), none, "{name}");
        for mode in [0o664, 0o646] {
            chmod(&config, mode);
            assert_eq!(found(&fx.tmp, me), shown(&config), "{name} {mode:o}");
        }
        fs::remove_file(&config).expect("removed");
        symlink(&target, &config).expect("linked");
        assert_eq!(found(&fx.tmp, me), shown(&config), "{name}");
        fs::write(&target, "").expect("written");
        chmod(&target, 0o644);
        assert_eq!(found(&fx.tmp, me), none, "{name}");
        chmod(&target, 0o666);
        assert_eq!(found(&fx.tmp, me), shown(&config), "{name}");
        fs::remove_file(&config).expect("removed");
        fs::remove_file(&target).expect("removed");
    }
    fs::remove_dir(&entry).expect("removed");
    symlink(&shared, &entry).expect("linked");
    assert_eq!(found(&fx.tmp, me), none);
    let inner = fx.root.join("open/inner");
    fs::create_dir_all(&inner).expect("made");
    fs::remove_file(&entry).expect("removed");
    symlink(&inner, &entry).expect("linked");
    assert_eq!(found(&fx.tmp, me), none);
    chmod(inner.parent().expect("a parent"), 0o777);
    assert_eq!(found(&fx.tmp, me), shown(&entry));
    chmod(inner.parent().expect("a parent"), 0o755);
    let hop = fx.root.join("hop");
    private_dir(&hop);
    symlink(&inner, hop.join("middle")).expect("linked");
    fs::remove_file(&entry).expect("removed");
    symlink(hop.join("middle"), &entry).expect("linked");
    assert_eq!(found(&fx.tmp, me), none);
    chmod(&hop, 0o777);
    assert_eq!(found(&fx.tmp, me), shown(&entry));
    fs::remove_file(&entry).expect("removed");
    symlink(&shared, &entry).expect("linked");
    chmod(&shared, 0o777);
    assert_eq!(found(&fx.tmp, me), shown(&entry));
    let done = fx.red_green(&Call::default());
    assert_eq!(
        (done.code, done.stdout.as_str()),
        (2, ""),
        "{}",
        done.shown()
    );
    assert!(
        done.stderr.contains(&entry.to_string_lossy().into_owned()),
        "{}",
        done.stderr
    );
    assert!(fx.builds().is_empty());
}

/// A path whose links loop is rejected when the resolution hands it back unresolved: the status read
/// after it meets the loop.
#[test]
fn a_looping_directory_is_rejected_when_resolve_returns_it() {
    let fx = Fixture::new();
    let lp = fx.root.join("loop");
    symlink(&lp, &lp).expect("the loop is made");
    let rejected = resolved_by(&lp.join("receipts"), |path| Ok(path.to_path_buf()))
        .expect_err("the loop is rejected");
    assert!(
        rejected
            .to_string()
            .starts_with("a receipt or build directory cannot be resolved: "),
        "{rejected}"
    );
    let control = resolved_by(&fx.root.join("receipts"), |path| Ok(path.to_path_buf()));
    assert_eq!(control, Ok(fx.root.join("receipts")));
}
