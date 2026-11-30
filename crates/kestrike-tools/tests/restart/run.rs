//! These Linux tests check token lifetime in a start's directory, single-process claims on a
//! shell's token, and the bound on chains of unclaimed starts.

use std::ffi::OsStr;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use kestrike_tools::paths::single;
use kestrike_tools::shell;
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;

use super::token::{
    DEEPEST, TOKEN, answered, bound_the_chain, expect_child, parent_in, parent_of, removed,
    started_again, starts_above, unclaimed,
};

const LIMIT: Duration = Duration::from_secs(300);

pub(crate) fn own_proc() {
    let status = fs::read_to_string("/proc/self/status")
        .unwrap_or_else(|error| panic!("/proc/self/status: {error}"));
    assert!(
        own_view(&status, std::process::id()),
        "/proc numbers the processes of another namespace than this process's own"
    );
}

fn own_view(status: &str, id: u32) -> bool {
    let mut lines = status
        .lines()
        .filter_map(|line| line.strip_prefix("NStgid:"));
    let (Some(ids), None) = (lines.next(), lines.next()) else {
        return false;
    };
    let mut ids = ids.split_ascii_whitespace();
    ids.next() == Some(id.to_string().as_str()) && ids.next().is_none()
}

/// `Start` owns the directory of one start's token.
/// The directory goes when the `Start` drops, so the caller keeps the `Start` until the child's claim.
pub(crate) struct Start {
    made: Removed,
    place: PathBuf,
}

impl Start {
    /// The child finds the token through `variable`, which `of` sets in `command`'s environment.
    pub(crate) fn of(command: &mut Command, variable: &str) -> Self {
        let made = Removed::new("start");
        let place = made.0.clone();
        expect_child(&place);
        command.env(variable, &place);
        Self { made, place }
    }

    /// The final component of the path in `variable` identifies `name` to the child.
    ///
    /// # Panics
    ///
    /// `named` panics unless `name` is a single path component.
    pub(crate) fn named(command: &mut Command, variable: &str, name: &str) -> Self {
        assert!(
            single(OsStr::new(name)),
            "{name:?} is no one name of a directory"
        );
        let made = Removed::new("start");
        let place = made.0.join(name);
        fs::create_dir(&place).expect("the named directory is made");
        expect_child(&place);
        command.env(variable, &place);
        Self { made, place }
    }

    pub(crate) fn taken(&self) -> bool {
        !unclaimed(&self.place)
    }
}

/// The shell must `exec` the test executable so that `$$` matches the PID used by [`started_by_shell`].
/// The line exits 125 where `variable` holds a relative path or the token cannot be created.
pub(crate) fn shell_token(variable: &str) -> String {
    format!(
        "case \"${{{variable}}}\" in /*) : > \"${{{variable}}}/{TOKEN}.$$\" || exit 125 ;; *) exit 125 ;; esac\n"
    )
}

pub(crate) fn shell_word(path: &Path) -> String {
    shell::join(&[Text::from_os(path.as_os_str())]).to_string()
}

/// Returns the directory in `variable` when this process removes the token named by its own process id.
/// A [`shell_token`] line creates that token.
pub(crate) fn started_by_shell(variable: &str) -> Option<PathBuf> {
    answered(true, variable, || {
        claimed_by_id(PathBuf::from(std::env::var_os(variable)?))
    })
}

fn claimed_by_id(place: PathBuf) -> Option<PathBuf> {
    let token = place.join(format!("{TOKEN}.{}", std::process::id()));
    (place.is_absolute() && removed(&token)).then_some(place)
}

/// `left` records the entry names in the directory the run's variables named, after the command exits.
pub(crate) struct Ran {
    pub(crate) output: Output,
    pub(crate) shown: String,
    pub(crate) left: Vec<String>,
}

impl Ran {
    pub(crate) fn passed(&self) -> String {
        let stdout = String::from_utf8_lossy(&self.output.stdout).into_owned();
        assert!(self.output.status.success(), "{}", self.shown);
        assert!(stdout.contains("1 passed"), "{}", self.shown);
        assert_eq!(self.left, Vec::<String>::new(), "{}", self.shown);
        stdout
    }

    fn refused(&self, sentence: &str) {
        assert_eq!(self.output.status.code(), Some(101), "{}", self.shown);
        assert!(self.shown.contains(sentence), "{}", self.shown);
        assert_eq!(self.left, Vec::<String>::new(), "{}", self.shown);
    }
}

pub(crate) fn role_needs_its_token(case: &str, variables: &[&str], token: &str, sentence: &str) {
    assert!(
        variables.contains(&token),
        "{token} is one of {variables:?}"
    );
    without_token(case, variables).passed();
    with_shell_token(case, variables, token).refused(sentence);
}

/// `Removed` recursively removes its directory under `CARGO_TARGET_TMPDIR` on drop.
struct Removed(PathBuf);

impl Removed {
    fn new(label: &str) -> Self {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let prefix = format!("kestrike-tools-restart-{label}-");
        Self(make_temp_dir(&prefix, parent).expect("the directory is made"))
    }

    fn entries(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.0)
            .expect("the directory lists")
            .map(|entry| {
                let name = entry.expect("the directory lists").file_name();
                name.to_string_lossy().into_owned()
            })
            .collect();
        names.sort_unstable();
        names
    }
}

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn without_token(case: &str, variables: &[&str]) -> Ran {
    without_token_with(case, variables, &[])
}

pub(crate) fn without_token_with(case: &str, variables: &[&str], values: &[(&str, &str)]) -> Ran {
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args(["--exact", case, "--nocapture", "--test-threads", "1"])
        .envs(values.iter().copied());
    ran(case, command, variables)
}

fn with_shell_token(case: &str, variables: &[&str], token: &str) -> Ran {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(format!("{}exec \"$0\" \"$@\" 3>&1", shell_token(token)))
        .arg(std::env::current_exe().expect("the test executable"))
        .args(["--exact", case, "--nocapture", "--test-threads", "1"])
        .env_clear()
        .env("TMPDIR", std::env::temp_dir());
    ran(case, command, variables)
}

pub(crate) fn wrapper_starts_its_role(wrapper: impl FnOnce(&Path) -> String, sentence: &str) {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Removed::new("wrapper");
    let starts = scratch.0.join("it's a \\ \"dir");
    fs::create_dir(&starts).expect("the directory is made");
    let file = starts.join("stand-in");
    fs::write(&file, wrapper(&starts)).expect("the wrapper is written");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700))
        .expect("the wrapper is made executable");
    let mut command = Command::new(&file);
    command.env_clear().env("TMPDIR", std::env::temp_dir());
    bound_the_chain();
    let output = bounded(command, LIMIT);
    let shown = format!(
        "{}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(101), "{shown}");
    assert!(shown.contains(sentence), "{shown}");
    let left: Vec<_> = fs::read_dir(&starts)
        .expect("the directory lists")
        .map(|entry| entry.expect("the directory lists").file_name())
        .collect();
    assert_eq!(left, ["stand-in"], "{shown}");
}

/// All environment variables listed in `variables` point to the same initially empty directory.
fn ran(case: &str, mut command: Command, variables: &[&str]) -> Ran {
    let place = Removed::new("no-token");
    for variable in variables {
        command.env(variable, &place.0);
    }
    bound_the_chain();
    let output = bounded(command, LIMIT);
    let left = place.entries();
    let shown = format!(
        "{case}: {}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ran {
        output,
        shown,
        left,
    }
}

/// The output of `command`, started as the leader of a process group of its own, which must end
/// and close both its streams within `limit`. Two threads read its streams while this one holds the
/// child, which stays unreaped until both readers end; past the limit the child's group is killed
/// while the child stands unreaped, and then the child is reaped. The child gets `SIGKILL` when the
/// thread that started it ends. That signal reaches the direct child alone, and the kill at the
/// limit reaches the child's own process group alone.
///
/// # Panics
///
/// `bounded` panics before it starts the child where SIGCHLD is ignored or carries
/// `SA_NOCLDWAIT`: the kernel would reap the child, and the group's number could pass to other
/// processes before the kill. The group stays the case's while this thread is the child's one
/// waiter and SIGCHLD stays waitable until the kill.
pub(crate) fn bounded(mut command: Command, limit: Duration) -> Output {
    let shown = format!("{command:?}");
    if let Err(reason) = waitable() {
        panic!("{shown} is not started: {reason}");
    }
    let parent = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    // `prctl` reads its four variadic operands as `unsigned long` values.
    let death = libc::c_ulong::try_from(libc::SIGKILL).expect("a signal number fits");
    let unused: libc::c_ulong = 0;
    // SAFETY: the closure runs in the child between fork and exec and calls only `prctl` and
    // `getppid`, which are async-signal-safe and touch no memory of the parent.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    let drain = |stream: Option<Box<dyn std::io::Read + Send>>| {
        let mut stream = stream.expect("the stream is piped");
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).expect("the stream reads");
            bytes
        })
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
    );
    let begun = std::time::Instant::now();
    let status = loop {
        if stdout.is_finished()
            && stderr.is_finished()
            && let Some(status) = child.try_wait().expect("the child is waited for")
        {
            break status;
        }
        if begun.elapsed() > limit {
            let group = -libc::pid_t::try_from(child.id()).expect("a process id fits");
            // SAFETY: `kill` takes a process group and a signal number and touches no memory of
            // this process; the group's leader stands unreaped and SIGCHLD was waitable at the
            // start, so the group is this case's while this thread is the leader's one waiter.
            let killed = unsafe { libc::kill(group, libc::SIGKILL) };
            let reaped = child.wait();
            panic!("{shown} ran past {limit:?}; kill {killed}, wait {reaped:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Output {
        status,
        stdout: stdout.join().expect("the reader of standard output ends"),
        stderr: stderr.join().expect("the reader of standard error ends"),
    }
}

/// `waitable` rejects a `SIGCHLD` action with handler `SIG_IGN` or flag `SA_NOCLDWAIT` because the
/// kernel reaps children on exit in either case.
fn waitable() -> Result<(), String> {
    // SAFETY: all-zero bytes are a valid `sigaction`. With a null new action, `sigaction` preserves
    // the installed action and copies it into `current`, a local owned by the block.
    let current = unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut current) != 0 {
            let error = std::io::Error::last_os_error();
            return Err(format!("the action of SIGCHLD cannot be read: {error}"));
        }
        current
    };
    if current.sa_sigaction == libc::SIG_IGN {
        Err("SIGCHLD is ignored, so the kernel reaps the child".to_owned())
    } else if current.sa_flags & libc::SA_NOCLDWAIT != 0 {
        Err("SIGCHLD carries SA_NOCLDWAIT, so the kernel reaps the child".to_owned())
    } else {
        Ok(())
    }
}

#[test]
fn a_start_s_directory_holds_the_token_until_it_is_claimed_and_goes_on_drop() {
    let mut command = Command::new("/bin/true");
    let start = Start::of(&mut command, "A_START");
    let place = start.place.clone();
    let named: Vec<_> = command
        .get_envs()
        .filter(|(name, _)| *name == "A_START")
        .collect();
    assert_eq!(
        named,
        [(std::ffi::OsStr::new("A_START"), Some(place.as_os_str()))]
    );
    assert_eq!(start.made.entries(), [TOKEN]);
    assert!(!start.taken());
    assert_eq!(
        super::claimed(place.clone().into_os_string()),
        Some(place.clone())
    );
    assert!(start.taken());
    assert_eq!(start.made.entries(), Vec::<String>::new());
    drop(start);
    assert!(
        fs::symlink_metadata(&place).is_err(),
        "the directory is gone"
    );
}

#[test]
fn a_shell_s_token_carries_its_process_id_and_one_process_claims_it() {
    let place = Removed::new("shell-token");
    let token = shell_token("A_SHELL_START");
    assert_eq!(
        token,
        "case \"${A_SHELL_START}\" in /*) : > \"${A_SHELL_START}/started-again.$$\" || exit 125 ;; \
         *) exit 125 ;; esac\n"
    );
    let run = |directory: &Path| {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", &format!("{token}exit 7")])
            .current_dir(&place.0)
            .env_clear()
            .env("A_SHELL_START", directory);
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the shell starts");
        let id = child.id();
        let output = child.wait_with_output().expect("the shell ends");
        (id, output)
    };
    let (id, output) = run(&place.0);
    assert_eq!(output.status.code(), Some(7), "{output:?}");
    assert_eq!(place.entries(), [format!("{TOKEN}.{id}")]);
    for refused in [place.0.join("missing"), PathBuf::from(".")] {
        let (_, output) = run(&refused);
        assert!(
            !output.status.success() && output.status.code() != Some(7),
            "{output:?}"
        );
        assert_eq!(place.entries(), [format!("{TOKEN}.{id}")]);
    }

    assert_eq!(claimed_by_id(place.0.clone()), None, "another process's id");
    let own = place.0.join(format!("{TOKEN}.{}", std::process::id()));
    fs::File::create_new(&own).expect("the token of this process is made");
    assert_eq!(claimed_by_id(place.0.clone()), Some(place.0.clone()));
    assert_eq!(
        claimed_by_id(place.0.clone()),
        None,
        "the token names one start"
    );
    assert_eq!(place.entries(), [format!("{TOKEN}.{id}")]);
}

fn relative_to(directory: &Path) -> PathBuf {
    let here = std::env::current_dir().expect("the working directory is known");
    let mut path = PathBuf::new();
    for _ in here.components().skip(1) {
        path.push("..");
    }
    path.join(directory.strip_prefix("/").expect("an absolute directory"))
}

#[test]
fn a_relative_directory_names_no_start_and_keeps_its_token() {
    let place = Removed::new("relative");
    let relative = relative_to(&place.0);
    assert!(relative.is_relative());
    expect_child(&place.0);
    let own = format!("{TOKEN}.{}", std::process::id());
    fs::File::create_new(place.0.join(&own)).expect("the token of this process is made");
    assert!(fs::symlink_metadata(relative.join(TOKEN)).is_ok());
    assert_eq!(super::claimed(relative.clone().into_os_string()), None);
    assert_eq!(claimed_by_id(relative), None);
    assert_eq!(place.entries(), [TOKEN.to_owned(), own]);
    assert_eq!(claimed_by_id(place.0.clone()), Some(place.0.clone()));
    assert_eq!(
        super::claimed(place.0.clone().into_os_string()),
        Some(place.0.clone())
    );
}

#[test]
fn a_token_that_cannot_be_looked_up_is_no_claimed_token() {
    let scratch = Removed::new("lookup");
    assert!(!unclaimed(&scratch.0));
    assert!(!unclaimed(&scratch.0.join("missing")));
    fs::File::create_new(scratch.0.join("file")).expect("the file is made");
    assert!(!unclaimed(&scratch.0.join("file")));
    std::os::unix::fs::symlink(TOKEN, scratch.0.join(TOKEN)).expect("the link is made");
    assert!(unclaimed(&scratch.0), "a link at the name stands there");
    let place = scratch.0.join("loop");
    std::os::unix::fs::symlink("loop", &place).expect("the link is made");
    let payload = std::panic::catch_unwind(|| unclaimed(&place)).expect_err("the lookup fails");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(
        message.starts_with(&format!("{}: ", place.join(TOKEN).display())),
        "{message}"
    );
}

#[test]
fn a_named_start_takes_one_name_of_a_directory() {
    let outside = Removed::new("named");
    let escape = outside.0.join("escape");
    let absolute = escape.to_str().expect("a scratch path is UTF-8");
    for name in ["", ".", "..", "a/b", "a/", "../escape", absolute] {
        let mut command = Command::new("/bin/true");
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Start::named(&mut command, "A_NAMED_START", name)
        }));
        assert!(refused.is_err(), "{name:?}");
        assert_eq!(command.get_envs().count(), 0, "{name:?}");
    }
    assert_eq!(outside.entries(), Vec::<String>::new());
    let mut command = Command::new("/bin/true");
    let start = Start::named(&mut command, "A_NAMED_START", "words");
    assert_eq!(start.place.file_name(), Some(OsStr::new("words")));
    assert_eq!(start.place.parent(), Some(start.made.0.as_path()));
    assert!(!start.taken());
}

#[test]
fn a_stat_record_gives_the_parent_behind_any_command_name() {
    assert_eq!(parent_in(b"4242 (a (b) c) S 17 4242 4242 0 -1"), Some(17));
    assert_eq!(parent_in(b"4242 (tools-12345678\xc3) S 17 4242"), Some(17));
    assert_eq!(parent_in(b"4242 (sh) R 1 4242"), Some(1));
    assert_eq!(parent_in(b"1 (init) S 0 1 1"), Some(0));
    assert_eq!(parent_in(b"4242 (sh"), None);
    assert_eq!(parent_in(b"4242 (sh) R"), None);
    assert_eq!(parent_in(b"4242 (sh) R parent"), None);
    assert_eq!(parent_in(b"4242 (sh) R \xc3 17"), None);
}

#[test]
fn a_status_of_one_matching_id_is_this_process_s_own_view() {
    assert!(own_view("Name:\tsh\nNStgid:\t40\nNSpid:\t40\n", 40));
    for other in [
        "Name:\tsh\nNSpid:\t40\n",
        "NStgid:\t41\n",
        "NStgid:\t40\t40\n",
        "NStgid:\t7\t40\n",
        "NStgid:\t40\t7\n",
        "NStgid:\n",
        "NStgid:\t40\nNStgid:\t40\n",
        "",
    ] {
        assert!(!own_view(other, 40), "{other:?}");
    }
    own_proc();
    assert_eq!(parent_of("self"), Some(std::os::unix::process::parent_id()));
}

const TWICE: &str = "restart::run::a_claimed_start_answers_each_later_question_the_same";
const TWICE_AT: &str = "KESTRIKE_TOOLS_TWICE";
const TWICE_RAN: &str = "the start's child passed\n";

#[test]
fn a_claimed_start_answers_each_later_question_the_same() {
    if let Some(place) = started_again(TWICE_AT) {
        assert!(!unclaimed(&place), "the first question took the token");
        assert_eq!(started_again(TWICE_AT), Some(place));
        assert_eq!(started_again("KESTRIKE_TOOLS_TWICE_OTHER"), None);
        assert_eq!(started_by_shell(TWICE_AT), None);
        return;
    }
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command.args(["--exact", TWICE, "--nocapture", "--test-threads", "1"]);
    let start = Start::of(&mut command, TWICE_AT);
    let output = bounded(command, LIMIT);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("1 passed"), "{shown}");
    assert!(start.taken(), "{shown}");
    print!("{TWICE_RAN}");
}

/// A start's directory stands under `CARGO_TARGET_TMPDIR`, so the child passes while `TMPDIR` names
/// a missing directory.
#[test]
fn a_start_needs_no_usable_temporary_directory() {
    let missing = Removed::new("missing").0.join("missing");
    let missing = missing.to_str().expect("a scratch path is UTF-8");
    let ran = without_token_with(TWICE, &[TWICE_AT], &[("TMPDIR", missing)]);
    let stdout = ran.passed();
    assert!(stdout.contains(TWICE_RAN), "{}", ran.shown);
}

const CHAIN: &str = "restart::run::a_chain_of_starts_that_claim_nothing_ends_at_the_bound";
const CHAIN_AT: &str = "KESTRIKE_TOOLS_CHAIN";
const REFUSED: &str = "the chain ended at its level: ";

fn chain_record() -> (u32, u32) {
    let record = std::env::var_os(CHAIN_AT)
        .map(PathBuf::from)
        .filter(|place| place.is_absolute() && unclaimed(place))
        .map(|place| fs::read_to_string(place.join("level")).expect("the starter's record reads"));
    let Some(record) = record else {
        return (0, starts_above());
    };
    let (level, base) = record
        .trim()
        .split_once(' ')
        .expect("a record holds a level and a base");
    (
        level.parse().expect("a level is a number"),
        base.parse().expect("a base is a number"),
    )
}

/// Each process below the bound leaves its token unclaimed and reruns the test in a child process.
/// `Start::of` panics in the process that has `DEEPEST` ancestors running the test executable.
#[test]
fn a_chain_of_starts_that_claim_nothing_ends_at_the_bound() {
    let (level, base) = chain_record();
    assert!(level <= DEEPEST + 1, "the chain passed its bound");
    let ends = DEEPEST
        .checked_sub(base)
        .expect("fewer than eight starts stand above the chain's first process");
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command.args(["--exact", CHAIN, "--nocapture", "--test-threads", "1"]);
    let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Start::of(&mut command, CHAIN_AT)
    }));
    let start = match started {
        Ok(start) => start,
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .expect("the panic carries a formatted message");
            assert_eq!(
                *message,
                format!("{DEEPEST} starts of the test executable stand above this one")
            );
            assert_eq!(level, ends, "the refusal comes at the eighth ancestor");
            println!("{REFUSED}{level}");
            return;
        }
    };
    assert!(level < ends, "a start at level {level} of {ends}");
    fs::write(start.place.join("level"), format!("{} {base}\n", level + 1))
        .expect("the record is written");
    let limit = Duration::from_secs(u64::from(150 - 10 * level));
    let output = bounded(command, limit);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(!start.taken(), "{shown}");
    assert!(stdout.contains(&format!("{REFUSED}{ends}\n")), "{shown}");
    println!("{REFUSED}{ends}");
}

const REAPED: &str = "restart::run::a_bounded_start_is_refused_where_the_kernel_reaps_the_child";
const REAPED_AT: &str = "KESTRIKE_TOOLS_REAPED";

fn reaped_window(place: &Path) {
    use crate::fis_support::window::{ignores, nocldwait};
    let arm = place
        .file_name()
        .and_then(OsStr::to_str)
        .expect("the directory is named by the arm");
    let reason = match arm {
        "ignored" => {
            assert!(
                ignores(libc::SIGCHLD),
                "the window starts with SIGCHLD ignored"
            );
            Some("SIGCHLD is ignored, so the kernel reaps the child")
        }
        "nocldwait" => {
            nocldwait();
            Some("SIGCHLD carries SA_NOCLDWAIT, so the kernel reaps the child")
        }
        "waitable" => None,
        other => panic!("no arm {other}"),
    };
    let marker = place.join("marker");
    let mut touch = Command::new("/usr/bin/touch");
    touch.arg(&marker);
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bounded(touch, Duration::from_secs(60))
    }));
    match (reason, ended) {
        (Some(reason), Err(payload)) => {
            let message = payload
                .downcast_ref::<String>()
                .expect("the panic carries a formatted message");
            assert!(
                message.ends_with(&format!(" is not started: {reason}")),
                "{message}"
            );
            assert!(message.contains("/usr/bin/touch"), "{message}");
            assert!(!marker.exists(), "no child started");
        }
        (None, Ok(output)) => {
            assert!(output.status.success(), "{output:?}");
            assert!(marker.exists(), "the child made its marker");
        }
        (reason, ended) => panic!("{arm}: {reason:?}, {:?}", ended.map(|output| output.status)),
    }
}

/// The directory's name tells the child which arm `reaped_window` checks.
#[test]
fn a_bounded_start_is_refused_where_the_kernel_reaps_the_child() {
    if let Some(place) = started_again(REAPED_AT) {
        reaped_window(&place);
        return;
    }
    for (arm, option) in [
        ("ignored", "--ignore-signal=CHLD"),
        ("nocldwait", "--default-signal=CHLD"),
        ("waitable", "--default-signal=CHLD"),
    ] {
        let mut command = Command::new("/usr/bin/env");
        command
            .arg(option)
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", REAPED, "--nocapture", "--test-threads", "1"]);
        let start = Start::named(&mut command, REAPED_AT, arm);
        let output = bounded(command, LIMIT);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let shown = format!(
            "{arm}: {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{shown}");
        assert!(stdout.contains("1 passed"), "{shown}");
        assert!(start.taken(), "{shown}");
    }
}

#[test]
fn a_child_past_its_limit_is_killed_with_its_group_and_named() {
    let tag = format!("600.5{}", std::process::id());
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "/usr/bin/sleep \"$1\" & wait", "sh", &tag]);
    let limit = Duration::from_millis(500);
    let payload =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bounded(command, limit)))
            .expect_err("the child runs past its limit");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert!(message.starts_with("\"/bin/sh\" \"-c\""), "{message}");
    assert!(
        message.ends_with(" ran past 500ms; kill 0, wait Ok(ExitStatus(unix_wait_status(9)))"),
        "{message}"
    );
    let needle = format!("sleep\0{tag}\0");
    let runs = || {
        fs::read_dir("/proc")
            .expect("procfs is mounted")
            .filter_map(Result::ok)
            .any(|entry| {
                fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| {
                    cmdline
                        .windows(needle.len())
                        .any(|window| window == needle.as_bytes())
                })
            })
    };
    let begun = std::time::Instant::now();
    while runs() {
        assert!(
            begun.elapsed() < Duration::from_secs(30),
            "the sleeper of the killed group ends"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_stand_in_s_control_takes_no_input_from_the_run_s_environment() {
    let inputs = Removed::new("inputs");
    for (case, variable) in [
        (
            "plant_runner::standins::the_role_variables_start_a_stand_in_only_with_the_token_of_its_start",
            "STANDIN_LOG",
        ),
        (
            "weaken_orderings::standins::the_role_variables_start_a_stand_in_only_with_the_token_of_its_start",
            "STUB_PLAN",
        ),
        (
            "red_green::support::the_role_variable_starts_a_run_only_with_the_token_of_its_start",
            "RED_GREEN_ARGS",
        ),
        (
            "host_stop_controller::started::the_role_variable_starts_a_stand_in_only_with_the_token_of_its_start",
            "HOST_STOP_AWS_ARGC",
        ),
    ] {
        let input = inputs.0.join(variable);
        let input = input.to_str().expect("a scratch path is UTF-8");
        let ran = without_token_with(case, &[], &[(variable, input)]);
        ran.passed();
        assert_eq!(inputs.entries(), Vec::<String>::new(), "{}", ran.shown);
    }
}
