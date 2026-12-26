//! The Cargo calls of one run: the build step's, each stream's and the listings', each with the caller's
//! words.
//!
//! [`STREAMS`] is the table of the streams, and [`SELECTIONS`] holds the two selections of the build
//! step and of the listings. Between them the selections select every package of the workspace once, and
//! each call of a stream selects within one of them, so a call that runs test programs finds them built
//! where Cargo finds each unit of them fresh, which the tool does not check,
//! but for the one package whose check Cargo runs on every build, which the module's documentation
//! names.
//! [`Words`] cuts the caller's words and routes them: a word that selects a package goes to the calls that
//! hold `--workspace`, where Cargo narrows nothing by it, and to no other, where it would add a package
//! to a row's selection. [`runner`] writes the word under which Cargo starts a test program through the
//! runner's entry of this tool. [`threads`] gives the count of test threads that the calls of a row
//! with a multiple of its own carry in [`THREADS`].

use std::ffi::{OsStr, OsString};
use std::num::NonZero;
use std::process::Command;

use super::NAME;
use super::runner::ENTRY;

/// The program of every call.
pub(super) const CARGO: &str = "cargo";

/// The package whose test programs the first two streams run and the last stream excludes.
const TOOLS: &str = "kestrike-tools";

/// The variable from which libtest reads its count of test threads where its words name none.
pub(super) const THREADS: &str = "RUST_TEST_THREADS";

/// The test threads the stream `tools` runs on for each one that the caller's settings give libtest.
/// The cases of that test program start the tools' binary and stand-ins and wait for them, so each of
/// its test threads holds no CPU for a large share of a run, and a count of one thread a CPU leaves
/// CPUs idle while cases wait their turn. The commit that set this count states the share and the
/// run's time at each count it tried.
const TOOLS_THREADS: usize = 2;

/// The two selections of the build step and of each listing, in the order of their calls.
const SELECTIONS: [&[&str]; 2] = [&["-p", TOOLS], &["--workspace", "--exclude", TOOLS]];

/// The streams in the table's order: each row's name, which names its files in the work directory, the
/// test threads its test programs run on for each one of the caller's ([`threads`]), and
/// the words of its `cargo test` calls, which run one after the other. A package that no row names
/// runs in the last row, which selects by exclusion.
///
/// The last row's `--doc` call excludes by name each member whose library sets `doctest = false`, here
/// `no-python` and `unit-test-attribute`: `cargo test --doc` runs a library's doc tests whatever that
/// field says, and with these excluded the call runs the doc tests that `cargo test` runs with no
/// target word. The names stand in that call and in no other place of the tool's code, so a member
/// that sets the field takes one `--exclude` with its name there; the texts and the cases that state
/// the call's words follow it. Until it stands there, the member gets a summary
/// under a target that no listing holds, and the judge refuses the run. The call selects fewer
/// packages than the build step's second call, and finds that call's builds where taking the
/// excluded members out together leaves each package it still builds with the features and the
/// other build inputs it had; the two excluded here hold none of the tables `dependencies`,
/// `dev-dependencies`, `build-dependencies`, `target` and `features`,
/// which a case of the tool holds.
pub(super) const STREAMS: [(&str, usize, &[&[&str]]); 3] = [
    ("tools", TOOLS_THREADS, &[&["-p", TOOLS, "--test", "tools"]]),
    (
        "library",
        1,
        &[&["-p", TOOLS, "--lib"], &["-p", TOOLS, "--doc"]],
    ),
    (
        "others",
        1,
        &[
            &["--workspace", "--exclude", TOOLS, "--tests"],
            &[
                "--workspace",
                "--exclude",
                TOOLS,
                "--exclude",
                "no-python",
                "--exclude",
                "unit-test-attribute",
                "--doc",
            ],
        ],
    ),
];

/// `text` as a TOML basic string: between quotes, with a quote and a backslash behind a backslash and
/// each control character as `\uXXXX`.
fn quoted(text: &str) -> String {
    let mut quoted = String::from('"');
    for letter in text.chars() {
        match letter {
            '"' | '\\' => quoted.extend(['\\', letter]),
            control if control.is_control() => {
                quoted.push_str(&format!("\\u{:04X}", u32::from(control)));
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

/// The Cargo configuration under which Cargo starts each test program of a call through the runner's
/// entry of this tool: the tools binary `binary` with the top level `top`, the tool's name, the entry's
/// word and `errors`, the file the entry makes the program's standard error. Each of the five words
/// stands as a TOML basic string. The key `cfg(all())` holds for every target.
pub(super) fn runner(binary: &str, top: &str, errors: &str) -> String {
    let words = [binary, top, NAME, ENTRY, errors].map(quoted);
    format!(r#"target."cfg(all())".runner=[{}]"#, words.join(","))
}

/// The value of [`THREADS`] for the calls of a row that runs `times` test threads for each one of the
/// caller's, or `None` where the row's calls keep the caller's variable as it stands. `set` is the
/// caller's value of the variable and `cpus` the count libtest takes where the variable is unset or
/// is no text: the host's available parallelism. The caller's count is read as libtest reads it, a
/// positive decimal integer. A row of one thread for each of the caller's keeps the variable, and so
/// does every row where the caller's value is no such integer, which each test program then refuses
/// as it does under one `cargo test`, and where the product passes `usize`. A `--test-threads` word
/// behind the caller's `--` outranks the variable in libtest, so it holds for every row.
pub(super) fn threads(set: Option<&OsStr>, cpus: usize, times: usize) -> Option<String> {
    if times == 1 {
        return None;
    }
    let given = match set.map(OsStr::to_str) {
        None | Some(None) => cpus,
        Some(Some(text)) => text.parse::<NonZero<usize>>().ok()?.get(),
    };
    Some(given.checked_mul(times)?.to_string())
}

/// The caller's words, cut at the first `--`.
pub(super) struct Words<'a> {
    /// The words ahead of the cut.
    ahead: &'a [OsString],
    /// The words ahead of the cut without those that select a package.
    unpackaged: Vec<&'a OsString>,
    /// The cut and the words behind it.
    behind: &'a [OsString],
}

impl<'a> Words<'a> {
    /// Cuts `arguments` and sets apart the words ahead of the cut that select a package in one of
    /// Cargo's five spellings: `-p` and `--package` with the next word as the name, where that word
    /// starts with no `-`, and `-pNAME`, `-p=NAME` and `--package=NAME`, which hold it. A `p` behind
    /// other short flags in one word, as in `-vp NAME`, is none of the five and stays a word of every
    /// call.
    pub(super) fn of(arguments: &'a [OsString]) -> Self {
        let cut = arguments
            .iter()
            .position(|argument| argument == "--")
            .unwrap_or(arguments.len());
        let (ahead, behind) = arguments.split_at(cut);
        let mut unpackaged = Vec::new();
        let mut words = ahead.iter();
        while let Some(word) = words.next() {
            let bytes = word.as_encoded_bytes();
            if bytes == b"-p" || bytes == b"--package" {
                let named = |next: &OsString| !next.as_encoded_bytes().starts_with(b"-");
                if words.as_slice().first().is_some_and(named) {
                    words.next();
                }
            } else if !(bytes.starts_with(b"-p") || bytes.starts_with(b"--package=")) {
                unpackaged.push(word);
            }
        }
        Self {
            ahead,
            unpackaged,
            behind,
        }
    }

    /// `cargo test` with the words `selection`, then `mode`, then the caller's words ahead of the cut:
    /// all of them where the selection holds `--workspace`, and those that select no package elsewhere.
    fn cargo(&self, selection: &[&str], mode: &[&str]) -> Command {
        let mut call = Command::new(CARGO);
        call.arg("test").args(selection).args(mode);
        if selection.contains(&"--workspace") {
            call.args(self.ahead);
        } else {
            call.args(&self.unpackaged);
        }
        call
    }

    /// The build step's calls, one for each selection.
    pub(super) fn build(&self) -> Vec<Command> {
        SELECTIONS
            .iter()
            .map(|selection| self.cargo(selection, &["--no-run"]))
            .collect()
    }

    /// The calls of a stream whose row holds the words `calls`: each with `--no-fail-fast` and the
    /// caller's words on both sides of the cut. A call that starts test programs through Cargo, which is
    /// each but a `--doc` call, carries the runner word `runner`. Where `threads` holds a count, each
    /// call carries it as [`THREADS`]; the other calls keep the caller's environment whole.
    pub(super) fn stream(
        &self,
        calls: &[&[&str]],
        runner: &str,
        threads: Option<&str>,
    ) -> Vec<Command> {
        calls
            .iter()
            .map(|words| {
                let mut call = if words.contains(&"--doc") {
                    self.cargo(words, &["--no-fail-fast"])
                } else {
                    self.cargo(words, &["--no-fail-fast", "--config", runner])
                };
                call.args(self.behind);
                if let Some(threads) = threads {
                    call.env(THREADS, threads);
                }
                call
            })
            .collect()
    }

    /// The calls of one listing, one for each selection: `-- --list` and then `last`.
    pub(super) fn listing(&self, last: Option<&str>) -> Vec<Command> {
        SELECTIONS
            .iter()
            .map(|selection| {
                let mut call = self.cargo(selection, &[]);
                call.args(["--", "--list"]).args(last);
                call
            })
            .collect()
    }
}
