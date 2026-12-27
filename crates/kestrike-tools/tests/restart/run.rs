//! These Linux tests check token lifetime in a start's directory, single-process claims on a
//! shell's token, and the bound on chains of unclaimed starts.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::paths::single;
use kestrike_tools::shell;
use kestrike_tools::text::Text;

use super::bounded::bounded;
use super::own::Own;
use super::ran::Ran;
use super::token::{
    DEEPEST, TOKEN, answered, bound_the_chain, claimed_by, expect_child, parent_in, parent_of,
    removed, started_again, starts_above, unclaimed,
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
/// Dropping a `Start` removes the directory, so the caller holds it until the child has ended.
#[must_use]
pub(crate) struct Start {
    made: Removed,
    place: PathBuf,
    own: Own,
}

impl Start {
    /// The child finds the token through `variable`, which `of` sets in `command`'s environment.
    pub(crate) fn of(command: &mut Command, variable: &str) -> Self {
        let made = Removed::new("start");
        let place = made.0.clone();
        let own = Own::of(&place);
        expect_child(&place);
        command.env(variable, &place);
        Self { made, place, own }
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
        crate::paths::tests::private_dir(&place).expect("the named directory is made");
        let own = Own::of(&place);
        expect_child(&place);
        command.env(variable, &place);
        Self { made, place, own }
    }

    pub(crate) fn place(&self) -> &Path {
        &self.place
    }

    pub(crate) fn taken(&self) -> bool {
        self.own.taken_at(&self.place)
    }
}

/// The shell must `exec` the test executable so that `$$` matches the PID used by [`started_by_shell`].
/// The shell exits 125 when `variable` expands to an empty string or a relative path.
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

impl Ran {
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
pub(super) struct Removed(pub(super) PathBuf);

impl Removed {
    /// `new` takes the path of a directory that the checked helper makes under the scratch root
    /// and gives up to this value, whose drop is the directory's one removal. The helper sets
    /// mode 0700 behind the making with no link followed, which restores the owner bits a umask
    /// took, reads the entry back, and removes the directory it made where that step fails.
    pub(super) fn new(label: &str) -> Self {
        let parent = crate::scratch_support::scratch_root();
        let made = crate::paths::tests::Scratch::within(parent, &format!("restart-{label}"));
        Self(made.released())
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

pub(crate) fn without_token_under(case: &str, variables: &[&str], options: &[&str]) -> Ran {
    let mut command = Command::new("/usr/bin/env");
    command
        .args(options)
        .arg(std::env::current_exe().expect("the test executable"))
        .args(["--exact", case, "--nocapture", "--test-threads", "1"]);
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
    let scratch = Removed::new("wrapper");
    let starts = scratch.0.join("it's a \\ \"dir");
    crate::paths::tests::private_dir(&starts).expect("the directory is made");
    let file = starts.join("stand-in");
    super::executable(&file, &wrapper(&starts));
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
    Ran::of(case, output, left)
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
    let own = std::process::id();
    assert_eq!(
        super::claimed(place.clone().into_os_string()),
        None,
        "the starter is no child of its own"
    );
    assert_eq!(
        claimed_by(place.clone().into_os_string(), own + 1),
        None,
        "a child of another process"
    );
    assert_eq!(start.made.entries(), [TOKEN]);
    assert!(!start.taken());
    assert_eq!(
        claimed_by(place.clone().into_os_string(), own),
        Some(place.clone())
    );
    assert!(start.taken());
    assert_eq!(start.made.entries(), Vec::<String>::new());
    drop(start);
    assert_eq!(
        fs::symlink_metadata(&place)
            .map_err(|error| error.kind())
            .err(),
        Some(std::io::ErrorKind::NotFound),
        "the directory is gone"
    );
    let vanished = Start::of(&mut command, "A_START");
    fs::remove_dir_all(&vanished.place).expect("the directory is removed");
    assert!(!vanished.taken(), "a directory that is gone shows no claim");
    let replaced = Start::of(&mut command, "A_START");
    fs::remove_dir_all(&replaced.place).expect("the directory is removed");
    crate::paths::tests::private_dir(&replaced.place).expect("a directory takes the path");
    assert!(
        !replaced.taken(),
        "another directory at the path shows no claim"
    );
}

#[test]
fn a_start_reads_its_token_in_the_directory_it_made() {
    let mut command = Command::new("/bin/true");
    let start = Start::of(&mut command, "A_HELD_START");
    let aside = start.place.with_extension("aside");
    let swap = || {
        fs::rename(&start.place, &aside).expect("the directory is moved aside");
        crate::paths::tests::private_dir(&start.place).expect("a directory takes the path");
    };
    assert!(
        !start.own.taken_behind(&start.place, &swap),
        "an empty directory that takes the path between the lookups shows no claim"
    );
    assert!(!unclaimed(&start.place), "the path names no token");
    assert!(
        start.own.holds_token(),
        "the directory it made holds its token"
    );
    assert!(!start.taken());
    let own = std::process::id();
    assert_eq!(
        claimed_by(aside.clone().into_os_string(), own),
        Some(aside.clone())
    );
    assert!(!start.own.holds_token());
    assert!(!start.taken(), "another directory stands at the path");
    fs::remove_dir(&start.place).expect("the other directory is removed");
    fs::rename(&aside, &start.place).expect("the directory is moved back");
    assert!(start.taken());
}

#[test]
fn a_start_holds_a_directory_and_no_other_entry_at_its_path() {
    let place = Removed::new("held");
    let (file, link, fifo) = (
        place.0.join("file"),
        place.0.join("link"),
        place.0.join("fifo"),
    );
    fs::File::create_new(&file).expect("the file is made");
    std::os::unix::fs::symlink(&place.0, &link).expect("the link is made");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes())
        .expect("a scratch path holds no NUL");
    // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", std::io::Error::last_os_error());
    for refused in [file, link, fifo] {
        let asked = refused.clone();
        let ended = within(Duration::from_secs(60), move || {
            std::panic::catch_unwind(|| Own::of(&asked)).map(drop)
        });
        let payload = ended.expect_err("an entry that is no directory is refused");
        let message = payload
            .downcast_ref::<String>()
            .expect("the panic carries a formatted message");
        assert!(
            message.starts_with(&format!("{}: ", refused.display())),
            "{message}"
        );
    }
    assert!(Own::of(&place.0).stands_at(&place.0));
}

fn within<T: Send + 'static>(limit: Duration, call: impl FnOnce() -> T + Send + 'static) -> T {
    let (sent, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(call()));
    answer.recv_timeout(limit).expect("the call returns")
}

#[test]
fn a_token_is_a_regular_file_of_the_starter_s_digits_alone() {
    let place = Removed::new("digits");
    let token = place.0.join(TOKEN);
    let own = std::process::id();
    let asked = |place: &Path| claimed_by(place.as_os_str().to_owned(), own);
    for written in [
        format!("+{own}"),
        format!("0{own}"),
        format!("{own}\n"),
        format!("{own} "),
        format!("{own}0"),
        String::new(),
    ] {
        fs::write(&token, &written).expect("the token is written");
        assert_eq!(asked(&place.0), None, "{written:?}");
        assert_eq!(fs::read_to_string(&token).ok(), Some(written));
    }
    fs::write(&token, [0xff, 0xfe]).expect("the token is written");
    assert_eq!(asked(&place.0), None, "bytes that are no text");
    fs::write(&token, "0").expect("the token is written");
    let none = claimed_by(place.0.as_os_str().to_owned(), 0);
    assert_eq!(none, None, "a parent that reads as 0");
    assert_eq!(fs::read_to_string(&token).ok().as_deref(), Some("0"));
    fs::write(&token, own.to_string()).expect("the token is written");
    let linked = Removed::new("linked");
    std::os::unix::fs::symlink(&token, linked.0.join(TOKEN)).expect("the link is made");
    let other = Removed::new("fifo");
    let fifo = std::ffi::CString::new(other.0.join(TOKEN).as_os_str().as_encoded_bytes())
        .expect("a scratch path holds no NUL");
    // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
    let made = unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    let entries = [linked.0.clone(), other.0.clone()];
    for (refused, parent) in entries.iter().flat_map(|entry| [(entry, own), (entry, 0)]) {
        let asked = refused.clone();
        let ended = within(Duration::from_secs(60), move || {
            std::panic::catch_unwind(|| claimed_by(asked.into_os_string(), parent))
        });
        let payload = ended.expect_err("an entry that is no regular file is refused");
        let message = payload
            .downcast_ref::<String>()
            .expect("the panic carries a formatted message");
        assert!(message.contains("stands and cannot be read"), "{message}");
        assert!(fs::symlink_metadata(refused.join(TOKEN)).is_ok());
    }
    assert_eq!(fs::read_to_string(&token).ok(), Some(own.to_string()));
    assert_eq!(asked(&place.0), Some(place.0.clone()));
    assert_eq!(place.entries(), Vec::<String>::new());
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
    let own_id = std::process::id();
    assert_eq!(claimed_by(relative.clone().into_os_string(), own_id), None);
    assert_eq!(claimed_by_id(relative), None);
    assert_eq!(place.entries(), [TOKEN.to_owned(), own]);
    assert_eq!(claimed_by_id(place.0.clone()), Some(place.0.clone()));
    assert_eq!(
        claimed_by(place.0.clone().into_os_string(), own_id),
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

const KIN: &str = "restart::run::a_start_is_claimed_by_a_child_of_its_starter_alone";
const KIN_AT: &str = "KESTRIKE_TOOLS_KIN";
const KIN_ASKS: &str = "KESTRIKE_TOOLS_KIN_ASKS";
const KIN_MARK: &str = "asks";
const KIN_ROW: &str = "the row passed: ";

/// A shell that replaces itself with the test executable keeps this process as the asker's parent.
/// A shell that starts the test executable as its own child is the asker's parent instead.
/// Each shell writes the asker's parent id as a token into the directory [`KIN_ASKS`] names, and
/// a process is the asker only where it claims that token.
#[test]
fn a_start_is_claimed_by_a_child_of_its_starter_alone() {
    if started_again(KIN_ASKS).is_some() {
        let answer = match started_again(KIN_AT) {
            Some(_) => "claimed",
            None => "refused",
        };
        println!("the asker {answer} the start");
        return;
    }
    for (parent, starts, answer) in [
        ("$PPID", "exec \"$0\" \"$@\"", "claimed"),
        ("$$", "\"$0\" \"$@\"; exit $?", "refused"),
    ] {
        let asks = Removed::new("asks");
        let script =
            format!("set -C; printf %s \"{parent}\" > \"${KIN_ASKS}/{TOKEN}\" && {starts}");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", &script])
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", KIN, "--nocapture", "--test-threads", "1"])
            .env(KIN_ASKS, &asks.0);
        let start = Start::of(&mut command, KIN_AT);
        let output = bounded(command, LIMIT);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let shown = format!(
            "{script}: {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{shown}");
        assert!(stdout.contains("1 passed"), "{shown}");
        assert!(
            stdout.contains(&format!("the asker {answer} the start\n")),
            "{shown}"
        );
        let claimed = answer == "claimed";
        assert_eq!(start.taken(), claimed, "{shown}");
        let stands: &[&str] = if claimed { &[] } else { &[TOKEN] };
        assert_eq!(start.made.entries(), stands, "{shown}");
        assert_eq!(asks.entries(), Vec::<String>::new(), "{shown}");
        println!("{KIN_ROW}{answer}");
    }
}

#[test]
fn the_kin_case_runs_its_rows_where_its_variables_name_an_empty_directory() {
    let ran = without_token(KIN, &[KIN_AT, KIN_ASKS]);
    let stdout = ran.passed();
    for answer in ["claimed", "refused"] {
        assert!(
            stdout.contains(&format!("{KIN_ROW}{answer}\n")),
            "{}",
            ran.shown
        );
    }
}

#[test]
fn the_kin_case_runs_its_rows_and_leaves_a_decoy_where_its_directory_holds_no_token() {
    let decoy = Removed::new("decoy");
    fs::File::create_new(decoy.0.join(KIN_MARK)).expect("the decoy is made");
    let place = decoy.0.to_str().expect("the directory's path is UTF-8");
    let ran = without_token_with(KIN, &[KIN_AT], &[(KIN_ASKS, place)]);
    let stdout = ran.passed();
    for answer in ["claimed", "refused"] {
        assert!(
            stdout.contains(&format!("{KIN_ROW}{answer}\n")),
            "{}",
            ran.shown
        );
    }
    assert_eq!(decoy.entries(), [KIN_MARK], "{}", ran.shown);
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
    let mut marked = Command::new("/bin/true");
    super::limits::marks_its_start(&mut marked, &marker);
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bounded(marked, Duration::from_secs(60))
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
            assert!(message.contains("/bin/true"), "{message}");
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
