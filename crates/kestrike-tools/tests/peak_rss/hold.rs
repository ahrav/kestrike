//! Held starts and probes run in the runner's and the prober's role processes, so every Landlock
//! domain belongs to a process of its own.

use super::*;
use kestrike_tools::peak_rss::{Tried, try_create};
use std::{
    ffi::{CString, OsStr},
    os::unix::{
        ffi::OsStringExt,
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    },
    time::Instant,
};

/// `landlock_refusal` returns `None` for a Landlock ABI of 3 or more, and otherwise the line that
/// names the ABI or the error of the version query.
pub(super) fn landlock_refusal() -> Option<String> {
    // SAFETY: a null attribute with size 0 and flag 1 asks the kernel for its Landlock ABI version.
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            0 as libc::c_long,
            0 as libc::c_long,
            1 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
        )
    };
    match abi {
        3.. => None,
        0.. => Some(format!("Landlock ABI {abi} handles no truncation")),
        _ => Some(format!(
            "landlock_create_ruleset: {}",
            std::io::Error::last_os_error()
        )),
    }
}

macro_rules! domain_or_skip {
    () => {
        if let Some(refusal) = landlock_refusal() {
            eprintln!(
                "skipped: this kernel offers no Landlock domain that holds a directory: {refusal}"
            );
            return;
        }
        if let Some(above) = unlisted_ancestor() {
            eprintln!(
                "skipped: the hold lists {}, which this user cannot list",
                above.display()
            );
            return;
        }
    };
}

/// `unlisted_ancestor` searches from the physical scratch root upward, returning the first directory
/// that `read_dir` refuses; each case's hold lists those directories.
pub(super) fn unlisted_ancestor() -> Option<std::path::PathBuf> {
    let root = fs::canonicalize(crate::scratch_support::scratch_root()).unwrap();
    root.ancestors()
        .find(|above| fs::read_dir(above).is_err())
        .map(Path::to_path_buf)
}

/// `roles` stands beside `base`, which holds `evidence` to hold, `tmp` for `TMPDIR` and `linked`,
/// a link to `base`.
struct Tree {
    roles: Scratch,
    _base: Scratch,
    base: std::path::PathBuf,
    evidence: std::path::PathBuf,
    beside: std::path::PathBuf,
    linked: std::path::PathBuf,
}

fn tree() -> Tree {
    let roles = files();
    let scratch = Scratch::new("peak-held");
    let base = fs::canonicalize(&scratch.0).unwrap();
    let made = |name: &str| {
        let path = base.join(name);
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        path
    };
    let (evidence, beside) = (made("evidence"), made("tmp"));
    symlink(&base, base.join("linked")).unwrap();
    Tree {
        roles,
        _base: scratch,
        linked: base.join("linked/evidence"),
        base,
        evidence,
        beside,
    }
}

impl Tree {
    fn started(&self, role: &str, args: &[&OsStr], vars: &[(&str, &OsStr)]) -> Output {
        let mut cmd = launcher(&self.roles.0, self.roles.0.join(role));
        cmd.env("PATH", &self.roles.0)
            .args(args)
            .env("TMPDIR", &self.beside);
        for (name, value) in vars {
            cmd.env(name, value);
        }
        run(cmd)
    }

    fn holds(&self, directory: &OsStr, vars: &[(&str, &OsStr)]) -> Output {
        self.started("runner", &["holds".as_ref(), directory], vars)
    }

    fn entries(&self) -> Vec<std::ffi::OsString> {
        let mut names: Vec<_> = fs::read_dir(&self.evidence)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    }
}

type Var<'a> = (&'a str, &'a OsStr);

fn ended(out: &Output, code: i32, stderr: &[u8]) {
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    assert_eq!(out.stdout, b"", "{out:?}");
    assert_eq!(out.stderr, stderr, "{out:?}");
}

fn refused(directory: &Path, reason: &str) -> Vec<u8> {
    let mut line = b"peak-rss: no Landlock domain holds ".to_vec();
    line.extend_from_slice(directory.as_os_str().as_bytes());
    line.extend_from_slice(format!(": {reason}\n").as_bytes());
    line
}

fn os(path: &Path) -> &OsStr {
    path.as_os_str()
}

/// `holds` answers 0 for a directory named by its physical path with `TMPDIR` beside it and a home
/// above it, and 1 with the reason for a link in the path, a `TMPDIR` above, equal to or below the
/// directory, and a `HOME` equal to or below it. The held directory stays empty after each row. An
/// entry at `peak-rss.holds` keeps its status, as each probe names a file of its own. Where `run`
/// refuses the hold, it exits before it starts the binary or writes a row; where it builds the hold,
/// `run` returns the binary's exit status and writes its row.
#[test]
fn the_peak_runner_holds_no_directory_that_would_not_stay_held_and_starts_no_binary_it_cannot_hold()
{
    domain_or_skip!();
    let t = tree();
    let (base, evidence) = (t.base.clone(), t.evidence.clone());
    let physical = format!(
        "the path is not the directory's physical path, {}",
        evidence.display()
    );
    let through_a_link = refused(&t.linked, &physical);
    let place = |kind: &str, at: &Path, how: &str| {
        let reason = format!(
            "the {kind} directory {} is {how} it, where a held process makes no entry",
            at.display()
        );
        refused(&evidence, &reason)
    };
    let (temporary, home) = (evidence.join("temporary"), evidence.join("home"));
    let rows: [(&Path, &[Var], i32, Vec<u8>); 8] = [
        (&evidence, &[], 0, Vec::new()),
        (&evidence, &[("HOME", os(&base))], 0, Vec::new()),
        (&t.linked, &[], 1, through_a_link.clone()),
        (
            &evidence,
            &[("TMPDIR", os(&base))],
            1,
            place("temporary", &base, "above"),
        ),
        (
            &evidence,
            &[("TMPDIR", os(&evidence))],
            1,
            place("temporary", &evidence, "in"),
        ),
        (
            &evidence,
            &[("TMPDIR", os(&temporary))],
            1,
            place("temporary", &temporary, "in"),
        ),
        (
            &evidence,
            &[("HOME", os(&evidence))],
            1,
            place("home", &evidence, "in"),
        ),
        (
            &evidence,
            &[("HOME", os(&home))],
            1,
            place("home", &home, "in"),
        ),
    ];
    for (directory, vars, code, stderr) in rows {
        ended(&t.holds(os(directory), vars), code, &stderr);
        assert_eq!(t.entries(), Vec::<std::ffi::OsString>::new());
    }
    let taken = evidence.join("peak-rss.holds");
    let mut tried = Vec::new();
    let making: [&dyn Fn(); 2] = [&|| fs::write(&taken, b"as it was\n").unwrap(), &|| {
        fs::DirBuilder::new().mode(0o700).create(&taken).unwrap()
    }];
    for make in making {
        make();
        let before = fs::symlink_metadata(&taken).unwrap();
        let out = t.started(
            "prober",
            &[os(&evidence), "10".as_ref(), "record".as_ref()],
            &[],
        );
        assert_eq!(
            (out.status.code(), &*out.stderr),
            (Some(0), &b""[..]),
            "{out:?}"
        );
        tried.push(out.stdout);
        assert_eq!(t.entries(), ["peak-rss.holds"]);
        let after = fs::symlink_metadata(&taken).unwrap();
        let status = |m: &fs::Metadata| (m.ino(), m.mode(), m.size(), m.mtime(), m.mtime_nsec());
        assert_eq!(status(&after), status(&before));
        if after.is_file() {
            assert_eq!(fs::read(&taken).unwrap(), b"as it was\n");
            fs::remove_file(&taken).unwrap();
        } else {
            fs::remove_dir(&taken).unwrap();
        }
    }
    for name in &tried {
        let name = name.strip_suffix(b"\0").unwrap();
        let digits = name
            .strip_prefix(evidence.join("peak-rss.holds.").as_os_str().as_bytes())
            .unwrap();
        assert!(
            digits.len() == 32
                && digits
                    .iter()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
    }
    assert_ne!(tried[0], tried[1], "each call names a file of its own");
    let (started, record) = (t.beside.join("started"), evidence.join("peak-rss.txt"));
    let binary = base.join("kestrike-0123abcd");
    executable(
        &binary,
        &format!("#!/bin/sh\n: > {}\nexit 3\n", shell_word(&started)),
    );
    for (directory, code, stderr) in [(&t.linked, 1, through_a_link), (&evidence, 3, Vec::new())] {
        let vars = [
            ("PEAK_RSS_RECORD", os(&record)),
            ("PEAK_RSS_HOLD", os(directory)),
        ];
        ended(
            &t.started("runner", &["run".as_ref(), os(&binary)], &vars),
            code,
            &stderr,
        );
        assert_eq!(
            started.exists(),
            code == 3,
            "a binary that is not held does not start"
        );
        assert_eq!(record.exists(), code == 3);
    }
    let rows = fs::read_to_string(&record).unwrap();
    let (name, rest) = rows.split_once('\t').unwrap();
    let (end, peak) = rest.split_once('\t').unwrap();
    assert_eq!((name, end), ("kestrike-0123abcd", "exit 3"));
    assert!(
        peak.strip_suffix('\n').unwrap().parse::<u64>().is_ok(),
        "{rows}"
    );
}

/// After the one-second bound the prober kills and reaps its child, names the held directory and
/// the bound on standard error, and exits 1, for a step that pauses and for one that stops traced
/// by the prober. The traced child remains alive while stopped.
#[test]
fn a_trying_step_that_does_not_end_is_killed_at_its_bound() {
    domain_or_skip!();
    let t = tree();
    for step in ["pause", "traced"] {
        let at = Instant::now();
        let args = [os(&t.evidence), "1".as_ref(), step.as_ref()];
        let out = t.started("prober", &args, &[]);
        let spent = at.elapsed();
        let mut line = b"peak-rss: a process started with ".to_vec();
        line.extend_from_slice(t.evidence.as_os_str().as_bytes());
        line.extend_from_slice(b" held did not end in 1 seconds\n");
        ended(&out, 1, &line);
        assert!(spent >= Duration::from_secs(1), "{spent:?}");
        // The 9 s limit leaves the role's start and the hold's build 8 s, and fails a probe that
        // waits its 10 s default.
        assert!(spent < Duration::from_secs(9), "{spent:?}");
        assert_eq!(t.entries(), Vec::<std::ffi::OsString>::new());
    }
}

/// A step that made its file ends the probe with exit 1 and the line that names the held directory;
/// a step that exits 7 and one that SIGKILL ends give exit 1 and no line. In the test's own process,
/// with no domain, `try_create` makes and removes a file at a fresh name and fails with `EEXIST` at
/// a taken one.
#[test]
fn a_step_that_makes_its_file_or_ends_otherwise_answers_1() {
    domain_or_skip!();
    let t = tree();
    let mut line = b"peak-rss: a process started with ".to_vec();
    line.extend_from_slice(t.evidence.as_os_str().as_bytes());
    line.extend_from_slice(b" held made a file in it\n");
    for (step, stderr) in [("made", line), ("code", Vec::new()), ("killed", Vec::new())] {
        let args = [os(&t.evidence), "10".as_ref(), step.as_ref()];
        ended(&t.started("prober", &args, &[]), 1, &stderr);
        assert_eq!(t.entries(), Vec::<std::ffi::OsString>::new());
    }
    let fresh = CString::new(t.beside.join("fresh").into_os_string().into_vec()).unwrap();
    assert_eq!(try_create(&fresh), Tried::Made);
    assert!(!t.beside.join("fresh").exists());
    fs::write(t.beside.join("taken"), b"").unwrap();
    let taken = CString::new(t.beside.join("taken").into_os_string().into_vec()).unwrap();
    assert_eq!(try_create(&taken), Tried::Failed(libc::EEXIST));
}

/// `landlock_restrict_self` rejects a seventeenth domain with `Argument list too long`, and the
/// runner exits 1 before the binary creates its marker or the runner records a row.
#[test]
fn sixteen_stacked_domains_refuse_the_hold_before_the_binary_starts() {
    domain_or_skip!();
    for filled in [true, false] {
        let t = tree();
        let (started, record) = (t.beside.join("started"), t.beside.join("peak-rss.txt"));
        let binary = t.base.join("probe");
        executable(
            &binary,
            &format!("#!/bin/sh\n: > {}\n", shell_word(&started)),
        );
        let mut vars = vec![
            ("PEAK_RSS_RECORD", os(&record)),
            ("PEAK_RSS_HOLD", os(&t.evidence)),
        ];
        if filled {
            vars.push(("FILL_LANDLOCK", "1".as_ref()));
        }
        let out = t.started("runner", &["run".as_ref(), os(&binary)], &vars);
        if filled {
            let reason = "landlock_restrict_self: Argument list too long";
            ended(&out, 1, &refused(&t.evidence, reason));
        } else {
            ended(&out, 0, b"");
        }
        assert_eq!((started.exists(), record.exists()), (!filled, !filled));
    }
}

/// Inside the held directory the hold denies a new file, an open for writing, a truncation, a hard
/// link, a rename, an unlink, a new directory, the removal of an empty one and a symbolic link, and
/// it denies the rename of the held directory itself.
#[test]
fn a_held_binary_changes_nothing_under_the_directory_and_makes_a_file_beside_it() {
    domain_or_skip!();
    for held in [true, false] {
        let t = tree();
        let kept = t.evidence.join("kept");
        fs::write(&kept, b"kept\n").unwrap();
        fs::write(t.evidence.join("gone"), b"").unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(t.evidence.join("empty"))
            .unwrap();
        let standing = t.base.join("standing");
        fs::write(&standing, b"standing\n").unwrap();
        let hold = if held { os(&t.evidence) } else { "".as_ref() };
        let changer = t.roles.0.join("changer");
        let args = [
            "run".as_ref(),
            os(&changer),
            os(&t.evidence),
            os(&t.beside),
            os(&standing),
        ];
        let out = t.started("runner", &args, &[("PEAK_RSS_HOLD", hold)]);
        assert_eq!(
            (out.status.code(), &*out.stderr),
            (Some(0), &b""[..]),
            "{out:?}"
        );
        let answer = if held { "permission denied" } else { "ok" };
        let inside = [
            "create",
            "write",
            "truncate",
            "link",
            "rename",
            "unlink",
            "mkdir",
            "rmdir",
            "symlink",
            "rename held",
        ];
        let expected: String = inside
            .iter()
            .map(|change| format!("{change}: {answer}\n"))
            .chain(["beside", "write standing", "truncate standing"].map(|c| format!("{c}: ok\n")))
            .collect();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
        let left = if held {
            ["empty", "gone", "kept"].as_slice()
        } else {
            &["dir", "hard", "link", "moved", "new"]
        };
        assert_eq!(t.entries(), left);
        if held {
            assert_eq!(fs::read(&kept).unwrap(), b"kept\n");
        }
        assert!(t.beside.join("made").is_file());
        assert_eq!(fs::read(&standing).unwrap(), b"");
    }
}

/// A held binary starts with descriptors 0, 1 and 2 alone and with `NoNewPrivs` set. The control
/// arm's shell opens descriptor 9 and lists it in `/proc/$$/fd`, and the unheld binary starts with
/// the `NoNewPrivs` of the test's own thread.
#[test]
fn a_held_binary_holds_no_descriptor_of_the_hold_and_starts_with_no_new_privs() {
    domain_or_skip!();
    let t = tree();
    let observe = |hold: &OsStr, words: &[&str]| {
        let mut args: Vec<&OsStr> = vec!["run".as_ref()];
        args.extend(words.iter().map(OsStr::new));
        let out = t.started("runner", &args, &[("PEAK_RSS_HOLD", hold)]);
        assert_eq!(
            (out.status.code(), &*out.stderr),
            (Some(0), &b""[..]),
            "{out:?}"
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let listing = ["/bin/sh", "-c", "/bin/ls -1 /proc/$$/fd; :"];
    assert_eq!(observe(os(&t.evidence), &listing), "0\n1\n2\n");
    let mut planted = Command::new("/bin/sh");
    planted.args(["-c", "exec 9</dev/null; /bin/ls -1 /proc/$$/fd; :"]);
    let direct = run(planted);
    assert!(
        String::from_utf8(direct.stdout)
            .unwrap()
            .lines()
            .any(|fd| fd == "9")
    );
    let own = fs::read_to_string("/proc/thread-self/status").unwrap();
    let own = own
        .lines()
        .find_map(|line| line.strip_prefix("NoNewPrivs:"))
        .map(str::trim)
        .unwrap()
        .to_owned();
    if own == "1" {
        eprintln!(
            "the unheld arm cannot show that the hold sets NoNewPrivs: this thread has it set"
        );
    }
    for (hold, flag) in [(os(&t.evidence), "1"), ("".as_ref(), own.as_str())] {
        let status = observe(hold, &["/bin/cat", "/proc/self/status"]);
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix("NoNewPrivs:"));
        assert_eq!(line.map(str::trim), Some(flag), "{status}");
    }
}

/// `holds` rejects a relative or empty path, a trailing slash and a `..` component, each spelled
/// apart from its physical path, and `/`, which holds `TMPDIR`. For a missing directory or a regular
/// file, `holds` exits 1 and gives the OS error and the path it tried on one standard error line. It
/// reads an unset or empty `TMPDIR` as `/tmp`, so it refuses a directory directly below `/tmp`, and
/// holds the directory under an empty `HOME`. It reads `TMPDIR` and `HOME` through their physical
/// paths. It holds a directory whose name holds the byte 0xFF and writes that byte in a refusal of
/// it. For a user other than root it names an ancestor that user cannot list, and an entry beside the
/// path that it cannot open.
#[test]
fn each_state_of_the_directory_and_its_variables_has_its_answer() {
    domain_or_skip!();
    let t = tree();
    let (base, evidence) = (&t.base, &t.evidence);
    let roles = fs::canonicalize(&t.roles.0).unwrap();
    let physical = |at: &Path| {
        format!(
            "the path is not the directory's physical path, {}",
            at.display()
        )
    };
    let in_it = format!(
        "the temporary directory {} is in it, where a held process makes no entry",
        t.beside.display()
    );
    let slashed = format!("{}/", evidence.display());
    let parent = format!("{}/../evidence", evidence.display());
    for (directory, reason) in [
        ("evidence", physical(&roles.join("evidence"))),
        ("", physical(&roles)),
        (slashed.as_str(), physical(evidence)),
        (parent.as_str(), physical(evidence)),
        ("/", in_it),
    ] {
        let out = t.holds(directory.as_ref(), &[]);
        ended(&out, 1, &refused(Path::new(directory), &reason));
    }
    fs::write(base.join("file"), b"").unwrap();
    for (name, text) in [
        ("absent", "No such file or directory"),
        ("file", "Not a directory"),
    ] {
        let directory = base.join(name);
        let out = t.holds(os(&directory), &[]);
        assert_eq!(
            (out.status.code(), &*out.stdout),
            (Some(1), &b""[..]),
            "{out:?}"
        );
        let line = String::from_utf8(out.stderr).unwrap();
        let head = format!("peak-rss: {text}: '{}/peak-rss.holds.", directory.display());
        let digits = line
            .strip_prefix(&head)
            .and_then(|rest| rest.strip_suffix("'\n"));
        assert_eq!(digits.map(str::len), Some(32), "{line}");
    }
    let tmp = fs::canonicalize("/tmp").unwrap();
    let above = format!(
        "the temporary directory {} is above it, where a held process makes no entry",
        tmp.display()
    );
    let slash_tmp = if evidence.starts_with(&tmp) {
        refused(evidence, &above)
    } else {
        Vec::new()
    };
    let code = if slash_tmp.is_empty() { 0 } else { 1 };
    let mut unset = launcher(&t.roles.0, t.roles.0.join("runner"));
    unset.arg("holds").arg(evidence);
    ended(&run(unset), code, &slash_tmp);
    ended(
        &t.holds(os(evidence), &[("TMPDIR", "".as_ref())]),
        code,
        &slash_tmp,
    );
    ended(&t.holds(os(evidence), &[("HOME", "".as_ref())]), 0, b"");
    let absent = tmp.join(format!("peak-rss-absent-{}", std::process::id()));
    assert!(!absent.exists());
    let under_tmp = format!(
        "the temporary directory {} is above it, where a held process makes no entry",
        tmp.display()
    );
    let mut unset = launcher(&t.roles.0, t.roles.0.join("runner"));
    unset.arg("holds").arg(&absent);
    ended(&run(unset), 1, &refused(&absent, &under_tmp));
    let empty = [("TMPDIR", "".as_ref())];
    ended(
        &t.holds(os(&absent), &empty),
        1,
        &refused(&absent, &under_tmp),
    );
    let linked_base = base.join("linked");
    let base_above = format!(
        "the temporary directory {} is above it, where a held process makes no entry",
        base.display()
    );
    let through = [("TMPDIR", os(&linked_base))];
    ended(
        &t.holds(os(evidence), &through),
        1,
        &refused(evidence, &base_above),
    );
    let home_in = format!(
        "the home directory {} is in it, where a held process makes no entry",
        evidence.display()
    );
    let home = [("HOME", os(&t.linked))];
    ended(
        &t.holds(os(evidence), &home),
        1,
        &refused(evidence, &home_in),
    );
    let odd = base.join(OsStr::from_bytes(b"odd\xff"));
    fs::DirBuilder::new().mode(0o700).create(&odd).unwrap();
    ended(&t.holds(os(&odd), &[]), 0, b"");
    let mut odd_in = b"the temporary directory ".to_vec();
    odd_in.extend_from_slice(odd.as_os_str().as_bytes());
    odd_in.extend_from_slice(b" is in it, where a held process makes no entry");
    let mut odd_line = b"peak-rss: no Landlock domain holds ".to_vec();
    odd_line.extend_from_slice(odd.as_os_str().as_bytes());
    odd_line.extend_from_slice(b": ");
    odd_line.extend_from_slice(&odd_in);
    odd_line.push(b'\n');
    ended(&t.holds(os(&odd), &[("TMPDIR", os(&odd))]), 1, &odd_line);
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } != 0 {
        let locked = base.join("locked");
        fs::DirBuilder::new().mode(0o700).create(&locked).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(locked.join("evidence"))
            .unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o300)).unwrap();
        let out = t.holds(os(&locked.join("evidence")), &[]);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let reason = format!("Permission denied: '{}'", locked.display());
        ended(&out, 1, &refused(&locked.join("evidence"), &reason));
        let shut = base.join("shut");
        fs::DirBuilder::new().mode(0o700).create(&shut).unwrap();
        for name in ["evidence", "other"] {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(shut.join(name))
                .unwrap();
        }
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o600)).unwrap();
        let out = t.holds(os(&shut.join("evidence")), &[]);
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
        ended(
            &out,
            1,
            &refused(&shut.join("evidence"), "Permission denied: 'other'"),
        );
    }
    assert_eq!(t.entries(), Vec::<std::ffi::OsString>::new());
}
