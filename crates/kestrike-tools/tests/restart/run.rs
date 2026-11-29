use std::fs;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use kestrike_tools::temp_dir::make_temp_dir;

use super::{TOKEN, expect_child, removed, unclaimed};

const LIMIT: Duration = Duration::from_secs(240);

const DEEPEST: u32 = 8;

pub(super) fn bound_the_chain() {
    let above = starts_above();
    assert!(
        above < DEEPEST,
        "{above} starts of the test executable stand above this one"
    );
}

fn starts_above() -> u32 {
    let Ok(own) = fs::read_link("/proc/self/exe") else {
        return 0;
    };
    let mut above = 0;
    let mut parent = parent_of("self");
    while let Some(id) = parent
        && id > 1
    {
        if fs::read_link(format!("/proc/{id}/exe")).is_ok_and(|exe| exe == own) {
            above += 1;
        }
        parent = parent_of(&id.to_string());
    }
    above
}

fn parent_of(process: &str) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    parent_in(&stat)
}

/// Returns the parent's id from a `/proc/<pid>/stat` line: the second field after the last `)`,
/// since the command name before it may hold spaces and parentheses.
fn parent_in(stat: &str) -> Option<u32> {
    let (_, fields) = stat.rsplit_once(')')?;
    fields.split_ascii_whitespace().nth(1)?.parse().ok()
}

pub(crate) struct Start {
    made: Removed,
    place: PathBuf,
}

impl Start {
    pub(crate) fn of(command: &mut Command, variable: &str) -> Self {
        let made = Removed::new("start");
        let place = made.0.clone();
        expect_child(&place);
        command.env(variable, &place);
        Self { made, place }
    }

    pub(crate) fn named(command: &mut Command, variable: &str, name: &str) -> Self {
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

pub(crate) fn shell_token(variable: &str) -> String {
    format!(": > \"${{{variable}}}/{TOKEN}.$$\" || exit 125\n")
}

pub(crate) fn started_by_shell(variable: &str) -> Option<PathBuf> {
    claimed_by_id(PathBuf::from(std::env::var_os(variable)?))
}

fn claimed_by_id(place: PathBuf) -> Option<PathBuf> {
    let token = place.join(format!("{TOKEN}.{}", std::process::id()));
    removed(&token).then_some(place)
}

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
}

struct Removed(PathBuf);

impl Removed {
    fn new(label: &str) -> Self {
        let parent = std::env::temp_dir()
            .canonicalize()
            .expect("the temporary directory resolves");
        let prefix = format!("kestrike-tools-{label}-");
        Self(make_temp_dir(&prefix, &parent).expect("the directory is made"))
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
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command.args(["--exact", case, "--nocapture", "--test-threads", "1"]);
    ran(case, command, variables)
}

pub(crate) fn with_shell_token(case: &str, variables: &[&str], token: &str) -> Ran {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(format!("{}exec \"$0\" \"$@\" 3>&1", shell_token(token)))
        .arg(std::env::current_exe().expect("the test executable"))
        .args(["--exact", case, "--nocapture", "--test-threads", "1"]);
    ran(case, command, variables)
}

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
/// thread that started it ends, so a case's processes end with the test executable.
pub(crate) fn bounded(mut command: Command, limit: Duration) -> Output {
    let parent = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    // SAFETY: the closure runs in the child between fork and exec and calls only `prctl` and
    // `getppid`, which are async-signal-safe and touch no memory of the parent.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::Error::other("the starter ended before the exec"));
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
            // this process; the group's leader stands unreaped, so the group is this case's.
            let killed = unsafe { libc::kill(group, libc::SIGKILL) };
            let reaped = child.wait();
            panic!("the binary ran past {limit:?}; kill {killed}, wait {reaped:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Output {
        status,
        stdout: stdout.join().expect("the reader of standard output ends"),
        stderr: stderr.join().expect("the reader of standard error ends"),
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
        ": > \"${A_SHELL_START}/started-again.$$\" || exit 125\n"
    );
    let run = |directory: &std::path::Path| {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", &format!("{token}exit 7")])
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
    let (_, output) = run(&place.0.join("missing"));
    assert!(
        !output.status.success() && output.status.code() != Some(7),
        "{output:?}"
    );
    assert_eq!(place.entries(), [format!("{TOKEN}.{id}")]);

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

#[test]
fn a_stat_line_gives_the_parent_behind_a_name_with_spaces_and_parentheses() {
    assert_eq!(parent_in("4242 (a (b) c) S 17 4242 4242 0 -1"), Some(17));
    assert_eq!(parent_in("4242 (sh) R 1 4242"), Some(1));
    assert_eq!(parent_in("4242 (sh"), None);
    assert_eq!(parent_in("4242 (sh) R"), None);
    assert_eq!(parent_in("4242 (sh) R parent"), None);
    // SAFETY: `getppid` takes no argument and always succeeds.
    let parent = unsafe { libc::getppid() };
    assert_eq!(
        parent_of("self"),
        Some(u32::try_from(parent).expect("a process id is positive"))
    );
}

const CHAIN: &str = "restart::run::a_chain_of_starts_that_claim_nothing_ends_at_the_bound";
const LEVEL: &str = "KESTRIKE_TOOLS_CHAIN_LEVEL";
const REFUSED: &str = "the chain ended with starts above: ";

#[test]
fn a_chain_of_starts_that_claim_nothing_ends_at_the_bound() {
    let level: u32 = std::env::var(LEVEL)
        .ok()
        .and_then(|level| level.parse().ok())
        .unwrap_or(0);
    assert!(level <= DEEPEST + 1, "the chain passed its bound");
    let above = starts_above();
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args(["--exact", CHAIN, "--nocapture", "--test-threads", "1"])
        .env(LEVEL, (level + 1).to_string());
    let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Start::of(&mut command, "KESTRIKE_TOOLS_CHAIN")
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
            assert_eq!(above, DEEPEST);
            println!("{REFUSED}{above}");
            return;
        }
    };
    assert!(above < DEEPEST, "{above} starts stand above a new start");
    let output = bounded(command, LIMIT);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(!start.taken(), "{shown}");
    assert!(stdout.contains(&format!("{REFUSED}{DEEPEST}\n")), "{shown}");
    println!("{REFUSED}{DEEPEST}");
}
