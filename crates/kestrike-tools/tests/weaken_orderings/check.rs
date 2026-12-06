use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::SystemTime;

use kestrike_tools::genmc::{package_sources, read_decoded};
use kestrike_tools::json::{self, Text, Value};
use kestrike_tools::orderings::check::{check, check_built};
use kestrike_tools::orderings::sites::EXTERNAL;
use kestrike_tools::python::hexdigest;

use super::fixture::{Fixture, head_bytes, own_git, replace_entry};
use super::standins::scoped_files;
use super::{Scratch, tool, top};

/// The directories of the checkout that hold every file `check` reads: the crate's sources, and the
/// catalog, the declarations and the kernel package.
const READ: [&str; 2] = ["crates/kestrike/src", "verification"];

/// `exported` makes the directory `tree` in `scratch`, unpacks into it the archive `git archive` writes
/// for `HEAD` of the checkout `top` under [`READ`], and returns the path to `tree`. Git reads the
/// commit's objects with lazy fetching off and writes one file in `scratch`, which this function
/// removes. The archive's mask keeps each directory writable by its owner, and `tar` runs without
/// `TAR_OPTIONS`. `tree` gets the epoch as its modification time, so an entry made in it later moves
/// that time on a clock of any resolution.
fn exported(top: &Path, scratch: &Path) -> PathBuf {
    let (packed, tree) = (scratch.join("tree.tar"), scratch.join("tree"));
    fs::create_dir(&tree).expect("made");
    let mut archive = Command::new("git");
    archive.arg("-C").arg(top).args(["-c", "tar.umask=0002"]);
    archive.args(["archive", "--format=tar", "-o"]).arg(&packed);
    archive.args(["HEAD", "--"]).args(READ);
    let archive = own_git(&mut archive).env("GIT_NO_LAZY_FETCH", "1");
    let archived = archive.output().expect("git starts");
    assert!(archived.status.success(), "{archived:?}");
    let mut unpack = Command::new("tar");
    unpack.arg("-xf").arg(&packed).arg("-C").arg(&tree);
    let unpacked = unpack.env_remove("TAR_OPTIONS").output();
    let unpacked = unpacked.expect("tar starts");
    assert!(unpacked.status.success(), "{unpacked:?}");
    fs::remove_file(&packed).expect("removed");
    let holder = fs::File::open(&tree).expect("opens");
    holder.set_modified(SystemTime::UNIX_EPOCH).expect("set");
    tree
}

/// `listing` holds `root` and every entry under it, each with its path, its mode, which names its kind,
/// and its modification and change times; a regular file also with its size and the SHA-256 digest of
/// its bytes, and a link with its target text. `listing` treats each link as a leaf, and takes a regular
/// file's status and bytes from one descriptor. A write can change the recorded times while preserving
/// the same entries and bytes, as a file made and removed again does to its directory.
pub(super) fn listing(root: &Path) -> BTreeSet<(PathBuf, String)> {
    let mut found = BTreeSet::new();
    let mut pending = vec![root.to_owned()];
    while let Some(path) = pending.pop() {
        let mut status = fs::symlink_metadata(&path).expect("stats");
        let held = if status.is_dir() {
            let entries = fs::read_dir(&path).expect("lists");
            pending.extend(entries.map(|entry| entry.expect("lists").path()));
            String::new()
        } else if status.is_file() {
            let mut open = fs::OpenOptions::new();
            open.read(true);
            open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
            let mut file = open.open(&path).expect("opens");
            status = file.metadata().expect("stats");
            assert!(status.is_file(), "{} stays a file", path.display());
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).expect("reads");
            format!("{} bytes {}", bytes.len(), hexdigest(&bytes))
        } else if status.is_symlink() {
            format!("{:?}", fs::read_link(&path).expect("reads"))
        } else {
            String::new()
        };
        let modified = (status.mtime(), status.mtime_nsec());
        let changed = (status.ctime(), status.ctime_nsec());
        let mode = status.mode();
        found.insert((path, format!("{mode:o} {modified:?} {changed:?} {held}")));
    }
    found
}

/// `WEAKEN_BUILD_RECORD` names the kernel library's build record, which the case on the checkout
/// passes to `check --record`. The `workspace` lane of `scripts/rust-lane.sh` sets it for the
/// suite to its copy of the dependency file beside the library named by the lane's `build` step.
/// The case resolves a relative value against its working directory, the package's directory
/// under Cargo, and an empty value names that directory. When `check` refuses a record, `check`
/// exits with code 2, failing the case and the lane. A stale record adds its line to a report of
/// exit 0 or 1 and preserves the result of the check without a record.
const RECORD: &str = "WEAKEN_BUILD_RECORD";

/// `named` resolves a value of [`RECORD`] against the working directory, so an empty value names
/// that directory.
fn named(value: OsString) -> PathBuf {
    let from = std::env::current_dir().expect("the working directory resolves");
    from.join(value)
}

/// `started` runs `check` on `top` from `start` and returns the run with the record's path. A
/// `value` of [`RECORD`] reaches the command as `--record` with the path [`named`] gives it.
fn started(top: &Path, start: &Path, value: Option<OsString>) -> (Output, Option<PathBuf>) {
    let record = value.map(named);
    let mut command = Command::new(super::BINARY);
    command.arg(top).args(["weaken-orderings", "check"]);
    match &record {
        Some(record) => {
            println!("check takes the build record {}", record.display());
            command.arg("--record").arg(record);
        }
        None => println!("{RECORD} names no build record: check runs with none"),
    }
    let run = command.current_dir(start).output();
    (run.expect("the binary starts"), record)
}

/// An empty value of [`RECORD`] names the case's working directory and a relative value names a
/// file under it, while `check` starts in a scratch directory. `check` refuses each record with
/// exit 2, and the decoded `error` ends with the reader's sentence for that path.
#[test]
fn an_empty_and_a_relative_value_of_the_record_s_variable_name_records_the_check_refuses() {
    let top = top();
    let scratch = Scratch::new("check-values");
    let refused = [
        ("", "/ is no regular file"),
        (
            "Cargo.toml",
            "/Cargo.toml is no dependency file of one build: line 1 is no rule",
        ),
    ];
    for (value, reason) in refused {
        let (run, record) = started(&top, &scratch.0, Some(value.into()));
        assert_eq!(agreed(&run, &top, record.as_deref(), value), 2, "{run:?}");
        let printed = String::from_utf8_lossy(&run.stdout);
        let Ok(Value::Object(report)) = json::parse(&printed) else {
            panic!("{value:?}: the report is an object: {printed}");
        };
        let Some(Value::String(error)) = report.get("error") else {
            panic!("{value:?}: the report names its error: {printed}");
        };
        assert!(error.to_string().ends_with(reason), "{value:?}: {error}");
    }
}

/// `unrecorded` checks that `run` exited with code 0 and printed a report in the tool's layout
/// whose `record` member names `record`, fresh or stale, and returns that member. It asserts that
/// the remaining report matches the library's check of `root` without a record. `run` supplies
/// the only read of `record`, so later changes to source timestamps preserve the outcome.
fn unrecorded(run: &Output, root: &Path, record: &Path) -> String {
    assert_eq!(run.status.code(), Some(0), "{run:?}");
    let printed = std::str::from_utf8(&run.stdout).expect("UTF-8");
    let parsed = json::parse(printed).expect("one JSON report");
    let layout = format!("{}\n", json::indented_in_order(&parsed));
    assert_eq!(printed, layout);
    let Value::Object(mut report) = parsed else {
        panic!("the report is an object");
    };
    let Some(Value::String(line)) = report.remove("record") else {
        panic!("the report names its record: {printed}");
    };
    let (line, given) = (
        line.to_string(),
        Text::from_os(record.as_os_str()).to_string(),
    );
    let stale = format!("{given}: stale and not used, since ");
    assert!(line == given || line.starts_with(&stale), "{line}");
    let read = |path: &str| read_decoded(root, path);
    let (plain, _) = check(&read, root, root, EXTERNAL, &package_sources);
    assert_eq!(Value::Object(report), plain, "{line}");
    line
}

fn agreed(run: &Output, root: &Path, record: Option<&Path>, label: &str) -> u8 {
    let read = |path: &str| read_decoded(root, path);
    let (expected, code) = match record {
        None => check(&read, root, root, EXTERNAL, &package_sources),
        Some(record) => check_built(&read, root, root, EXTERNAL, &package_sources, record),
    };
    assert_eq!(run.status.code(), Some(i32::from(code)), "{label}: {run:?}");
    let printed = std::str::from_utf8(&run.stdout).expect("UTF-8");
    assert_eq!(
        json::parse(printed).expect("one JSON report"),
        expected,
        "{label}"
    );
    let report = format!("{}\n", json::indented_in_order(&expected));
    assert_eq!(printed, report, "{label}");
    code
}

/// `check` on the checkout exits 0, prints the report the library's check gives for the same tree and
/// preserves the listing of its working directory. Other processes write in the checkout, so the case
/// compares listings around a second run, on a tree exported from `HEAD` under [`READ`]: `check`
/// preserves the listing of the scratch directory, which holds the exported tree and the command's
/// working directory, and gives the code and the report of the library's check for that tree. The
/// working tree's binary can refuse the data of `HEAD` with code 1. Code 2 on that tree has two
/// causes. `HEAD` lacks an input of the check, which fails the case. Or an uncommitted change pairs
/// a rule of the working tree's reader with the data it reads, and `HEAD` holds the older data: the
/// case then holds the code and the report to the library's check, as it holds code 1. `git status`
/// over [`READ`] and the tools crate's sources tells the two apart. Where [`RECORD`] names a file,
/// the checkout run passes the path as `--record`, and [`unrecorded`] verifies exit code 0
/// and compares the remaining fields with the library's report for a check without a record. In
/// the control the case makes one empty file in the tree, and the two
/// listings differ at that file and at the tree's directory alone.
#[test]
fn the_command_prints_the_report_and_writes_nothing() {
    let top = top();
    let scratch = Scratch::new("check");
    let start = scratch.0.join("start");
    fs::create_dir(&start).expect("made");
    let empty = listing(&scratch.0);
    let (run, record) = started(&top, &start, std::env::var_os(RECORD));
    match &record {
        None => assert_eq!(agreed(&run, &top, None, "on the checkout"), 0, "{run:?}"),
        Some(record) => println!("the report's record: {}", unrecorded(&run, &top, record)),
    }
    assert_eq!(listing(&scratch.0), empty);

    let tree = exported(&top, &scratch.0);
    let ahead = listing(&scratch.0);
    let run = tool(&tree, &["check"], &start);
    let behind = listing(&scratch.0);
    let changed: Vec<_> = ahead.symmetric_difference(&behind).collect();
    assert!(changed.is_empty(), "the run changed {changed:?}");
    let label = format!("on `HEAD` under {READ:?}");
    if agreed(&run, &tree, None, &label) == 2 {
        let mut status = Command::new("git");
        status.args(["--no-optional-locks", "-c", "core.fsmonitor=false", "-C"]);
        status.arg(&top).arg("--work-tree=.");
        status.args(["status", "--porcelain", "--untracked-files=all", "--"]);
        status.args(READ).arg("crates/kestrike-tools/src");
        let status = own_git(&mut status).output().expect("git starts");
        assert!(status.status.success(), "{status:?}");
        let lacks = "`HEAD` lacks an input of the check";
        assert!(!status.stdout.is_empty(), "{label}: {lacks}: {run:?}");
    }
    let made = tree.join("made");
    fs::File::create_new(&made).expect("made");
    let planted = listing(&scratch.0);
    let differing = planted.symmetric_difference(&ahead);
    let differing: BTreeSet<&Path> = differing.map(|(path, _)| path.as_path()).collect();
    assert_eq!(differing, BTreeSet::from([tree.as_path(), made.as_path()]));
}

/// A tree that holds none of the check's inputs exits 2 with the report of one member, `error`, naming
/// the unreadable catalog; a word that names no command exits 2 with the usage on standard error and
/// nothing on standard output; and `--help` prints the help, which lists the refusals, and exits 0.
#[test]
fn a_helper_that_cannot_load_or_a_usage_error_exits_2() {
    let scratch = Scratch::new("unreadable");
    let run = tool(&scratch.0, &["check"], &scratch.0);
    assert_eq!(
        run.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report =
        json::parse(&String::from_utf8(run.stdout).expect("UTF-8")).expect("one JSON report");
    let Value::Object(report) = report else {
        panic!("the report is an object");
    };
    assert_eq!(report.len(), 1);
    let Some(Value::String(error)) = report.get("error") else {
        panic!("the report names its error");
    };
    assert!(
        error.to_string().starts_with(
            "unreadable catalog or declaration: verification/orderings/expected.json: "
        ),
        "{error}"
    );
    let top = top();
    let run = tool(&top, &["bogus"], &scratch.0);
    assert_eq!(
        (run.status.code(), run.stdout.as_slice()),
        (Some(2), &b""[..])
    );
    let stderr = String::from_utf8(run.stderr).expect("UTF-8");
    assert!(stderr.contains("usage:"), "{stderr}");
    assert!(
        stderr.contains(
            "error: argument command: invalid choice: 'bogus' (choose from 'check', 'run')"
        ),
        "{stderr}"
    );
    let run = tool(&top, &["--help"], &scratch.0);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        String::from_utf8(run.stdout)
            .expect("UTF-8")
            .contains("`check` refuses, each by name:")
    );
}

/// `copy_tracked` copies each file Git tracks under `directory` of the checkout `top` into `to`, each a
/// regular file at its own path.
fn copy_tracked(top: &Path, directory: &str, to: &Path) {
    let listed = Command::new("git")
        .arg("-C")
        .arg(top)
        .args(["ls-files", "-z", "--", directory])
        .output()
        .expect("git starts");
    assert!(listed.status.success(), "{listed:?}");
    for name in String::from_utf8(listed.stdout).expect("UTF-8").split('\0') {
        if name.is_empty() {
            continue;
        }
        let source = top.join(name);
        let status = fs::symlink_metadata(&source).expect("stats");
        if !status.is_file() {
            continue;
        }
        let copy = to.join(name);
        fs::create_dir_all(copy.parent().expect("a parent")).expect("made");
        fs::copy(&source, &copy).expect("copied");
    }
}

/// A tree that holds the declarations but no crate source exits 1 with a report that
/// credits nothing and refuses each listed file as one the kernel package does not include.
#[test]
fn the_command_exits_1_and_prints_the_refusing_report() {
    let top = top();
    let scratch = Scratch::new("refusing");
    copy_tracked(&top, "verification", &scratch.0);
    let run = tool(&scratch.0, &["check"], &scratch.0);
    assert_eq!(
        run.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let report =
        json::parse(&String::from_utf8(run.stdout).expect("UTF-8")).expect("one JSON report");
    let Value::Object(report) = report else {
        panic!("the report is an object");
    };
    assert_eq!(report.get("credited"), Some(&Value::Bool(false)));
    let expected = json::parse(
        r#"{"refusal": "scope file", "message": "crates/kestrike/src/storage/fill.rs is listed and the kernel package includes no production file there"}"#,
    )
    .expect("parses");
    let Some(Value::Array(refusals)) = report.get("refusals") else {
        panic!("the report lists its refusals");
    };
    assert!(refusals.contains(&expected), "{refusals:?}");
}

/// A report written past the soft file size limit fails with `EFBIG` and exits 120: the tool ignores
/// SIGXFSZ, so the limit ends no process. The tool starts with SIGXFSZ at its default action and unblocked,
/// and the limit lowers the soft bound alone.
#[test]
fn a_report_past_the_file_size_limit_exits_120() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    let top = top();
    let scratch = Scratch::new("check-fsize");
    let sink = fs::File::create(scratch.0.join("out")).expect("made");
    let mut command = Command::new(super::BINARY);
    command
        .arg(&top)
        .args(["weaken-orderings", "check"])
        .current_dir(&scratch.0)
        .stdout(sink);
    // SAFETY: the hook runs in the forked child before `exec` and calls only `signal`, `sigemptyset`,
    // `sigaddset`, `sigprocmask`, `getrlimit` and `setrlimit`, which are async-signal-safe, on local
    // values that outlive the calls.
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGXFSZ, libc::SIG_DFL);
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGXFSZ);
            libc::sigprocmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
            let mut limit: libc::rlimit = std::mem::zeroed();
            if libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            limit.rlim_cur = limit.rlim_max.min(100);
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let status = command.status().expect("the binary starts");
    assert_eq!(status.signal(), None, "{status:?}");
    assert_eq!(status.code(), Some(120));
    assert!(fs::metadata(scratch.0.join("out")).expect("stats").len() <= 100);
}

/// The walk of the crate's sources holds one directory open at a time, so a chain of 100
/// directories fits within the child's descriptor limit. The hook computes the soft
/// `RLIMIT_NOFILE` it installs, the smaller of 64 and the hard limit, and requests `FD_CLOEXEC`
/// for the descriptor numbers from 3 up to that limit, the numbers the child can allocate below
/// it. Descriptors that `fcntl` successfully marks close at `exec`. The hook then sets the soft
/// limit in the
/// child alone. The leaf holds a `macro` item, and the report's `stop` names it at the chain's
/// end. In the control one directory stands in the chain's place.
#[test]
fn the_check_walks_a_chain_of_directories_under_a_low_open_file_limit() {
    use std::os::unix::process::CommandExt;
    let top = top();
    for depth in [100, 1] {
        let scratch = Scratch::new("check-nofile");
        copy_tracked(&top, "verification", &scratch.0);
        let mut deep = scratch.0.join("crates/kestrike/src");
        let mut place = String::from("crates/kestrike/src");
        for _ in 0..depth {
            deep.push("d");
            place.push_str("/d");
        }
        fs::create_dir_all(&deep).expect("made");
        fs::write(deep.join("leaf.rs"), "macro leaf() {}\n").expect("written");
        let mut command = Command::new(super::BINARY);
        command
            .arg(&scratch.0)
            .args(["weaken-orderings", "check"])
            .current_dir(&scratch.0);
        // SAFETY: the hook runs in the forked child before `exec`. It passes a local `rlimit` to
        // `getrlimit` and `setrlimit`, calls `fcntl` with integer arguments, and calls
        // `last_os_error` if `getrlimit` or `setrlimit` fails.
        unsafe {
            command.pre_exec(|| {
                let mut limit: libc::rlimit = std::mem::zeroed();
                if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                limit.rlim_cur = limit.rlim_max.min(64);
                let below = libc::c_int::try_from(limit.rlim_cur).unwrap_or(libc::c_int::MAX);
                for descriptor in 3..below {
                    libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC);
                }
                if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let run = command.output().expect("the binary starts");
        let printed = String::from_utf8(run.stdout).expect("UTF-8");
        assert_eq!(run.status.code(), Some(1), "depth {depth}: {printed}");
        let Value::Object(report) = json::parse(&printed).expect("one JSON report") else {
            panic!("the report is an object");
        };
        assert_eq!(report.get("error"), None, "depth {depth}");
        assert_eq!(report.get("credited"), Some(&Value::Bool(false)));
        let line = format!(
            "{place}/leaf.rs:1: a `macro` item; no file is excluded, and each file the \
             declarations would exclude counts as production"
        );
        let Some(Value::String(stop)) = report.get("stop") else {
            panic!("depth {depth}: the report holds the stop's line: {printed}");
        };
        assert_eq!(stop.to_string(), line, "depth {depth}");
    }
}

/// The help written to a standard output that refuses every write exits 120.
#[test]
fn a_help_that_standard_output_refuses_exits_120() {
    let top = top();
    let scratch = Scratch::new("help-full");
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("opens");
    let status = Command::new(super::BINARY)
        .arg(&top)
        .args(["weaken-orderings", "--help"])
        .current_dir(&scratch.0)
        .stdout(full)
        .status()
        .expect("the binary starts");
    assert_eq!(status.code(), Some(120));
}

/// A macro containing `mod` in an unscoped crate source stops all exclusions: the report records
/// the full stop line, sets `excluded` to `[]`, and refuses each file the control excludes as a
/// production file that `files` lacks, so the exit is 1. In the control the same file holds a
/// function, the report has no `stop` member and the exit is 0.
#[test]
fn the_command_reports_the_stop_for_a_construct_in_a_file_no_row_scopes() {
    let fixture = Fixture::new("check-stop");
    let file = "crates/kestrike/src/planted_stop.rs";
    let checked = |text: &str| {
        replace_entry(&fixture.repo, file, text.as_bytes());
        let run = tool(&fixture.repo, &["check"], &fixture.repo);
        let printed = String::from_utf8(run.stdout).expect("UTF-8");
        let Value::Object(report) = json::parse(&printed).expect("one JSON report") else {
            panic!("the report is an object");
        };
        (run.status.code(), report, printed)
    };
    let (code, control, printed) = checked("fn made() {}\n");
    assert_eq!(code, Some(0), "{printed}");
    assert_eq!(control.get("stop"), None, "{printed}");
    let Some(Value::Array(excluded)) = control.get("excluded") else {
        panic!("the report lists the excluded files: {printed}");
    };
    assert!(!excluded.is_empty(), "{printed}");
    let lacked: Vec<Value> = excluded
        .iter()
        .map(|file| {
            let Value::String(file) = file else {
                panic!("an excluded file is a text: {printed}");
            };
            let refusal = format!(
                r#"{{"refusal": "scope file", "message": "{file} is a production file the kernel package includes and files lacks"}}"#
            );
            json::parse(&refusal).expect("JSON")
        })
        .collect();

    let (code, stopped, printed) = checked("make! { mod live; }\n");
    assert_eq!(code, Some(1), "{printed}");
    let line = format!(
        "{file}:1: a macro whose tokens hold `mod` or a path attribute; no file is excluded, and \
         each file the declarations would exclude counts as production"
    );
    let Some(Value::String(stop)) = stopped.get("stop") else {
        panic!("the report holds the stop's line: {printed}");
    };
    assert_eq!(stop.to_string(), line, "{printed}");
    assert_eq!(
        stopped.get("excluded"),
        Some(&Value::Array(Vec::new())),
        "{printed}"
    );
    assert_eq!(
        stopped.get("refusals"),
        Some(&Value::Array(lacked)),
        "{printed}"
    );
}

/// `check` on a clone whose tracked content names a file outside the clone, or a GenMC case that is no
/// one plain file-name component, exits 2 and prints a report of one member, `error`, with the
/// refusal's sentence: a crate source and a file of the kernel package that are links out of the clone,
/// a declared package that climbs out, and a declared case name with path parts. The clone as cloned
/// exits 0.
#[test]
fn tracked_content_that_leaves_the_clone_exits_2_with_one_sentence() {
    use std::os::unix::fs::symlink;

    use kestrike_tools::orderings::check::GENMC;

    use super::fixture::{Fixture, checked_parents, get, read_json, replace_entry, restore_entry};

    let fixture = Fixture::new("check-outside");
    let outside = fixture.base.join("outside.rs");
    fs::write(&outside, b"\xff\n").expect("written");
    let error = |label: &str| {
        let run = tool(&fixture.repo, &["check"], &fixture.base);
        let printed = String::from_utf8(run.stdout).expect("UTF-8");
        assert_eq!(run.status.code(), Some(2), "{label}: {printed}");
        let Value::Object(report) = json::parse(&printed).expect("one JSON report") else {
            panic!("{label}: the report is an object");
        };
        assert_eq!(report.len(), 1, "{label}: {printed}");
        match report.get("error") {
            Some(Value::String(error)) => error.to_string(),
            _ => panic!("{label}: {printed}"),
        }
    };
    let run = tool(&fixture.repo, &["check"], &fixture.base);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stdout)
    );
    let declared = read_json(&fixture.repo.join(GENMC));
    let package = match get(&declared, "package") {
        Value::String(package) => package.to_string(),
        _ => panic!("the declaration names its package"),
    };
    for link in [
        "crates/kestrike/src/linked.rs".to_owned(),
        format!("{package}/src/linked.rs"),
    ] {
        checked_parents(&fixture.repo, &link);
        symlink(&outside, fixture.repo.join(&link)).expect("linked");
        assert_eq!(
            error(&link),
            format!("a path outside the checkout: {link} leaves the checkout through a link")
        );
        fs::remove_file(fixture.repo.join(&link)).expect("removed");
    }
    let planted = |change: &dyn Fn(&mut kestrike_tools::json::Object)| {
        let mut declared = declared.clone();
        let Value::Object(object) = &mut declared else {
            panic!("the declaration is an object");
        };
        change(object);
        replace_entry(&fixture.repo, GENMC, json::line(&declared).as_bytes());
    };
    planted(&|declared| {
        declared.insert("package", Value::String("../outside".into()));
    });
    assert_eq!(
        error("the package"),
        "a path outside the checkout: the GenMC declaration's package '../outside' holds a .. \
         component"
    );
    planted(&|declared| {
        let Some(Value::Object(cases)) = declared.get_mut("cases") else {
            panic!("the declaration holds cases");
        };
        let case = cases.get("sb_sc").expect("the case is declared").clone();
        cases.insert("join/../../zq-outside", case);
    });
    assert_eq!(
        error("the case name"),
        "unreadable catalog or declaration: the GenMC declaration names the case \
         'join/../../zq-outside', and a case name is a lowercase ASCII letter followed by lowercase \
         ASCII letters, digits, _ or -"
    );
    restore_entry(&fixture.repo, GENMC);
    let run = tool(&fixture.repo, &["check"], &fixture.base);
    assert_eq!(run.status.code(), Some(0));
}

#[test]
fn the_command_refuses_a_scoped_file_with_a_lone_carriage_return_beside_its_crlf_control() {
    let fixture = Fixture::new("check-lone-return");
    let file = &scoped_files(&fixture.repo)[0];
    let committed = String::from_utf8(head_bytes(&fixture.repo, file)).expect("UTF-8");
    let checked = |bytes: &str| {
        replace_entry(&fixture.repo, file, bytes.as_bytes());
        let run = tool(&fixture.repo, &["check"], &fixture.repo);
        let printed = String::from_utf8(run.stdout).expect("UTF-8");
        (run.status.code(), printed, run.stderr)
    };
    let expected = checked(&committed);
    assert_eq!(expected.0, Some(0), "{expected:?}");
    let (code, printed, _) = checked(&format!("{committed}\r"));
    assert_eq!(code, Some(1), "{printed}");
    let report = json::parse(&printed).expect("one JSON report");
    let line = committed.matches('\n').count() + 1;
    let refusal = format!(
        r#"{{"refusal": "scope file", "message": "{file}:{line}: a carriage return with no line feed behind it"}}"#
    );
    let refusal = json::parse(&refusal).expect("JSON");
    let Value::Object(report) = report else {
        panic!("the report is an object");
    };
    let Some(Value::Array(refusals)) = report.get("refusals") else {
        panic!("the report lists its refusals");
    };
    let (own, others): (Vec<&Value>, Vec<&Value>) =
        refusals.iter().partition(|found| **found == refusal);
    assert_eq!(own.len(), 1, "{printed}");
    let lacked = " is a production file the kernel package includes and files lacks";
    for other in others {
        assert!(json::dump(other).contains(lacked), "{printed}");
    }
    let Some(Value::String(stop)) = report.get("stop") else {
        panic!("the report holds the stop's line: {printed}");
    };
    let place = format!("{file}:{line}: a source that holds a carriage return");
    assert!(stop.to_string().starts_with(&place), "{printed}");
    assert_eq!(checked(&committed.replace('\n', "\r\n")), expected);
}
