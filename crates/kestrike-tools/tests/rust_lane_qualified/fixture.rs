use std::fmt::Write;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::Value;

use crate::pre_push_checks::push::{Run, top};

use crate::recorded_support::head_form::{closing_read, named_run};
use crate::rust_lane::receipt::{credit, items, member, parsed, string, words};
use crate::rust_lane::{LIMIT, Lane};
use crate::rust_lane_asan_qemu::install_unsanitized;
use crate::rust_lane_hosts::{new_dir, new_file};
use crate::rust_lane_workflows::workflow::read;

const STEP: Duration = Duration::from_secs(120);

static FIXTURES: LazyLock<Value> = LazyLock::new(|| parsed(include_str!("fixtures.json")));

/// The recorded lines, each run line of the fleet's scenarios as the head's judge reads it. The recording predates
/// the names on a run line, so a recorded run line takes, behind its two counts, as many names as it counts reached,
/// from the list that a run of the worker printed for its scenario, in the list's order and from the first again
/// where the count passes the list. The recorded lines of `stall`, `impaired-brief` and `zone-paused` count another
/// number than their scenario's list holds. Those lists stand under `reached` of the `long-run` fixture, copied from
/// the member lines of one run of the two fleet cases, each scenario's as it stood on all 16 roots. They are no copy
/// of the inventory's row: the judge refuses a fixture's line whose names and the row's list for its scenario differ
/// as collections of names, and it holds no order of the names.
/// A recorded run line of a scenario that `reached` does not hold takes the name `unnamed` for each situation it
/// counts reached. The judge refuses such a line that counts one or more where a span uses the line.
/// The closing line of the recorded run of the drawn cycles stands with the crashes that the rounds of its composed
/// line define, as `closing_read` writes it: the recording predates the rule that holds the two lines to each other.
static WITNESSES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let recorded = read("crates/kestrike-tools/src/selector/pattern_recorded.json");
    let Value::Object(reached) = member(member(&FIXTURES, "long-run"), "reached") else {
        panic!("the long-run fixture holds the situations each scenario's run reached")
    };
    let held = |scenario: &str, _: bool| -> Vec<&'static str> {
        let names = reached.get(scenario).map(items).unwrap_or_default();
        let name = |name: &'static Value| match name {
            Value::String(name) => name.to_str().expect("a name of scalar values"),
            other => panic!("a situation's name, not {other:?}"),
        };
        names.iter().map(name).collect()
    };
    let mut lines = words(member(&parsed(&recorded), "lines"));
    for at in 1..lines.len() {
        if let Some(closing) = closing_read(&lines[at - 1], &lines[at]) {
            lines[at] = closing;
        }
    }
    lines
        .into_iter()
        .map(|line| named_run(&line, "unnamed", held).unwrap_or(line))
        .collect()
});

#[derive(Clone, Copy)]
pub(super) enum Output {
    Passing,
    Zero,
    Cut,
    Failed,
    Bare,
    Capped,
    BoundOnly,
}

pub(super) struct Fixture<'a> {
    pub(super) lane: Lane,
    pub(super) home: PathBuf,
    pub(super) selection: Vec<String>,
    job: &'a str,
    target: String,
    listed: Vec<String>,
    ignored: Vec<String>,
}

impl<'a> Fixture<'a> {
    pub(super) fn new(job: &'a str) -> Self {
        let lane = Lane::new();
        for child in ["scripts", "verification", "crates", ".github", "Cargo.toml"] {
            symlink(top().join(child), lane.path(child))
                .unwrap_or_else(|error| panic!("{child}: {error}"));
        }
        let lock = fs::read(top().join("Cargo.lock")).expect("read the workspace lock");
        new_file(&lane.path("Cargo.lock"), &lock);
        let home = lane.path("home");
        new_dir(&home);
        install_unsanitized(&lane);
        let inventory = parsed(&read("scripts/test-inventory.json"));
        let spec = member(member(&inventory, "qualified"), job);
        let selection: Vec<_> = items(member(spec, "rows"))
            .iter()
            .flat_map(|row| words(member(row, "tests")))
            .collect();
        let target = string(member(spec, "target"));
        let registry = parsed(&read("scripts/test-registry.json"));
        let ignored: Vec<_> = items(member(&registry, "rows"))
            .iter()
            .filter(|row| {
                string(member(row, "cfg")) == "ordinary" && string(member(row, "target")) == target
            })
            .map(|row| string(member(row, "id")))
            .collect();
        let mut listed = if member(spec, "ignored") == &Value::Bool(true) {
            vec![]
        } else {
            selection.clone()
        };
        listed.push("filler::an_unselected_case".into());
        listed.extend(ignored.iter().cloned());
        Self {
            lane,
            home,
            selection,
            job,
            target,
            listed,
            ignored,
        }
    }

    fn expected(&self, field: &str) -> &'static Value {
        member(member(&FIXTURES, self.job), field)
    }

    pub(super) fn obligations(&self) -> Vec<String> {
        words(self.expected("obligations"))
    }
    pub(super) fn command(&self) -> String {
        string(self.expected("command"))
    }
    pub(super) fn title(&self) -> String {
        string(self.expected("title"))
    }

    /// The count of the cases of the lane's selection, as the fixture states it by itself.
    pub(super) fn selected(&self) -> &'static Value {
        self.expected("selected")
    }

    /// The cases of the lane's selection that the fixture holds by their own names: a case that
    /// prints no line the lane's rows read stands under no line of the `witnesses` table, so a
    /// selection without it gives the same passing run.
    pub(super) fn silent(&self) -> Vec<String> {
        words(self.expected("silent"))
    }

    fn listing(header: &str, names: &[String]) -> String {
        let mut listed = format!("{header}\n");
        for name in names {
            writeln!(listed, "{name}: test").unwrap();
        }
        writeln!(listed, "\n{} tests, 0 benchmarks", names.len()).unwrap();
        listed
    }

    fn outcomes(&self, witnesses: bool) -> String {
        let Value::Object(placed) = self.expected("witnesses") else {
            panic!("case witness table")
        };
        let mut out = String::new();
        for test in &self.selection {
            let lines = if witnesses {
                placed.get(test).map(witness_lines).unwrap_or_default()
            } else {
                vec![]
            };
            if self.target == "net_unit" && !lines.is_empty() {
                write!(out, "test {test} ... ").unwrap();
                for line in lines {
                    writeln!(out, "{line}").unwrap();
                }
                out.push_str("ok\n");
            } else {
                for line in lines {
                    writeln!(out, "{line}").unwrap();
                }
                writeln!(out, "test {test} ... ok").unwrap();
            }
        }
        out
    }
    fn output(&self, kind: Output, header: &str) -> String {
        let passed = self.selection.len();
        let filtered = self
            .listed
            .len()
            .checked_sub(passed)
            .expect("selected IDs are listed");
        match kind {
            Output::Zero => format!(
                "{header}\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n"
            ),
            Output::Cut => format!("{header}\n\nrunning 1 test\nlong-run: churn: seed 10\n"),
            Output::Failed => format!(
                concat!(
                    "{}\n\nrunning 3 tests\ntest long_run::the_long_run_gate_passes ... FAILED\n",
                    "test scaled::every_seed_passes_on_one_engine_each ... ok\n",
                    "test scaled::every_larger_geometry_passes_on_one_engine_each ... ok\n\n",
                    "test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; {} filtered out; finished in 0.00s\n"
                ),
                header, filtered
            ),
            Output::Passing | Output::Bare | Output::Capped | Output::BoundOnly => {
                let lines = if matches!(kind, Output::Capped) {
                    "serve-search-shallow: Incomplete Totals { alphabet: 12, depth: 5 }\n"
                } else {
                    ""
                };
                let mut outcomes =
                    self.outcomes(matches!(kind, Output::Passing | Output::BoundOnly));
                if matches!(kind, Output::BoundOnly) {
                    let completed = "serve-search-shallow: Exhaustive Totals";
                    assert_eq!(outcomes.matches(completed).count(), 1);
                    outcomes =
                        outcomes.replacen(completed, "serve-search-shallow: Incomplete Totals", 1);
                }
                format!(
                    "{header}\n\nrunning {passed} tests\n{lines}{outcomes}\ntest result: ok. {passed} passed; 0 failed; 0 ignored; 0 measured; {filtered} filtered out; finished in 0.00s\n"
                )
            }
        }
    }

    pub(super) fn run(&self, kind: Output, exit: u32) -> (Run, Value) {
        let lane = &self.lane;
        let header = string(self.expected("header"));
        let stubs = [
            (
                "STUB_LIST",
                "stub-list.txt",
                Self::listing(&header, &self.listed),
            ),
            (
                "STUB_IGNORED",
                "stub-ignored.txt",
                Self::listing(&header, &self.ignored),
            ),
            ("STUB_RUN", "stub-run.txt", self.output(kind, &header)),
        ];
        let mut command = lane.lane(lane.dir(), Path::new("scripts/rust-lane.sh"), &[self.job]);
        for (name, file, contents) in stubs {
            let path = lane.path(file);
            new_file(&path, contents.as_bytes());
            command.env(name, path);
        }
        // The workspace lane exports both profile values to this test's process. The command
        // removes the inherited pair, so the values the stand-in Cargo dumps are the lane's own
        // export.
        command
            .env("HOME", &self.home)
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("CARGO_PROFILE_DEV_OPT_LEVEL")
            .env_remove("CARGO_PROFILE_DEV_DEBUG")
            .env("STUB_RUN_EXIT", exit.to_string())
            .env("STUB_ENV", lane.path("cargo-calls.txt"))
            .env("STUB_ENV_DUMP", lane.path("cargo-env.txt"));
        let step = lane.run_at_work(command, STEP);
        (step, credit(lane, self.job))
    }

    pub(super) fn summary(&self) -> String {
        let lane = &self.lane;
        let command = lane.lane(
            lane.dir(),
            Path::new("scripts/rust-lane.sh"),
            &["summary", self.job],
        );
        let step = lane.run_at_work(command, LIMIT);
        assert_eq!(step.code, Some(0), "{step:?}");
        lane.read("summary.md")
    }
}

/// The lines a passing run of a case prints, in the order of its entry's items. An array `[first, end)` is that
/// span of [`WITNESSES`], the recorded lines as the head's judge reads them; a string is a literal line, taken as
/// written. The table names each line under the test that prints it. The literal form is for a line that the
/// recording does not hold as a credited run of the lane prints it: each line of a case or of a scenario that the
/// recording holds no line of, the digest rows among them, and a line in the place of a recorded one that such a
/// run prints otherwise, as the run lines of `stall`, `impaired-brief` and `zone-paused` and the closing lines
/// whose counts changed. Such a line is copied, byte for byte, from a credited run of the lane, and it is one line
/// as the judge splits a run's output, so a string that `Text::splitlines` does not give back whole as its one
/// line is refused: an empty string, and one that holds a line terminator of that rule.
pub(super) fn witness_lines(entry: &Value) -> Vec<&str> {
    let mut lines = Vec::new();
    for item in items(entry) {
        match item {
            Value::String(text) => {
                assert_eq!(
                    text.splitlines().as_slice(),
                    std::slice::from_ref(text),
                    "a literal witness line is one line as the judge splits lines: {text:?}"
                );
                lines.push(text.to_str().expect("a literal witness line is UTF-8"));
            }
            Value::Array(span) => {
                let [Value::Integer(first), Value::Integer(end)] = span.as_slice() else {
                    panic!("witness span: {span:?}")
                };
                let first: usize = first.to_string().parse().expect("first line index");
                let end: usize = end.to_string().parse().expect("exclusive end line index");
                assert!(first < end, "empty witness span: {span:?}");
                lines.extend(WITNESSES[first..end].iter().map(String::as_str));
            }
            other => panic!("witness item: {other:?}"),
        }
    }
    lines
}
