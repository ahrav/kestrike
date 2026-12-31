//! The Cargo calls of one run: the build step's, the call that lists the tests the shares take, each
//! stream's and the listings', each with the caller's words.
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
//! runner's entry of this tool.

use std::ffi::OsString;
use std::process::Command;

use super::NAME;
use super::runner::ENTRY;

/// The program of every call.
pub(super) const CARGO: &str = "cargo";

/// The package whose test programs every stream but the last runs and the last stream excludes.
const TOOLS: &str = "kestrike-tools";

/// The test target of [`TOOLS`] that the first streams run in shares. It is the longest test program of
/// the suite.
pub(super) const SPLIT: &str = "tools";

/// The count of the shares of [`SPLIT`]. The rows of [`STREAMS`] at the places below it run one share
/// each, the row at place `share` the tests that the selector's
/// [`share_of`](crate::selector::share_of) places in `share`.
pub(super) const SHARES: usize = 3;

/// The calls of a row that runs one share, ahead of the share's tests.
const SHARE: &[&[&str]] = &[&["-p", TOOLS, "--test", SPLIT]];

/// The two selections of the build step and of each listing, in the order of their calls.
const SELECTIONS: [&[&str]; 2] = [&["-p", TOOLS], &["--workspace", "--exclude", TOOLS]];

/// The streams in the table's order: each row's name, which names its files in the work directory, and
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
pub(super) const STREAMS: [(&str, &[&[&str]]); SHARES + 2] = [
    ("tools-0", SHARE),
    ("tools-1", SHARE),
    ("tools-2", SHARE),
    (
        "library",
        &[&["-p", TOOLS, "--lib"], &["-p", TOOLS, "--doc"]],
    ),
    (
        "others",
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

    /// The call that lists the tests of `selection`: `-- --list` and then `last`.
    fn list(&self, selection: &[&str], last: Option<&str>) -> Command {
        let mut call = self.cargo(selection, &[]);
        call.args(["--", "--list"]).args(last);
        call
    }

    /// The call that lists the tests of [`SPLIT`].
    pub(super) fn split_listing(&self) -> Command {
        self.list(SHARE[0], None)
    }

    /// Whether the words behind the cut hold libtest's flag `--exact`, which libtest refuses to take
    /// twice: the word stands ahead of a further `--` and is not the value of the option ahead of it.
    fn exact(&self) -> bool {
        let mut words = self.behind.iter().skip(1);
        while let Some(word) = words.next() {
            match word.as_encoded_bytes() {
                b"--exact" => return true,
                b"--" => return false,
                b"--skip" | b"--test-threads" | b"--logfile" | b"--color" | b"--format"
                | b"--shuffle-seed" | b"-Z" => {
                    words.next();
                }
                _ => {}
            }
        }
        false
    }

    /// The calls of a stream whose row holds the words `calls`: each with `--no-fail-fast` and the
    /// caller's words on both sides of the cut. A call that starts test programs through Cargo, which is
    /// each but a `--doc` call, carries the runner word `runner`. Where `share` is given, each call names
    /// its tests by their exact IDs behind the cut, under one `--exact`. They stand ahead of the caller's
    /// words, so an option there that lacks its value takes none of them, and a further `--` leaves
    /// `--exact` a flag. A share with no test gives no call: under `--exact` and no name the program
    /// would run every test. The judge then refuses the run for the summary it lacks.
    pub(super) fn stream(
        &self,
        calls: &[&[&str]],
        runner: &str,
        share: Option<&[String]>,
    ) -> Vec<Command> {
        if share.is_some_and(<[String]>::is_empty) {
            return Vec::new();
        }
        calls
            .iter()
            .map(|words| {
                let mut call = if words.contains(&"--doc") {
                    self.cargo(words, &["--no-fail-fast"])
                } else {
                    self.cargo(words, &["--no-fail-fast", "--config", runner])
                };
                if let Some(tests) = share {
                    let exact = (!self.exact()).then_some("--exact");
                    call.arg("--").args(exact).args(tests);
                    call.args(self.behind.iter().skip(1));
                } else {
                    call.args(self.behind);
                }
                call
            })
            .collect()
    }

    /// The calls of one listing, one for each selection.
    pub(super) fn listing(&self, last: Option<&str>) -> Vec<Command> {
        SELECTIONS
            .iter()
            .map(|selection| self.list(selection, last))
            .collect()
    }
}
