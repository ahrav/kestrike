//! The library's unit tests start their own test executable again through [`Start`].

#[cfg(target_os = "linux")]
#[path = "../../tests/restart/beside.rs"]
mod beside;
#[cfg(target_os = "linux")]
#[path = "../../tests/restart/bounded.rs"]
mod bounded;
#[cfg(target_os = "linux")]
mod guard;
#[cfg(target_os = "linux")]
#[path = "../../tests/restart/holder.rs"]
mod holder;
#[path = "../../../kestrike/src/restart/own.rs"]
mod own;
#[cfg(target_os = "linux")]
#[path = "../../tests/restart/ran.rs"]
mod ran;
#[cfg(target_os = "linux")]
use crate::stand_in::waitable;
#[path = "../../../kestrike/src/restart/token.rs"]
mod token;
#[cfg(target_os = "linux")]
#[path = "../../tests/restart/traced.rs"]
mod traced;
#[cfg(all(target_os = "linux", not(miri)))]
mod watched;
#[cfg(all(target_os = "linux", not(miri)))]
mod watcher;

use std::path::Path;
use std::process::Command;

#[cfg(target_os = "linux")]
pub(crate) use beside::install_beside;
#[cfg(target_os = "linux")]
pub(crate) use bounded::bounded;
#[cfg(target_os = "linux")]
pub(crate) use guard::{beside_profiles, passes_under, role_needs_its_token, runs_its_own_rows};
#[cfg(target_os = "linux")]
pub(crate) use holder::Holder;
use own::Own;
use token::expect_child;
pub(crate) use token::started_again;
#[cfg(target_os = "linux")]
pub(crate) use traced::{trace_me, try_trace_me};
#[cfg(all(target_os = "linux", not(miri)))]
use watched::passed;
#[cfg(all(target_os = "linux", not(miri)))]
pub(crate) use watcher::{
    exempt, fork_handlers_registered, inherited_death_signal, watcher_answered,
};

/// Miri starts no process, so no child of [`bounded`] stands for a watcher to stop.
#[cfg(all(target_os = "linux", miri))]
fn passed(_pin: &std::os::fd::OwnedFd) -> std::io::Result<()> {
    Ok(())
}

/// Linux builds outside Miri use `watcher::exempt` to exempt the calling thread from the fork
/// handler for the duration of `start`.
#[cfg(all(target_os = "linux", miri))]
pub(crate) fn exempt<T>(start: impl FnOnce() -> T) -> T {
    start()
}

#[cfg(all(target_os = "linux", miri))]
pub(crate) fn inherited_death_signal() -> libc::c_int {
    -1
}

#[cfg(all(target_os = "linux", miri))]
pub(crate) fn watcher_answered() -> bool {
    false
}

#[cfg(all(target_os = "linux", miri))]
pub(crate) fn fork_handlers_registered() -> bool {
    false
}

/// # Panics
///
/// `own_proc` panics if [`crate::process::own_view`] returns an error for `/proc` and this
/// process's id.
#[cfg(target_os = "linux")]
pub(crate) fn own_proc() {
    if let Err(error) = crate::process::own_view(Path::new("/proc"), std::process::id()) {
        panic!("{error}");
    }
}

use crate::paths::tests::Scratch;
#[cfg(target_os = "linux")]
use crate::red_green::expected::{QUOTE, QUOTED};
#[cfg(target_os = "linux")]
use crate::text::Text;

/// `Start` owns the scratch directory containing a single-use child token.
/// Dropping a `Start` removes the directory, so the caller holds it until the child has ended.
#[must_use]
pub(crate) struct Start {
    variable: String,
    made: Scratch,
    own: Own,
}

impl Start {
    /// The caller passes [`Start::place`] to the child under the name `variable`.
    pub(crate) fn new(variable: &str) -> Self {
        let made = Scratch::new("start");
        let own = Own::of(&made.0);
        expect_child(&made.0);
        Self {
            variable: variable.to_owned(),
            made,
            own,
        }
    }

    /// On Linux with glibc, outside Miri, `of` first asks the allocator to return free memory to
    /// the system where a claim of a trim is due (`watcher::trim_ahead_of_a_start`): a start that
    /// goes through `fork` copies page tables for the memory the process holds resident.
    pub(crate) fn of(command: &mut Command, variable: &str) -> Self {
        #[cfg(all(target_os = "linux", not(miri), target_env = "gnu"))]
        watcher::trim_ahead_of_a_start();
        let start = Self::new(variable);
        command.env(variable, start.place());
        start
    }

    pub(crate) fn place(&self) -> &Path {
        &self.made.0
    }

    pub(crate) fn taken(&self) -> bool {
        self.own.taken_at(&self.made.0)
    }

    /// `unclaimed` returns `false` when the original directory no longer occupies its path.
    pub(crate) fn unclaimed(&self) -> bool {
        self.own.holds_token() && self.own.stands_at(&self.made.0)
    }

    /// With `--nocapture`, [`claimed_line`] confirms that a process claimed the start.
    ///
    /// # Panics
    ///
    /// `expect_taken` panics unless [`Start::taken`] holds: the directory this `Start` made has
    /// lost its token and still stands at `Start::place`.
    pub(crate) fn expect_taken(&self) {
        assert!(
            self.taken(),
            "no process claimed the start that {} names",
            self.variable
        );
        println!("{}", claimed_line(&self.variable));
    }

    /// `disowned` gives the start's directory up with no removal and leaves the start in place
    /// to read, through the scratch's entry of that name. A case that takes the directory from
    /// the path it was made at calls it ahead of its first such act.
    pub(crate) fn disowned(&mut self) {
        self.made.disowned();
    }
}

fn claimed_line(variable: &str) -> String {
    format!("the child claimed the start that {variable} names")
}

/// `case_id` returns the ID the test executable lists for `module`'s test `name`. `module` is a
/// value of `module_path!()`, and the ID starts with the module path following the crate name:
/// a test of the crate's root has its name as its ID.
pub(crate) fn case_id(module: &str, name: &str) -> String {
    match module.split_once("::") {
        Some((_, path)) => format!("{path}::{name}"),
        None => name.to_owned(),
    }
}

#[test]
fn a_case_id_holds_the_modules_below_the_crate_and_the_name() {
    let nested = case_id("kestrike_tools::tools::lane_summary::tests", "probe");
    assert_eq!(nested, "tools::lane_summary::tests::probe");
    assert_eq!(case_id("kestrike_tools", "root_probe"), "root_probe");
}

#[test]
fn a_start_holds_its_token_until_a_claim_and_its_directory_goes_on_drop() {
    let mut command = Command::new("/bin/true");
    let start = Start::of(&mut command, "A_UNIT_START");
    let place = start.place().to_owned();
    let named: Vec<_> = command.get_envs().collect();
    assert_eq!(
        named,
        [(
            std::ffi::OsStr::new("A_UNIT_START"),
            Some(place.as_os_str())
        )]
    );
    assert_eq!(crate::paths::tests::names_in(&place), [token::TOKEN]);
    assert!(token::unclaimed(&place));
    assert!(!start.taken());
    assert!(start.unclaimed());
    let unclaimed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| start.expect_taken()));
    assert!(unclaimed.is_err(), "an unclaimed start fails the case");
    let own = std::process::id();
    assert_eq!(
        token::claimed(place.clone().into_os_string()),
        None,
        "the starter is no child of its own"
    );
    assert_eq!(
        token::claimed_by(place.clone().into_os_string(), own + 1),
        None,
        "a child of another process"
    );
    assert!(!start.taken());
    assert_eq!(
        token::claimed_by(place.clone().into_os_string(), own),
        Some(place.clone())
    );
    assert!(!token::unclaimed(&place));
    assert!(start.taken());
    assert!(!start.unclaimed(), "a claimed start");
    start.expect_taken();
    assert_eq!(
        token::claimed_by(place.clone().into_os_string(), own),
        None,
        "the token names one start"
    );
    drop(start);
    assert_eq!(
        std::fs::symlink_metadata(&place)
            .map_err(|error| error.kind())
            .err(),
        Some(std::io::ErrorKind::NotFound),
        "the directory is gone"
    );
    let mut vanished = Start::new("A_UNIT_START");
    vanished.disowned();
    std::fs::remove_dir_all(vanished.place()).expect("the directory is removed");
    assert!(!vanished.taken(), "a directory that is gone shows no claim");
    assert!(
        !vanished.unclaimed(),
        "a directory that is gone holds no token"
    );
    let mut replaced = Start::new("A_UNIT_START");
    replaced.disowned();
    std::fs::remove_dir_all(replaced.place()).expect("the directory is removed");
    crate::paths::tests::private_dir(replaced.place()).expect("a directory takes the path");
    assert!(
        !replaced.taken(),
        "another directory at the path shows no claim"
    );
    std::fs::remove_dir(replaced.place()).expect("the other directory is removed");
    let mut moved = Start::new("A_UNIT_START");
    moved.disowned();
    let aside = Scratch::new("aside");
    let kept = aside.0.join("kept");
    std::fs::rename(moved.place(), &kept).expect("the directory moves aside");
    crate::paths::tests::private_dir(moved.place()).expect("a directory takes the path");
    std::fs::File::create_new(moved.place().join(token::TOKEN))
        .and_then(|mut token| std::io::Write::write_all(&mut token, own.to_string().as_bytes()))
        .expect("the other directory holds a token");
    assert_eq!(crate::paths::tests::names_in(&kept), [token::TOKEN]);
    assert!(
        !moved.unclaimed() && !moved.taken(),
        "another directory at the path, with a token of its own, is neither state of the start"
    );
    std::fs::remove_dir_all(moved.place()).expect("the other directory is removed");
}

/// The child needs owner-read permission to read and claim the token. The thread sets the mask
/// in a file system context of its own.
/// A default ACL that grants owner read and write permissions could let the token's open yield
/// mode 0600 even under umask 0400. The control file's mode of 0200 shows that the umask filters
/// an open that requests mode 0600 in the scratch directory.
#[cfg(target_os = "linux")]
#[test]
fn a_token_has_mode_0600_and_is_claimed_under_a_umask_that_clears_the_owner_s_read_bit() {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let place = Scratch::new("token-mode");
    crate::paths::tests::clear_default_list(&place.0);
    let claimed = std::thread::scope(|scope| {
        let masked = || {
            // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
            // its own umask.
            let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
            assert_eq!(unshared, 0, "{}", std::io::Error::last_os_error());
            // SAFETY: `umask` takes no pointer and sets the mask of this thread's context.
            unsafe { libc::umask(0o400) };
            let control = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(place.0.join("control"))
                .and_then(|control| control.metadata());
            let mode = control.expect("the control is made").permissions().mode();
            assert_eq!(mode & 0o7777, 0o200, "the control's mode is {mode:o}");
            expect_child(&place.0);
            let token = std::fs::symlink_metadata(place.0.join(token::TOKEN));
            let mode = token.expect("the token stands").permissions().mode();
            assert_eq!(mode & 0o7777, 0o600, "the token's mode is {mode:o}");
            token::claimed_by(place.0.clone().into_os_string(), std::process::id())
        };
        let ended = scope.spawn(masked).join();
        ended.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    });
    assert_eq!(claimed, Some(place.0.clone()));
}

/// A process keeps an open descriptor through a later mode change, so the open that creates the
/// token requests mode 0600. With umask 0, the token's initial mode equals the requested mode.
/// `unshare(CLONE_FS)` preserves the umask of other test threads.
/// A default ACL that grants the group and others no permission could let an open that requests
/// mode 0666 yield mode 0600. The control file's mode of 0666 shows that a file made in the
/// scratch directory keeps the mode its open requests.
#[cfg(target_os = "linux")]
#[test]
fn a_token_is_created_with_mode_0600_under_a_umask_of_0() {
    use std::os::unix::fs::PermissionsExt;

    let place = Scratch::new("token-created");
    crate::paths::tests::clear_default_list(&place.0);
    let created = std::thread::scope(|scope| {
        let unmasked = || {
            // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
            // its own umask.
            let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
            assert_eq!(unshared, 0, "{}", std::io::Error::last_os_error());
            // SAFETY: `umask` takes no pointer and sets the mask of this thread's context.
            unsafe { libc::umask(0) };
            let control = std::fs::File::create_new(place.0.join("control"))
                .and_then(|control| control.metadata());
            let mode = control.expect("the control is made").permissions().mode();
            assert_eq!(mode & 0o7777, 0o666, "the control's mode is {mode:o}");
            let created = std::cell::Cell::new(None);
            token::expect_child_behind(&place.0, &|| {
                let token = std::fs::symlink_metadata(place.0.join(token::TOKEN));
                let mode = token.expect("the token stands").permissions().mode();
                created.set(Some(mode & 0o7777));
            });
            created.get()
        };
        let ended = scope.spawn(unmasked).join();
        ended.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    });
    assert_eq!(
        created.map(|mode| format!("{mode:o}")).as_deref(),
        Some("600"),
        "the token's mode at its creation"
    );
}

#[cfg(target_os = "linux")]
const RERUN: std::time::Duration = std::time::Duration::from_secs(300);

/// `/proc/self/fd/0` names the file the child holds as its standard input.
#[cfg(target_os = "linux")]
#[test]
fn a_bounded_child_reads_the_null_device_whatever_standard_input_its_command_named() {
    let mut command = Command::new("/usr/bin/readlink");
    command
        .arg("/proc/self/fd/0")
        .stdin(std::process::Stdio::piped());
    let output = bounded(command, std::time::Duration::from_secs(60));
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "/dev/null\n");
}

/// Libtest uses these arguments to run only `test` on one thread.
/// [`started_alone`] requires them of the process that claims a start.
pub(crate) fn words(test: &str) -> [&str; 3] {
    ["--exact", "--test-threads=1", test]
}

/// `ALONE` records that [`started_alone`] admitted a rerun with one exact test case and one
/// libtest worker.
static ALONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `started_alone` is [`started_again`] for a case that changes a setting of its whole process,
/// such as the SIGCHLD disposition. Pass the calling case's exact libtest name as `test`.
/// When `started_alone` returns `Some`, this process may call [`sigchld_set`].
///
/// # Panics
///
/// `started_alone` panics ahead of the claim where `variable` is set and the arguments behind
/// `argv[0]` differ from [`words`] of `test`. The message holds both argument lists.
pub(crate) fn started_alone(variable: &str, test: &str) -> Option<std::path::PathBuf> {
    let words = words(test);
    let given: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    assert!(
        std::env::var_os(variable).is_none() || given == words,
        "{variable} is set, and this process has the arguments {given:?} where a rerun of the \
         case has {words:?}"
    );
    let place = started_again(variable);
    if place.is_some() {
        ALONE.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    place
}

/// The handler of a SIGCHLD action and whether the action carries `SA_NOCLDWAIT`. The kernel
/// reaps a child on exit under `(SIG_IGN, false)` or `(SIG_DFL, true)`.
pub(crate) type Sigchld = (libc::sighandler_t, bool);

const UNADMITTED: &str = "sigchld_set changes the SIGCHLD action of the whole process, and no \
                          claim through started_alone admitted this process";

/// # Errors
///
/// `sigchld_held` returns the error of `sigaction`.
pub(crate) fn sigchld_held() -> std::io::Result<Sigchld> {
    // SAFETY: all-zero bytes are a valid `sigaction`, and `found` is a live local. With a null
    // new action, `sigaction` writes the action this process holds into `found`.
    unsafe {
        let mut found: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &raw mut found) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok((found.sa_sigaction, found.sa_flags & libc::SA_NOCLDWAIT != 0))
    }
}

/// `sigchld_set` installs `handler` with `flags` and an empty mask as the SIGCHLD action of the
/// whole process, and returns what [`sigchld_held`] then reads.
///
/// # Errors
///
/// `sigchld_set` returns the OS error from the first failing `sigemptyset` or `sigaction` call.
///
/// # Panics
///
/// `sigchld_set` panics with [`UNADMITTED`] before `sigaction` unless [`started_alone`] admitted
/// this process. Under a reaping action the kernel releases a child's id at its exit, and a case
/// that shares the process may still signal or wait by that id.
/// `sigchld_set` panics unless `handler` is `SIG_DFL` or `SIG_IGN`: the kernel would call any
/// other value as a function of this process.
pub(crate) fn sigchld_set(
    handler: libc::sighandler_t,
    flags: libc::c_int,
) -> std::io::Result<Sigchld> {
    assert!(
        ALONE.load(std::sync::atomic::Ordering::SeqCst),
        "{UNADMITTED}"
    );
    assert!(
        handler == libc::SIG_DFL || handler == libc::SIG_IGN,
        "{handler} names a function as the handler of SIGCHLD"
    );
    // SAFETY: all-zero bytes are a valid `sigaction`, and `new` is a live local. `sigemptyset`
    // writes `new.sa_mask`, and `sigaction` reads `new`. The assertion restricts `handler`
    // to `SIG_DFL` or `SIG_IGN`, which select kernel-defined signal dispositions.
    unsafe {
        let mut new: libc::sigaction = std::mem::zeroed();
        new.sa_sigaction = handler;
        new.sa_flags = flags;
        if libc::sigemptyset(&raw mut new.sa_mask) != 0
            || libc::sigaction(libc::SIGCHLD, &raw const new, std::ptr::null_mut()) != 0
        {
            return Err(std::io::Error::last_os_error());
        }
    }
    sigchld_held()
}

/// Separate tokens let the same process enter the `ROLE` branch while `ADMIT` remains available
/// for admission.
#[cfg(target_os = "linux")]
#[test]
fn sigchld_set_changes_the_action_only_behind_a_claim_of_started_alone() {
    const NAME: &str = "sigchld_set_changes_the_action_only_behind_a_claim_of_started_alone";
    const ROLE: &str = "KESTRIKE_RESTART_SIGCHLD_ROLE";
    const ADMIT: &str = "KESTRIKE_RESTART_SIGCHLD_ADMIT";
    if started_again(ROLE).is_none() {
        let mut role = Command::new(std::env::current_exe().expect("the test executable"));
        let admit = Start::of(&mut role, ADMIT);
        rerun(role, module_path!(), NAME, ROLE);
        admit.expect_taken();
        return;
    }
    let set = || std::panic::catch_unwind(|| sigchld_set(libc::SIG_DFL, libc::SA_NOCLDWAIT));
    let held = || sigchld_held().map_err(|error| error.raw_os_error());
    let test = case_id(module_path!(), NAME);
    assert_eq!(
        held(),
        Ok((libc::SIG_DFL, false)),
        "the action the role starts under"
    );
    assert_eq!(
        started_alone("KESTRIKE_RESTART_SIGCHLD_UNSET", &test),
        None,
        "an unset variable names no start"
    );
    let refused = set().expect_err("a call ahead of a claim of started_alone is refused");
    let message = refused.downcast_ref::<String>().expect("a message");
    assert_eq!(message, UNADMITTED);
    assert_eq!(
        held(),
        Ok((libc::SIG_DFL, false)),
        "a refused call leaves the action"
    );
    assert!(
        started_alone(ADMIT, &test).is_some(),
        "the role claims the start that admits it"
    );
    let admitted = set().expect("a call behind the claim returns");
    assert_eq!(
        admitted.map_err(|error| error.raw_os_error()),
        Ok((libc::SIG_DFL, true))
    );
}

/// `rerun` starts `launcher` with the libtest words that run the case `name` of `module` alone,
/// names a new [`Start`] to it in the variable `start`, and waits under [`bounded`] with a limit
/// of [`RERUN`]. `launcher` ends in the test executable's path. `rerun` honors explicit
/// `launcher` settings for `RUST_TEST_NOCAPTURE`. By default, `rerun` removes
/// `RUST_TEST_NOCAPTURE` from the child's environment, so libtest captures what the child's case
/// prints.
///
/// # Panics
///
/// `rerun` panics unless the run succeeds, passes one test and takes the start's token. The
/// message for a failed run holds the blocks of [`reported`].
#[cfg(target_os = "linux")]
pub(crate) fn rerun(launcher: Command, module: &str, name: &str, start: &str) {
    let (test, output, start) = reran(launcher, module, name, start);
    let stdout = decoded(&output.stdout);
    assert!(
        output.status.success(),
        "the child's case passes:\n{}",
        reported(&test, &stdout, &decoded(&output.stderr))
    );
    assert!(
        stdout.contains("test result: ok. 1 passed; 0 failed;"),
        "the child ran its one case:\n{}",
        quoted(QUOTED[0], &test, &stdout)
    );
    start.expect_taken();
}

/// `rerun_failed` starts the case as [`rerun`] does and returns the child's standard output,
/// its standard error and the blocks of [`reported`] for both.
///
/// # Panics
///
/// `rerun_failed` panics unless the child exits with status 101, reports its one case as
/// failed and takes the start's token. Signal termination fails the status check. [`bounded`]
/// enforces the [`RERUN`] time limit.
#[cfg(target_os = "linux")]
pub(crate) fn rerun_failed(
    launcher: Command,
    module: &str,
    name: &str,
    start: &str,
) -> (String, String, String) {
    let (test, output, start) = reran(launcher, module, name, start);
    let stdout = decoded(&output.stdout);
    let stderr = decoded(&output.stderr);
    let report = reported(&test, &stdout, &stderr);
    assert_eq!(
        output.status.code(),
        Some(101),
        "the child's case fails by libtest's status:\n{report}"
    );
    assert!(
        stdout.contains("test result: FAILED. 0 passed; 1 failed;"),
        "the child ran its one case:\n{}",
        quoted(QUOTED[0], &test, &stdout)
    );
    start.expect_taken();
    (stdout, stderr, report)
}

/// `quiet` runs the test executable in a child with `filter` as libtest's name filter and `own`
/// as its skip filter. [`bounded`] collects the child's stdout and stderr and enforces the time
/// limit of [`RERUN`]. `quiet` removes `RUST_TEST_NOCAPTURE` from the child's environment, so
/// libtest captures what a case prints.
///
/// # Panics
///
/// `quiet` panics unless the child passes every case it runs, prints exactly one libtest summary
/// line and that line reports a passed run, reports each of `cases` as passed, and leaves its
/// standard error empty. Each assertion failure includes the stdout and stderr blocks from
/// [`reported`].
#[cfg(target_os = "linux")]
pub(crate) fn quiet(filter: &str, own: &str, cases: &[&str]) {
    let mut child = Command::new(std::env::current_exe().expect("the test executable"));
    child.args([filter, "--skip", own]).env_remove(CAPTURE);
    let output = bounded(child, RERUN);
    let stdout = decoded(&output.stdout);
    let stderr = decoded(&output.stderr);
    if let Err(broken) = quietly(output.status.success(), &stdout, &stderr, cases) {
        panic!("{broken}:\n{}", reported(own, &stdout, &stderr));
    }
}

/// `quietly` returns `Err` with the first violated requirement of [`quiet`]. A case that
/// `selector::parse_summaries` records as failed violates [`quiet`] even when the summary
/// reports success.
#[cfg(target_os = "linux")]
fn quietly(success: bool, stdout: &str, stderr: &str, cases: &[&str]) -> Result<(), String> {
    if cases.is_empty() {
        return Err("the guard lists a case it requires".to_owned());
    }
    if !success {
        return Err("the child's cases pass".to_owned());
    }
    let (run, passed) = (Text::from(stdout), Text::from("test result: ok. "));
    let summaries = crate::test_run::summaries(&run);
    if !matches!(summaries.as_slice(), [summary] if summary.starts_with(&passed)) {
        return Err("the child printed one summary, of a passed run".to_owned());
    }
    let read = crate::selector::parse_summaries(&run)
        .map_err(|error| format!("the child's results are read: {error}"))?;
    let mut failed = read.iter().flat_map(|(_, target)| target.failed_names());
    if let Some(failed) = failed.next() {
        return Err(format!("the child reported no failed case: {failed}"));
    }
    for case in cases {
        let passed = format!("test {case} ... ok");
        if !stdout.lines().any(|line| line == passed) {
            return Err(format!("the child passed {case}"));
        }
    }
    if !stderr.is_empty() {
        return Err("the child's cases wrote to its standard error".to_owned());
    }
    Ok(())
}

/// The first run is libtest's output for two passed cases, and `quietly` takes it. Each row
/// changes one thing in that run and names the rule it breaks. The forged row is the output of
/// a child in which one case failed and a later case wrote a summary line of a passed run and
/// exited with status 0.
#[cfg(target_os = "linux")]
#[test]
fn a_run_is_quiet_only_where_it_passes_with_one_summary_and_no_failed_result_line() {
    const SUMMARY: &str = "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 0.01s\n";
    let results = "\nrunning 2 tests\ntest restart::first ... ok\ntest restart::second ... ok\n\n";
    let passed = format!("{results}{SUMMARY}\n");
    let cases = ["restart::first", "restart::second"];
    assert_eq!(quietly(true, &passed, "", &cases), Ok(()));
    let forged = passed.replace(
        "test restart::second",
        "test restart::other ... FAILED\ntest restart::second",
    );
    let failed = forged.replace("ok. 2 passed; 0 failed", "FAILED. 2 passed; 1 failed");
    let split = passed.replace(
        "test restart::second",
        "test restart::other ... \na line of the case\nFAILED\ntest restart::second",
    );
    let none: [&str; 0] = [];
    assert_eq!(
        quietly(true, &passed, "", &none),
        Err("the guard lists a case it requires".to_owned())
    );
    let rows = [
        (false, &passed, "", "the child's cases pass"),
        (
            true,
            &forged,
            "",
            "the child reported no failed case: restart::other",
        ),
        (
            true,
            &split,
            "",
            "the child reported no failed case: restart::other",
        ),
        (
            true,
            &failed,
            "",
            "the child printed one summary, of a passed run",
        ),
        (
            true,
            &format!("{passed}{SUMMARY}"),
            "",
            "the child printed one summary, of a passed run",
        ),
        (
            true,
            &results.to_owned(),
            "",
            "the child printed one summary, of a passed run",
        ),
        (
            true,
            &passed.replace("restart::second", "restart::third"),
            "",
            "the child passed restart::second",
        ),
        (
            true,
            &passed,
            "a refusal\n",
            "the child's cases wrote to its standard error",
        ),
    ];
    for (success, stdout, stderr, broken) in rows {
        let judged = quietly(success, stdout, stderr, &cases);
        assert_eq!(judged, Err(broken.to_owned()), "{stdout}{stderr}");
    }
}

#[cfg(target_os = "linux")]
const CAPTURE: &str = "RUST_TEST_NOCAPTURE";

#[cfg(target_os = "linux")]
fn reran(
    mut launcher: Command,
    module: &str,
    name: &str,
    start: &str,
) -> (String, std::process::Output, Start) {
    let test = case_id(module, name);
    launcher.args(words(&test));
    if !launcher.get_envs().any(|(name, _)| name == CAPTURE) {
        launcher.env_remove(CAPTURE);
    }
    let start = Start::of(&mut launcher, start);
    let output = bounded(launcher, RERUN);
    (test, output, start)
}

pub(crate) fn decoded(stream: &[u8]) -> String {
    let mut text = String::new();
    for chunk in stream.utf8_chunks() {
        text.push_str(chunk.valid());
        match chunk.invalid() {
            [] => {}
            [0x9b] => text.push_str("\u{1b}["),
            _ => text.push(char::REPLACEMENT_CHARACTER),
        }
    }
    text
}

/// The report of the test `test`: its standard output and its standard error, each a block of
/// [`quoted`]. Both headers name `test`, whichever cases the started process ran.
#[cfg(target_os = "linux")]
pub(crate) fn reported(test: &str, stdout: &str, stderr: &str) -> String {
    [stdout, stderr]
        .iter()
        .zip(QUOTED)
        .map(|(stream, open)| quoted(open, test, stream))
        .collect()
}

/// `quoted` writes the block that `red_green::expected` reads as the lines `test` printed in
/// `stream`: the header of `open` and `test`, then `stream` with a [`QUOTE`] at its start and behind
/// each of its line breaks, the breaks of [`Text::line_ranges`]. The block holds no `QUOTE` behind a
/// final LF of `stream`, and one LF more where `stream` holds text and ends in none. One empty
/// line ends the block. Every other line of
/// the block that a reader of [`Text::line_ranges`] finds is the header or opens with `QUOTE`, so
/// the libtest summary of `test` reads as no summary of the test that prints the block.
///
/// # Panics
///
/// `quoted` panics where `test` holds a line break, which would end the header inside the ID.
#[cfg(target_os = "linux")]
fn quoted(open: &str, test: &str, stream: &str) -> String {
    let broken = |code: char| crate::text::is_line_break(code.into());
    assert!(!test.contains(broken), "a test ID is one line: {test:?}");
    let mut block = format!("{open}{test}\n");
    let mut end = 0;
    for line in Text::from(stream).line_ranges() {
        block.push_str(&stream[end..line.start]);
        block.push_str(QUOTE);
        block.push_str(&stream[line.clone()]);
        end = line.end;
    }
    let last = &stream[end..];
    block.push_str(last);
    if !(stream.is_empty() || last.ends_with('\n')) {
        if !last.is_empty() {
            block.push_str(QUOTE);
        }
        block.push('\n');
    }
    block.push('\n');
    block
}

#[cfg(target_os = "linux")]
const CHILD: &str = "restart::a_child_case";

/// Each line break of [`Text::line_ranges`]: the ten code points and CR LF.
#[cfg(target_os = "linux")]
fn breaks() -> Vec<String> {
    let mut breaks: Vec<String> = (0..=0x10_ffff)
        .filter(|&code| crate::text::is_line_break(code))
        .map(|code| {
            char::from_u32(code)
                .expect("a line break is a character")
                .into()
        })
        .collect();
    assert_eq!(breaks.len(), 10, "{breaks:?}");
    breaks.push("\r\n".to_owned());
    breaks
}

#[cfg(target_os = "linux")]
#[test]
fn a_quoted_block_gives_the_reproducer_no_summary_line_behind_any_line_break() {
    use crate::test_run::summaries;

    const SUMMARY: &str = "test result: FAILED. 0 passed; 1 failed";
    for ended in breaks() {
        let stream = format!("a child line{ended}{SUMMARY}{ended}a last line");
        assert_eq!(
            summaries(&Text::from(stream.as_str())),
            [Text::from(SUMMARY)],
            "{ended:?}: the reproducer reads the child's own summary"
        );
        let block = quoted(QUOTED[0], CHILD, &stream);
        assert_eq!(
            block,
            format!(
                "quoted stdout of {CHILD}\n| a child line{ended}| {SUMMARY}{ended}| a last line\n\n"
            ),
            "{ended:?}"
        );
        assert_eq!(
            summaries(&Text::from(block.as_str())),
            Vec::<Text>::new(),
            "{ended:?}: a quoted line reads as a summary"
        );
    }
    let rows = [
        ("", ""),
        ("a", "| a\n"),
        ("a\n", "| a\n"),
        ("a\r\n", "| a\r\n"),
        ("\n", "| \n"),
        ("a\u{b}", "| a\u{b}| \n"),
        ("\r", "| \r| \n"),
        ("\n\u{b}a\r\n\r", "| \n| \u{b}| a\r\n| \r| \n"),
    ];
    for (stream, lines) in rows {
        assert_eq!(
            quoted(QUOTED[1], CHILD, stream),
            format!("quoted stderr of {CHILD}\n{lines}\n"),
            "{stream:?}"
        );
    }
    let broken = std::panic::catch_unwind(|| quoted(QUOTED[0], "a::b\u{b}test result: ok", ""));
    assert!(broken.is_err(), "a test ID that holds a line break");
}

/// The text red-green keeps of a block is the text it keeps of the stream under the block's own
/// test ID, between the NUL of the header and the NUL behind the block, whatever break ends the
/// stream's lines and whether or not the stream ends in one.
#[cfg(target_os = "linux")]
#[test]
fn red_green_reads_a_quoted_block_as_the_stream_its_test_printed() {
    use crate::red_green::evidence::STREAMS;
    use crate::red_green::expected::unframed;

    let own = Text::from("a::parent_case");
    let edge = Text::from("\0\n");
    for ended in breaks() {
        for last in ["", ended.as_str(), "\n"] {
            let stream = format!(
                "running 1 test{ended}first payload line{ended}second payload line{ended}{ended}\
                 stack backtrace:{ended}   0: f{ended}test {CHILD} ... FAILED{ended}| a line{ended}\
                 test a::parent_case ... ok{ended}test result: FAILED. 0 passed; 1 failed{last}"
            );
            let printed = if stream.ends_with('\n') {
                stream.clone()
            } else {
                format!("{stream}\n")
            };
            let kept = unframed(printed.as_bytes(), &Text::from(CHILD), STREAMS[0]);
            let block = quoted(QUOTED[0], CHILD, &stream);
            assert_eq!(
                unframed(block.as_bytes(), &own, STREAMS[0]),
                Text::join("", [&edge, &kept, &edge, &Text::from("\n")]),
                "{ended:?} {last:?}"
            );
        }
    }
    let lines = Text::from(
        "\0\n\0\nfirst payload line\nsecond payload line\n\n\0\n\0\n\0\n| a line\n\
         test a::parent_case ... ok\n\0\n\0\n\n",
    );
    let stream = "running 1 test\nfirst payload line\nsecond payload line\n\n\
                  stack backtrace:\n   0: f\ntest restart::a_child_case ... FAILED\n| a line\n\
                  test a::parent_case ... ok\ntest result: FAILED. 0 passed; 1 failed\n";
    let block = quoted(QUOTED[0], CHILD, stream);
    assert_eq!(unframed(block.as_bytes(), &own, STREAMS[0]), lines);
}

/// The report holds one block for each stream, so the header of the second stands between the
/// last line of standard output and the first line of standard error.
#[cfg(target_os = "linux")]
#[test]
fn the_report_of_a_rerun_keeps_its_two_streams_in_blocks_of_their_own() {
    use crate::red_green::evidence::STREAMS;
    use crate::red_green::expected::unframed;

    let report = reported(
        CHILD,
        "running 1 test\nfirst payload line",
        "second payload line\nthird line\n",
    );
    assert_eq!(
        report,
        format!(
            "quoted stdout of {CHILD}\n| running 1 test\n| first payload line\n\n\
             quoted stderr of {CHILD}\n| second payload line\n| third line\n\n"
        )
    );
    let message = format!("the child's case passes:\n{report}");
    assert_eq!(
        unframed(
            message.as_bytes(),
            &Text::from("a::parent_case"),
            STREAMS[0]
        ),
        Text::from(
            "the child's case passes:\n\0\n\0\nfirst payload line\n\0\n\n\0\n\
             second payload line\nthird line\n\0\n\n"
        )
    );
    assert_eq!(
        reported(CHILD, "", ""),
        format!("{}{CHILD}\n\n{}{CHILD}\n\n", QUOTED[0], QUOTED[1])
    );
}

/// The child's stdout includes the rerun test's report, so the child's report holds a block inside
/// a block. red-green retains the same payload from the outer block as from the child's stdout by
/// using the child's test ID for both.
#[cfg(target_os = "linux")]
#[test]
fn red_green_reads_a_block_inside_a_block_by_the_test_id_of_the_inner_block() {
    use crate::red_green::evidence::STREAMS;
    use crate::red_green::expected::unframed;
    use crate::test_run::summaries;

    const INNER: &str = "restart::an_inner_case";
    let own = Text::from("a::parent_case");
    let edge = Text::from("\0\n");
    for ended in breaks() {
        let printed = format!(
            "running 1 test{ended}first payload line{ended}second payload line{ended}\
             test {INNER} ... FAILED{ended}test result: FAILED. 0 passed; 1 failed{ended}"
        );
        let inner = reported(INNER, &printed, "an inner error line");
        let stream = format!(
            "running 1 test{ended}the child's case passes:\n{inner}test {CHILD} ... FAILED{ended}\
             test result: FAILED. 0 passed; 1 failed\n"
        );
        let kept = unframed(stream.as_bytes(), &Text::from(CHILD), STREAMS[0]);
        let block = quoted(QUOTED[0], CHILD, &stream);
        assert_eq!(
            unframed(block.as_bytes(), &own, STREAMS[0]),
            Text::join("", [&edge, &kept, &edge, &Text::from("\n")]),
            "{ended:?}"
        );
        assert_eq!(
            summaries(&Text::from(block.as_str())),
            Vec::<Text>::new(),
            "{ended:?}"
        );
    }
    let inner = reported(
        INNER,
        "running 1 test\nfirst payload line\nsecond payload line\n\
         test restart::an_inner_case ... FAILED\ntest result: FAILED. 0 passed; 1 failed\n",
        "an inner error line\n",
    );
    let stream =
        format!("running 1 test\nthe child's case passes:\n{inner}test {CHILD} ... FAILED\n");
    let report = reported(CHILD, &stream, "");
    assert_eq!(
        report,
        format!(
            "quoted stdout of {CHILD}\n| running 1 test\n| the child's case passes:\n\
             | quoted stdout of {INNER}\n| | running 1 test\n| | first payload line\n\
             | | second payload line\n| | test {INNER} ... FAILED\n\
             | | test result: FAILED. 0 passed; 1 failed\n| \n| quoted stderr of {INNER}\n\
             | | an inner error line\n| \n| test {CHILD} ... FAILED\n\n\
             quoted stderr of {CHILD}\n\n"
        )
    );
    let kept = unframed(report.as_bytes(), &own, STREAMS[0]);
    assert_eq!(
        kept,
        Text::from(
            "\0\n\0\nthe child's case passes:\n\0\n\0\nfirst payload line\nsecond payload line\n\
             \0\n\0\n\0\n\n\0\nan inner error line\n\0\n\n\0\n\0\n\n\0\n\0\n\n"
        )
    );
    for framing in ["test result:", "an_inner_case", "running 1 test", "quoted"] {
        assert!(
            !kept.contains(&Text::from(framing)),
            "{framing:?} in {kept:?}"
        );
    }
    let stream = format!("{}| second\n", reported(INNER, "", "first\n"));
    let kept = unframed(reported(CHILD, &stream, "").as_bytes(), &own, STREAMS[0]);
    assert_eq!(
        kept,
        Text::from("\0\n\0\n\0\n\n\0\nfirst\n\0\n\n| second\n\0\n\n\0\n\0\n\n"),
        "a line of the child behind the inner report keeps its own prefix"
    );
}

/// With `RUST_TEST_NOCAPTURE=1` and one test thread, libtest writes the opening of the child's
/// result line and the child's first printed line on one line. red-green keeps the printed text
/// behind a NUL that stands for the opening.
#[cfg(target_os = "linux")]
#[test]
fn red_green_keeps_the_line_an_uncaptured_child_prints_behind_the_opening_of_its_result_line() {
    use crate::red_green::evidence::STREAMS;
    use crate::red_green::expected::unframed;

    const START: &str = "KESTRIKE_RESTART_UNCAPTURED_RERUN";
    const NAME: &str =
        "red_green_keeps_the_line_an_uncaptured_child_prints_behind_the_opening_of_its_result_line";
    const PRINTED: &str = "trace hash differs";
    const UNTERMINATED: &str = "KESTRIKE_RESTART_UNCAPTURED_UNTERMINATED";
    if started_again(START).is_some() {
        if std::env::var_os(UNTERMINATED).is_some() {
            print!("{PRINTED}");
        } else {
            println!("{PRINTED}");
        }
        panic!("the child's case fails");
    }
    let child = case_id(module_path!(), NAME);
    for (unterminated, printed, kept_line) in [
        (false, format!("{PRINTED}\n"), format!("\n\0{PRINTED}\n")),
        (
            true,
            format!("{PRINTED}FAILED\n"),
            format!("\n\0{PRINTED}\0\n"),
        ),
    ] {
        let mut launcher = Command::new(std::env::current_exe().expect("the test executable"));
        launcher.env(CAPTURE, "1");
        if unterminated {
            launcher.env(UNTERMINATED, "1");
        } else {
            launcher.env_remove(UNTERMINATED);
        }
        let (stdout, _, report) = rerun_failed(launcher, module_path!(), NAME, START);
        assert!(
            stdout.contains(&format!("\ntest {child} ... {printed}")),
            "{unterminated}: {stdout}"
        );
        let kept = unframed(report.as_bytes(), &Text::from("a::parent_case"), STREAMS[0]);
        assert!(
            kept.contains(&Text::from(kept_line)),
            "{unterminated}: {kept:?}"
        );
        for framing in [NAME, "FAILED"] {
            assert!(
                !kept.contains(&Text::from(framing)),
                "{unterminated}: {framing:?} in {kept:?}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
fn terminal(directory: &Path, name: &str, reset: &[u8], select: Option<&[u8]>) {
    const RESET: usize = 39;
    const COLORS: usize = 13;
    const FOREGROUND: usize = 359;
    let (numbers, strings) = match select {
        Some(_) => (COLORS + 1, FOREGROUND + 2),
        None => (0, RESET + 1),
    };
    let mut table = Vec::new();
    let mut offsets = vec![u16::MAX; strings];
    let mut placed = |at: usize, string: &[u8]| {
        offsets[at] = u16::try_from(table.len()).expect("a short table");
        table.extend_from_slice(string);
        table.push(0);
    };
    placed(RESET, reset);
    for (at, string) in select
        .into_iter()
        .flat_map(|select| [select; 2])
        .enumerate()
    {
        placed(FOREGROUND + at, string);
    }
    let names = name.len() + 1;
    let header = [0o432, names, 0, numbers, strings, table.len()];
    let mut entry: Vec<u8> = header
        .iter()
        .flat_map(|word| u16::try_from(*word).expect("a short entry").to_le_bytes())
        .collect();
    entry.extend_from_slice(name.as_bytes());
    entry.resize(entry.len() + 1 + names % 2, 0);
    let colors = |at: usize| if at == COLORS { 8 } else { u16::MAX };
    entry.extend((0..numbers).flat_map(|at| colors(at).to_le_bytes()));
    entry.extend(offsets.iter().flat_map(|offset| offset.to_le_bytes()));
    entry.extend_from_slice(&table);
    let initial = directory.join(&name[..1]);
    std::fs::create_dir_all(&initial).expect("the entry's directory is made");
    std::fs::write(initial.join(name), entry).expect("the entry is written");
}

#[cfg(target_os = "linux")]
#[test]
fn red_green_frames_the_outcome_libtest_writes_under_a_padded_reset_and_under_the_8_bit_csi() {
    use crate::red_green::evidence::STREAMS;
    use crate::red_green::expected::unframed;

    const START: &str = "KESTRIKE_RESTART_TERMINAL_RERUN";
    const NAME: &str =
        "red_green_frames_the_outcome_libtest_writes_under_a_padded_reset_and_under_the_8_bit_csi";
    const PRINTED: &str = "trace hash differs\u{1b}[39m";
    if started_again(START).is_some() {
        print!("{PRINTED}");
        panic!("the child's case fails");
    }
    let entries = Scratch::new("terminal-entries");
    let child = case_id(module_path!(), NAME);
    type Row<'a> = (&'a str, &'a [u8], Option<&'a [u8]>, &'a [u8]);
    let rows: [Row; 2] = [
        (
            "kestrike-padded",
            b"\x1b[m\x0f$<2>",
            None,
            b"FAILED\x1b[m\x0f$<2>",
        ),
        (
            "kestrike-eight",
            b"\x9b0m\x1b(B",
            Some(b"\x9b3%p1%dm"),
            b"\x9b31mFAILED\x9b0m\x1b(B",
        ),
    ];
    for (name, reset, select, outcome) in rows {
        terminal(&entries.0, name, reset, select);
        let mut launcher = Command::new(std::env::current_exe().expect("the test executable"));
        launcher
            .args(["--color", "always"])
            .env(CAPTURE, "1")
            .env("TERMINFO", &entries.0)
            .env("TERM", name);
        let (_, output, start) = reran(launcher, module_path!(), NAME, START);
        start.expect_taken();
        let line = [format!("\ntest {child} ... {PRINTED}").as_bytes(), outcome].concat();
        assert!(
            output.stdout.windows(line.len()).any(|held| held == line),
            "{name}: premise: libtest writes the entry's sequences: {:?}",
            String::from_utf8_lossy(&output.stdout)
        );
        let kept = unframed(&output.stdout, &Text::from(child.as_str()), STREAMS[0]);
        assert!(
            kept.contains(&Text::from(format!("\n\0{PRINTED}\0\n"))),
            "{name}: {kept:?}"
        );
        assert!(!kept.contains(&Text::from("FAILED")), "{name}: {kept:?}");
        let report = reported(&child, &decoded(&output.stdout), &decoded(&output.stderr));
        let relayed = unframed(report.as_bytes(), &Text::from("a::parent"), STREAMS[0]);
        assert!(
            relayed.contains(&Text::from(PRINTED)),
            "{name}: {relayed:?}"
        );
        assert!(
            !relayed.contains(&Text::from("FAILED")),
            "{name}: {relayed:?}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_uncaptured_child_case_passes_where_its_environment_sets_the_unterminated_arm_s_variable() {
    passes_under(
        module_path!(),
        "red_green_keeps_the_line_an_uncaptured_child_prints_behind_the_opening_of_its_result_line",
        &["KESTRIKE_RESTART_UNCAPTURED_UNTERMINATED=1"],
    );
}

/// The case fails where `rerun` started it and passes where libtest did: `rerun`'s message for the
/// failed run holds the child's libtest report, which names the child's test ID, and red-green
/// keeps of it the lines the child's test printed, under the ID of another test.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_rerun_reports_blocks_that_red_green_reads_by_the_test_id_of_the_child() {
    use std::io::Write;

    use crate::red_green::evidence::STREAMS;
    use crate::red_green::expected::unframed;
    use crate::test_run::summaries;

    const START: &str = "KESTRIKE_RESTART_FAILED_RERUN";
    const NAME: &str =
        "a_failed_rerun_reports_blocks_that_red_green_reads_by_the_test_id_of_the_child";
    const PRINTED: &str = "a line of the child\u{b}and its end behind a vertical tab";
    const PAYLOAD: &str = "first payload line\nsecond payload line";
    const ERROR: &str = "the child's own standard error";
    if started_again(START).is_some() {
        println!("{PRINTED}");
        std::io::stderr()
            .write_all(ERROR.as_bytes())
            .expect("the child writes its standard error");
        panic!("{PAYLOAD}");
    }
    let launcher = Command::new(std::env::current_exe().expect("the test executable"));
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        rerun(launcher, module_path!(), NAME, START)
    }))
    .expect_err("the child's case fails");
    let message = failed
        .downcast_ref::<String>()
        .expect("the message is formatted");
    let child = format!("restart::{NAME}");
    for line in [
        format!("\n{}{child}\n", QUOTED[0]),
        format!("\n| test {child} ... FAILED\n"),
        format!("\n| ---- {child} stdout ----\n"),
        format!("\n|     {child}\n"),
        "\n| test result: FAILED. 0 passed; 1 failed;".to_owned(),
    ] {
        assert!(message.contains(&line), "{line:?} in {message}");
    }
    assert!(
        message.ends_with(&format!("\n{}{child}\n| {ERROR}\n\n", QUOTED[1])),
        "{message}"
    );
    assert_eq!(
        summaries(&Text::from(message.as_str())),
        Vec::<Text>::new(),
        "{message}"
    );
    let kept = unframed(
        message.as_bytes(),
        &Text::from("a::parent_case"),
        STREAMS[0],
    );
    for held in [PRINTED, PAYLOAD] {
        assert!(kept.contains(&Text::from(held)), "{held:?} in {kept:?}");
    }
    for framing in [NAME, "test result:", "running 1 test", "failures:"] {
        assert!(
            !kept.contains(&Text::from(framing)),
            "{framing:?} in {kept:?}"
        );
    }
    assert!(
        kept.ends_with(&Text::from(format!("\0\n{ERROR}\n\0\n\n"))),
        "{kept:?}"
    );
}

/// With `RUST_TEST_NOCAPTURE=1`, libtest prints a failed case's lines outside the
/// `---- <test> stdout ----` block in a failed rerun's report.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_rerun_reports_its_child_s_captured_lines_under_an_inherited_nocapture() {
    passes_under(
        module_path!(),
        "a_failed_rerun_reports_blocks_that_red_green_reads_by_the_test_id_of_the_child",
        &["RUST_TEST_NOCAPTURE=1"],
    );
}
