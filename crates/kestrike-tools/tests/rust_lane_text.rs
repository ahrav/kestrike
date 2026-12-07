//! The cases hold the text of `scripts/rust-lane.sh` to `.github/workflows/agent-checks.yml`, to the native
//! install script and its documented build, to the reach measurement's script, to the kernel crate's sources,
//! manifest and test inventory, and to the guide `docs/agents/ci.md`. Each case reads the checkout's files in
//! the test's own process and fails with the name of a missing shell function, constant, job or match.
//!
//! Patterns write white space as [`SPACE`], a word character as [`WORD`] and a non-space character as
//! [`NONSPACE`], the classes of a Python `str` pattern, because the kernel crate's sources hold text outside
//! ASCII. Outside multi-line mode, a pattern's end of text is `\n?\z`, which allows one final line feed.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::classes::{NONSPACE, SPACE, WORD, bounded_iter, compiled, is_digit, is_word};
use kestrike_tools::json::{self, Integer, Value};
use kestrike_tools::text::{is_space, newlines, strip_str, words};
use regex::{Captures, Regex};

use crate::pre_push_checks::push::top;
use crate::rust_lane_workflows::workflow::{
    ADDED_STEPS, NAME, WORKFLOW, lines, read, workflow_jobs,
};

const LANE_SCRIPT: &str = "scripts/rust-lane.sh";

fn matched<'h>(pattern: &str, text: &'h str) -> Captures<'h> {
    compiled(pattern)
        .captures(text)
        .unwrap_or_else(|| panic!("{pattern} matched nothing"))
}

fn find_all<'h>(pattern: &str, text: &'h str) -> Vec<&'h str> {
    let regex = compiled(pattern);
    let group = usize::from(regex.captures_len() > 1);
    regex
        .captures_iter(text)
        .map(|found| found.get(group).map_or("", |part| part.as_str()))
        .collect()
}

/// `int` reads a run of decimal digits of any script as a number. Each block of Unicode decimal digits holds
/// its ten values in order from its zero, and blocks that touch each start at a zero, so a digit's value is
/// its distance from the first digit of its run, modulo ten.
///
/// # Panics
///
/// `int` panics on a text that is empty or holds a character that is no decimal digit, and on a value past
/// the range of `i128`.
fn int(digits: &str) -> i128 {
    assert!(!digits.is_empty(), "an empty text reads as no number");
    digits.chars().fold(0, |value: i128, digit| {
        assert!(
            is_digit(digit),
            "{digits:?} holds {digit:?}, no decimal digit"
        );
        let mut zero = u32::from(digit);
        while char::from_u32(zero - 1).is_some_and(is_digit) {
            zero -= 1;
        }
        value
            .checked_mul(10)
            .and_then(|tens| tens.checked_add(i128::from((u32::from(digit) - zero) % 10)))
            .unwrap_or_else(|| panic!("{digits} reads within the range of i128"))
    })
}

fn total(values: &[i128]) -> i128 {
    values
        .iter()
        .try_fold(0_i128, |sum, value| sum.checked_add(*value))
        .expect("the sum fits in i128")
}

/// `function` returns the text behind the first `\n<name>() {` of `script`, up to the first `\n}\n` behind
/// it or to the end of `script`.
///
/// # Panics
///
/// `function` panics with `name` when `script` holds no `\n<name>() {`.
fn function<'s>(script: &'s str, name: &str) -> &'s str {
    let (_, rest) = script
        .split_once(&format!("\n{name}() {{"))
        .unwrap_or_else(|| panic!("{LANE_SCRIPT} defines no function {name} at column 0"));
    rest.split_once("\n}\n").map_or(rest, |(body, _)| body)
}

fn job(name: &str) -> String {
    workflow_jobs(&read(WORKFLOW)).get(name).to_owned()
}

fn budgets(body: &str) -> Vec<i128> {
    find_all(r"--kill-after=\d+s (\d+)m", body)
        .into_iter()
        .map(int)
        .collect()
}

fn measured_run<'s>(script: &'s str, lane: &str) -> (i128, &'s str) {
    let found = matched(
        &format!(r"(?m)((?:^#.*\n)+){lane}_MEASURED_SECONDS=(\d+)$"),
        script,
    );
    (
        int(found.get(2).expect("group 2 matched").as_str()),
        found.get(1).expect("group 1 matched").as_str(),
    )
}

fn tlc_allowance(script: &str) -> i128 {
    let factor = int(&matched(
        r#"\n  allowance=\$\(\((\d+) \* TLC_MEASURED_SECONDS\)\)\n  limit=\$\(\(allowance - began\)\)s\n  deadline "\$limit" "\$\{argv\[@\]\}" > "\$EVIDENCE/tlc\.txt""#,
        script,
    )[1]);
    factor
        .checked_mul(measured_run(script, "TLC").0)
        .expect("the allowance fits in i128")
}

/// The TLC step's `timeout` is the lane's allowance and five minutes: the allowance counts from the lane's
/// start, and the five minutes are the stop's and the judgment's.
#[test]
fn the_tlc_run_deadline_ends_five_minutes_before_its_workflow_step() {
    let step = int(&matched(
        &format!(r"--kill-after=\d+s (\d+)m{SPACE}+bash scripts/rust-lane\.sh tlc "),
        &job("tlc"),
    )[1]);
    assert_eq!(tlc_allowance(&read(LANE_SCRIPT)) + 5 * 60, step * 60);
}

fn without_closing_comments(text: &str) -> String {
    let comments = compiled(&format!(r"((?:\n{SPACE}*#.*)+)\n?\z"));
    match comments.captures(text).and_then(|found| found.get(1)) {
        Some(lines) => format!("{}{}", &text[..lines.start()], &text[lines.end()..]),
        None => text.to_owned(),
    }
}

fn position(steps: &[String], step: &str) -> usize {
    steps
        .iter()
        .position(|text| text == step)
        .expect("the step stands among the steps")
}

fn indices(steps: &[String], keep: impl Fn(&str) -> bool) -> Vec<usize> {
    (0..steps.len()).filter(|at| keep(&steps[*at])).collect()
}

/// A step beside a job's lane runs after the lane and ahead of the job's evidence upload, unless the job was
/// cancelled, writes its own subdirectory of the job's evidence, and has a budget at least five minutes above
/// the deadlines its lane function sets.
#[test]
fn each_added_step_keeps_its_own_evidence_and_budget() {
    let jobs = workflow_jobs(&read(WORKFLOW));
    let lane_script = read(LANE_SCRIPT);
    for (job, added) in ADDED_STEPS {
        let body = jobs.get(job);
        assert!(
            body.contains("    env:\n      EVIDENCE: ${{ github.workspace }}/evidence\n"),
            "job {job}: {body}"
        );
        let steps: Vec<String> = body
            .split("\n      - ")
            .skip(1)
            .map(without_closing_comments)
            .collect();
        let mut directories: BTreeMap<&str, &str> = BTreeMap::new();
        for (step, constants) in added {
            let call = format!("bash scripts/rust-lane.sh {step}");
            let found: Vec<&String> = steps.iter().filter(|text| text.ends_with(&call)).collect();
            assert_eq!(found.len(), 1, "job {job}, step {step}: {steps:?}");
            let found = found[0].as_str();
            let own = format!("bash scripts/rust-lane.sh {job}");
            let lane = indices(&steps, |text| text.ends_with(&own));
            assert_eq!(lane.len(), 1, "job {job}, step {step}: {steps:?}");
            assert!(
                position(&steps, found) > lane[0],
                "job {job}, step {step}: the added step runs after the job's lane"
            );
            let upload = indices(&steps, |text| text.starts_with("name: Evidence\n"));
            assert_eq!(upload.len(), 1, "job {job}, step {step}: {steps:?}");
            assert!(
                steps[upload[0]].contains("\n          path: evidence\n"),
                "job {job}, step {step}: {}",
                steps[upload[0]]
            );
            assert!(
                position(&steps, found) < upload[0],
                "job {job}, step {step}: the job's evidence upload holds the added step's evidence"
            );
            assert!(
                found.contains("\n        if: ${{ !cancelled() }}\n"),
                "job {job}, step {step}: {found}"
            );
            assert!(
                !found.contains("continue-on-error"),
                "job {job}, step {step}: {found}"
            );
            assert!(
                compiled(&format!(
                    r"\n        run: >-\n          exec timeout --kill-after=60s \d+m\n          bash scripts/rust-lane\.sh {step}\n?\z"
                ))
                .is_match(found),
                "job {job}, step {step}: {found}"
            );
            let body_of = compiled(&format!(r"(?s)\n{step}\(\) \{{\n(.*?)\n\}}\n"))
                .captures(&lane_script)
                .unwrap_or_else(|| panic!("job {job}: {LANE_SCRIPT} defines no function {step}"));
            let calls = find_all(
                &format!(r"(?m)^{SPACE}*(?:step {WORD}+ )?deadline{SPACE}+({NONSPACE}+)"),
                body_of.get(1).expect("group 1 matched").as_str(),
            );
            let minute = compiled(&format!(r#"\A"\$\{{({WORD}+)\}}m"\z"#));
            let used: Vec<Option<&str>> = calls
                .iter()
                .map(|call| {
                    minute
                        .captures(call)
                        .map(|found| found.get(1).expect("group 1 matched").as_str())
                })
                .collect();
            assert!(
                !used.contains(&None),
                "job {job}, step {step}: each deadline in the step's function names a minute constant: {calls:?}"
            );
            let used: Vec<&str> = used.into_iter().flatten().collect();
            let distinct: BTreeSet<&str> = used.iter().copied().collect();
            let mut covered: Vec<&str> = constants.to_vec();
            covered.sort_unstable();
            assert_eq!(
                distinct.into_iter().collect::<Vec<_>>(),
                covered,
                "job {job}, step {step}: the budget covers every deadline the step's function sets"
            );
            let evidence = find_all(
                &format!(
                    r"\n          EVIDENCE: \$\{{\{{ github\.workspace \}}\}}/evidence/({NAME}+)\n"
                ),
                found,
            );
            assert_eq!(evidence.len(), 1, "job {job}, step {step}: {found}");
            assert!(
                !directories.contains_key(evidence[0]),
                "job {job}, step {step}: each added step writes its own evidence subdirectory"
            );
            directories.insert(evidence[0], step);
            let budget = int(&matched(r"--kill-after=\d+s (\d+)m", found)[1]);
            let minutes: BTreeMap<&str, i128> = constants
                .iter()
                .map(|name| {
                    (
                        *name,
                        int(&matched(&format!(r"(?m)^{name}=(\d+)$"), &lane_script)[1]),
                    )
                })
                .collect();
            let spent: Vec<i128> = used.iter().map(|name| minutes[name]).collect();
            assert!(
                budget - total(&spent) >= 5,
                "job {job}, step {step}: {budget} minutes for {used:?}"
            );
        }
    }
}

/// The Kani step's second budget is five minutes above the deadlines of `kani_setup` and `kani` and the
/// scheduled total in whole minutes, rounded up.
#[test]
fn the_kani_step_budget_holds_a_cold_provision_the_listing_and_the_scheduled_run() {
    let script = read(LANE_SCRIPT);
    let lane = [function(&script, "kani_setup"), function(&script, "kani")].concat();
    let mut nested: Vec<i128> = find_all(r"deadline (\d+)m ", &lane)
        .into_iter()
        .map(int)
        .collect();
    let factor = int(&matched(
        r#"KANI_TOTAL:-\$\(\((\d+) \* KANI_MEASURED_SECONDS\)\)s\}"\n  fi"#,
        &lane,
    )[1]);
    let seconds = factor
        .checked_mul(measured_run(&script, "KANI").0)
        .expect("the total fits in i128");
    nested.push(-(-seconds).div_euclid(60));
    assert_eq!(nested.len(), 3, "{nested:?}");
    let budgets = budgets(&job("kani"));
    assert_eq!(budgets[1] - total(&nested), 5, "{budgets:?} {nested:?}");
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(members) => members
            .get(key)
            .unwrap_or_else(|| panic!("the object holds no member {key}")),
        other => panic!("{other:?} is no object, so it holds no member {key}"),
    }
}

fn length(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.len(),
        Value::Object(members) => members.len(),
        Value::String(text) => text.code_points().count(),
        other => panic!("{other:?} has no length"),
    }
}

fn document(path: &str) -> Value {
    json::parse(&read(path)).unwrap_or_else(|error| panic!("{path} reads as JSON: {error:?}"))
}

/// The Miri step's second budget is at least five minutes above the interpreter's setup, the two listings,
/// the judged run and one control run for each control of the inventory.
#[test]
fn the_miri_step_budget_holds_the_setup_the_listings_the_corpus_and_the_controls() {
    let script = read(LANE_SCRIPT);
    let setup: Vec<i128> = find_all(r"deadline (\d+)m ", function(&script, "interpreter"))
        .into_iter()
        .map(int)
        .collect();
    let lane = function(&script, "miri");
    let listing = int(&matched(r"LIST=\(deadline (\d+)m ", lane)[1]);
    let judged = int(&matched(r"judge (\d+)m --cfg miri", lane)[1]);
    let control = int(&matched(r"deadline (\d+)m ", function(&script, "miri_controls"))[1]);
    let controls = length(member(
        member(&document("scripts/test-inventory.json"), "miri"),
        "controls",
    ));
    let mut nested = setup.clone();
    nested.extend([listing, listing, judged]);
    nested.extend(std::iter::repeat_n(control, controls));
    assert_eq!(setup.len(), 1, "{nested:?}");
    assert!(controls >= 1, "{nested:?}");
    let budgets = budgets(&job("miri"));
    assert!(budgets[1] - total(&nested) >= 5, "{budgets:?} {nested:?}");
}

#[test]
fn the_controlled_build_pins_the_workflow_commits_and_the_documented_options() {
    let script = read("crates/spdk-sys/native/install.sh");
    let workflow = read(WORKFLOW);
    for name in ["SPDK_COMMIT", "DPDK_COMMIT"] {
        let pinned = &matched(&format!(r"(?m)^{name}=({WORD}+)$"), &script)[1];
        assert!(
            workflow.contains(&format!("  {name}: {pinned}\n")),
            "{name}"
        );
    }
    let documented = read("crates/spdk-sys/src/lib.rs");
    let block = &matched(
        r"(?s)//! \./configure (.*?)//! sudo make install",
        &documented,
    )[1];
    let block_lines = lines(block);
    let joined: Vec<&str> = block_lines
        .iter()
        .map(|line| strip_str(line.strip_prefix("//!").unwrap_or(line)).trim_end_matches('\\'))
        .collect();
    let block = words(&joined.join(" ")).collect::<Vec<_>>().join(" ");
    let options = matched(r"(?s)CONFIGURE=\((.*?)\)\n", &script);
    let configure: BTreeSet<&str> =
        words(options.get(1).expect("group 1 matched").as_str()).collect();
    let documented: BTreeSet<&str> = words(&block)
        .filter(|token| token.starts_with("--") && *token != "--prefix=/usr/local")
        .collect();
    assert_eq!(configure, documented);
    let variables = matched(
        &format!(r#"MAKE_VARIABLES=\(({NONSPACE}+){SPACE}+"DPDK_DRIVERS=([^"]*)"\)"#),
        &script,
    );
    let make = format!("make {} DPDK_DRIVERS=\"{}\"", &variables[1], &variables[2]);
    assert!(block.contains(&make), "{make} not found in {block}");
}

#[test]
fn the_workspace_lane_s_first_cargo_step_and_the_reach_build_refuse_a_lock_file_the_manifests_have_outgrown()
 {
    let script = read(LANE_SCRIPT);
    let cargo = find_all(
        r#""\$\{STABLE_CARGO\[@\]\}" ([^\n]*)"#,
        function(&script, "workspace"),
    );
    assert_eq!(
        &cargo[..cargo.len().min(2)],
        ["fmt --all -- --check", "check --locked --workspace"],
        "{cargo:?}"
    );
    let measure = read("verification/reach/measure.sh");
    let builds: Vec<&str> = bounded_iter(&compiled(r"cargo build [^|\n]*"), &measure)
        .map(|found| found.get(0).expect("the whole match").as_str())
        .collect();
    assert_eq!(
        builds,
        [
            "cargo build --locked --release -p campaign-supervisor --message-format=json-render-diagnostics "
        ]
    );
}

struct Start {
    pattern: Regex,
}

struct Found {
    line: String,
    whole: String,
    flag: Option<String>,
}

impl Start {
    fn new() -> Self {
        Self {
            pattern: compiled(&format!(
                r#"(?:"\$\{{STABLE_CARGO\[@\]\}}"|(cargo)(?: "\+\$NIGHTLY"| \+%s)?)(?: miri)? (test|check|clippy|build|tree)( {NONSPACE}+)?"#
            )),
        }
    }

    fn starts(&self, line: &str) -> Vec<Found> {
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(candidate) = self.pattern.captures_at(line, at) {
            let whole = candidate.get(0).expect("the whole match");
            let ahead = candidate.get(1).is_some_and(|cargo| {
                line[..cargo.start()]
                    .chars()
                    .next_back()
                    .is_some_and(is_word)
            });
            let subcommand = candidate.get(2).expect("the subcommand matched");
            let behind = line[subcommand.end()..].chars().next().is_some_and(is_word);
            if ahead || behind {
                at = whole.start()
                    + line[whole.start()..]
                        .chars()
                        .next()
                        .map_or(1, char::len_utf8);
                continue;
            }
            found.push(Found {
                line: line.to_owned(),
                whole: whole.as_str().to_owned(),
                flag: candidate.get(3).map(|flag| flag.as_str().to_owned()),
            });
            at = whole.end();
        }
        found
    }
}

const MESSAGE: &str = "sys.exit(f\"cargo check reported ";

fn judged(start: &Start, text: &str) -> Vec<Found> {
    lines(text)
        .iter()
        .filter(|line| {
            !line
                .trim_start_matches(|c: char| is_space(u32::from(c)))
                .starts_with('#')
                && !line.contains(MESSAGE)
        })
        .flat_map(|line| start.starts(line))
        .collect()
}

fn unflagged(start: &Start, text: &str) -> Vec<String> {
    judged(start, text)
        .into_iter()
        .filter(|found| found.flag.as_deref() != Some(" --locked"))
        .map(|found| found.line)
        .collect()
}

#[test]
fn each_resolving_cargo_command_of_the_lane_script_passes_locked_behind_its_subcommand() {
    let start = Start::new();
    let script = read(LANE_SCRIPT);
    assert_eq!(unflagged(&start, &script), Vec::<String>::new());
    let mut spellings: BTreeMap<&str, usize> = BTreeMap::new();
    for found in judged(&start, &script) {
        let spelling = if found.whole.contains("STABLE_CARGO") {
            "STABLE_CARGO"
        } else if found.whole.contains("NIGHTLY") {
            "NIGHTLY"
        } else if found.whole.contains("+%s") {
            "+%s"
        } else {
            "cargo"
        };
        *spellings.entry(spelling).or_default() += 1;
    }
    assert_eq!(
        spellings,
        BTreeMap::from([
            ("+%s", 2),
            ("NIGHTLY", 8),
            ("STABLE_CARGO", 23),
            ("cargo", 1)
        ]),
        "starts of \"${{STABLE_CARGO[@]}}\", of cargo \"+$NIGHTLY\", of the printed cargo +%s miri replay lines \
         and of the GenMC arm's bare cargo check"
    );
    let rows = [
        (
            r#"  step check deadline 9m "${STABLE_CARGO[@]}" check --locked --workspace"#,
            r#"  step check deadline 9m "${STABLE_CARGO[@]}" check --workspace"#,
        ),
        (
            r#"  "${STABLE_CARGO[@]}" test --locked -p kestrike --lib"#,
            r#"  "${STABLE_CARGO[@]}" test -p kestrike --lib"#,
        ),
        (
            r#"  "${STABLE_CARGO[@]}" test --locked -p kestrike --lib"#,
            r#"  "${STABLE_CARGO[@]}" test -p kestrike --locked --lib"#,
        ),
        (
            r#"  "${STABLE_CARGO[@]}" test --locked registry_tests"#,
            r#"  "${STABLE_CARGO[@]}" test registry_tests"#,
        ),
        (
            r#"  cargo "+$NIGHTLY" miri test --locked -p kestrike"#,
            r#"  cargo "+$NIGHTLY" miri test -p kestrike"#,
        ),
        (
            "  printf 'cargo +%s miri test --locked -p kestrike'",
            "  printf 'cargo +%s miri test -p kestrike'",
        ),
        (
            "  cargo check --locked --manifest-path x",
            "  cargo check --manifest-path x",
        ),
    ];
    for (flagged, bare) in rows {
        assert_eq!(
            unflagged(&start, flagged),
            Vec::<String>::new(),
            "{flagged}"
        );
        assert_eq!(unflagged(&start, bare), [bare], "{bare}");
    }
}

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()));
        let kind = entry
            .file_type()
            .unwrap_or_else(|error| panic!("{} has a type: {error}", entry.path().display()));
        if entry.file_name().as_encoded_bytes().ends_with(b".rs") {
            found.push(entry.path());
        }
        if kind.is_dir() {
            sources(&entry.path(), found);
        }
    }
}

fn read_path(path: &Path) -> String {
    newlines(
        fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("{} reads as UTF-8: {error}", path.display())),
    )
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_else(|| panic!("{} has a UTF-8 file name", path.display()))
        .to_owned()
}

fn holds(predicate: &str, clippy: bool) -> bool {
    let predicate = strip_str(predicate);
    if predicate == "test" || predicate == "clippy" {
        return predicate == "test" || clippy;
    }
    let form = compiled(r"(?s)\A(all|any|not)\((.*)\)\z")
        .captures(predicate)
        .unwrap_or_else(|| {
            panic!("the cfg predicate {predicate:?} is test, clippy, all, any or not")
        });
    let (operator, inner) = (
        form.get(1).expect("group 1 matched").as_str(),
        form.get(2).expect("group 2 matched").as_str(),
    );
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0_i64, 0);
    for (at, c) in inner.char_indices() {
        depth += i64::from(c == '(') - i64::from(c == ')');
        if c == ',' && depth == 0 {
            parts.push(&inner[start..at]);
            start = at + c.len_utf8();
        }
    }
    parts.push(&inner[start..]);
    let values: Vec<bool> = parts
        .into_iter()
        .filter(|part| !strip_str(part).is_empty())
        .map(|part| holds(part, clippy))
        .collect();
    match operator {
        "not" => !*values
            .first()
            .unwrap_or_else(|| panic!("the predicate {predicate:?} gives not() no operand")),
        "all" => values.into_iter().all(|value| value),
        _ => values.into_iter().any(|value| value),
    }
}

fn is_text(value: &Value, expected: &str) -> bool {
    matches!(value, Value::String(text) if *text == expected)
}

/// Every `unit_test!` of the kernel crate's module tree hands its tests to one root macro, and for each group
/// exactly one root that brings in the attribute keeps the group's tests, with and without Clippy.
#[test]
fn each_unit_test_of_the_kestrike_builds_in_exactly_one_target() {
    let source = top().join("crates/kestrike/src");
    let mut paths = Vec::new();
    sources(&source, &mut paths);
    paths.sort();
    let texts: Vec<(PathBuf, String)> = paths
        .into_iter()
        .map(|path| {
            let text = read_path(&path);
            (path, text)
        })
        .collect();
    let relative = |path: &Path| {
        path.strip_prefix(&source)
            .expect("a source lies under the crate's src")
            .to_str()
            .expect("a source's path reads as UTF-8")
            .to_owned()
    };
    let mut roots: BTreeMap<String, &str> = BTreeMap::new();
    for (path, text) in &texts {
        if text.contains("\nextern crate unit_test_attribute;\n") {
            roots.insert(file_name(path), text);
        }
    }
    let manifest = read("crates/kestrike/Cargo.toml");
    let harnessed: Vec<&str> = compiled(&format!(
        r#"(?m)^path = "src/({WORD}+\.rs)"\n(harness = false\n)?"#
    ))
    .captures_iter(&manifest)
    .filter(|found| found.get(2).is_none_or(|tail| tail.as_str().is_empty()))
    .map(|found| found.get(1).expect("group 1 matched").as_str())
    .collect();
    let mut expected: Vec<&str> = [&["lib.rs"][..], &harnessed].concat();
    expected.sort_unstable();
    assert_eq!(
        roots.keys().map(String::as_str).collect::<Vec<_>>(),
        expected,
        "the library's root and each harnessed test target of its sources bring in the attribute"
    );
    let definition = compiled(r"(?ms)^ *macro_rules! unit_test \{\n(.*?)\n *\}$");
    let hand = compiled(&format!(
        r"\A *\(\$\(\$test:tt\)\*\) => \{{ \$crate::({WORD}+)! \{{ \$\(\$test\)\* \}} \}};\z"
    ));
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (path, text) in &texts {
        if !text.contains("macro_rules! unit_test {\n") {
            continue;
        }
        for body in find_all_with(&definition, text) {
            let handed = hand.captures(body).unwrap_or_else(|| {
                panic!(
                    "{}: a `unit_test!` hands its tests whole to one root macro: {body:?}",
                    path.display()
                )
            });
            groups
                .entry(handed.get(1).expect("group 1 matched").as_str().to_owned())
                .or_default()
                .push(relative(path));
        }
    }
    assert!(
        groups.values().flatten().any(|path| path == "mod.rs"),
        "the tree's own `unit_test!` stands in mod.rs"
    );
    let attribute = compiled(&format!(
        r"#\[{SPACE}*(?:::)?(?:core|std)::prelude::{WORD}+::test{SPACE}*\]"
    ));
    let around: BTreeMap<String, Vec<&str>> = texts
        .iter()
        .filter(|(path, _)| !roots.contains_key(&file_name(path)))
        .filter(|(_, text)| text.contains("::prelude::"))
        .map(|(path, text)| (relative(path), find_all_with(&attribute, text)))
        .filter(|(_, found)| !found.is_empty())
        .collect();
    assert_eq!(
        around,
        BTreeMap::new(),
        "a test attribute written by its path skips the tree's `#[test]`"
    );
    let inventory = document("scripts/test-inventory.json");
    let unit_tests = member(
        member(member(&inventory, "ordinary"), "kestrike"),
        "unit_tests",
    );
    let targets: Vec<&str> = ["kestrike"]
        .into_iter()
        .chain(
            harnessed
                .iter()
                .map(|name| name.strip_suffix(".rs").unwrap_or(name)),
        )
        .collect();
    assert!(
        matches!(unit_tests, Value::Array(items) if items.len() == targets.len()
            && items.iter().zip(&targets).all(|(item, name)| is_text(item, name))),
        "the inventory names the library's target and each harnessed target of its sources as unit_tests: \
         {unit_tests:?} against {targets:?}"
    );
    let keep = " #[::core::prelude::v1::test] $($test)* ";
    for clippy in [false, true] {
        for (group, paths) in &groups {
            let root_macro = compiled(&format!(
                r"(?m)^(?:#\[cfg\((.*)\)\]\n)?macro_rules! {group} \{{\n    \(\$\(\$test:tt\)\*\) => \{{(.*)\}};\n\}}$"
            ));
            let path_use = compiled(&format!(
                r"(?m)^(?:#\[cfg\(test\)\]\n)?pub\(crate\) use {group};$"
            ));
            let mut kept = Vec::new();
            for (name, text) in &roots {
                let found: Vec<(&str, &str)> = root_macro
                    .captures_iter(text)
                    .map(|found| {
                        (
                            found.get(1).map_or("", |predicate| predicate.as_str()),
                            found.get(2).expect("group 2 matched").as_str(),
                        )
                    })
                    .collect();
                let bodies: Vec<&str> = found
                    .iter()
                    .filter(|(predicate, _)| predicate.is_empty() || holds(predicate, clippy))
                    .map(|(_, body)| *body)
                    .collect();
                assert_eq!(
                    bodies.len(),
                    1,
                    "{name} defines {group}! once for clippy={clippy}: {found:?}"
                );
                assert!(
                    bodies[0] == keep || bodies[0].is_empty(),
                    "{name} keeps the tests of {group}! as standard tests or drops them"
                );
                if bodies[0] == keep {
                    kept.push(name.as_str());
                }
                assert!(
                    path_use.is_match(text),
                    "{name} gives {group}! the path the tree names it by"
                );
                let include = text
                    .find("\n::core::include!(\"mod.rs\");\n")
                    .unwrap_or_else(|| panic!("{name} includes the module tree"));
                let extern_crate = text
                    .find("\nextern crate unit_test_attribute;\n")
                    .unwrap_or_else(|| panic!("{name} brings in the attribute"));
                assert!(
                    include < extern_crate,
                    "{name} brings in the attribute behind the include of the module tree"
                );
            }
            assert_eq!(
                kept.len(),
                1,
                "exactly one root keeps the tests {paths:?} hand to {group}! for clippy={clippy}; these keep them: \
                 {kept:?}"
            );
        }
    }
}

fn find_all_with<'h>(regex: &Regex, text: &'h str) -> Vec<&'h str> {
    let group = usize::from(regex.captures_len() > 1);
    regex
        .captures_iter(text)
        .map(|found| found.get(group).map_or("", |part| part.as_str()))
        .collect()
}

#[test]
fn the_asan_builds_take_the_job_count_their_measurement_was_taken_at() {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "asan");
    let jobs = find_all(r"(?m)^ASAN_BUILD_JOBS=(\d+)$", &script);
    assert_eq!(jobs, ["2"]);
    let named = find_all(
        &format!(
            r#"\n  step ({NONSPACE}+) deadline "\$\{{{WORD}+\}}m" "\$\{{sanitized\[@\]\}}" --jobs "\$ASAN_BUILD_JOBS" "#
        ),
        lane,
    );
    assert_eq!(named, ["build", "build-net", "build-failover"]);
    let measured = document("verification/asan/measurement.json");
    let Value::Object(members) = &measured else {
        panic!("verification/asan/measurement.json holds an object: {measured:?}");
    };
    let count = int(jobs[0]);
    let equal = match members.get("build_jobs") {
        Some(Value::Integer(value)) => {
            u64::try_from(count).is_ok_and(|count| *value == Integer::from(count))
        }
        Some(Value::Float(value)) => *value == count as f64,
        Some(Value::Bool(value)) => i128::from(*value) == count,
        _ => false,
    };
    assert!(
        equal,
        "build_jobs of the measurement is {:?}, the lane's {count}",
        members.get("build_jobs")
    );
}

#[test]
fn the_asan_options_read_alike_in_the_lane_the_hardware_cases_and_the_guide() {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "asan");
    let found = matched(
        &format!(r#"(?m)^  export RUSTFLAGS="\$ASAN_RUSTFLAGS" ASAN_OPTIONS=({NONSPACE}+)$"#),
        lane,
    );
    let options = found.get(1).expect("group 1 matched").as_str();
    assert_eq!(options, "detect_leaks=0:allocator_may_return_null=1");
    assert_eq!(
        find_all(&format!(r"ASAN_OPTIONS=({NONSPACE}+)"), lane),
        [options, "$ASAN_OPTIONS\"", "%s"],
        "the pin line and the replay line print the exported variable"
    );
    let real = read("crates/kestrike/src/native/chain_tests/real.rs");
    assert_eq!(
        find_all(
            &format!(r#"std::env::var\("ASAN_OPTIONS"\)\.as_deref\(\),{SPACE}*Ok\("([^"]*)"\)"#),
            &real
        ),
        [options]
    );
    let guide = words(&read("docs/agents/ci.md"))
        .collect::<Vec<_>>()
        .join(" ");
    let sentence = format!("`ASAN_OPTIONS={options}`, as `scripts/rust-lane.sh asan` sets them.");
    assert!(
        guide.contains(&sentence),
        "{sentence} not found in docs/agents/ci.md"
    );
}
