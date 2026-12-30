//! Each case runs `git` in its own scratch tree. A stand-in `git` has a `PATH` containing only its own
//! scratch directory. `holds` compares an outcome with the row of `checkout_recorded.json` under the
//! arrangement's name.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use super::{Look, checkout_commit, stored_bytes};
use crate::environ::{Environ, set};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::tracked_tree::{commit, environ, git, output, refused, tracked_tree};
use crate::paths::tests::Scratch;
use crate::process::refuse_ignored_sigchld;
use crate::process::tests::{Held, waitable};
use crate::process_support::{Pinned, Stat};
use crate::readiness::record_support::{CONTEXT, admitted_rows};
use crate::restart::{Start, role_needs_its_token, started_again};
use crate::text::Text;

const ROWS: &str = include_str!("checkout_recorded.json");

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

const NAME: &[u8] = b"caf\xe9.txt";

/// `holds` asserts that `outcome` matches the expectation in row `name`: its `listed` names, its
/// `sentence`, or a sentence that starts with its `opening`, which `git`'s or the system's own words
/// follow. It returns an empty string for a matching `listed` row and the refusal's sentence for a
/// matching `sentence` or `opening` row.
fn holds(name: &str, outcome: Result<Vec<Text>, Refusal>) -> String {
    let Some(Value::Array(rows)) = RECORDED.get("rows") else {
        panic!("the rows file holds its rows");
    };
    let row = rows
        .iter()
        .find_map(|row| match row {
            Value::Object(row) if matches!(row.get("name"), Some(Value::String(named)) if *named == name) => {
                Some(row)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("a row is named {name}"));
    if let Some(Value::Array(names)) = row.get("listed") {
        let names: Vec<Text> = names
            .iter()
            .map(|named| match named {
                Value::String(named) => named.clone(),
                other => panic!("{name}: a listed name is a text, not {other:?}"),
            })
            .collect();
        assert_eq!(outcome, Ok(names), "{name}");
        return String::new();
    }
    let refusal = outcome.expect_err(name);
    assert_eq!(refusal.kind(), Kind::Refused, "{name}");
    match (row.get("sentence"), row.get("opening")) {
        (Some(Value::String(whole)), None) => assert_eq!(refusal.sentence(), whole, "{name}"),
        (None, Some(Value::String(opening))) => assert!(
            refusal.sentence().starts_with(opening),
            "{name}: {}",
            refusal.sentence()
        ),
        other => panic!("the row {name} records one outcome: {other:?}"),
    }
    refusal.sentence().to_string()
}

fn write(root: &Path, name: &[u8], bytes: &[u8]) {
    fs::write(root.join(OsStr::from_bytes(name)), bytes).expect("the file is written");
}

fn tree(label: &str, names: &[&[u8]]) -> Scratch {
    let scratch = Scratch::new(label);
    for name in names {
        write(&scratch.0, name, b"committed\n");
    }
    tracked_tree(&scratch.0);
    commit(&scratch.0, "the tree's one commit");
    scratch
}

#[test]
fn a_copy_below_another_repository_has_no_commit_and_no_list_of_modified_files() {
    let repository = Scratch::new("readiness-copy");
    let copy = crate::kani::top::tests::copy_below_a_repository(&repository);
    write(&copy, b"tracked", b"edited\n");
    let opening = "the checkout's commit cannot be read: git rev-parse HEAD exited 128: ";
    let (kind, sentence) = refused(checkout_commit(&copy, &environ()));
    assert_eq!(kind, Kind::Refused);
    assert!(sentence.starts_with(opening), "{sentence}");
    let opening = "the checkout's state cannot be read: git status exited 128: ";
    let (kind, sentence) = refused(read(&copy));
    assert_eq!(kind, Kind::Refused);
    assert!(sentence.starts_with(opening), "{sentence}");
}

fn modified_files(root: &Path, environ: &Environ) -> Result<Vec<Text>, Refusal> {
    super::modified_files(root, environ).map(|modified| modified.names)
}

fn listed(root: &Path, environ: &Environ, look: Look<'_>) -> Result<Vec<Text>, Refusal> {
    super::listed(root, environ, look).map(|modified| modified.names)
}

fn read(root: &Path) -> Result<Vec<Text>, Refusal> {
    modified_files(root, &environ())
}

fn texts(names: &[&str]) -> Result<Vec<Text>, Refusal> {
    Ok(names.iter().map(|&name| Text::from(name)).collect())
}

use crate::stand_in::executable as script;

/// `stand_in` writes a `git` that runs the shell line `status` where its fourth argument is `status`,
/// the shell line `listing` where it is `ls-files`, and `exit 99` otherwise, and returns an
/// environment whose `PATH` is its directory alone.
fn stand_in(scratch: &Scratch, status: &str, listing: &str) -> Environ {
    let directory = scratch.0.join("bin");
    DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("the stand-in's directory is made");
    script(
        &directory.join("git"),
        &format!(
            "#!/bin/sh\n[ \"$4\" = -c ] && shift 2\ncase \"$4\" in\nstatus) {status} ;;\nls-files) {listing} ;;\n*) exit 99 ;;\nesac\n"
        ),
    );
    vec![(OsString::from("PATH"), directory.into_os_string())]
}

fn lose(child: &mut Child) -> io::Result<Option<ExitStatus>> {
    child.wait()?;
    Err(io::Error::from_raw_os_error(libc::ECHILD))
}

/// `modified_files` leaves untracked files out and lists tracked files with edits in the working
/// tree or index. It also lists files marked `--assume-unchanged` or `--skip-worktree` regardless of
/// their contents. It refuses the checkout when polling the child for `git status` or `git ls-files`
/// returns `ECHILD`; with `Child::try_wait`, it lists `tracked.txt`.
#[test]
fn judge_refuses_a_checkout_with_a_tracked_file_that_differs_from_its_commit() {
    let clean = tree("checkout-clean", &[b"tracked.txt"]);
    holds("a clean tree", read(&clean.0));
    write(&clean.0, b"untracked.txt", b"untracked\n");
    holds("an untracked file", read(&clean.0));
    let both = tree("checkout-untracked", &[b"tracked.txt", b"untracked.txt"]);
    write(&both.0, b"untracked.txt", b"edited\n");
    holds("the same file tracked and edited", read(&both.0));
    let edited = tree("checkout-edited", &[b"tracked.txt"]);
    write(&edited.0, b"tracked.txt", b"edited\n");
    holds("a file edited in the working tree", read(&edited.0));
    holds("a lost status", listed(&edited.0, &environ(), &mut lose));
    git(&edited.0, &["add", "tracked.txt"]);
    holds("a file staged", read(&edited.0));
    let mut first = None;
    let mut second_lost = |child: &mut Child| {
        if *first.get_or_insert(child.id()) == child.id() {
            child.try_wait()
        } else {
            lose(child)
        }
    };
    assert_eq!(
        refused(listed(&edited.0, &environ(), &mut second_lost)),
        (
            Kind::Refused,
            "the checkout's state cannot be read: the exit status of git ls-files was lost"
                .to_owned()
        )
    );
    for (flag, clear) in [
        ("--assume-unchanged", "--no-assume-unchanged"),
        ("--skip-worktree", "--no-skip-worktree"),
    ] {
        let flagged = tree("checkout-flagged", &[b"tracked.txt"]);
        git(&flagged.0, &["update-index", flag, "tracked.txt"]);
        holds(&format!("a file under {flag}"), read(&flagged.0));
        write(
            &flagged.0,
            b"tracked.txt",
            format!("edited under {flag}\n").as_bytes(),
        );
        holds(&format!("a file edited under {flag}"), read(&flagged.0));
        git(&flagged.0, &["update-index", clear, "tracked.txt"]);
        commit(&flagged.0, "the edit made under the flag");
        assert_eq!(read(&flagged.0), texts(&[]), "{flag}");
    }
    let absent = clean.0.join("absent");
    let sentence = holds("an absent root", read(&absent));
    assert!(
        sentence.contains(&absent.display().to_string()),
        "{sentence}"
    );
}

/// For a directory outside a checkout, the refusal reports `git`'s diagnostic. If `git` fails to
/// start, the refusal reports the OS error.
#[test]
fn a_root_git_cannot_read_and_a_git_that_cannot_start_are_refused() {
    let clean = tree("checkout-roots", &[b"tracked.txt"]);
    assert_eq!(read(&clean.0), texts(&[]));
    let plain = Scratch::new("checkout-plain");
    holds("a directory that is no checkout", read(&plain.0));
    let empty = Scratch::new("checkout-no-git");
    let mut bare = environ();
    set(&mut bare, "PATH", empty.0.clone().into_os_string());
    assert_eq!(
        holds("no git to start", modified_files(&clean.0, &bare)),
        "the checkout's state cannot be read: No such file or directory (os error 2)"
    );
}

/// For an absent root, `//` and a trailing `/.` preserve the plain spelling's refusal for
/// `modified_files` and `checkout_commit`. For a populated tree whose spelling exceeds `PATH_MAX`,
/// `modified_files` returns the plain spelling's list, including the `ls-files`-only name, and
/// `checkout_commit` returns the tree's head. A NUL byte in `root` or in the first value of a name in
/// `environ` yields `Kind::Fault` before `git` starts. The child receives the first value for that
/// name even if a later value contains a NUL. Failure to start `git` yields `Kind::Refused`.
#[test]
fn a_root_reaches_git_in_its_pure_spelling_and_a_nul_byte_is_a_fault() {
    let clean = tree("checkout-spelled", &[b"tracked.txt"]);
    let absent = clean.0.join("absent");
    let pure = read(&absent);
    assert_eq!(refused(pure.clone()).0, Kind::Refused);
    let mut padded = clean.0.clone().into_os_string();
    padded.push("//absent/.");
    assert_eq!(read(Path::new(&padded)), pure);
    let commit_of = |top: &Path| checkout_commit(top, &environ());
    let refused_commit = commit_of(&absent);
    assert_eq!(refused(refused_commit.clone()).0, Kind::Refused);
    assert_eq!(commit_of(Path::new(&padded)), refused_commit);

    let populated = tree("checkout-spelled-long", &[b"tracked.txt", b"flagged.txt"]);
    scripts(&populated.0);
    write(&populated.0.join("scripts"), b"tool.sh", b"committed\n");
    let head = commit(&populated.0, "the scripts directory");
    git(
        &populated.0,
        &["update-index", "--assume-unchanged", "flagged.txt"],
    );
    let mut long = populated.0.clone().into_os_string();
    while long.len() <= libc::PATH_MAX as usize {
        long.push("/.");
    }
    assert_eq!(read(&populated.0), texts(&["flagged.txt"]));
    assert_eq!(read(Path::new(&long)), texts(&["flagged.txt"]));
    assert_eq!(commit_of(Path::new(&long)), Ok(head));

    let nul = clean.0.join(OsStr::from_bytes(b"a\0b"));
    assert_eq!(
        refused(read(&nul)),
        (Kind::Fault, "nul byte found in provided data".to_owned())
    );
    let marked = Scratch::new("checkout-spelled-marked");
    let marker = marked.0.join("ran");
    let mut base = stand_in(&marked, "printf ran >> \"$MARKER\"", "exit 0");
    base.push((OsString::from("MARKER"), marker.clone().into_os_string()));
    let valued = |values: [&[u8]; 2]| {
        let mut valued = base.clone();
        for value in values {
            valued.push((
                OsString::from("CHECKOUT_VALUE"),
                OsStr::from_bytes(value).to_owned(),
            ));
        }
        valued
    };
    assert_eq!(
        refused(modified_files(&marked.0, &valued([b"a\0b", b"ok"]))).0,
        Kind::Fault
    );
    assert!(!marker.exists(), "a NUL in the first value starts no git");
    assert_eq!(
        modified_files(&marked.0, &valued([b"ok", b"a\0b"])),
        texts(&[])
    );
    assert!(
        marker.exists(),
        "a NUL in a later value starts the stand-in"
    );
    let empty = Scratch::new("checkout-spelled-no-git");
    let mut bare = environ();
    set(&mut bare, "PATH", empty.0.clone().into_os_string());
    assert_eq!(refused(modified_files(&clean.0, &bare)).0, Kind::Refused);
}

/// `GIT_DIR` and `GIT_WORK_TREE` can select a checkout other than the one at `root`.
#[test]
fn the_environment_s_git_dir_selects_the_checkout_read() {
    let clean = tree("checkout-named-clean", &[b"tracked.txt"]);
    let edited = tree("checkout-named-edited", &[b"tracked.txt"]);
    write(&edited.0, b"tracked.txt", b"edited\n");
    let mut named = environ();
    set(
        &mut named,
        "GIT_DIR",
        edited.0.join(".git").into_os_string(),
    );
    set(
        &mut named,
        "GIT_WORK_TREE",
        edited.0.clone().into_os_string(),
    );
    assert_eq!(
        holds(
            "a GIT_DIR and a GIT_WORK_TREE of the environment",
            modified_files(&clean.0, &named)
        ),
        ""
    );
    assert_eq!(read(&clean.0), texts(&[]));
    let root = tree("checkout-named-root", &[b"tracked.txt", b"root-only.txt"]);
    let other = tree("checkout-named-other", &[b"tracked.txt", b"index-only.txt"]);
    git(
        &other.0,
        &["update-index", "--assume-unchanged", "index-only.txt"],
    );
    write(&other.0, b"tracked.txt", b"edited\n");
    let index = other.0.join(".git").into_os_string();
    let work_tree = other.0.clone().into_os_string();
    for (name, variables) in [
        (
            "a GIT_DIR and a GIT_WORK_TREE of another checkout with an index of its own",
            vec![
                ("GIT_DIR", index.clone()),
                ("GIT_WORK_TREE", work_tree.clone()),
            ],
        ),
        (
            "a GIT_WORK_TREE of another checkout alone",
            vec![("GIT_WORK_TREE", work_tree.clone())],
        ),
        (
            "a GIT_DIR of another checkout alone",
            vec![("GIT_DIR", index.clone())],
        ),
    ] {
        let mut named = environ();
        for (variable, value) in variables {
            set(&mut named, variable, value);
        }
        holds(name, modified_files(&root.0, &named));
    }
}

/// `modified_files` faults on the name `GIT=DIR` before the stand-in `git` writes its marker. The
/// control run replaces `GIT=DIR` with `GIT_DIR`, so the marker distinguishes name validation from a
/// failure to launch the stand-in.
#[test]
fn an_environ_name_holding_an_equals_sign_faults_ahead_of_any_git() {
    let scratch = Scratch::new("checkout-equals");
    let marker = scratch.0.join("ran");
    let mut environ = stand_in(&scratch, "printf ran >> \"$MARKER\"", "exit 0");
    environ.push((OsString::from("MARKER"), marker.clone().into_os_string()));
    let mut equals = environ.clone();
    equals.push((OsString::from("GIT=DIR"), OsString::from("x")));
    assert_eq!(
        refused(modified_files(&scratch.0, &equals)),
        (Kind::Fault, "illegal environment variable name".to_owned())
    );
    assert!(!marker.exists(), "no git started");
    environ.push((OsString::from("GIT_DIR"), OsString::from("x")));
    assert_eq!(modified_files(&scratch.0, &environ), texts(&[]));
    assert!(marker.exists(), "the stand-in started");
}

fn runs(pid: u32) -> bool {
    let pid = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    matches!(Stat::read(pid), Ok(Some(stat)) if stat.state != b'Z')
}

/// Redirecting both output streams lets the reader reach the wait while `git` is still running. The
/// refusal keeps the polling error after the reader reaps the child. If the polling callback kills
/// the running child, the refusal reports `git status exited -9`. Where the polling callback reaps
/// the child by its id and then fails, the cleanup's wait by that id returns `ECHILD`, which the
/// cleanup counts as success, and the refusal keeps the callback's error. The child the callback
/// reaps leads a process group, and a [`Reserved`] keeps the child's id in use from before the
/// callback's reap until the cleanup has returned.
#[test]
fn a_wait_that_raises_ends_the_git_child_before_the_error_goes_on() {
    let scratch = Scratch::new("checkout-raises");
    let environ = stand_in(
        &scratch,
        "exec /usr/bin/sleep 600 >/dev/null 2>&1",
        "exit 0",
    );
    let mut children = BTreeSet::new();
    let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
        children.insert(child.id());
        Err(io::Error::other("the wait is interrupted"))
    });
    assert_eq!(
        refused(outcome),
        (
            Kind::Refused,
            "the checkout's state cannot be read: the wait is interrupted".to_owned()
        )
    );
    assert_eq!(children.len(), 1, "one git child started: {children:?}");
    let pid = *children.first().expect("the look saw the child");
    let pid = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
    assert!(
        matches!(Stat::read(pid), Ok(None)),
        "the child {pid} is gone and reaped"
    );
    let mut seen = false;
    let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
        let found = child.try_wait()?;
        if found.is_none() && !seen {
            seen = runs(child.id());
            child.kill()?;
        }
        Ok(found)
    });
    assert!(seen, "the child ran until the case ended it");
    assert_eq!(
        refused(outcome),
        (
            Kind::Refused,
            "the checkout's state cannot be read: git status exited -9: ".to_owned()
        )
    );

    let scratch = Scratch::new("checkout-raises-reaped");
    let (environ, start) = traced(&scratch, "run-leading");
    let mut children = BTreeSet::new();
    let mut reserved = None;
    let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
        children.insert(id_of(child));
        reserved = Some(Reserved::reaping(child));
        Err(io::Error::other("the wait is interrupted"))
    });
    start.expect_taken();
    assert_eq!(
        refused(outcome),
        (
            Kind::Refused,
            "the checkout's state cannot be read: the wait is interrupted".to_owned()
        )
    );
    assert_eq!(children.len(), 1, "one git child started: {children:?}");
    reserved
        .expect("the look reserved the child's id")
        .released();
}

const LIMITED: &str = "KESTRIKE_TOOLS_CHECKOUT_LIMITED_STARTED";
const LIMITED_TREE: &str = "KESTRIKE_TOOLS_CHECKOUT_LIMITED_TREE";
const LIMITED_ROLE: &str = "readiness::checkout::tests::role_of_the_limited_read";

/// In its role the test executable writes the list of the tree `LIMITED_TREE` names as one JSON line
/// to its standard error, then makes the empty file `listed` in that tree.
#[test]
fn role_of_the_limited_read() {
    if started_again(LIMITED).is_none() {
        return;
    }
    let root = PathBuf::from(std::env::var_os(LIMITED_TREE).expect("the role is given a tree"));
    let names = read(&root).expect("the role lists the tree");
    let line = json::line(&Value::Array(
        names.into_iter().map(Value::String).collect(),
    ));
    io::stderr()
        .write_all(format!("{line}\n").as_bytes())
        .expect("the list is written");
    fs::File::create_new(root.join("listed")).expect("the role marks its run");
}

/// `limited` starts the role through `/bin/sh`, which sets the file size limit to zero bytes and
/// replaces itself with the test executable, and returns the role's standard error.
fn limited(root: &Path) -> Vec<u8> {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg("ulimit -f 0\nexec \"$0\" \"$@\"")
        .arg(std::env::current_exe().expect("the test executable is named"))
        .args(["--exact", LIMITED_ROLE, "--test-threads=1"])
        .env(LIMITED_TREE, root)
        .env("LLVM_PROFILE_FILE", "/dev/null")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let start = Start::of(&mut command, LIMITED);
    let output = command.output().expect("the role starts");
    assert!(
        output.status.success(),
        "{}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    start.expect_taken();
    fs::remove_file(root.join("listed")).expect("the role ran");
    output.stderr
}

/// Pipes carry `git`'s listing to the role under the zero-byte file size limit.
#[test]
fn a_checkout_is_read_under_a_file_size_limit_of_zero_bytes() {
    let printed = |line: Vec<u8>| -> Result<Vec<Text>, Refusal> {
        let line = String::from_utf8(line).expect("the role prints UTF-8");
        let Ok(Value::Array(names)) = json::parse(&line) else {
            panic!("the role prints a list: {line}");
        };
        Ok(names
            .into_iter()
            .map(|name| match name {
                Value::String(name) => name,
                other => panic!("the role prints names: {other:?}"),
            })
            .collect())
    };
    let clean = tree("checkout-limited", &[b"tracked.txt"]);
    let line = limited(&clean.0);
    assert_eq!(line, b"[]\n");
    holds(
        "a clean tree under a file size limit of zero",
        printed(line),
    );
    write(&clean.0, b"tracked.txt", b"edited\n");
    let line = limited(&clean.0);
    assert_eq!(line, b"[\"tracked.txt\"]\n");
    holds(
        "a file edited under a file size limit of zero",
        printed(line),
    );
}

#[test]
fn the_limited_role_runs_only_with_the_token_of_its_start() {
    role_needs_its_token(
        module_path!(),
        "role_of_the_limited_read",
        LIMITED,
        &[LIMITED_TREE],
        &|directory| {
            write(directory, b"tracked.txt", b"committed\n");
            tracked_tree(directory);
            commit(directory, "the role's tree");
        },
        "the role lists the tree",
    );
}

/// Each stand-in `git` starts a holder of its standard error, which runs while the file that `LIVE`
/// names stands, for at most 300 sleeps of 0.1 seconds each. With `Child::try_wait`, `modified_files`
/// returns the recorded `seen.txt` in under 10 seconds while both holders still run. When the
/// child-status check reports no exit, the read returns only after a thread sleeps 1.5 seconds and
/// removes the file named by `LIVE`.
#[test]
fn a_process_that_git_leaves_holding_its_standard_error_is_not_waited_for() {
    let scratch = Scratch::new("checkout-holder");
    let started = scratch.0.join("started");
    let [first_live, live] = [1, 2].map(|arm| scratch.0.join(format!("live-{arm}")));
    let holder = scratch.0.join("holder");
    script(
        &holder,
        "#!/bin/sh\nn=0\nwhile [ -e \"$LIVE\" ] && [ $n -lt 300 ]; do\n  /usr/bin/sleep 0.1\n  n=$((n + 1))\ndone\n",
    );
    let holds_stderr = "\"$HOLDER\" >/dev/null &\necho $! >> \"$STARTED\"";
    let base = stand_in(
        &scratch,
        &format!("{holds_stderr}\nprintf ' M seen.txt\\n'"),
        holds_stderr,
    );
    let environ_of = |live: &Path| {
        let mut environ = base.clone();
        for (name, value) in [
            ("HOLDER", holder.as_path()),
            ("STARTED", started.as_path()),
            ("LIVE", live),
        ] {
            environ.push((OsString::from(name), value.as_os_str().to_owned()));
        }
        environ
    };
    fs::write(&first_live, "").expect("the holders' file is made");
    let began = Instant::now();
    let names = modified_files(&scratch.0, &environ_of(&first_live));
    let took = began.elapsed();
    let holders: Vec<u32> = fs::read_to_string(&started)
        .expect("the stand-ins recorded their holders")
        .split_whitespace()
        .map(|pid| pid.parse().expect("a holder's id is a number"))
        .collect();
    assert_eq!(holders.len(), 2);
    holds("a git that leaves a holder of its standard error", names);
    assert!(took < Duration::from_secs(10), "{took:?}");
    for &pid in &holders {
        assert!(runs(pid), "the holder {pid} runs on behind the read");
    }
    fs::remove_file(&first_live).expect("the first holders end");

    fs::write(&live, "").expect("the holders' file is made");
    let environ = environ_of(&live);
    let names = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(1500));
            fs::remove_file(&live).expect("the second holders end");
        });
        let names = listed(&scratch.0, &environ, &mut |_: &mut Child| Ok(None));
        assert!(!live.exists(), "the read returned behind the release");
        names
    });
    holds("a git that leaves a holder of its standard error", names);

    let recorded = Scratch::new("checkout-holder-recorded");
    holds(
        "a git that leaves a holder of its standard error",
        modified_files(
            &recorded.0,
            &stand_in(
                &recorded,
                "/usr/bin/sleep 2 >/dev/null & printf ' M seen.txt\\n'",
                "/usr/bin/sleep 2 >/dev/null &",
            ),
        ),
    );
}

/// `git` quotes non-UTF-8 pathnames by default and emits raw bytes with `core.quotePath` off or for
/// the tested `--assume-unchanged` entry. The diagnostic renders byte `0xff` from `git`'s standard
/// error as `\xff`.
#[test]
fn a_tracked_name_that_is_no_utf8_is_read_as_git_writes_it() {
    let named = tree("checkout-name", &[NAME]);
    holds("a clean tree with a name that is no UTF-8", read(&named.0));
    write(&named.0, NAME, b"edited\n");
    holds("a name that is no UTF-8, edited", read(&named.0));
    git(&named.0, &["config", "core.quotePath", "false"]);
    holds(
        "a name that is no UTF-8, edited, with core.quotePath off",
        read(&named.0),
    );
    commit(&named.0, "the edit of the name");
    assert_eq!(read(&named.0), texts(&[]));
    let flag = |root: &Path| {
        let flag = ["update-index", "--assume-unchanged"].map(OsStr::new);
        let flagged = output(
            root,
            &environ(),
            &[&flag[..], &[OsStr::from_bytes(NAME)]].concat(),
        );
        assert!(flagged.status.success(), "{flagged:?}");
    };
    flag(&named.0);
    assert_eq!(
        read(&named.0),
        Ok(vec![Text::from_os(OsStr::from_bytes(NAME))])
    );
    let fresh = tree("checkout-name-flagged", &[NAME]);
    flag(&fresh.0);
    holds(
        "a name that is no UTF-8 under --assume-unchanged",
        read(&fresh.0),
    );
    let absent = named.0.join(OsStr::from_bytes(b"absent\xff"));
    let sentence = holds("an absent root whose name is no UTF-8", read(&absent));
    assert!(sentence.contains("absent\\xff"), "{sentence}");
}

/// The diagnostic escapes byte `0xff` in the stand-in's stderr and trims surrounding whitespace. A
/// failed `ls-files` appears by name in the diagnostic after `status` exits 0.
#[test]
fn a_failed_command_names_itself_and_escapes_its_standard_error() {
    let scratch = Scratch::new("checkout-escaped");
    holds(
        "standard error that is no UTF-8",
        modified_files(
            &scratch.0,
            &stand_in(
                &scratch,
                "printf ' fatal: \\377 bad\\t\\n' >&2; exit 3",
                "exit 0",
            ),
        ),
    );
    let scratch = Scratch::new("checkout-ls-files");
    holds(
        "an ls-files that fails",
        modified_files(
            &scratch.0,
            &stand_in(&scratch, "printf ' M a\\n'", "printf 'boom\\n' >&2; exit 5"),
        ),
    );
    let scratch = Scratch::new("checkout-truncated");
    holds(
        "standard error with a truncated sequence",
        modified_files(
            &scratch.0,
            &stand_in(&scratch, "printf 'bad \\342\\202\\n' >&2; exit 3", "exit 0"),
        ),
    );
}

#[test]
fn a_failed_status_starts_no_ls_files() {
    for (status, ran) in [("exit 3", false), ("exit 0", true)] {
        let scratch = Scratch::new("checkout-second");
        let marker = scratch.0.join("ran");
        let mut environ = stand_in(&scratch, status, "printf ran >> \"$MARKER\"");
        environ.push((OsString::from("MARKER"), marker.clone().into_os_string()));
        let outcome = modified_files(&scratch.0, &environ);
        assert_eq!(outcome.is_ok(), ran, "{status}: {outcome:?}");
        assert_eq!(marker.exists(), ran, "{status}");
    }
}

/// Signal 9 yields code `-9`. The control uses a separate stand-in that exits 0 with empty stdout;
/// `modified_files` returns an empty list.
#[test]
fn a_stand_in_a_signal_ends_gives_a_negative_code() {
    let scratch = Scratch::new("checkout-signal");
    holds(
        "a stand-in a signal ends",
        modified_files(&scratch.0, &stand_in(&scratch, "kill -9 $$", "exit 0")),
    );
    let scratch = Scratch::new("checkout-signal-control");
    assert_eq!(
        modified_files(&scratch.0, &stand_in(&scratch, "exit 0", "exit 0")),
        texts(&[])
    );
}

const TRACED: &str = "KESTRIKE_TOOLS_CHECKOUT_TRACED_STARTED";
const TRACED_DIRECTORY: &str = "KESTRIKE_TOOLS_CHECKOUT_TRACED_DIRECTORY";
const TRACED_PROGRAM: &str = "KESTRIKE_TOOLS_CHECKOUT_TRACED_PROGRAM";
const TRACED_ROLE: &str = "readiness::checkout::tests::role_of_the_traced_git";

/// In its role the test executable reads the file `mode` of the directory `TRACED_DIRECTORY` names.
/// Where `mode` ends in `-leading`, the role asks for SIGKILL at the end of the thread that started
/// it, checks that its parent is still the process it started under, makes itself the leader of a
/// new process group in its session, and takes the text ahead of `-leading` as its mode. The role
/// then writes its process id into the file `pid` of the same directory. Where the mode starts with
/// `stop` or is `run`, the role checks that `/usr/bin/sleep` is a regular file and replaces itself
/// with `/usr/bin/sleep`. Under `stop-closed` the role first opens `/dev/null` for the sleep's
/// standard output and standard error. Where the mode starts with `stop`, the role calls `trace_me`
/// after the file check and, for `stop-closed`, after opening `/dev/null` for both streams.
/// `sleep.exec()` immediately follows: that `execve` stops the role for its tracer, and a failed
/// file check or `/dev/null` open ends the role before tracing begins. Under `run` the role stays
/// untraced. For any other mode the test function returns and the role exits 0.
#[test]
fn role_of_the_traced_git() {
    let starter = std::os::unix::process::parent_id();
    if started_again(TRACED).is_none() {
        return;
    }
    let directory =
        PathBuf::from(std::env::var_os(TRACED_DIRECTORY).expect("the role is given a directory"));
    let mode = fs::read_to_string(directory.join("mode")).expect("the mode is read");
    let mode = match mode.strip_suffix("-leading") {
        Some(mode) => {
            let death = libc::c_ulong::try_from(libc::SIGKILL).expect("a signal number fits");
            let unused: libc::c_ulong = 0;
            // SAFETY: `prctl` reads its five operands as integers and no memory.
            let armed =
                unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) };
            assert_eq!(armed, 0, "prctl: {}", io::Error::last_os_error());
            assert_eq!(
                std::os::unix::process::parent_id(),
                starter,
                "the role's parent is the process that started it"
            );
            // SAFETY: `setpgid` reads two integers and no memory.
            let led = unsafe { libc::setpgid(0, 0) };
            assert_eq!(led, 0, "setpgid: {}", io::Error::last_os_error());
            mode
        }
        None => mode.as_str(),
    };
    fs::write(directory.join("pid"), std::process::id().to_string())
        .expect("the role's id is recorded");
    let stops = mode.starts_with("stop");
    if stops || mode == "run" {
        let program = Path::new("/usr/bin/sleep");
        assert!(
            fs::metadata(program).is_ok_and(|found| found.is_file()),
            "{} is a file",
            program.display()
        );
        let mut sleep = Command::new(program);
        sleep.arg("30");
        if mode == "stop-closed" {
            let null = || {
                fs::OpenOptions::new()
                    .write(true)
                    .open("/dev/null")
                    .expect("/dev/null opens")
            };
            sleep.stdout(null()).stderr(null());
        }
        if stops {
            crate::restart::trace_me();
        }
        panic!("the role is replaced: {}", sleep.exec());
    }
}

/// `traced` writes `mode` into the scratch tree and a stand-in `git` whose `status` replaces itself
/// with the test executable in the traced role, and returns its environment with the role's start.
fn traced(scratch: &Scratch, mode: &str) -> (Environ, Start) {
    fs::write(scratch.0.join("mode"), mode).expect("the mode is written");
    let mut environ = stand_in(
        scratch,
        &format!("exec \"${TRACED_PROGRAM}\" --exact {TRACED_ROLE} --test-threads=1 >/dev/null"),
        "exit 0",
    );
    let start = Start::new(TRACED);
    for (name, value) in [
        (TRACED, start.place().as_os_str().to_owned()),
        (TRACED_DIRECTORY, scratch.0.clone().into_os_string()),
        (
            TRACED_PROGRAM,
            std::env::current_exe()
                .expect("the test executable is named")
                .into_os_string(),
        ),
        ("LLVM_PROFILE_FILE", OsString::from("/dev/null")),
    ] {
        environ.push((OsString::from(name), value));
    }
    (environ, start)
}

/// `listed` returns the fault `process stopped by delivery of signal 5` for both stopping modes, and
/// after `listed` returns, `Stat::read` returns `Ok(None)` for the id the role recorded and the
/// callback observed. Under `stop`, `sleep` keeps the stderr pipe open, and the callback reads the
/// state `t`, a stop for a tracer, when it reports the stop. Where the callback kills and reaps the
/// stopped child before reporting the stop, `listed` returns the same fault; the child the callback
/// reaps leads a process group, and a [`Reserved`] keeps the child's id in use from before the
/// callback's reap until `listed` has returned, so the SIGKILL `listed` then sends to the reserved id
/// returns `ESRCH`. Under `stop-closed` the
/// callback returns `Ok(None)`, so the wait observes the stop after both pipes reach EOF. Under `exit`
/// the role exits 0 and the list is empty.
#[test]
fn a_git_that_stops_for_its_tracer_is_killed_and_reaped_behind_the_fault() {
    let gone = |scratch: &Scratch, ids: &BTreeSet<libc::pid_t>| {
        let pid: libc::pid_t = fs::read_to_string(scratch.0.join("pid"))
            .expect("the role recorded its id")
            .parse()
            .expect("the id is a number");
        assert_eq!(ids.first(), Some(&pid), "the look saw the role: {ids:?}");
        assert!(
            matches!(Stat::read(pid), Ok(None)),
            "the child {pid} is gone and reaped"
        );
    };
    let stop = (
        Kind::Fault,
        "process stopped by delivery of signal 5".to_owned(),
    );

    for reaped_by_the_case in [false, true] {
        let scratch = Scratch::new("checkout-traced");
        let mode = if reaped_by_the_case {
            "stop-leading"
        } else {
            "stop"
        };
        let (environ, start) = traced(&scratch, mode);
        let mut stopped = None;
        let mut ids = BTreeSet::new();
        let mut reserved = None;
        let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
            let pid = id_of(child);
            ids.insert(pid);
            let found = child.try_wait()?;
            if found.is_some_and(|status| status.stopped_signal().is_some()) {
                stopped = Some(Stat::read(pid).map(|stat| stat.map(|stat| stat.state)));
                if reaped_by_the_case {
                    reserved = Some(Reserved::reaping(child));
                }
            }
            Ok(found)
        });
        start.expect_taken();
        assert_eq!(
            refused(outcome),
            stop,
            "reaped by the case: {reaped_by_the_case}"
        );
        assert!(
            matches!(stopped, Some(Ok(Some(b't')))),
            "the look saw the child stopped for its tracer: {stopped:?}"
        );
        gone(&scratch, &ids);
        if reaped_by_the_case {
            reserved
                .expect("the look reserved the id of the child it reaped")
                .released();
        }
    }

    let scratch = Scratch::new("checkout-traced-closed");
    let (environ, start) = traced(&scratch, "stop-closed");
    let mut ids = BTreeSet::new();
    let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
        ids.insert(id_of(child));
        Ok(None)
    });
    start.expect_taken();
    assert_eq!(refused(outcome), stop);
    gone(&scratch, &ids);

    let scratch = Scratch::new("checkout-traced-control");
    let (environ, start) = traced(&scratch, "exit");
    let mut ids = BTreeSet::new();
    let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
        if ids.is_empty() {
            ids.insert(id_of(child));
        }
        child.try_wait()
    });
    assert_eq!(outcome, texts(&[]));
    start.expect_taken();
    gone(&scratch, &ids);
}

fn id_of(child: &Child) -> libc::pid_t {
    libc::pid_t::try_from(child.id()).expect("a process id fits pid_t")
}

/// `ended_by_id` sends SIGKILL to `pid`, waits for that id until a wait reports its end, and returns
/// the status of that end as `waitpid` stored it. The caller passes the id of a child of this
/// process that no wait has reaped, so the id names that child for the signal and for the wait. The
/// reap frees the id for a new process unless a process group still uses it. A caller whose next
/// step signals or waits by `pid` holds a [`Reserved`] of the child from before this call until
/// that step returns. [`Reserved::reaping`] returns the reservation to its caller.
fn ended_by_id(pid: libc::pid_t) -> libc::c_int {
    // SAFETY: `kill` reads two integers and no memory.
    let sent = unsafe { libc::kill(pid, libc::SIGKILL) };
    assert_eq!(sent, 0, "kill: {}", io::Error::last_os_error());
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live, writable `c_int` for the whole `waitpid` call.
        let waited = unsafe { libc::waitpid(pid, &raw mut status, 0) };
        if waited == -1 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        assert_eq!(waited, pid, "waitpid: {}", io::Error::last_os_error());
        if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
            return status;
        }
    }
}

/// When a poll starts at or after `LEADS`, [`Reserved::of`] panics if the `git` child still does
/// not lead a process group of its own.
const LEADS: Duration = Duration::from_secs(30);

/// How long [`Reserved::answers`] waits for the member's line, from its write.
const ANSWERS: Duration = Duration::from_secs(30);

/// A `git` child's process id, kept in use across the child's reap. `leader` pins the child, which
/// leads a process group whose id is its process id. `member` is a `/usr/bin/cat` the case starts
/// in that group on two pipes of the case's own and holds until [`Reserved::ended`] reaps it. The
/// member reads until the last writer of its input closes, so it runs while the case holds it and
/// ends with the test process. While the case holds `member` unreaped, running or ended, the kernel
/// keeps the group's id in use: a new process gets another id, and once the `git` child is reaped a
/// signal to the id as a process returns `ESRCH` and a wait for the id returns `ECHILD`. `reader`
/// is the thread [`Reserved::answers`] starts. Dropping a `Reserved` calls [`Reserved::ended`],
/// then sends SIGKILL through the pin to a `git` child that is still unreaped.
struct Reserved {
    leader: Pinned,
    member: Option<Held>,
    reader: Option<std::thread::JoinHandle<()>>,
}

fn in_group(member: &Child, group: libc::pid_t) -> bool {
    let member = id_of(member);
    // SAFETY: `getpgid` reads one integer and no memory.
    waitable(member, false) == Some(false) && unsafe { libc::getpgid(member) } == group
}

impl Reserved {
    /// `reaping` reserves the id of `child`, an unreaped child of this process, with
    /// [`Reserved::of`], and then kills and reaps `child` by its id with [`ended_by_id`]. The reap
    /// follows a failed reservation as well, since `child` is unreaped on each way out of `of`.
    ///
    /// # Panics
    ///
    /// This process ignores SIGCHLD or carries `SA_NOCLDWAIT`, which `reaping` checks before it
    /// starts or signals a process; [`Reserved::of`] panics, and `reaping` resumes that panic
    /// after reaping `child`; or the wait status indicates an exit or a signal other than SIGKILL,
    /// for example if `child` ended by itself before the signal.
    fn reaping(child: &mut Child) -> Self {
        if let Err(reason) = refuse_ignored_sigchld() {
            panic!("the case reaps no child under its runner's SIGCHLD action: {reason}");
        }
        let pid = id_of(child);
        let reserved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Self::of(child)));
        let status = ended_by_id(pid);
        let reserved = reserved.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        assert!(
            libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL,
            "the child {pid} runs until the case's SIGKILL: status {status}"
        );
        reserved
    }

    /// `of` pins `child`, a child of this process that no wait has reaped and that the caller alone
    /// waits for, polls until `child` leads its own process group, and starts the member in that
    /// group. `of` returns once it has read `child` as unreaped and leading its group, and the
    /// member as running in that group. `of` leaves `child` unreaped on each way out.
    ///
    /// # Panics
    ///
    /// `Pinned::child` fails to open the pidfd for `child`; `child` does not lead its own group
    /// when polled once [`LEADS`] has passed, or has ended while it leads none; the member cannot
    /// start in the group; [`Held::new`] refuses the member; or one of the reads after the member's
    /// start fails. Unwinding drops the pin, which sends SIGKILL to `child`, and, once
    /// [`Held::new`] has returned, the member's [`Held`], which kills and reaps the member.
    fn of(child: &mut Child) -> Self {
        let leader = Pinned::child(child);
        let pid = leader.pid;
        // SAFETY: `getpgid` reads one integer and no memory.
        let leads = || unsafe { libc::getpgid(pid) } == pid;
        let begun = Instant::now();
        loop {
            let late = begun.elapsed() >= LEADS;
            if leads() {
                break;
            }
            assert!(
                !leader.ended() && !late,
                "the child {pid} leads a process group of its own within {LEADS:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let member = Command::new("/usr/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(pid)
            .spawn()
            .unwrap_or_else(|error| panic!("a member joins the group {pid}: {error}"));
        let member = Held::new(member);
        assert!(
            !leader.reaped() && leads(),
            "the child {pid} is unreaped and leads its own group"
        );
        assert!(in_group(&member, pid), "the group {pid} holds the member");
        Self {
            leader,
            member: Some(member),
            reader: None,
        }
    }

    /// `answers` writes one line to the member's standard input and returns `true` if the reader
    /// thread delivers the matching line to `answers` through the channel within [`ANSWERS`] of
    /// the write, on the monotonic clock. A process that a fatal signal has reached runs no further
    /// instruction of its program, so an answer shows that no fatal signal reached the member
    /// before the line was written. The reader thread takes the member's standard output and ends
    /// at the line or at the member's end; [`Reserved::ended`] joins it. A second call returns
    /// `false`.
    fn answers(&mut self) -> bool {
        let Some(member) = self.member.as_deref_mut() else {
            return false;
        };
        let (Some(input), Some(mut output)) = (member.stdin.as_mut(), member.stdout.take()) else {
            return false;
        };
        let written = Instant::now();
        if input.write_all(b"x\n").is_err() {
            return false;
        }
        let (send, received) = std::sync::mpsc::channel();
        self.reader = Some(std::thread::spawn(move || {
            let mut line = [0; 2];
            let read = output.read_exact(&mut line).map(|()| line);
            let _ = send.send(read);
        }));
        let left = ANSWERS.saturating_sub(written.elapsed());
        matches!(received.recv_timeout(left), Ok(Ok(line)) if line == *b"x\n")
    }

    /// `ended` sends SIGKILL to the group of the `git` child's id and reaps the member, which
    /// empties that group once the `git` child is reaped. The signal precedes the close of the
    /// member's input, which the wait makes, so SIGKILL ends a member that ran. Where the signal or
    /// the wait fails, the drop of the member's [`Held`] kills and reaps the member. `ended` then
    /// joins the reader thread. A matching echo can complete its read before the member exits.
    /// `ended` returns the member's status, the error of the signal or of the wait, or `None` where
    /// an earlier call took the member.
    fn ended(&mut self) -> Option<io::Result<ExitStatus>> {
        let mut member = self.member.take()?;
        // SAFETY: `killpg` reads two integers and no memory. `member` is a child of this process in
        // the group of the id `self.leader.pid`, and only this call waits for it, so the member is
        // unreaped and the id names that group alone.
        let ended = if unsafe { libc::killpg(self.leader.pid, libc::SIGKILL) } == -1 {
            Err(io::Error::last_os_error())
        } else {
            member.wait()
        };
        drop(member);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        Some(ended)
    }

    /// `released` asserts that the pin reads the `git` child as reaped, that the member still runs
    /// in the group of the child's id, which therefore stayed in use since [`Reserved::of`], that
    /// the member answers, so no fatal signal reached that group while the code under test ran, and
    /// that a wait for the child's id finds no child of this process. It then calls
    /// [`Reserved::ended`] and asserts that SIGKILL ended the member: `killpg` uses the reserved id
    /// as a process-group id.
    fn released(mut self) {
        let pid = self.leader.pid;
        assert!(self.leader.reaped(), "the child {pid} is reaped");
        assert!(
            self.member
                .as_deref()
                .is_some_and(|member| in_group(member, pid)),
            "the group {pid} holds the member"
        );
        assert!(
            self.answers(),
            "the member of the group {pid} answers within {ANSWERS:?}"
        );
        assert_eq!(
            waitable(pid, false),
            None,
            "the id {pid} names no child of this process"
        );
        let ended = self.ended();
        assert!(
            matches!(&ended, Some(Ok(status)) if status.signal() == Some(libc::SIGKILL)),
            "a SIGKILL to the group {pid} ends its member: {ended:?}"
        );
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        self.ended();
    }
}

/// A look that waits until the traced child stands in the state `t` and then fails leaves the stop
/// report to `Child::try_wait` in the cleanup, which takes it as the child's status: the refusal keeps
/// the look's error, and the child stays stopped and unreaped until the case ends it by its id.
#[test]
fn a_stop_the_cleanup_finds_behind_a_failed_look_stays_stopped() {
    let scratch = Scratch::new("checkout-traced-cleanup");
    let (environ, start) = traced(&scratch, "stop");
    let mut ids = BTreeSet::new();
    let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
        let pid = id_of(child);
        ids.insert(pid);
        for _ in 0..3000 {
            if matches!(Stat::read(pid), Ok(Some(stat)) if stat.state == b't') {
                return Err(io::Error::other("the wait is interrupted"));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the child {pid} stops for its tracer");
    });
    start.expect_taken();
    assert_eq!(
        refused(outcome),
        (
            Kind::Refused,
            "the checkout's state cannot be read: the wait is interrupted".to_owned()
        )
    );
    assert_eq!(ids.len(), 1, "one git child started: {ids:?}");
    let pid = *ids.first().expect("the look saw the child");
    assert!(
        matches!(Stat::read(pid), Ok(Some(stat)) if stat.state == b't'),
        "the child {pid} stays stopped"
    );
    ended_by_id(pid);
    assert!(
        matches!(Stat::read(pid), Ok(None)),
        "the child {pid} is gone and reaped"
    );
}

#[test]
fn the_traced_role_runs_only_with_the_token_of_its_start() {
    role_needs_its_token(
        module_path!(),
        "role_of_the_traced_git",
        TRACED,
        &[TRACED_DIRECTORY],
        &|directory| fs::write(directory.join("mode"), "exit").expect("the mode is written"),
        "the mode is read",
    );
}

/// `modified_files` splits `status` output at CR, CRLF, or LF; a tab in the same place leaves one
/// line, and a last line with no line end is a line. A line shorter than three bytes and an entry of
/// one byte give the empty name, each alone and together; an entry tagged `H` and an empty entry give
/// none, and any other tag gives its name. A name in both outputs is listed once, names stand in code
/// point order, and an `ls-files` output of 2,100,000 bytes is read to its last entry.
#[test]
fn the_outputs_split_at_their_line_ends_and_entries() {
    for (name, status, listing) in [
        (
            "a first output split at carriage returns",
            "printf ' M one\\r M two\\r\\n M three\\n'",
            "exit 0",
        ),
        (
            "a first output split at line feeds alone",
            "printf ' M one\\t M two\\n M three\\n'",
            "exit 0",
        ),
        (
            "a last status line with no line end",
            "printf ' M one\\n M two'",
            "exit 0",
        ),
        (
            "short status lines and the tags of ls-files",
            "printf ' M\\n\\n M x\\n'",
            "printf 'H kept\\0S skipped\\0h assumed\\0\\0x\\0'",
        ),
        (
            "a status line of two bytes alone",
            "printf ' M\\n'",
            "exit 0",
        ),
        ("an empty status line alone", "printf '\\n'", "exit 0"),
        (
            "an ls-files entry of one byte alone",
            "exit 0",
            "printf 'x\\0'",
        ),
        (
            "ls-files tags other than H, S and h",
            "exit 0",
            "printf 's both\\0M merged\\0H kept\\0'",
        ),
        (
            "a name in both outputs",
            "printf ' M same\\n'",
            "printf 'h same\\0'",
        ),
        (
            "names whose byte order differs from their code point order",
            "printf ' M \\200\\n M \\303\\251\\n'",
            "exit 0",
        ),
        (
            "a status name holding separators that are no line end",
            "printf ' M a\\013b\\014c\\034d\\302\\205e\\342\\200\\250f\\n'",
            "exit 0",
        ),
        (
            "a name in UTF-8 of two bytes",
            "printf ' M caf\\303\\251\\n'",
            "exit 0",
        ),
        (
            "an ls-files output past a pipe's capacity",
            "exit 0",
            "/usr/bin/yes 'H kept' | /usr/bin/head -c 2100000 | /usr/bin/tr '\\n' '\\0'; printf 'h last\\0'",
        ),
    ] {
        let scratch = Scratch::new("checkout-lines status ");
        for present in [&b"skipped"[..], b"both"] {
            write(&scratch.0, present, b"in the work tree\n");
        }
        holds(
            name,
            modified_files(&scratch.0, &stand_in(&scratch, status, listing)),
        );
    }
}

#[test]
fn a_sparse_clone_gives_the_count_of_the_files_it_leaves_out_and_names_a_present_one() {
    let sparse = Scratch::new("checkout-sparse");
    fs::create_dir(sparse.0.join("closed")).expect("the directory is made");
    for name in ["kept.txt", "marked.txt", "closed/one.txt", "closed/two.txt"] {
        write(&sparse.0, name.as_bytes(), b"committed\n");
    }
    tracked_tree(&sparse.0);
    commit(&sparse.0, "the tree's one commit");
    let rules = ["sparse-checkout", "set", "--no-cone", "/*", "!/closed/"];
    git(&sparse.0, &rules);
    assert!(!sparse.0.join("closed/one.txt").exists());
    let modified = || super::modified_files(&sparse.0, &environ()).expect("the clone is read");
    assert_eq!((modified().names, modified().left_out), (vec![], 2));
    git(
        &sparse.0,
        &["update-index", "--skip-worktree", "marked.txt"],
    );
    write(&sparse.0, b"marked.txt", b"edited\n");
    fs::remove_file(sparse.0.join("kept.txt")).expect("the file is removed");
    let named = ["kept.txt", "marked.txt"].map(Text::from).to_vec();
    assert_eq!((modified().names, modified().left_out), (named, 2));
}

fn scripts(root: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(root.join("scripts"))
        .expect("the scripts directory is made");
}

/// `checkout_commit` returns the head commit of a tree with a `scripts` directory, and refuses a
/// tree outside a Git repository when `git rev-parse HEAD` exits 128.
#[test]
fn judge_refuses_a_checkout_at_another_commit_than_the_inputs_revision() {
    let scratch = Scratch::new("checkout-commit");
    scripts(&scratch.0);
    write(&scratch.0.join("scripts"), b"tool.sh", b"committed\n");
    tracked_tree(&scratch.0);
    let head = commit(&scratch.0, "the commit the checkout stands at");
    assert_eq!(checkout_commit(&scratch.0, &environ()), Ok(head));
    let plain = Scratch::new("checkout-commit-plain");
    scripts(&plain.0);
    let (kind, sentence) = refused(checkout_commit(&plain.0, &environ()));
    assert_eq!(kind, Kind::Refused);
    assert!(
        sentence
            .starts_with("the checkout's commit cannot be read: git rev-parse HEAD exited 128: "),
        "{sentence}"
    );
}

/// `checkout_commit` starts `git` in `<top>/scripts` and `modified_files` starts it at `<top>`, so a
/// repository of its own at `scripts` gives the commit while the outer tree gives the list.
#[test]
fn a_second_repository_at_scripts_gives_the_commit_and_the_outer_tree_the_list() {
    let outer = tree("checkout-nested", &[b"tracked.txt"]);
    let outer_head = git(&outer.0, &["rev-parse", "HEAD"]).stdout;
    let inner = outer.0.join("scripts");
    scripts(&outer.0);
    write(&inner, b"tool.sh", b"inner\n");
    tracked_tree(&inner);
    let inner_head = commit(&inner, "the inner repository's commit");
    assert_ne!(
        String::from_utf8_lossy(&outer_head).trim(),
        inner_head,
        "the two repositories stand at different commits"
    );
    write(&outer.0, b"tracked.txt", b"edited\n");
    assert_eq!(checkout_commit(&outer.0, &environ()), Ok(inner_head));
    assert_eq!(read(&outer.0), texts(&["tracked.txt"]));
}

/// `checkout_commit` starts `git` in `<top>/scripts`, so with `scripts/hardware-lane.py` a link to
/// the lane file of another checkout it returns the commit of `top`, where the lane's own lookup
/// would start in the directory containing the link's target.
#[test]
fn a_lane_file_linked_into_another_checkout_leaves_the_commit_of_top() {
    let checkout = |label: &str, bytes: &[u8]| {
        let scratch = Scratch::new(label);
        scripts(&scratch.0);
        write(&scratch.0.join("scripts"), b"hardware-lane.py", bytes);
        tracked_tree(&scratch.0);
        let head = commit(&scratch.0, "the lane file");
        (scratch, head)
    };
    let (other, other_head) = checkout("checkout-lane-other", b"other\n");
    let (top, head) = checkout("checkout-lane-top", b"top\n");
    assert_ne!(
        head, other_head,
        "the two checkouts stand at different commits"
    );
    let lane = top.0.join("scripts").join("hardware-lane.py");
    fs::remove_file(&lane).expect("the lane file is removed");
    std::os::unix::fs::symlink(other.0.join("scripts").join("hardware-lane.py"), &lane)
        .expect("the lane link is made");
    assert_eq!(checkout_commit(&top.0, &environ()), Ok(head));
}

fn rev_parse(scratch: &Scratch, body: &str) -> Environ {
    script(&scratch.0.join("git"), &format!("#!/bin/sh\n{body}\n"));
    vec![(OsString::from("PATH"), scratch.0.clone().into_os_string())]
}

/// `checkout_commit` reports a nonzero `git rev-parse HEAD` exit as `Kind::Refused` and includes the
/// exit code and stderr. It reports `Kind::Fault` when `git` fails to start or stdout contains invalid
/// UTF-8; the fault diagnostic names `git rev-parse HEAD` and identifies the startup or decoding
/// failure.
#[test]
fn a_commit_git_refuses_is_refused_and_one_it_cannot_give_is_a_fault() {
    let top = Path::new("/checkout");
    let printed = Scratch::new("checkout-commit-printed");
    assert_eq!(
        checkout_commit(top, &rev_parse(&printed, "printf 'abc\\n'")),
        Ok("abc".to_owned())
    );
    let fails = Scratch::new("checkout-commit-fails");
    assert_eq!(
        refused(checkout_commit(
            top,
            &rev_parse(&fails, "printf 'fatal: bad\\n' >&2; exit 3")
        )),
        (
            Kind::Refused,
            "the checkout's commit cannot be read: git rev-parse HEAD exited 3: fatal: bad"
                .to_owned()
        )
    );
    let undecodable = Scratch::new("checkout-commit-undecodable");
    assert_eq!(
        refused(checkout_commit(
            top,
            &rev_parse(&undecodable, "printf 'abc\\377\\n'")
        )),
        (
            Kind::Fault,
            "git rev-parse HEAD wrote output that is no UTF-8".to_owned()
        )
    );
    let refused_undecodable = Scratch::new("checkout-commit-undecodable-error");
    assert_eq!(
        refused(checkout_commit(
            top,
            &rev_parse(&refused_undecodable, "printf 'bad\\377\\n' >&2; exit 3")
        )),
        (
            Kind::Fault,
            "git rev-parse HEAD wrote output that is no UTF-8".to_owned()
        )
    );
    let empty = Scratch::new("checkout-commit-no-git");
    let bare = vec![(OsString::from("PATH"), empty.0.clone().into_os_string())];
    assert_eq!(
        refused(checkout_commit(top, &bare)),
        (
            Kind::Fault,
            "git rev-parse HEAD cannot start: No such file or directory (os error 2)".to_owned()
        )
    );
}

const OWN: &str = ": judge reads the revision's own bytes";

fn answered(root: &Path, args: &[&str]) -> String {
    let printed = String::from_utf8(git(root, args).stdout).expect("git answers in UTF-8");
    printed.trim().to_owned()
}

fn seen(path: &str, blob: &str) -> Vec<(PathBuf, Option<String>)> {
    vec![(PathBuf::from(path), Some(blob.to_owned()))]
}

#[test]
fn a_read_passes_where_the_commit_stores_its_blob_or_git_tracks_no_entry_at_its_path() {
    let scratch = tree("stored-bytes", &[b"a.txt", b"b.txt"]);
    let root = &scratch.0;
    let head = answered(root, &["rev-parse", "HEAD"]);
    let stored = answered(root, &["rev-parse", "HEAD:a.txt"]);
    write(root, b"other", b"other bytes\n");
    let other = answered(root, &["hash-object", "--no-filters", "other"]);
    let held = |reads: &[(PathBuf, Option<String>)]| stored_bytes(root, &environ(), &head, reads);
    assert_eq!(held(&seen("a.txt", &stored)), Ok(()));
    assert_eq!(held(&seen("other", &other)), Ok(()));
    assert_eq!(held(&[]), Ok(()));
    let differs = format!(
        "judge read 'a.txt' as blob {other} and commit {head} stores blob {stored} at that path{OWN}"
    );
    let refusal = (Kind::Refused, differs);
    assert_eq!(refused(held(&seen("a.txt", &other))), refusal);
    let twice = [seen("a.txt", &stored), seen("a.txt", &other)].concat();
    assert_eq!(refused(held(&twice)), refusal);
    let reversed = [seen("a.txt", &other), seen("a.txt", &stored)].concat();
    assert_eq!(refused(held(&reversed)), refusal);
    let absent = |path: &str| vec![(PathBuf::from(path), None)];
    assert_eq!(held(&absent("nowhere")), Ok(()));
    let unfound = format!(
        "judge found no file at 'a.txt' and commit {head} stores blob {stored} at that path{OWN}"
    );
    let once_absent = [seen("a.txt", &stored), absent("a.txt")].concat();
    assert_eq!(
        refused(held(&once_absent)),
        (Kind::Refused, unfound.clone())
    );
    assert_eq!(refused(held(&absent("a.txt"))), (Kind::Refused, unfound));
    git(root, &["add", "other"]);
    assert_eq!(held(&absent("other")), Ok(()));
    let unheld =
        format!("judge read 'other', which the index tracks and commit {head} does not hold{OWN}");
    assert_eq!(
        refused(held(&seen("other", &other))),
        (Kind::Refused, unheld)
    );
}

#[test]
fn a_read_at_a_path_the_commit_stores_as_a_link_is_refused_with_the_entry_s_mode() {
    let scratch = tree("stored-link", &[b"a.txt"]);
    let root = &scratch.0;
    std::os::unix::fs::symlink("a.txt", root.join("link")).expect("the link is made");
    let head = commit(root, "a link to the file");
    let stored = answered(root, &["rev-parse", "HEAD:a.txt"]);
    let sentence = format!(
        "judge read 'link' as blob {stored} and commit {head} stores an entry of mode 120000 at that path{OWN}"
    );
    let outcome = stored_bytes(root, &environ(), &head, &seen("link", &stored));
    assert_eq!(refused(outcome), (Kind::Refused, sentence));
}

#[test]
fn the_stored_entries_are_the_commit_s_own_under_a_replace_ref() {
    let scratch = tree("stored-replaced", &[b"a.txt"]);
    let root = &scratch.0;
    let head = answered(root, &["rev-parse", "HEAD"]);
    let stored = answered(root, &["rev-parse", "HEAD:a.txt"]);
    write(root, b"a.txt", b"replaced\n");
    let other = commit(root, "the file with other bytes");
    let replaced = answered(root, &["rev-parse", "HEAD:a.txt"]);
    git(root, &["reset", "--quiet", "--hard", &head]);
    git(root, &["replace", &head, &other]);
    let named = format!("{head}:a.txt");
    assert_eq!(answered(root, &["rev-parse", &named]), replaced);
    let held = |blob: &str| stored_bytes(root, &environ(), &head, &seen("a.txt", blob));
    assert_eq!(held(&stored), Ok(()));
    let differs = format!(
        "judge read 'a.txt' as blob {replaced} and commit {head} stores blob {stored} at that path{OWN}"
    );
    assert_eq!(refused(held(&replaced)), (Kind::Refused, differs));
}

/// A `git rev-parse` whose output found no room for its buffer is the marked fault, made with
/// nothing asked of the allocator. A start that the system refuses for want of memory is a failed
/// system call and keeps its sentence, and an exit other than 0 stays a refusal.
#[test]
fn a_commit_whose_output_finds_no_room_is_the_marked_fault_and_a_failed_start_keeps_its_sentence() {
    use crate::hardware_host::RevisionError;
    let roomless = RevisionError::Start(io::ErrorKind::OutOfMemory.into());
    let (marked, bytes) = crate::heap::asked(|| super::unread_commit(roomless));
    assert!(marked.is_unfit(), "{marked:?}");
    assert_eq!(bytes, 0, "bytes asked");
    let starved = RevisionError::Start(io::Error::from_raw_os_error(libc::ENOMEM));
    let starved = super::unread_commit(starved);
    assert_eq!(starved.kind(), Kind::Fault);
    assert!(!starved.is_unfit());
    assert_eq!(
        starved.to_string(),
        "git rev-parse HEAD cannot start: Cannot allocate memory (os error 12)"
    );
    let exited = super::unread_commit(RevisionError::Exited {
        code: 128,
        stderr: "fatal: not a git repository".to_owned(),
    });
    assert_eq!(exited.kind(), Kind::Refused);
    assert_eq!(
        exited.to_string(),
        "the checkout's commit cannot be read: git rev-parse HEAD exited 128: fatal: not a git repository"
    );
}
