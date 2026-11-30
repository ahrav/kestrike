//! In each restarting unit test, a role runs only after its process claims the token for its start.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::bounded::bounded;
use super::claimed_line;
use super::ran::Ran;
use super::token::{expect_child, started_again, unclaimed};
use crate::paths::tests::{Scratch, names_in};

const LIMIT: Duration = Duration::from_secs(120);

fn case_id(module: &str, name: &str) -> String {
    let (_, path) = module
        .split_once("::")
        .expect("a test module lies under the crate");
    format!("{path}::{name}")
}

/// A process whose environment names no profile file writes `default_<hash>_<pid>.profraw` into its
/// working directory when its build is instrumented for coverage.
fn profile(name: &str) -> bool {
    name.starts_with("default_") && name.ends_with(".profraw")
}

/// `tree` lists each entry below `directory` by its path from there, a file with its length, in
/// ascending order.
fn tree(directory: &Path) -> Vec<String> {
    let mut listed = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(at) = pending.pop() {
        for name in names_in(&at) {
            let path = at.join(&name);
            let status = std::fs::symlink_metadata(&path).expect("an entry has a status");
            let shown = path
                .strip_prefix(directory)
                .expect("an entry lies below the directory")
                .display()
                .to_string();
            if status.is_dir() {
                listed.push(format!("{shown}/"));
                pending.push(path);
            } else {
                listed.push(format!("{shown} {}", status.len()));
            }
        }
    }
    listed.sort_unstable();
    listed
}

struct Rooms {
    named: Scratch,
    input: Scratch,
    working: Scratch,
    temporary: Scratch,
}

impl Rooms {
    fn new() -> Self {
        Self {
            named: Scratch::new("named"),
            input: Scratch::new("input"),
            working: Scratch::new("working"),
            temporary: Scratch::new("temporary"),
        }
    }

    /// `ran` runs the case `id` alone within [`LIMIT`], with `start` naming the start directory and
    /// each of `inputs` naming `input`.
    ///
    /// # Panics
    ///
    /// The working directory holds an entry other than a [`profile`] file once the run has ended.
    fn ran(&self, id: &str, shows: bool, start: &str, inputs: &[&str], input: &Path) -> Ran {
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command.args(["--exact", id]);
        if shows {
            command.arg("--nocapture");
        }
        command
            .arg("--test-threads=1")
            .env(start, &self.named.0)
            .env("TMPDIR", &self.temporary.0)
            .current_dir(&self.working.0);
        for name in inputs {
            command.env(name, input);
        }
        let output = bounded(command, LIMIT);
        let ran = Ran::of(id, output, names_in(&self.named.0));
        let mut gained = names_in(&self.working.0);
        gained.retain(|name| !profile(name));
        assert_eq!(
            gained,
            Vec::<String>::new(),
            "the working directory gained an entry\n{}",
            ran.shown
        );
        ran
    }
}

/// The case must print one [`claimed_line`] for each child its own rows start, `claims` in all.
/// The case's variables point to an empty directory, so each claim counted here must come from a child.
pub(crate) fn runs_its_own_rows(
    module: &str,
    name: &str,
    start: &str,
    inputs: &[&str],
    claims: usize,
) {
    let id = case_id(module, name);
    let rooms = Rooms::new();
    let ran = rooms.ran(&id, true, start, inputs, &rooms.named.0);
    let stdout = ran.passed();
    assert_eq!(
        stdout.matches(&claimed_line(start)).count(),
        claims,
        "{}",
        ran.shown
    );
}

/// `role_needs_its_token` runs the role's case four times, each in directories of its own.
/// `usable` fills the input directory with what the role reads.
///
/// 1. An empty start directory and a missing input path: the case passes and leaves the start
///    directory empty.
/// 2. A start token and a missing path in the second run's input directory: the case claims the
///    token, exits with code 101, and prints `first_read`, the diagnostic from the role's first
///    read of the path.
/// 3. An empty start directory and the usable input: the case passes and leaves the input and the
///    start directory as they stood.
/// 4. A start token and the usable input: the case claims the token, passes, and changes the
///    input or leaves an entry in the start directory. Runs 3 and 4 use separate directories with
///    matching initial input trees, so run 4 shows that run 3 would see a role that ran.
pub(crate) fn role_needs_its_token(
    module: &str,
    name: &str,
    start: &str,
    inputs: &[&str],
    usable: &dyn Fn(&Path),
    first_read: &str,
) {
    let id = case_id(module, name);
    let rooms = Rooms::new();
    let absent = rooms.input.0.join("missing");
    rooms.ran(&id, false, start, inputs, &absent).passed();

    let rooms = Rooms::new();
    let absent = rooms.input.0.join("missing");
    expect_child(&rooms.named.0);
    let ran = rooms.ran(&id, false, start, inputs, &absent);
    assert!(!unclaimed(&rooms.named.0), "{}", ran.shown);
    assert_eq!(ran.output.status.code(), Some(101), "{}", ran.shown);
    assert!(ran.shown.contains(first_read), "{}", ran.shown);

    let rooms = Rooms::new();
    usable(&rooms.input.0);
    let stood = tree(&rooms.input.0);
    let ran = rooms.ran(&id, false, start, inputs, &rooms.input.0);
    ran.passed();
    assert_eq!(tree(&rooms.input.0), stood, "{}", ran.shown);

    let rooms = Rooms::new();
    usable(&rooms.input.0);
    let stood = tree(&rooms.input.0);
    expect_child(&rooms.named.0);
    let ran = rooms.ran(&id, false, start, inputs, &rooms.input.0);
    assert!(!unclaimed(&rooms.named.0), "{}", ran.shown);
    ran.succeeded();
    assert!(
        tree(&rooms.input.0) != stood || !ran.left.is_empty(),
        "the role left no entry behind\n{}",
        ran.shown
    );
}

const LEAVES: &str = "KESTRIKE_TOOLS_RESTART_LEAVES";
const LEAVES_NAME: &str = "KESTRIKE_TOOLS_RESTART_LEAVES_NAME";

/// A run passes its check of the working directory with a [`profile`] file there, and fails it
/// with the entry's name for any other file.
#[test]
fn a_run_s_working_directory_may_gain_a_profile_file_and_no_other_entry() {
    if started_again(LEAVES).is_some() {
        let name = std::env::var_os(LEAVES_NAME).expect("the role is given a name");
        std::fs::File::create_new(&name).expect("the role creates its file");
        return;
    }
    let id = case_id(
        module_path!(),
        "a_run_s_working_directory_may_gain_a_profile_file_and_no_other_entry",
    );
    for (name, tolerated) in [
        ("default_11400714819323198485_4242.profraw", true),
        ("default.profraw", false),
        ("default_1_2.profdata", false),
        ("left", false),
    ] {
        let rooms = Rooms::new();
        expect_child(&rooms.named.0);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            rooms.ran(&id, false, LEAVES, &[LEAVES_NAME], Path::new(name))
        }));
        assert!(!unclaimed(&rooms.named.0), "{name}: the role ran");
        assert_eq!(names_in(&rooms.working.0), [name]);
        match ran {
            Ok(ran) => {
                assert!(tolerated, "{name}: {}", ran.shown);
                ran.passed();
            }
            Err(payload) => {
                let message = payload
                    .downcast_ref::<String>()
                    .expect("the panic carries a formatted message");
                assert!(!tolerated, "{name}: {message}");
                assert!(
                    message.contains("the working directory gained an entry")
                        && message.contains(&format!("left: [{name:?}]")),
                    "{name}: {message}"
                );
            }
        }
    }
}
