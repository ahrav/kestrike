//! A case's fixture: a scratch directory of its own under `CARGO_TARGET_TMPDIR`, mode 0700, holding the
//! stand-ins' state and the directory of their starts, a repository with a base and a head commit, and
//! the temporary directory the run gets as `TMPDIR`. The run is this test executable started again in
//! the role [`role`], with the fixture's environment, which removes the caller's `GIT_`, `GITHUB_` and
//! `CARGO_` variables and points Git's system and global configuration at nothing and a file of the
//! fixture.
//! [`Fixture::hashed`] also drops each inherited variable whose name starts with `RED_GREEN_`. Fixture
//! Git defaults to the files ref store and uses a `HOME` inside the scratch directory. The fixture
//! gives `git init` an explicit object format, branch and empty template setting. Its `PATH` is
//! [`anchored_path`](crate::main_ref_support::anchored_path), so the fixture's setup, the tool and the
//! stand-ins find one `git` from every directory where each entry has an absolute form that `PATH`
//! can hold. `PATH` treats a colon as an entry separator even when a directory name holds one, so
//! such an entry stays relative.

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::process::INTERRUPT;
use kestrike_tools::red_green::run::{Facts, run_with};
use kestrike_tools::temp_dir::{TempDirError, make_temp_dir};

pub use crate::pre_push_checks::push::executable;

use super::standins;
#[cfg(target_env = "gnu")]
use super::tracer::Trace;
use crate::process_support::{Pinned, Stat, marker};
use crate::restart::{Start, role_needs_its_token, shell_token, started_by_shell};

pub const TEST: &str = "storage::device::table_tests::a_poll_reports_each_completion_once";
pub const EXPECT: &str = "a poll counts that completion as delivered";
pub const PASSED: &str =
    "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s";
pub const FAILED: &str = "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s";
pub const TWO_LINES: &str = "first payload line\nsecond payload line";
pub const NO_EVIDENCE: &str =
    "left no readable artifact.json or attempt output of its own in the receipt";
/// The arguments that lead each Git step that builds a leg tree.
pub const HOOKLESS: &str = "-c core.hooksPath=/dev/null ";

const ROLE: &str = "RED_GREEN_ROLE";
const ROLE_TEST: &str = "red_green::support::role";
/// The file that holds the role's top and arguments, which libtest would refuse on its command line
/// where they are not UTF-8.
const ARGS: &str = "RED_GREEN_ARGS";
/// The user ID the role's ownership checks judge by, in decimal.
pub const UID: &str = "RED_GREEN_UID";
/// The run directory's name the role gives the run.
pub const RUN_NAME: &str = "RED_GREEN_RUN_NAME";
/// A file to which the role appends, a line each, the parent of each temporary directory it makes.
pub const MADE: &str = "RED_GREEN_MADE";
/// How the role's maker of the temporary directory acts: `fail` fails with the text
/// `no temporary directory`, and `signal` makes the directory, appends its path to the file [`MADE`]
/// names and records SIGTERM.
pub const MAKE_TEMP: &str = "RED_GREEN_MAKE_TEMP";
/// How the role starts a runner: `signal` starts it, appends its process ID to the file [`SPAWNED`]
/// names and records SIGINT and then SIGTERM; `fail` records SIGTERM and fails with the text
/// `spawn failed`; `error` fails with that text alone.
pub const SPAWN: &str = "RED_GREEN_SPAWN";
/// The file to which the role's `signal` start appends the runner's process ID.
pub const SPAWNED: &str = "RED_GREEN_SPAWNED";
/// The marker prefix of a [`Place`] under which the role names the thread that runs the tool to
/// the case and waits for the case's word on its trace of that thread, ahead of the run:
/// [`standins::await_tracer`].
pub const TRACED: &str = "RED_GREEN_TRACED";
/// The program the role's legs start in the place of the built binary.
pub const PROGRAM: &str = "RED_GREEN_PROGRAM";

/// `RECORD` is shell text for a stand-in Git. It appends the call as one line to `git_calls` in the
/// state directory: the subcommand and its operands joined by spaces, after the leading `-C DIR` and
/// `-c NAME=VALUE` options.
pub const RECORD: &str = "(while [ \"$#\" -gt 1 ] && { [ \"$1\" = -C ] || [ \"$1\" = -c ]; }; do \
                          shift 2; done\nprintf '%s\\n' \"$*\" >> \"$FAKE_STATE/git_calls\")\n";

/// The built binary that `scripts/tool.sh` starts.
pub const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// The checkout that holds this test executable's sources, the top a run is given by default.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout resolves")
}

/// The role runs the tool in a process of its own: the file [`ARGS`] names holds the top and the tool's
/// arguments, each ended by a NUL, and the variables [`UID`], [`RUN_NAME`], [`MADE`], [`MAKE_TEMP`],
/// [`SPAWN`], [`TRACED`] and [`PROGRAM`] set its facts. The wrapper hands the caller's standard output over as
/// descriptor 3 while libtest writes its own output to `/dev/null`.
#[test]
fn role() {
    if started_by_shell(ROLE).is_none() {
        return;
    }
    let list = std::env::var_os(ARGS).expect("the role is given its arguments");
    let args: Vec<OsString> = fs::read(&list)
        .unwrap_or_else(|error| panic!("{}: {error}", Path::new(&list).display()))
        .split(|&byte| byte == 0)
        .map(|arg| OsStr::from_bytes(arg).to_os_string())
        .collect();
    let (top, rest) = args.split_first().expect("the role is given the top");
    let uid = std::env::var(UID)
        .map_or_else(|_| me(), |uid| uid.parse().expect("the user ID is decimal"));
    let made = std::env::var_os(MADE);
    let make_temp = std::env::var(MAKE_TEMP).unwrap_or_default();
    let maker = |prefix: &str, parent: &Path| {
        if let Some(log) = &made {
            let mut line = parent.as_os_str().as_bytes().to_vec();
            line.push(b'\n');
            append(Path::new(log), &line);
        }
        if make_temp == "fail" {
            return Err(TempDirError::Random(std::io::Error::other(
                "no temporary directory",
            )));
        }
        let directory = make_temp_dir(prefix, parent)?;
        if make_temp == "signal" {
            if let Some(log) = &made {
                let mut line = directory.as_os_str().as_bytes().to_vec();
                line.push(b'\n');
                append(Path::new(log), &line);
            }
            INTERRUPT.record(libc::SIGTERM);
        }
        Ok(directory)
    };
    let spawn_mode = std::env::var(SPAWN).unwrap_or_default();
    let spawner = |command: &mut Command| match spawn_mode.as_str() {
        "signal" => {
            let child = command.spawn()?;
            if let Some(log) = std::env::var_os(SPAWNED) {
                append(Path::new(&log), format!("{}\n", child.id()).as_bytes());
            }
            INTERRUPT.record(libc::SIGINT);
            INTERRUPT.record(libc::SIGTERM);
            Ok(child)
        }
        "fail" => {
            INTERRUPT.record(libc::SIGTERM);
            Err(std::io::Error::other("spawn failed"))
        }
        "error" => Err(std::io::Error::other("spawn failed")),
        "reaped" => {
            let mut child = command.spawn()?;
            child.wait()?;
            INTERRUPT.record(libc::SIGTERM);
            Ok(child)
        }
        _ => command.spawn(),
    };
    let program = std::env::var_os(PROGRAM).map_or_else(|| PathBuf::from(BINARY), PathBuf::from);
    let facts = Facts {
        uid,
        run_name: std::env::var_os(RUN_NAME),
        make_temp: &maker,
        program: &program,
        spawn: &spawner,
        interrupt: &INTERRUPT,
    };
    // SAFETY: this process claimed the token of its start, so the wrapper of `Fixture::start` started
    // it and opened descriptor 3, which nothing else in the process owns, as the caller's standard
    // output.
    unsafe { restored(3, 1) };
    if let Some(marker) = std::env::var_os(TRACED) {
        standins::await_tracer(Path::new(&marker));
    }
    let code = run_with(Path::new(top), rest, &facts);
    std::process::exit(i32::from(code));
}

/// `restored` puts the descriptor `handed` on the descriptor `own`, which closes what `own` named, and
/// closes `handed`. A role calls it for a stream of its caller that the role's wrapper handed over as
/// `handed`, while libtest wrote its own lines to `/dev/null` on `own`.
///
/// # Safety
///
/// `handed` is an open descriptor above 2 that no `File`, `OwnedFd` or other owner in this process
/// holds, and `own` is this process's standard output or standard error, which the caller means to
/// replace for the whole process.
pub unsafe fn restored(handed: i32, own: i32) {
    // SAFETY: `dup2` takes two integers, and the caller's contract covers both descriptors.
    let put = unsafe { libc::dup2(handed, own) };
    assert_eq!(put, own, "the caller's stream is descriptor {handed}");
    // SAFETY: `close` takes an integer, and by the caller's contract nothing else owns `handed`.
    let closed = unsafe { libc::close(handed) };
    assert_eq!(closed, 0, "descriptor {handed} closes");
}

/// `me` is this process's real user ID.
pub fn me() -> u32 {
    // SAFETY: `getuid` takes no argument and always succeeds.
    unsafe { libc::getuid() }
}

static HOST: std::sync::Once = std::sync::Once::new();

/// `prepare_host` sets, once for the test process, the umask 022, so the fixtures get the same modes
/// under any caller's mask, and the subreaper flag, so a leg process that outlives the run it belongs
/// to becomes this process's zombie and is never reaped by another.
fn prepare_host() {
    HOST.call_once(|| {
        let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
        // SAFETY: `umask` takes an integer and always succeeds; `prctl` with
        // `PR_SET_CHILD_SUBREAPER` reads its four variadic operands as `unsigned long`, which each one
        // is, and touches no memory of the caller.
        let set = unsafe {
            libc::umask(0o022);
            libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused)
        };
        assert_eq!(set, 0, "the test process becomes a subreaper");
    });
}

pub fn append(path: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub fn write(path: &Path, contents: impl AsRef<[u8]>) {
    fs::write(path, contents).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

pub fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

pub fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// `private_dir` makes `path` with mode 0700 whatever the umask.
pub fn private_dir(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    chmod(path, 0o700);
}

pub fn os(bytes: &[u8]) -> &OsStr {
    OsStr::from_bytes(bytes)
}

/// One finished run of the tool: its exit, or the negated signal that ended it, and both streams.
#[derive(Debug)]
pub struct Done {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Done {
    pub fn shown(&self) -> String {
        format!("exit {}\n{}{}", self.code, self.stdout, self.stderr)
    }

    /// `line` is the one line of standard output.
    pub fn line(&self) -> &str {
        let lines: Vec<&str> = self.stdout.lines().collect();
        assert_eq!(lines.len(), 1, "{}", self.shown());
        lines[0]
    }
}

/// The options of one call of the tool. `base`, `head` and `cargo` default to the fixture's own, and an
/// empty value leaves the option out; `carry` names no `--carry` when it is empty.
#[derive(Clone)]
pub struct Call {
    pub extra: Vec<OsString>,
    pub carry: Vec<OsString>,
    pub expect: String,
    pub base: Option<String>,
    pub head: Option<String>,
    pub package: String,
    pub target: String,
    pub cargo: Option<String>,
    pub watchdog: String,
    pub top: Option<PathBuf>,
    pub env: Option<Vec<(OsString, OsString)>>,
    pub cwd: Option<PathBuf>,
    pub input: Vec<u8>,
    pub umask: Option<u32>,
}

impl Default for Call {
    fn default() -> Self {
        Self {
            extra: Vec::new(),
            carry: vec![OsString::from("table_tests.rs")],
            expect: EXPECT.to_owned(),
            base: None,
            head: None,
            package: "kestrike".to_owned(),
            target: "lib".to_owned(),
            cargo: None,
            watchdog: "30".to_owned(),
            top: None,
            env: None,
            cwd: None,
            input: Vec::new(),
            umask: None,
        }
    }
}

pub fn words(words: &[&str]) -> Vec<OsString> {
    words.iter().map(OsString::from).collect()
}

/// The fixture of one case; its scratch directory goes on drop.
pub struct Fixture {
    pub root: PathBuf,
    pub state: PathBuf,
    /// The directory in which each stand-in the fixture lays, and the recorder, claims the token of
    /// its start.
    pub starts: PathBuf,
    pub repo: PathBuf,
    pub tmp: PathBuf,
    pub base: String,
    pub head: String,
    pub env: Vec<(OsString, OsString)>,
    pub status: String,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        opened(&self.root);
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// `opened` gives each directory under `path` its owner's full access, so the removal can list it.
fn opened(path: &Path) {
    let Ok(status) = fs::symlink_metadata(path) else {
        return;
    };
    if !status.is_dir() {
        return;
    }
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            opened(&entry.path());
        }
    }
}

/// `claimed` makes a new directory `PREFIX-PID-N` under `base`, mode 0700, taking the next `N` on each
/// collision, so the fixture removes only the directory it made.
fn claimed(base: &Path, prefix: &str) -> PathBuf {
    loop {
        let scratch = base.join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        match DirBuilder::new().mode(0o700).create(&scratch) {
            Ok(()) => {
                chmod(&scratch, 0o700);
                return scratch;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("{}: {error}", scratch.display()),
        }
    }
}

impl Fixture {
    /// `new` builds the repository: a base of `.gitignore`, `Cargo.toml` and `table.rs`, and a head that
    /// fixes `table.rs` and adds the fix marker, the carried test file and files whose names a pathspec
    /// or a terminal could misread, with `origin/main` at the base. Its object IDs are SHA-1.
    pub fn new() -> Self {
        Self::hashed("sha1")
    }

    /// `hashed` builds the fixture of [`Fixture::new`] in a repository of the object format `format`.
    pub fn hashed(format: &str) -> Self {
        prepare_host();
        let base = crate::scratch_support::scratch_root();
        let root = claimed(base, "red-green")
            .canonicalize()
            .expect("the scratch directory resolves");
        let (state, repo, tmp) = (root.join("state"), root.join("repo"), root.join("tmp"));
        let starts = root.join("standin-starts");
        for directory in [&state, &repo, &tmp, &root.join("home"), &starts] {
            private_dir(directory);
        }
        standins::lay(&state, &starts);
        executable(
            &state.join("rustc"),
            "#!/bin/sh\necho 'rustc 1.99.0 (00000000 2026-01-01)'\n",
        );
        let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.as_bytes();
                !(name.starts_with(b"GIT_")
                    || name.starts_with(b"GITHUB_")
                    || name.starts_with(b"CARGO_")
                    || name.starts_with(b"RED_GREEN_")
                    || name == b"PATH")
            })
            .collect();
        for (name, value) in [
            ("PATH", crate::main_ref_support::anchored_path()),
            ("HOME", root.join("home").into_os_string()),
            ("GIT_DEFAULT_REF_FORMAT", OsString::from("files")),
            ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
            ("GIT_CONFIG_GLOBAL", root.join("global").into_os_string()),
            ("GIT_ATTR_NOSYSTEM", OsString::from("1")),
            ("XDG_CONFIG_HOME", root.join("xdg").into_os_string()),
            ("GIT_CEILING_DIRECTORIES", root.clone().into_os_string()),
            ("GIT_AUTHOR_NAME", OsString::from("t")),
            ("GIT_AUTHOR_EMAIL", OsString::from("t@example.com")),
            ("GIT_COMMITTER_NAME", OsString::from("t")),
            ("GIT_COMMITTER_EMAIL", OsString::from("t@example.com")),
            ("FAKE_STATE", state.clone().into_os_string()),
            ("RUSTC", state.join("rustc").into_os_string()),
            ("TMPDIR", tmp.clone().into_os_string()),
        ] {
            env.push((OsString::from(name), value));
        }
        let mut fixture = Self {
            root,
            state,
            starts,
            repo,
            tmp,
            base: String::new(),
            head: String::new(),
            env,
            status: String::new(),
        };
        fixture.plan("{}");
        let format = format!("--object-format={format}");
        fixture.git(&["init", "-q", "-b", "main", "--template=", &format]);
        // After `git init --template=`, the fixture creates `.git/info` and `.git/hooks` so tests can
        // write attributes and hooks.
        for directory in ["info", "hooks"] {
            fs::create_dir_all(fixture.repo.join(".git").join(directory))
                .expect("the directory is made");
        }
        fixture.base = fixture.commit(&[
            (b".gitignore", "/target\n"),
            (b"Cargo.toml", "[package]\n"),
            (b"table.rs", "unfixed\n"),
        ]);
        private_dir(&fixture.repo.join("sub"));
        fixture.head = fixture.commit(&[
            (b"table.rs", "fixed\n"),
            (b"fix.marker", ""),
            (b"table_tests.rs", "#[test]\n"),
            (b"notes.txt", "a head file\n"),
            (b"sub/x.rs", "x\n"),
            (b"t[a-z].rs", ""),
            (b"tb.rs", ""),
            (b"\xff.rs", ""),
            (b"cr\r.rs", ""),
        ]);
        let base = fixture.base.clone();
        fixture.git(&["update-ref", "refs/remotes/origin/main", &base]);
        fixture.status = fixture.git(&["status", "--porcelain"]);
        fixture
    }

    /// `plan` writes the legs' plan, a JSON object.
    pub fn plan(&self, plan: &str) {
        write(&self.state.join("plan.json"), plan);
    }

    /// `git` runs Git in the repository with the fixture's environment and returns its stripped output.
    pub fn git(&self, args: &[&str]) -> String {
        let args: Vec<OsString> = words(args);
        self.git_os(&args, None)
    }

    pub fn git_os(&self, args: &[OsString], input: Option<&str>) -> String {
        let mut child = crate::git_support::unmaintained(&mut Command::new(real_git()))
            .args(args)
            .current_dir(&self.repo)
            .env_clear()
            .envs(self.env.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("git starts");
        let mut stdin = child.stdin.take().expect("the input is piped");
        stdin
            .write_all(input.unwrap_or_default().as_bytes())
            .expect("the input reaches git");
        drop(stdin);
        let output = child.wait_with_output().expect("git ends");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// `commit` writes each file, stages it and commits, and returns the new commit's ID.
    pub fn commit(&self, files: &[(&[u8], &str)]) -> String {
        for (name, content) in files {
            write(&self.repo.join(os(name)), content);
            self.git_os(
                &[
                    OsString::from("add"),
                    OsString::from("--"),
                    os(name).to_owned(),
                ],
                None,
            );
        }
        self.git(&["commit", "-q", "-m", "change"]);
        self.git(&["rev-parse", "HEAD"])
    }

    /// `with_env` is the fixture's environment with each of `vars` set.
    pub fn with_env(&self, vars: &[(&str, &OsStr)]) -> Vec<(OsString, OsString)> {
        let mut env: Vec<(OsString, OsString)> = self
            .env
            .iter()
            .filter(|(name, _)| !vars.iter().any(|(set, _)| name == set))
            .cloned()
            .collect();
        env.extend(
            vars.iter()
                .map(|(name, value)| (OsString::from(name), value.to_os_string())),
        );
        env
    }

    /// `path_env` is the fixture's environment with `directory` first on `PATH`.
    pub fn path_env(&self, directory: &Path) -> Vec<(OsString, OsString)> {
        let mut path = directory.as_os_str().to_os_string();
        path.push(":");
        path.push(crate::main_ref_support::anchored_path());
        self.with_env(&[("PATH", &path)])
    }

    /// `pinned` holds the process whose id `file` names by a pidfd, where that process carries this
    /// fixture's state directory as `FAKE_STATE`, which the fixture's environment gives to the tool
    /// and through it to each stand-in and its children. A signal through the handle reaches that
    /// process alone, and the handle's drop sends it SIGKILL.
    ///
    /// # Errors
    ///
    /// `pinned` propagates the errors of [`marker`] and of [`Pinned::carrying`]. It returns
    /// `InvalidData` unless the entire file is one canonical decimal id above 1.
    pub fn pinned(&self, file: &Path) -> io::Result<Pinned> {
        let text = marker(file)?;
        match std::str::from_utf8(&text).ok().and_then(canonical) {
            Some(id) if id > 1 => self.pinned_id(id),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} holds no process id above 1", file.display()),
            )),
        }
    }

    pub fn pinned_id(&self, pid: libc::pid_t) -> io::Result<Pinned> {
        Pinned::carrying(pid, "FAKE_STATE", self.state.as_os_str())
    }

    /// `record` is the pair a stand-in of `leg` wrote to `<leg>.standin`: its own id and the id of the
    /// parent it had then.
    ///
    /// # Errors
    ///
    /// `record` propagates the errors of [`marker`]. It returns `InvalidData` unless the entire file
    /// matches `"<own> <parent>\n"` and both ids are canonical positive decimals.
    pub fn record(&self, leg: &str) -> io::Result<(libc::pid_t, libc::pid_t)> {
        let path = self.state.join(format!("{leg}.standin"));
        let text = marker(&path)?;
        std::str::from_utf8(&text)
            .ok()
            .and_then(|text| text.strip_suffix('\n'))
            .and_then(|line| line.split_once(' '))
            .and_then(|(own, parent)| Some((canonical(own)?, canonical(parent)?)))
            .ok_or_else(|| {
                let what = format!("{} holds no line of two ids", path.display());
                io::Error::new(io::ErrorKind::InvalidData, what)
            })
    }

    /// `recorded_parent` holds, by a pidfd, the process that the stand-in of `leg` recorded as its
    /// parent, where the kernel names that process as the stand-in's parent.
    ///
    /// `recorded_parent` rejects `parent <= 1` and this test process's own id. This test process
    /// adopts the orphans of its cases, so a stand-in that had lost its starter when it wrote names
    /// its adopter. The parent that `/proc/<stand-in>/stat` reports must match the recorded id.
    /// `recorded_parent` then pins that id as [`Fixture::pinned`] does, then checks the
    /// kernel-reported parent again. A parent lives for as long as the kernel names it for its
    /// child, so where the second check names the recorded id, the process pinned between the two
    /// checks is the stand-in's parent.
    ///
    /// # Errors
    ///
    /// `recorded_parent` propagates record, stat, and pin errors. It returns `InvalidData` for a
    /// rejected parent id or if the stand-in is missing or its parent id differs at either check. A
    /// failed first check returns before pinning. A failure at the second check releases the pin
    /// through [`Pinned::released`].
    pub fn recorded_parent(&self, leg: &str) -> io::Result<Pinned> {
        self.recorded_parent_with(leg, || ())
    }

    /// `recorded_parent_with` follows [`Fixture::recorded_parent`] but calls `pinned` after pinning
    /// the parent and before the second check, so a case can change the stand-in's parent between
    /// the two.
    pub fn recorded_parent_with(&self, leg: &str, pinned: impl FnOnce()) -> io::Result<Pinned> {
        let (standin, parent) = self.record(leg)?;
        let refused = |what: String| io::Error::new(io::ErrorKind::InvalidData, what);
        let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits pid_t");
        if parent <= 1 || parent == own {
            return Err(refused(format!(
                "the stand-in {standin} of {leg} recorded the parent {parent}, which adopts orphans"
            )));
        }
        let named = |check: &str| match Stat::read(standin)? {
            Some(stat) if stat.parent == parent => Ok(()),
            other => Err(refused(format!(
                "at the {check} check the kernel names {:?} as the parent of the stand-in \
                 {standin} of {leg}, and its record names {parent}",
                other.map(|stat| stat.parent)
            ))),
        };
        named("first")?;
        let held = self.pinned_id(parent)?;
        pinned();
        match named("second") {
            Ok(()) => Ok(held),
            Err(error) => {
                held.released();
                Err(error)
            }
        }
    }

    /// `command` is the tool's argument list for `call`.
    pub fn command(&self, call: &Call) -> Vec<OsString> {
        let given =
            |value: &Option<String>, own: &str| value.clone().unwrap_or_else(|| own.to_owned());
        let mut argv = words(&[
            "--package",
            &call.package,
            "--target",
            &call.target,
            "--test",
            TEST,
            "--expect",
            &call.expect,
        ]);
        if !call.carry.is_empty() {
            argv.push(OsString::from("--carry"));
            argv.extend(call.carry.iter().cloned());
        }
        let base = given(&call.base, &self.base);
        if !base.is_empty() {
            argv.extend(words(&["--base", &base]));
        }
        let head = given(&call.head, &self.head);
        if !head.is_empty() {
            argv.extend(words(&["--head", &head]));
        }
        let cargo = given(&call.cargo, &self.state.join("cargo").to_string_lossy());
        if !cargo.is_empty() {
            argv.push(OsString::from(format!("--cargo={cargo}")));
        }
        argv.extend(words(&["--watchdog", &call.watchdog]));
        argv.extend(call.extra.iter().cloned());
        argv
    }

    /// `start` prepares the run of `call`: this test executable in the role, with the caller's standard
    /// output on descriptor 3 and libtest's own on `/dev/null`.
    pub fn start(&self, call: &Call) -> Command {
        let exe = std::env::current_exe().expect("the test executable is known");
        let top = call.top.clone().unwrap_or_else(root);
        let mut script = shell_token(ROLE);
        if let Some(mask) = call.umask {
            script.push_str(&format!("umask {mask:03o}; "));
        }
        script.push_str(&format!(
            "exec \"$0\" --exact {ROLE_TEST} --nocapture --test-threads 1 3>&1 1>/dev/null"
        ));
        let list = self.root.join(format!(
            "call-{}.args",
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let mut listed = Vec::new();
        for arg in std::iter::once(top.into_os_string()).chain(self.command(call)) {
            listed.extend_from_slice(arg.as_bytes());
            listed.push(0);
        }
        listed.pop();
        write(&list, listed);
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(script)
            .arg(exe)
            .current_dir(call.cwd.as_deref().unwrap_or(&self.repo))
            .env_clear()
            .envs(call.env.as_ref().unwrap_or(&self.env).iter().cloned())
            .env(ROLE, &self.root)
            .env(ARGS, &list);
        command
    }

    /// `start_tool` prepares the run of `call` as `scripts/tool.sh` starts the tool: the built binary
    /// with the checkout's top, the name `red-green` and the arguments, in `call.cwd` or the repository,
    /// with `call.env` or the fixture's environment.
    pub fn start_tool(&self, call: &Call) -> Command {
        let mut command = Command::new(BINARY);
        command
            .arg(call.top.clone().unwrap_or_else(root))
            .arg("red-green")
            .args(self.command(call))
            .current_dir(call.cwd.as_deref().unwrap_or(&self.repo))
            .env_clear()
            .envs(call.env.as_ref().unwrap_or(&self.env).iter().cloned());
        command
    }

    /// `start_tool_after` prepares the run of `call` as [`Fixture::start_tool`] does, with `/bin/sh`
    /// running `script` first and then starting the built binary in its place.
    pub fn start_tool_after(&self, call: &Call, script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg(format!("{script}\nexec \"$0\" \"$@\""))
            .arg(BINARY)
            .arg(call.top.clone().unwrap_or_else(root))
            .arg("red-green")
            .args(self.command(call))
            .current_dir(call.cwd.as_deref().unwrap_or(&self.repo))
            .env_clear()
            .envs(call.env.as_ref().unwrap_or(&self.env).iter().cloned());
        command
    }

    /// `red_green` runs `call` in the role to its end with `call.input` on its standard input, within
    /// the bound of [`Running::finish`].
    pub fn red_green(&self, call: &Call) -> Done {
        self.launch(self.start(call), &call.input, false).finish()
    }

    /// `red_green_grouped` runs `call` as [`Fixture::red_green`] does, with the run as the leader of a
    /// new process group. On timeout, [`Running::finish`] sends SIGKILL to the group if
    /// `child.try_wait()` returns `Ok(None)`, so a Git child that the run waits on ends with it.
    pub fn red_green_grouped(&self, call: &Call) -> Done {
        self.launch(self.start(call), &call.input, true).finish()
    }

    /// `tool` runs `call` through the built binary to its end with `call.input` on its standard input,
    /// within the bound of [`Running::finish`].
    pub fn tool(&self, call: &Call) -> Done {
        self.launch(self.start_tool(call), &call.input, false)
            .finish()
    }

    /// `spawn_tool` starts `call` through the built binary with an empty standard input and both
    /// output streams read by threads of their own.
    pub fn spawn_tool(&self, call: &Call) -> Running {
        self.launch(self.start_tool(call), &[], false)
    }

    /// `spawn` starts `call` in the role with an empty standard input and both output streams read by
    /// threads of their own.
    pub fn spawn(&self, call: &Call) -> Running {
        self.launch(self.start(call), &[], false)
    }

    /// `spawn_tool_after` starts the command of [`Fixture::start_tool_after`] with an empty standard
    /// input.
    pub fn spawn_tool_after(&self, call: &Call, script: &str) -> Running {
        self.launch(self.start_tool_after(call, script), &[], false)
    }

    /// `launch` is the one start of the tool under test: it removes each mark of a [`Place`] that an
    /// earlier start left in the state directory, then starts `command` with `input`. With `group`,
    /// the run leads a new process group and the [`Running`] carries that fact to [`end`].
    fn launch(&self, mut command: Command, input: &[u8], group: bool) -> Running {
        use std::os::unix::process::CommandExt;
        for entry in fs::read_dir(&self.state).expect("the state directory lists") {
            let path = entry.expect("an entry lists").path();
            let kind = path.extension().and_then(OsStr::to_str);
            if kind.is_some_and(|kind| PLACE_MARKS.contains(&kind)) {
                fs::remove_file(&path)
                    .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            }
        }
        if group {
            command.process_group(0);
        }
        let mut running = Running::start_with(command, input);
        running.group = group;
        running
    }

    /// `place` is the place `name` of this fixture's runs, with its marks in the state directory.
    pub fn place(&self, name: &str) -> Place {
        Place(self.state.join(name))
    }

    /// `lessor` starts the lessor of `place`, [`standins::lessor`], as a child of the case, ahead
    /// of the run whose leg it leases. With `refused` the lessor acts as on a mount that grants
    /// no lease. Its standard error goes to the file `lessor` of the place,
    /// which [`Lessor::finish`] shows where the lessor's exit is no good one.
    pub fn lessor(&self, place: &Place, refused: bool) -> Lessor {
        let log = place.mark("lessor");
        let errors =
            fs::File::create(&log).unwrap_or_else(|error| panic!("{}: {error}", log.display()));
        let (mut command, start) = standins::lessor_start(&place.0, refused);
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(errors))
            .spawn()
            .expect("the lessor starts");
        Lessor {
            child: Some(child),
            start,
            log,
            failed: place.mark("failed"),
        }
    }

    /// `receipts` is each `receipt.json` in a run directory under the repository's `target/red-green/`.
    pub fn receipts(&self) -> Vec<PathBuf> {
        let parent = self.repo.join("target/red-green");
        let Ok(entries) = fs::read_dir(&parent) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.expect("an entry lists").path().join("receipt.json"))
            .filter(|path| fs::symlink_metadata(path).is_ok())
            .collect()
    }

    /// `run` runs the fixture's own call with `edit` applied.
    pub fn run(&self, edit: impl FnOnce(&mut Call)) -> Done {
        let mut call = Call::default();
        edit(&mut call);
        self.red_green(&call)
    }

    /// `builds` is each build the `cargo` stand-in logged, in order.
    pub fn builds(&self) -> Vec<Value> {
        let path = self.state.join("builds.txt");
        let Ok(text) = fs::read_to_string(&path) else {
            return Vec::new();
        };
        text.lines()
            .map(|line| json::parse(line).expect("a build line is JSON"))
            .collect()
    }

    /// `build_legs` is the leg of each logged build.
    pub fn build_legs(&self) -> Vec<String> {
        self.builds()
            .iter()
            .map(|build| text(at(build, "leg")))
            .collect()
    }

    pub fn clear_builds(&self) {
        let _ = fs::remove_file(self.state.join("builds.txt"));
    }

    /// `receipt` is the path the one `receipt: ` line names and the receipt it holds.
    pub fn receipt(&self, done: &Done) -> (PathBuf, Value) {
        let lines: Vec<&str> = done
            .stderr
            .lines()
            .filter_map(|line| line.strip_prefix("receipt: "))
            .collect();
        assert_eq!(lines.len(), 1, "{}", done.shown());
        let path = PathBuf::from(lines[0]);
        let value = json::parse(&read(&path)).expect("the receipt is JSON");
        (path, value)
    }

    /// `attempt_output` is the base leg's attempt output on `stream`.
    pub fn attempt_output(&self, receipt: &Value, stream: &str) -> String {
        let artifact = PathBuf::from(text(at(at(at(receipt, "legs"), "base"), "artifact")));
        read(&artifact.with_file_name(format!("attempt-1.{stream}")))
    }

    /// `tree_of` is the files the test executable listed in the leg's tree.
    pub fn tree_of(&self, leg: &str) -> Value {
        json::parse(&read(&self.state.join(format!("{leg}-tree.json")))).expect("a tree is JSON")
    }

    /// `worktrees` counts the fields of the NUL-separated listing that open with the key `worktree`,
    /// one a registered worktree, so text inside a path adds none.
    pub fn worktrees(&self) -> usize {
        self.git(&["worktree", "list", "--porcelain", "-z"])
            .split('\0')
            .filter(|field| field.starts_with("worktree "))
            .count()
    }

    /// `refs` lists each ref with its object ID and target, then `HEAD` by its ID and full name.
    pub fn refs(&self) -> String {
        let head = self.git(&["rev-parse", "HEAD", "--symbolic-full-name", "HEAD"]);
        format!("{}\n{head}", self.git(&crate::main_ref_support::REFS))
    }

    /// The checkout holds one worktree and its first status, and the temporary directory is empty.
    pub fn assert_checkout_unchanged(&self) {
        assert_eq!(self.worktrees(), 1);
        assert_eq!(self.git(&["status", "--porcelain"]), self.status);
        let left: Vec<PathBuf> = fs::read_dir(&self.tmp)
            .expect("the temporary directory lists")
            .map(|entry| entry.expect("an entry lists").path())
            .collect();
        assert_eq!(left, Vec::<PathBuf>::new());
    }

    /// `git_wrapper` is the fixture's environment with a `git` first on `PATH` that runs `body`, a shell
    /// script in which `GIT` stands for the real Git, whose path the wrapper reads from `REAL_GIT`.
    pub fn git_wrapper(&self, body: &str) -> Vec<(OsString, OsString)> {
        let binaries = self.root.join("bin");
        if !binaries.exists() {
            private_dir(&binaries);
        }
        executable(
            &binaries.join("git"),
            &format!("#!/bin/sh\n{}", body.replace("GIT", "\"$REAL_GIT\"")),
        );
        let mut env = self.path_env(&binaries);
        env.push(("REAL_GIT".into(), real_git().into_os_string()));
        env
    }
}

/// `real_git` is the first `git` file in an entry of the fixtures' anchored `PATH`, an absolute path
/// that a stand-in can start from any directory.
pub fn real_git() -> PathBuf {
    crate::main_ref_support::on_path("git").expect("git stands on PATH")
}

/// `at` is the member `key` of the object `value`.
pub fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("no member {key} in {}", json::dump(value))),
        _ => panic!("{} is no object", json::dump(value)),
    }
}

pub fn has(value: &Value, key: &str) -> bool {
    matches!(value, Value::Object(object) if object.get(key).is_some())
}

/// `text` is the string `value` holds, as UTF-8 with each lone surrogate replaced.
pub fn text(value: &Value) -> String {
    match value {
        Value::String(text) => String::from_utf8_lossy(
            &text
                .to_os()
                .map_or_else(|| text.to_string().into_bytes(), OsString::into_vec),
        )
        .into_owned(),
        _ => panic!("{} is no string", json::dump(value)),
    }
}

pub fn texts(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().map(text).collect(),
        _ => panic!("{} is no array", json::dump(value)),
    }
}

/// `keys` is the member names of the object `value`, sorted.
pub fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Object(object) => {
            let mut names: Vec<String> = object.iter().map(|(key, _)| key.to_string()).collect();
            names.sort();
            names
        }
        _ => panic!("{} is no object", json::dump(value)),
    }
}

/// `sha256` is the SHA-256 of the file at `path`.
pub fn sha256(path: &Path) -> String {
    kestrike_tools::python::hexdigest(
        &fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display())),
    )
}

/// `assert_gone` waits up to 10 s for the process `pid` to end: its state file gone or its state `Z`.
pub fn assert_gone(pid: i32) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if state_of(pid).is_none_or(|state| state == 'Z') {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("process {pid} outlived the command");
}

/// `canonical` is the positive process id that `text` writes in decimal with no sign, space or
/// leading zero.
fn canonical(text: &str) -> Option<libc::pid_t> {
    let id: libc::pid_t = text.parse().ok()?;
    (id > 0 && id.to_string() == text).then_some(id)
}

pub fn pid_in(path: &Path) -> i32 {
    let pid: i32 = read(path).trim().parse().expect("a process ID");
    assert!(
        pid > 1,
        "{} names a process of its own: {pid}",
        path.display()
    );
    pid
}

/// `json_of` is `value` as compact JSON, members in their order.
pub fn json_of(value: &Value) -> String {
    json::text(value)
}

/// `members` is each member of the object `value` with its string.
pub fn members(value: &Value) -> std::collections::BTreeMap<String, String> {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(key, member)| (key.to_string(), text(member)))
            .collect(),
        _ => panic!("{} is no object", json::text(value)),
    }
}

/// `split` is the words a POSIX shell reads from `command`.
pub fn split(command: &str) -> Vec<String> {
    kestrike_tools::shell::split(&kestrike_tools::text::Text::from(command))
        .expect("the command parses")
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// `tree_keys` is the member names of the object `value` as texts, sorted.
pub fn tree_keys(value: &Value) -> Vec<kestrike_tools::text::Text> {
    match value {
        Value::Object(object) => {
            let mut names: Vec<_> = object.iter().map(|(key, _)| key.clone()).collect();
            names.sort();
            names
        }
        _ => panic!("{} is no object", json::text(value)),
    }
}

/// `code_of` is the exit code of `status`, or the negated signal that ended it.
pub fn code_of(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .expect("an exited run has a code or a signal")
}

/// A run in progress: the child, a thread that reads its standard output to its end, and one that
/// hands over the first line of its standard error and then reads the rest. A run still going when
/// the value drops is killed and reaped.
/// A run that [`Fixture::red_green_grouped`] starts leads a process group, and [`end`] sends SIGKILL to that
/// group, including the Git children of the run's checks, when `child.try_wait()` returns `Ok(None)`.
pub struct Running {
    child: Option<std::process::Child>,
    stdout: Option<std::thread::JoinHandle<Vec<u8>>>,
    stderr: Option<std::thread::JoinHandle<Vec<u8>>>,
    first: std::sync::mpsc::Receiver<String>,
    group: bool,
}

/// `end` sends SIGKILL to `child` and reaps it. Where `group` holds and `try_wait` returns `Ok(None)`,
/// the signal goes to the process group that `child` leads, and to `child` alone if that fails.
fn end(child: &mut std::process::Child, group: bool) {
    let id = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    // SAFETY: `kill` takes two integers. `try_wait` found the run still running, so it is unreaped
    // and its id still names the process group it leads.
    let grouped = group
        && matches!(child.try_wait(), Ok(None))
        && unsafe { libc::kill(-id, libc::SIGKILL) } == 0;
    if !grouped {
        let _ = child.kill();
    }
    let _ = child.wait();
}

/// The bound within which [`Running::finish`] waits for a run's exit and both its streams' end.
const FINISH: Duration = Duration::from_secs(120);

impl Running {
    /// `start` starts `command` with an empty standard input.
    pub fn start(command: Command) -> Self {
        Self::start_with(command, &[])
    }

    /// `start_with` starts `command` with `input`, which the pipe's buffer holds, as its standard input.
    pub fn start_with(mut command: Command, input: &[u8]) -> Self {
        use std::io::{BufRead, Read};
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the run starts");
        let written = child.stdin.take().map(|mut stdin| stdin.write_all(input));
        if !matches!(written, Some(Ok(()))) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the input reaches the run: {written:?}");
        }
        let mut out = child.stdout.take().expect("the output is piped");
        let err = child.stderr.take().expect("the errors are piped");
        let stdout = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            out.read_to_end(&mut bytes).expect("the output reads");
            bytes
        });
        let (send, first) = std::sync::mpsc::channel();
        let stderr = std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(err);
            let mut bytes = Vec::new();
            reader
                .read_until(b'\n', &mut bytes)
                .expect("the errors read");
            let _ = send.send(String::from_utf8_lossy(&bytes).into_owned());
            reader.read_to_end(&mut bytes).expect("the errors read");
            bytes
        });
        Self {
            child: Some(child),
            stdout: Some(stdout),
            stderr: Some(stderr),
            first,
            group: false,
        }
    }

    pub fn pid(&self) -> i32 {
        let child = self.child.as_ref().expect("the run is held");
        i32::try_from(child.id()).expect("a process ID fits i32")
    }

    /// `self` keeps the run unreaped, so its PID continues to identify the run.
    pub fn signal(&self, signal: i32) {
        assert!(kill(self.pid(), signal));
    }

    /// `signal_at` sends `signal` to the run while a stand-in holds `place`. It waits up to 120 s for the
    /// stand-in's `reached` mark, sends the signal through [`Running::signal`] and puts the `signalled`
    /// mark in place, which holds the run's process ID and lets the stand-in go on. The mark is written under
    /// another name and renamed, so a stand-in that finds it reads the whole ID. The one send is this case's: `self` holds the run unreaped
    /// from its start to [`Running::finish`], so the ID names the run at the send.
    pub fn signal_at(&self, place: &Place, signal: i32) {
        place.await_reached();
        self.signal(signal);
        let fresh = place.mark("signalling");
        write(&fresh, self.pid().to_string());
        fs::rename(&fresh, place.signalled())
            .unwrap_or_else(|error| panic!("{}: {error}", fresh.display()));
    }

    /// `traced` seizes the thread that runs the tool in this run, which the role names in the
    /// `thread` mark of `place`, calls `ahead`, and gives the role its word: `traced` behind the
    /// seize, or `untraced` where the host refuses it. The role starts the run only behind that
    /// word, so what `ahead` finds is the state that a trace stands ahead of, each leg's start
    /// among it.
    ///
    /// # Errors
    ///
    /// The host's refusal of the seize: `EPERM`, `EACCES` or `ENOSYS`. `ahead` is not called.
    #[cfg(target_env = "gnu")]
    pub fn traced(&self, place: &Place, ahead: impl FnOnce()) -> std::io::Result<Trace> {
        let named = place.mark("thread");
        wait_for(&named);
        let thread = read(&named);
        let thread = thread.trim().parse().expect("the role names its thread");
        let seized = Trace::seize(self.pid(), thread);
        let word = match &seized {
            Ok(_) => {
                ahead();
                "traced"
            }
            Err(refused) => {
                let host = [libc::EPERM, libc::EACCES, libc::ENOSYS];
                let code = refused.raw_os_error();
                assert!(
                    code.is_some_and(|code| host.contains(&code)),
                    "the seize of the thread {thread}: {refused}"
                );
                "untraced"
            }
        };
        write(&place.mark(word), "");
        seized
    }

    /// `signal_traced` sends `signal` to the run while `trace` holds its thread ahead of an
    /// open, as [`Running::signal_at`] sends it while a stand-in holds `place`, and leaves the
    /// marks that a lessor leaves there: `signalled`; `released`, since the signal was sent
    /// while the trace held the thread; and `freed` where the run still lives 200 ms behind the
    /// signal, when the detach lets the hold go. A run that ended at the signal, ahead of its
    /// read, is a zombie by then and leaves no `freed`. The thread is untraced from the detach
    /// on.
    #[cfg(target_env = "gnu")]
    pub fn signal_traced(&self, place: &Place, signal: i32, trace: Trace) {
        self.signal(signal);
        write(&place.signalled(), self.pid().to_string());
        write(&place.released(), "");
        std::thread::sleep(Duration::from_millis(200));
        let lived = state_of(self.pid()).is_some_and(|state| state != 'Z');
        trace.release();
        if lived {
            write(&place.freed(), "");
        }
    }

    /// `signal_ahead_of_exit` sends `signal` to the run so that the run finds it recorded when the step
    /// of the shell stand-in at `place` has ended. The stand-in closes its output ahead of its hold, so
    /// the run's readers end and the run's one thread takes the signal. This waits up to 10 s for the
    /// shell's whole ID in the `reached` mark and for the run to have one thread, stops the run with
    /// SIGSTOP, sends `signal`, which stays pending, creates the `signalled` mark, waits up to 30 s
    /// until the stand-in's shell has exited, and continues the run. The stopped run reaps no child, so
    /// the shell's ID names that shell or its zombie throughout.
    pub fn signal_ahead_of_exit(&self, place: &Place, signal: i32) {
        place.await_reached();
        let within = |bound: u64, what: &str, holds: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !holds() {
                assert!(start.elapsed() < Duration::from_secs(bound), "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let reached = place.reached();
        within(10, "the reached mark never held a whole line", &|| {
            read(&reached).ends_with('\n')
        });
        let shell = pid_in(&reached);
        let threads = format!("/proc/{}/task", self.pid());
        within(10, "the run never came down to one thread", &|| {
            fs::read_dir(&threads).is_ok_and(|entries| entries.count() == 1)
        });
        let reaches = |pid: i32, state: char, bound: u64| {
            within(bound, &format!("process {pid} never read {state}"), &|| {
                state_of(pid) == Some(state)
            });
        };
        self.signal(libc::SIGSTOP);
        reaches(self.pid(), 'T', 10);
        self.signal(signal);
        write(&place.signalled(), "");
        reaches(shell, 'Z', 30);
        self.signal(libc::SIGCONT);
    }

    /// `first_stderr_line` is the first line of standard error, or `None` when none arrives within 30 s.
    pub fn first_stderr_line(&self) -> Option<String> {
        self.first.recv_timeout(Duration::from_secs(30)).ok()
    }

    /// `finish` waits up to 120 s for the run's exit and both streams' end. A run that outlasts the bound
    /// is killed and reaped where it still runs, and fails the case with no join of a reader whose pipe
    /// a descendant holds.
    pub fn finish(mut self) -> Done {
        let mut child = self.child.take().expect("the run is held");
        let start = Instant::now();
        let mut exited = false;
        loop {
            if !exited {
                exited = match child.try_wait() {
                    Ok(status) => status.is_some(),
                    Err(error) => {
                        end(&mut child, self.group);
                        panic!("the run's state reads: {error}");
                    }
                };
            }
            let ended = |reader: &Option<std::thread::JoinHandle<Vec<u8>>>| {
                reader.as_ref().is_some_and(|reader| reader.is_finished())
            };
            if exited && ended(&self.stdout) && ended(&self.stderr) {
                break;
            }
            if start.elapsed() > FINISH {
                end(&mut child, self.group);
                panic!("the run or its streams outlived {FINISH:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // `try_wait` reaped the run and keeps its status, which `wait` returns.
        let status = child.wait().expect("the run's status reads");
        let stdout = self
            .stdout
            .take()
            .expect("held")
            .join()
            .expect("the reader ends");
        let stderr = self
            .stderr
            .take()
            .expect("held")
            .join()
            .expect("the reader ends");
        Done {
            code: code_of(status),
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            end(&mut child, self.group);
        }
    }
}

/// `state_of` is the state letter of the process `pid`, or `None` where it has no entry.
pub fn state_of(pid: i32) -> Option<char> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.trim_start().chars().next()
}

/// `assert_alive` asserts that the process `pid` runs: it has an entry and is no zombie.
pub fn assert_alive(pid: i32) {
    let state = state_of(pid);
    assert!(
        state.is_some_and(|state| state != 'Z'),
        "process {pid} runs: {state:?}"
    );
}

pub fn kill(pid: i32, signal: i32) -> bool {
    // SAFETY: `kill` imposes no caller-side memory safety preconditions.
    unsafe { libc::kill(pid, signal) == 0 }
}

/// `not_run` says on standard error that a case, or an arm of one, was not run, with `reason`,
/// and fails the case where the environment holds `KESTRIKE_REQUIRE_BODY`, the variable under
/// which a run asks for the body of each case: such a run takes no case for held whose body
/// the host could not run.
pub fn not_run(reason: &str) {
    assert!(
        std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
        "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
    );
    eprintln!("not run: {reason}");
}

/// `wait_for` waits up to 30 s for `path` to exist and fails the case otherwise.
pub fn wait_for(path: &Path) {
    let start = Instant::now();
    while fs::symlink_metadata(path).is_err() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{} never appeared",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A lessor that a case started and owns: the stand-in [`standins::lessor`] as the case's child,
/// with the token of its start. The case asks its good exit with [`Lessor::finish`] behind its
/// run's end. A lessor still going when the value drops is killed and reaped, so none outlives
/// its case with a lease held, also where the case fails first.
pub struct Lessor {
    child: Option<std::process::Child>,
    start: Start,
    log: PathBuf,
    failed: PathBuf,
}

impl Lessor {
    /// `leased` waits up to 120 s until the lessor has decided its lease at `place`, and tells
    /// whether it holds one. A lessor that ended ahead of its decision fails the case at once,
    /// with its exit and its standard error: it leaves each mark ahead of its end, so the marks
    /// are read once more behind the end.
    pub fn leased(&mut self, place: &Place) -> bool {
        let start = Instant::now();
        loop {
            if let Some(decision) = place.decided() {
                return decision;
            }
            let child = self.child.as_mut().expect("the lessor is held");
            let ended = child.try_wait().expect("the lessor is this case's child");
            if let Some(status) = ended {
                if let Some(decision) = place.decided() {
                    return decision;
                }
                panic!(
                    "the lessor ended with {status} ahead of its decision: {}",
                    self.shown()
                );
            }
            assert!(
                start.elapsed() < FINISH,
                "the lessor of {} never decided its lease",
                place.0.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// `finish` waits up to 120 s for the lessor's exit and fails the case unless it is a good
    /// one. The lessor's last call lets its lease go, and each of its failed calls and failed
    /// marks is a failing exit, so a good exit behind the run's end shows a good unlock.
    pub fn finish(mut self) {
        let mut child = self.child.take().expect("the lessor is held");
        let begun = Instant::now();
        let status = loop {
            match child.try_wait().expect("the lessor is this case's child") {
                Some(status) => break status,
                None if begun.elapsed() < FINISH => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!(
                        "the lessor did not end within {}s: {}",
                        FINISH.as_secs(),
                        self.shown()
                    );
                }
            }
        };
        assert!(
            status.success(),
            "the lessor ended with {status}: {}",
            self.shown()
        );
        assert!(self.start.taken(), "the lessor claimed its start");
    }

    /// The lessor's `failed` mark and its standard error, for a failed case's message.
    fn shown(&self) -> String {
        let read = |path: &Path| fs::read_to_string(path).unwrap_or_default();
        format!(
            "its failed mark {:?}; its standard error:\n{}",
            read(&self.failed),
            read(&self.log)
        )
    }
}

impl Drop for Lessor {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The extensions of a [`Place`]'s marks: the three of every stand-in, the name under which the
/// case writes `signalled`, the stub's `ready`, the four more that a lessor leaves, and the
/// three of a trace: the role's `thread` and the case's `traced` or `untraced`.
const PLACE_MARKS: [&str; 12] = [
    "reached",
    "signalled",
    "signalling",
    "released",
    "ready",
    "held",
    "unleasable",
    "failed",
    "freed",
    "thread",
    "traced",
    "untraced",
];

/// A place in a run where a stand-in waits for the case's signal. The stand-in creates the mark
/// `reached`, which holds a shell stand-in's process ID, and waits. The case sends the signal with [`Running::signal_at`] and creates the mark
/// `signalled`. The stand-in creates the mark `released` once it sees `signalled` and goes on, so
/// `released` shows that the signal was sent while the stand-in held the place. A lessor, the
/// stand-in that holds a write lease on a leg's attempt output, reads that output's path from the
/// stub's mark `ready` and leaves `held` once it has its lease, or `unleasable` on a mount that
/// grants none, or `failed` with the call and its error where a call of its own failed, and
/// `freed` where the run still lived when it let the lease go behind the signal. Where the
/// case holds the place by a trace of the role's thread ([`Running::traced`]), the role leaves
/// `thread`, the case answers `traced` or `untraced`, and the case leaves `signalled`,
/// `released` and `freed` itself, by [`Running::signal_traced`].
pub struct Place(PathBuf);

impl Place {
    fn mark(&self, kind: &str) -> PathBuf {
        let mut path = self.0.clone().into_os_string();
        path.push(".");
        path.push(kind);
        PathBuf::from(path)
    }

    /// `await_reached` waits up to 120 s for the `reached` mark and fails the case otherwise, and
    /// at once where a lessor has left its `failed` mark.
    fn await_reached(&self) {
        let reached = self.reached();
        let start = Instant::now();
        while fs::symlink_metadata(&reached).is_err() {
            self.refuse_failed();
            assert!(
                start.elapsed() < FINISH,
                "{} never appeared",
                reached.display()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// `refuse_failed` fails the case with the call and the error that a lessor's `failed` mark
    /// holds: a lessor whose own call failed is a broken fixture, and no mount's refusal. The
    /// waits of this place call it, so a case fails with the lessor's reason ahead of the bound
    /// of its wait; the lessor's exit, which [`Lessor::finish`] asks, holds every failed call.
    pub fn refuse_failed(&self) {
        if let Ok(fault) = fs::read_to_string(self.mark("failed")) {
            panic!("the lessor of {} failed: {fault}", self.0.display());
        }
    }

    pub fn reached(&self) -> PathBuf {
        self.mark("reached")
    }

    pub fn signalled(&self) -> PathBuf {
        self.mark("signalled")
    }

    pub fn released(&self) -> PathBuf {
        self.mark("released")
    }

    /// `freed` is the lessor's mark of a run that still lived when the lease was let go.
    pub fn freed(&self) -> PathBuf {
        self.mark("freed")
    }

    /// The prefix of this place's marks, as a role takes it under [`TRACED`].
    #[cfg(target_env = "gnu")]
    pub fn prefix(&self) -> &OsStr {
        self.0.as_os_str()
    }

    /// Whether `path` names the attempt output that the leg's stub named in the `ready` mark:
    /// the two resolve to one path. No path is that output while the stub has named none.
    #[cfg(target_env = "gnu")]
    pub fn names_output(&self, path: &Path) -> bool {
        let Ok(named) = fs::read_to_string(self.mark("ready")) else {
            return false;
        };
        match (fs::canonicalize(named), fs::canonicalize(path)) {
            (Ok(named), Ok(opened)) => named == opened,
            _ => false,
        }
    }

    /// The lessor's decision on its lease, where it has made one: whether it holds a write lease.
    /// On a mount that grants none the lessor holds nothing and the run goes on with no wait at
    /// this place. A lessor whose own call failed fails the case here, by
    /// [`Place::refuse_failed`].
    fn decided(&self) -> Option<bool> {
        self.refuse_failed();
        if self.mark("unleasable").exists() {
            return Some(false);
        }
        self.mark("held").exists().then_some(true)
    }

    /// `hold` is shell text for a stand-in. The first shell to run it creates `reached` exclusively
    /// with its process ID and waits up to 30 s for `signalled`, then creates `released` where `signalled` is there. A
    /// later shell passes at once.
    pub fn hold(&self) -> String {
        let base = self.0.display();
        format!(
            "if (set -C; echo $$ > '{base}.reached') 2>/dev/null; then i=0; \
             while [ ! -e '{base}.signalled' ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done; \
             [ -e '{base}.signalled' ] && : > '{base}.released'; fi; "
        )
    }
}

#[test]
fn the_role_variable_starts_a_run_only_with_the_token_of_its_start() {
    role_needs_its_token(ROLE_TEST, &[ROLE], ROLE, "the role is given its arguments");
}
