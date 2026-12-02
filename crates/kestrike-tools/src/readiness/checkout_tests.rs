//! Each case runs `git` in its own scratch tree. A stand-in `git` has a `PATH` containing only its own
//! scratch directory. `holds` compares an outcome with the row of `checkout_recorded.json` under the
//! arrangement's name.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use super::{checkout_commit, listed, modified_files};
use crate::environ::{Environ, set};
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::tracked_tree::{commit, environ, git, refused, tracked_tree};
use crate::paths::tests::Scratch;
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

fn read(root: &Path) -> Result<Vec<Text>, Refusal> {
    modified_files(root, &environ())
}

fn texts(names: &[&str]) -> Result<Vec<Text>, Refusal> {
    Ok(names.iter().map(|&name| Text::from(name)).collect())
}

/// `stand_in` writes a `git` that runs the shell line `status` for `status` and the shell line
/// `listing` for `ls-files`, and returns an environment whose `PATH` is its directory alone.
fn stand_in(scratch: &Scratch, status: &str, listing: &str) -> Environ {
    let directory = scratch.0.join("bin");
    DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .expect("the stand-in's directory is made");
    script(
        &directory.join("git"),
        &format!(
            "#!/bin/sh\ncase \" $* \" in\n*' status '*) {status} ;;\n*' ls-files '*) {listing} ;;\nesac\n"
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

/// The absent-root refusal includes the root path; the startup refusal includes the OS error.
#[test]
fn a_root_git_cannot_read_and_a_git_that_cannot_start_are_refused() {
    let clean = tree("checkout-roots", &[b"tracked.txt"]);
    assert_eq!(read(&clean.0), texts(&[]));
    let absent = clean.0.join("absent");
    let sentence = holds("an absent root", read(&absent));
    assert!(
        sentence.contains(&absent.display().to_string()),
        "{sentence}"
    );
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
}

/// `modified_files` faults on the name `GIT=DIR` before the stand-in `git` writes its marker. The
/// control run replaces `GIT=DIR` with `GIT_DIR`, so the marker distinguishes name validation from a
/// failure to launch the stand-in.
#[test]
fn a_name_with_an_equals_sign_starts_no_git() {
    let scratch = Scratch::new("checkout-equals");
    let marker = scratch.0.join("ran");
    let mut environ = stand_in(
        &scratch,
        &format!("printf ran >> '{}'", marker.display()),
        "exit 0",
    );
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
    fs::read_to_string(format!("/proc/{pid}/status")).is_ok_and(|status| {
        status
            .lines()
            .find_map(|line| line.strip_prefix("State:"))
            .is_some_and(|state| !state.trim_start().starts_with('Z'))
    })
}

fn running(child: &Child) -> bool {
    runs(child.id())
}

/// Redirecting both output streams lets the reader reach the wait while `git` is still running. The
/// refusal keeps the polling error after the reader reaps the child. If the polling callback kills
/// the running child, the refusal reports `git status exited -9`.
#[test]
fn a_wait_that_raises_ends_the_git_child_before_the_error_goes_on() {
    let scratch = Scratch::new("checkout-raises");
    let environ = stand_in(
        &scratch,
        "exec /usr/bin/sleep 600 >/dev/null 2>&1",
        "exit 0",
    );
    let mut pid = None;
    let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
        pid = Some(child.id());
        Err(io::Error::other("the wait is interrupted"))
    });
    assert_eq!(
        refused(outcome),
        (
            Kind::Refused,
            "the checkout's state cannot be read: the wait is interrupted".to_owned()
        )
    );
    let pid = pid.expect("the look saw the child");
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "the child {pid} is gone"
    );
    let mut seen = false;
    let outcome = listed(&scratch.0, &environ, &mut |child: &mut Child| {
        let found = child.try_wait()?;
        if found.is_none() && !seen {
            seen = running(child);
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
    let clean = tree("checkout-limited", &[b"tracked.txt"]);
    assert_eq!(limited(&clean.0), b"[]\n");
    write(&clean.0, b"tracked.txt", b"edited\n");
    assert_eq!(limited(&clean.0), b"[\"tracked.txt\"]\n");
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

/// Each stand-in `git` starts a holder of its standard error, which runs while the file `live` stands,
/// for at most 300 sleeps of 0.1 seconds each. With `Child::try_wait`, `modified_files` returns
/// `seen.txt` in under 10 seconds while both holders still run. When the child-status check reports
/// no exit, the read waits for the holders to exit after the test removes `live` at 1.5 seconds.
#[test]
fn a_process_that_git_leaves_holding_its_standard_error_is_not_waited_for() {
    let scratch = Scratch::new("checkout-holder");
    let (live, started) = (scratch.0.join("live"), scratch.0.join("started"));
    let holder = scratch.0.join("holder");
    script(
        &holder,
        &format!(
            "#!/bin/sh\nn=0\nwhile [ -e '{}' ] && [ $n -lt 300 ]; do\n  /usr/bin/sleep 0.1\n  n=$((n + 1))\ndone\n",
            live.display()
        ),
    );
    let holds_stderr = format!(
        "'{}' >/dev/null &\necho $! >> '{}'",
        holder.display(),
        started.display()
    );
    let environ = stand_in(
        &scratch,
        &format!("{holds_stderr}\nprintf ' M seen.txt\\n'"),
        &holds_stderr,
    );
    fs::write(&live, "").expect("the holders' file is made");
    let began = Instant::now();
    let names = modified_files(&scratch.0, &environ);
    let took = began.elapsed();
    let holders: Vec<u32> = fs::read_to_string(&started)
        .expect("the stand-ins recorded their holders")
        .split_whitespace()
        .map(|pid| pid.parse().expect("a holder's id is a number"))
        .collect();
    assert_eq!((names, holders.len()), (texts(&["seen.txt"]), 2));
    assert!(took < Duration::from_secs(10), "{took:?}");
    for &pid in &holders {
        assert!(runs(pid), "the holder {pid} runs on behind the read");
    }
    fs::remove_file(&live).expect("the first holders end");

    fs::write(&live, "").expect("the holders' file is made");
    let began = Instant::now();
    let names = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(1500));
            fs::remove_file(&live).expect("the second holders end");
        });
        listed(&scratch.0, &environ, &mut |_: &mut Child| Ok(None))
    });
    assert!(began.elapsed() >= Duration::from_millis(1500));
    assert_eq!(names, texts(&["seen.txt"]));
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
    let flagged = crate::git::command(&environ(), "git")
        .arg("-C")
        .arg(&named.0)
        .args(["update-index", "--assume-unchanged"])
        .arg(OsStr::from_bytes(NAME))
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
    assert!(flagged.status.success(), "{flagged:?}");
    holds(
        "a name that is no UTF-8 under --assume-unchanged",
        read(&named.0),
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

/// `modified_files` splits `status` output at CR, CRLF, or LF; a tab in the same place leaves one
/// line. A line shorter than three bytes and an entry of one byte give the empty name, an entry
/// tagged `H` and an empty entry give none.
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
            "short status lines and the tags of ls-files",
            "printf ' M\\n\\n M x\\n'",
            "printf 'H kept\\0S skipped\\0h assumed\\0\\0x\\0'",
        ),
    ] {
        let scratch = Scratch::new("checkout-lines");
        holds(
            name,
            modified_files(&scratch.0, &stand_in(&scratch, status, listing)),
        );
    }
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
