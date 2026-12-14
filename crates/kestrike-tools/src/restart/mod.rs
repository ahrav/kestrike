//! The library's unit tests start their own test executable again through [`Start`].

#[cfg(target_os = "linux")]
#[path = "../../tests/restart/bounded.rs"]
mod bounded;
#[cfg(target_os = "linux")]
mod guard;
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
mod watcher;

use std::path::Path;
use std::process::Command;

#[cfg(target_os = "linux")]
pub(crate) use bounded::bounded;
#[cfg(target_os = "linux")]
pub(crate) use guard::{beside_profiles, passes_under, role_needs_its_token, runs_its_own_rows};
use own::Own;
use token::expect_child;
pub(crate) use token::started_again;
#[cfg(target_os = "linux")]
pub(crate) use traced::{trace_me, try_trace_me};
#[cfg(all(target_os = "linux", not(miri)))]
pub(crate) use watcher::exempt;

/// Linux builds outside Miri use `watcher::exempt` to exempt the calling thread from the fork
/// handler for the duration of `start`.
#[cfg(all(target_os = "linux", miri))]
pub(crate) fn exempt<T>(start: impl FnOnce() -> T) -> T {
    start()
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

    pub(crate) fn of(command: &mut Command, variable: &str) -> Self {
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
    let vanished = Start::new("A_UNIT_START");
    std::fs::remove_dir_all(vanished.place()).expect("the directory is removed");
    assert!(!vanished.taken(), "a directory that is gone shows no claim");
    let replaced = Start::new("A_UNIT_START");
    std::fs::remove_dir_all(replaced.place()).expect("the directory is removed");
    std::fs::create_dir(replaced.place()).expect("a directory takes the path");
    assert!(
        !replaced.taken(),
        "another directory at the path shows no claim"
    );
}

/// The child needs owner-read permission to read and claim the token. The thread sets the mask
/// in a file system context of its own.
#[cfg(target_os = "linux")]
#[test]
fn a_token_has_mode_0600_and_is_claimed_under_a_umask_that_clears_the_owner_s_read_bit() {
    use std::os::unix::fs::PermissionsExt;

    let place = Scratch::new("token-mode");
    let claimed = std::thread::scope(|scope| {
        let masked = || {
            // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
            // its own umask.
            let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
            assert_eq!(unshared, 0, "{}", std::io::Error::last_os_error());
            // SAFETY: `umask` takes no pointer and sets the mask of this thread's context.
            unsafe { libc::umask(0o400) };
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
#[cfg(target_os = "linux")]
#[test]
fn a_token_is_created_with_mode_0600_under_a_umask_of_0() {
    use std::os::unix::fs::PermissionsExt;

    let place = Scratch::new("token-created");
    let created = std::thread::scope(|scope| {
        let unmasked = || {
            // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
            // its own umask.
            let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
            assert_eq!(unshared, 0, "{}", std::io::Error::last_os_error());
            // SAFETY: `umask` takes no pointer and sets the mask of this thread's context.
            unsafe { libc::umask(0) };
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

pub(crate) fn words(test: &str) -> [&str; 3] {
    ["--exact", "--test-threads=1", test]
}

/// `rerun` starts `launcher` with the libtest words that run the case `name` of `module` alone,
/// names a new [`Start`] to it in the variable `start`, and waits under [`bounded`] with a limit
/// of [`RERUN`]. `launcher` ends in the test executable's path.
///
/// # Panics
///
/// `rerun` panics unless the run succeeds, passes one test and takes the start's token. The
/// message for a failed run holds the blocks of [`reported`].
#[cfg(target_os = "linux")]
pub(crate) fn rerun(launcher: Command, module: &str, name: &str, start: &str) {
    let (test, output, start) = reran(launcher, module, name, start);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the child's case passes:\n{}",
        reported(&test, &stdout, &String::from_utf8_lossy(&output.stderr))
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
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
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

#[cfg(target_os = "linux")]
fn reran(
    mut launcher: Command,
    module: &str,
    name: &str,
    start: &str,
) -> (String, std::process::Output, Start) {
    let test = case_id(module, name);
    launcher
        .args(words(&test))
        .stdin(std::process::Stdio::null());
    let start = Start::of(&mut launcher, start);
    let output = bounded(launcher, RERUN);
    (test, output, start)
}

/// The report of the test `test`: its standard output and its standard error, each a block of
/// [`quoted`].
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
/// final LF of `stream`, and one LF more where `stream` holds text and ends in none. Every line of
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
                "quoted stdout of {CHILD}\n| a child line{ended}| {SUMMARY}{ended}| a last line\n"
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
            format!("quoted stderr of {CHILD}\n{lines}"),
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
            let kept = unframed(printed.as_bytes(), &Text::from(CHILD));
            let block = quoted(QUOTED[0], CHILD, &stream);
            assert_eq!(
                unframed(block.as_bytes(), &own),
                Text::join("", [&edge, &kept, &edge]),
                "{ended:?} {last:?}"
            );
        }
    }
    let lines = Text::from(
        "\0\n\0\nfirst payload line\nsecond payload line\n\n\0\n\0\n\0\n| a line\n\
         test a::parent_case ... ok\n\0\n\0\n",
    );
    let stream = "running 1 test\nfirst payload line\nsecond payload line\n\n\
                  stack backtrace:\n   0: f\ntest restart::a_child_case ... FAILED\n| a line\n\
                  test a::parent_case ... ok\ntest result: FAILED. 0 passed; 1 failed\n";
    let block = quoted(QUOTED[0], CHILD, stream);
    assert_eq!(unframed(block.as_bytes(), &own), lines);
}

/// The report holds one block for each stream, so the header of the second stands between the
/// last line of standard output and the first line of standard error.
#[cfg(target_os = "linux")]
#[test]
fn the_report_of_a_rerun_keeps_its_two_streams_in_blocks_of_their_own() {
    use crate::red_green::expected::unframed;

    let report = reported(
        CHILD,
        "running 1 test\nfirst payload line",
        "second payload line\nthird line\n",
    );
    assert_eq!(
        report,
        format!(
            "quoted stdout of {CHILD}\n| running 1 test\n| first payload line\n\
             quoted stderr of {CHILD}\n| second payload line\n| third line\n"
        )
    );
    let message = format!("the child's case passes:\n{report}");
    assert_eq!(
        unframed(message.as_bytes(), &Text::from("a::parent_case")),
        Text::from(
            "the child's case passes:\n\0\n\0\nfirst payload line\n\0\n\0\n\
             second payload line\nthird line\n\0\n"
        )
    );
    assert_eq!(
        reported(CHILD, "", ""),
        format!("{}{CHILD}\n{}{CHILD}\n", QUOTED[0], QUOTED[1])
    );
}

/// The case fails where `rerun` started it and passes where libtest did: `rerun`'s message for the
/// failed run holds the child's libtest report, which names the child's test ID, and red-green
/// keeps of it the lines the child's test printed, under the ID of another test.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_rerun_reports_blocks_that_red_green_reads_by_the_test_id_of_the_child() {
    use std::io::Write;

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
        message.ends_with(&format!("\n{}{child}\n| {ERROR}\n", QUOTED[1])),
        "{message}"
    );
    assert_eq!(
        summaries(&Text::from(message.as_str())),
        Vec::<Text>::new(),
        "{message}"
    );
    let kept = unframed(message.as_bytes(), &Text::from("a::parent_case"));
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
        kept.ends_with(&Text::from(format!("\0\n{ERROR}\n\0\n"))),
        "{kept:?}"
    );
}
