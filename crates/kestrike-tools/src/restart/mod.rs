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
#[path = "../../tests/restart/sigchld.rs"]
mod sigchld;
#[path = "../../../kestrike/src/restart/token.rs"]
mod token;
#[cfg(target_os = "linux")]
#[path = "../../tests/restart/traced.rs"]
mod traced;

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

use crate::paths::tests::Scratch;
#[cfg(target_os = "linux")]
use crate::red_green::expected::QUOTE;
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

#[cfg(target_os = "linux")]
const RERUN: std::time::Duration = std::time::Duration::from_secs(300);

/// `rerun` starts `launcher` with the libtest words that run the case `name` of `module` alone,
/// names a new [`Start`] to it in the variable `start`, and waits under [`bounded`] with a limit
/// of [`RERUN`]. `launcher` ends in the test executable's path.
///
/// # Panics
///
/// `rerun` panics unless the run succeeds, passes one test and takes the start's token.
#[cfg(target_os = "linux")]
pub(crate) fn rerun(mut launcher: Command, module: &str, name: &str, start: &str) {
    let (_, path) = module
        .split_once("::")
        .expect("a test module lies under the crate");
    launcher
        .args(["--exact", "--test-threads=1"])
        .arg(format!("{path}::{name}"))
        .stdin(std::process::Stdio::null());
    let start = Start::of(&mut launcher, start);
    let output = bounded(launcher, RERUN);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the child's case passes:\n{}{}",
        quoted(&stdout),
        quoted(&String::from_utf8_lossy(&output.stderr))
    );
    assert!(
        stdout.contains("test result: ok. 1 passed"),
        "the child ran its one case:\n{}",
        quoted(&stdout)
    );
    start.expect_taken();
}

/// The prefix distinguishes the child's libtest summary from the parent's summary in assertion
/// diagnostics.
#[cfg(target_os = "linux")]
fn quoted(output: &str) -> String {
    Text::from(output)
        .line_ranges()
        .map(|line| format!("{QUOTE}{}\n", &output[line]))
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
fn a_quoted_report_gives_the_reproducer_no_summary_line_behind_any_line_break() {
    use crate::test_run::summaries;

    const SUMMARY: &str = "test result: FAILED. 0 passed; 1 failed";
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
    for ended in breaks {
        let report = format!("a child line{ended}{SUMMARY}{ended}a last line");
        assert_eq!(
            summaries(&Text::from(report.as_str())),
            [Text::from(SUMMARY)],
            "{ended:?}: the reproducer reads the child's own summary"
        );
        let quoted = quoted(&report);
        assert_eq!(
            quoted,
            format!("| a child line\n| {SUMMARY}\n| a last line\n"),
            "{ended:?}"
        );
        assert_eq!(
            summaries(&Text::from(quoted.as_str())),
            Vec::<Text>::new(),
            "{ended:?}: a quoted line reads as a summary"
        );
    }
    assert_eq!(quoted(""), "");
    assert_eq!(quoted("\n\u{b}a\r\n\r"), "| \n| \n| a\n| \n");
}

#[cfg(target_os = "linux")]
#[test]
fn red_green_reads_a_quoted_report_as_the_child_printed_it() {
    use crate::red_green::expected::unframed;

    let test = Text::from("a::parent_case");
    let report = "running 1 test\nfirst payload line\nsecond payload line\n\
                  stack backtrace:\n   0: f\nfailures:\n\
                  test result: FAILED. 0 passed; 1 failed\n";
    let kept = unframed(report.as_bytes(), &test);
    assert_eq!(
        kept,
        Text::from("\0\nfirst payload line\nsecond payload line\n\0\n\0\n\0\n\0\n")
    );
    assert_eq!(unframed(quoted(report).as_bytes(), &test), kept);
    let message = format!("the child's case passes:\n{}", quoted(report));
    let searched = unframed(message.as_bytes(), &test);
    assert!(!searched.contains(&Text::from("test result:")));
    assert!(searched.contains(&Text::from("first payload line\nsecond payload line")));
}
