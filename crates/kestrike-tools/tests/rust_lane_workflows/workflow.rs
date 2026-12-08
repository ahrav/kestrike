//! [`read`] reads `\r\n` and `\r` as `\n`, as Python reads a file opened as text, and the readers break
//! lines and strip whitespace by the rules of Python's `str`.

use std::sync::LazyLock;

use kestrike_tools::classes::{SPACE, compiled};
use kestrike_tools::text::{Text, is_space, newlines, strip_str};
use regex::Regex;

use crate::pre_push_checks::push::top;

pub const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
pub const HARDWARE_WORKFLOW: &str = ".github/workflows/hardware.yml";

/// The lanes that a workflow step starts as `scripts/rust-lane.sh <lane>`, one step each.
pub const LANES: [&str; 27] = [
    "preflight",
    "workspace",
    "campaigns",
    "search",
    "fuzz-smoke",
    "long-run",
    "search-nightly",
    "isa-x86-64",
    "isa-aarch64",
    "loom",
    "miri",
    "asan",
    "qemu",
    "sweep",
    "rc11",
    "verus",
    "genmc",
    "kani",
    "tlc",
    "quint",
    "fuzz",
    "quarantine",
    "hardware",
    "fis",
    "barriers",
    "tag-compare-x86-64",
    "tag-compare-aarch64",
];

/// The jobs that need a native AArch64 host, and their runner selectors.
pub const AARCH64: [(&str, &str); 3] = [
    (
        "barriers",
        "[self-hosted, linux, arm64, kestrike-aarch64-native]",
    ),
    (
        "isa-aarch64",
        "[self-hosted, linux, arm64, kestrike-isa-aarch64]",
    ),
    (
        "tag-compare-aarch64",
        "[self-hosted, linux, arm64, kestrike-aarch64-native]",
    ),
];

/// The jobs that run on a GitHub-hosted runner on every event.
pub const HOSTED: [&str; 4] = ["comment-policy", "lane-script", "rust-format", "rust-gate"];

/// The jobs that run on a dedicated host, and their runner selectors.
pub const DEDICATED: [(&str, &str); 3] = [
    (
        "hardware",
        "[self-hosted, linux, \"${{ matrix.arch }}\", kestrike-hardware]",
    ),
    ("fis", "[self-hosted, linux, x64, kestrike-fis]"),
    (
        "isa-x86-64",
        "[self-hosted, linux, x64, kestrike-isa-x86-64]",
    ),
];

/// Jobs for these lanes verify the checker the runner provides.
pub const CHECKER_LANES: [&str; 1] = ["rc11"];

pub static RUST_LANES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    LANES
        .into_iter()
        .filter(|lane| !CHECKER_LANES.contains(lane))
        .collect()
});

/// A lane whose cases run in a job other than the one that judges them, and that job.
pub const RUNNERS: [(&str, &str); 1] = [("quint", "quint-shard")];

/// The minutes a lane's job keeps above the sum of its steps' deadlines.
pub const MARGIN_MINUTES: i128 = 10;

pub type AddedStep = (&'static str, &'static [&'static str]);

/// For each job, the steps it runs beside its lane, each with the deadline constants of
/// `scripts/rust-lane.sh` that the step's budget covers.
pub const ADDED_STEPS: [(&str, &[AddedStep]); 1] = [(
    "isa-aarch64",
    &[
        (
            "tsan",
            &[
                "TSAN_BUILD_MINUTES",
                "TSAN_RUN_MINUTES",
                "TSAN_CONTROL_MINUTES",
            ],
        ),
        ("litmus", &["LITMUS_BUILD_MINUTES", "LITMUS_RUN_MINUTES"]),
    ],
)];

pub const NAME: &str = r"[\p{L}\p{N}_-]";

/// `runner` returns the job that runs `lane`'s cases: the job of `lane`'s [`RUNNERS`] pair, or `lane` where
/// no pair names it.
pub fn runner(lane: &str) -> &str {
    RUNNERS
        .iter()
        .find(|(name, _)| *name == lane)
        .map_or(lane, |(_, job)| job)
}

/// `pinned_runner` gives the `runs-on` selector that [`DEDICATED`] or [`AARCH64`] pins for `job`.
pub fn pinned_runner(job: &str) -> Option<&'static str> {
    DEDICATED
        .iter()
        .chain(AARCH64.iter())
        .find(|(name, _)| *name == job)
        .map(|(_, selector)| *selector)
}

/// # Panics
///
/// `read` panics with the path when the checkout's file at `path` cannot be read as UTF-8.
pub fn read(path: &str) -> String {
    let path = top().join(path);
    newlines(
        std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{} reads as UTF-8: {error}", path.display())),
    )
}

/// `lines` breaks `text` where `str.splitlines()` does.
pub fn lines(text: &str) -> Vec<String> {
    Text::from(text)
        .splitlines()
        .iter()
        .map(|line| line.to_str().expect("a line of a str is UTF-8").to_owned())
        .collect()
}

/// `Keyed` keeps names in insertion order; [`Keyed::insert`] with an existing name replaces its value
/// in place.
#[derive(Debug, Default)]
pub struct Keyed(Vec<(String, String)>);

impl Keyed {
    pub fn insert(&mut self, name: String, value: String) {
        match self.0.iter_mut().find(|(stands, _)| *stands == name) {
            Some(entry) => entry.1 = value,
            None => self.0.push((name, value)),
        }
    }

    pub fn find(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(stands, _)| stands == name)
            .map(|(_, value)| value.as_str())
    }

    /// # Panics
    ///
    /// `get` panics with `name` when no entry has that name.
    pub fn get(&self, name: &str) -> &str {
        self.find(name)
            .unwrap_or_else(|| panic!("the map holds no job or lane {name}"))
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
    }

    /// `union` keeps `self`'s names in order, takes `other`'s value for a shared name in its place, and
    /// appends `other`'s new names in `other`'s order.
    pub fn union(mut self, other: Self) -> Self {
        for (name, value) in other.0 {
            self.insert(name, value);
        }
        self
    }
}

/// `workflow_jobs` cuts the text behind the first `\njobs:\n` into lines. A line of two spaces, a name and
/// a colon opens a job, and each later line joins the open job's body, so a body keeps its indentation and
/// runs to the next header. A second header of a name empties that job's body.
pub fn workflow_jobs(text: &str) -> Keyed {
    static HEADER: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("^  ({NAME}+):$")));
    let mut jobs = Keyed::default();
    let mut open: Option<(String, Vec<String>)> = None;
    let rest = text.split_once("\njobs:\n").map_or("", |(_, rest)| rest);
    for line in lines(rest) {
        if let Some(found) = HEADER.captures(&line) {
            if let Some((name, body)) = open.take() {
                jobs.insert(name, body.join("\n"));
            }
            open = Some((found[1].to_owned(), Vec::new()));
        } else if let Some((_, body)) = &mut open {
            body.push(line);
        }
    }
    if let Some((name, body)) = open {
        jobs.insert(name, body.join("\n"));
    }
    jobs
}

/// `run_values` returns, in line order, the rest of each line that is optional whitespace, `run: ` and a
/// value. For a value `>-`, the value is the lines below it up to the first non-blank line indented no
/// deeper than `run:`, each stripped, with blank lines dropped, joined by one space.
pub fn run_values(text: &str) -> Vec<String> {
    static RUN: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("^({SPACE}*)run: (.*)$")));
    let lines = lines(text);
    let mut values = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(found) = RUN.captures(line) else {
            continue;
        };
        let indent = found[1].chars().count();
        let mut value = found[2].to_owned();
        if value == ">-" {
            let mut body = Vec::new();
            for following in &lines[index + 1..] {
                let stripped = strip_str(following);
                if !stripped.is_empty() && indentation(following) <= indent {
                    break;
                }
                body.push(stripped);
            }
            body.retain(|part| !part.is_empty());
            value = body.join(" ");
        }
        values.push(value);
    }
    values
}

#[cfg(target_os = "linux")]
pub(crate) fn receipt_credit(job: &str) -> String {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let mut steps = jobs.get(job).split("\n      - name: ");
    let mut credits = steps
        .by_ref()
        .filter_map(|step| step.strip_prefix("Obligation receipt and credit\n"));
    let body = credits
        .next()
        .unwrap_or_else(|| panic!("{job} has a credit step"));
    assert!(credits.next().is_none(), "{job} has one credit step");
    let [command]: [String; 1] = run_values(body)
        .try_into()
        .unwrap_or_else(|_| panic!("{job}'s credit step has one run command"));
    assert!(
        !matches!(command.as_str(), "" | "|" | "|-"),
        "{job}: {body}"
    );
    command
}

pub fn lane_calls(text: &str) -> impl Iterator<Item = &str> {
    static LANE: LazyLock<Regex> =
        LazyLock::new(|| compiled(&format!(r"scripts/rust-lane\.sh ({NAME}+)")));
    LANE.captures_iter(text)
        .map(|found| found.get(1).expect("the pattern has one group").as_str())
}

/// `lane_commands` maps lanes of [`LANES`] to their [`run_values`]. The first `scripts/rust-lane.sh <name>`
/// of a value names its lane, and a later step of a lane replaces an earlier one.
pub fn lane_commands(text: &str) -> Keyed {
    let mut commands = Keyed::default();
    for value in run_values(text) {
        let lane = lane_calls(&value)
            .next()
            .filter(|lane| LANES.contains(lane))
            .map(str::to_owned);
        if let Some(lane) = lane {
            commands.insert(lane, value);
        }
    }
    commands
}

fn indentation(line: &str) -> usize {
    line.chars().take_while(|&c| is_space(u32::from(c))).count()
}

/// `rust_jobs` maps each lane of [`RUST_LANES`], in that order, to the body of the job [`runner`] names for
/// it, and omits a lane whose job `text` lacks.
pub fn rust_jobs(text: &str) -> Keyed {
    let jobs = workflow_jobs(text);
    let mut found = Keyed::default();
    for lane in RUST_LANES.iter() {
        if let Some(body) = jobs.find(runner(lane)) {
            found.insert((*lane).to_owned(), body.to_owned());
        }
    }
    found
}
