//! The cases read files of the checkout in the test's own process. They hold `scripts/rust-lane.sh` to the
//! workflow `.github/workflows/agent-checks.yml`, to `verification/asan/measurement.json`, to
//! `scripts/test-inventory.json`, to `crates/kestrike/src/native/chain_tests/real.rs` and to the guide
//! `docs/agents/ci.md`; `crates/spdk-sys/native/install.sh` to the workflow, to the build documented in
//! `crates/spdk-sys/src/lib.rs`, to the fuzz host's patch comparison in `docs/agents/sim-hosts.md` and to
//! the publisher's there;
//! the one `cargo build` of `verification/reach/measure.sh` to a fixed command;
//! and the roots and module tree under `crates/kestrike/src` to `crates/kestrike/Cargo.toml` and the
//! inventory; and the packages the step `doctests` names to the sources of each package under `crates/`.
//! A test checks that the guides and the install script state one trust model for a controlled build.
//! On Linux, the two usage cases also run `scripts/rust-lane.sh` as a child process and read
//! the usage line it prints on standard error.
//!
//! The patterns read text by the character classes of Python 3.9's `str` patterns, whose tables are those
//! of Unicode 13.0: [`DIGIT`], [`WORD`] and [`NAME`] hold the code points of that version, and [`SPACE`]
//! and [`NONSPACE`] are white space and its complement. A pattern for an end of text that may stand ahead
//! of one final line feed ends in `\n?\z`, and a pattern for a whole text is anchored by `\A` and `\z`.
//! [`bounded`] checks a word edge at each end of a match that is a character of [`WORD`].

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike_tools::classes::{self, Class, NONSPACE, SPACE};
use kestrike_tools::genmc;
use kestrike_tools::json::{self, Value};
use kestrike_tools::python;
use kestrike_tools::text::{Text, is_space, strip_str, words};
use regex::{Captures, Regex};

use crate::pre_push_checks::push::top;
use crate::rust_lane_workflows::workflow::{ADDED_STEPS, WORKFLOW, lines, read, workflow_jobs};

const DIGIT: &str = r"[\d&&\p{Age=V13_0}]";
const WORD: &str = r"[[\p{L}\p{N}_]&&\p{Age=V13_0}]";
const NAME: &str = r"[[\p{L}\p{N}_-]&&\p{Age=V13_0}]";

static WORD_CLASS: LazyLock<Class> = LazyLock::new(|| Class::new(WORD));

const LANE_SCRIPT: &str = "scripts/rust-lane.sh";

/// `compiled` compiles `pattern` with [`DIGIT`] in place of each `\d`. The patterns of this file hold no
/// escaped backslash ahead of a `d`.
fn compiled(pattern: &str) -> Regex {
    classes::compiled(&pattern.replace(r"\d", DIGIT))
}

fn is_word(c: char) -> bool {
    WORD_CLASS.contains(c)
}

/// `bounded` returns the matches of `regex` in `text` from left to right whose first and last characters,
/// where each is a character of [`WORD`], stand beside no such character outside the match. A refused
/// candidate resumes the search one code point after its start.
fn bounded<'h>(regex: &Regex, text: &'h str) -> Vec<Captures<'h>> {
    let word = |c: Option<char>| c.is_some_and(is_word);
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(candidate) = regex.captures_at(text, at) {
        let whole = candidate.get(0).expect("the whole match");
        let (start, end) = (whole.start(), whole.end());
        let inner = &text[start..end];
        let edges = !(word(inner.chars().next()) && word(text[..start].chars().next_back()))
            && !(word(inner.chars().next_back()) && word(text[end..].chars().next()));
        if edges {
            at = if end == start {
                end + text[end..].chars().next().map_or(1, char::len_utf8)
            } else {
                end
            };
            found.push(candidate);
        } else {
            at = start + text[start..].chars().next().map_or(1, char::len_utf8);
        }
        if at > text.len() {
            break;
        }
    }
    found
}

fn matched<'h>(pattern: &str, text: &'h str) -> Captures<'h> {
    compiled(pattern)
        .captures(text)
        .unwrap_or_else(|| panic!("{pattern} matched nothing"))
}

fn find_all<'h>(pattern: &str, text: &'h str) -> Vec<&'h str> {
    find_all_with(&compiled(pattern), text)
}

fn int(digits: &str) -> i128 {
    assert!(
        compiled(r"\A\d+\z").is_match(digits),
        "{digits:?} is a run of decimal digits of Unicode 13.0"
    );
    let value = python::decimal(digits).unwrap_or_else(|error| panic!("{error}"));
    value
        .to_string()
        .parse()
        .unwrap_or_else(|error| panic!("{value} reads as an i128: {error}"))
}

fn times(left: i128, right: i128) -> i128 {
    left.checked_mul(right).expect("the product fits in i128")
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
pub(crate) fn function<'s>(script: &'s str, name: &str) -> &'s str {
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

fn second(budgets: &[i128], job: &str) -> i128 {
    *budgets.get(1).unwrap_or_else(|| {
        panic!(
            "the job {job} holds {} matches of --kill-after=<seconds>s <minutes>m, short of two",
            budgets.len()
        )
    })
}

/// `measured_run` is the count of seconds in the line `<LANE>_MEASURED_SECONDS=<digits>` of
/// `script` that a run of comment lines precedes.
///
/// # Panics
///
/// `measured_run` panics where `script` holds no such line.
pub(crate) fn measured_run(script: &str, lane: &str) -> i128 {
    int(&measure(script, lane)[2])
}

/// `measured_comment` is the run of comment lines directly above the line
/// `<LANE>_MEASURED_SECONDS=<digits>` that [`measured_run`] reads.
#[cfg(target_os = "linux")]
pub(crate) fn measured_comment(script: &str, lane: &str) -> String {
    measure(script, lane)[1].to_owned()
}

fn measure<'h>(script: &'h str, lane: &str) -> Captures<'h> {
    matched(
        &format!(r"(?m)((?:^#.*\n)+){lane}_MEASURED_SECONDS=(\d+)$"),
        script,
    )
}

/// `tlc_allowance` is the TLC lane's allowance in seconds: the factor of the line
/// `allowance=$((<factor> * TLC_MEASURED_SECONDS))` of `script` times [`measured_run`] of `TLC`.
///
/// # Panics
///
/// `tlc_allowance` panics where `script` holds no such line ahead of the run's `limit` and
/// `deadline` lines, and where the product leaves `i128`.
pub(crate) fn tlc_allowance(script: &str) -> i128 {
    let factor = int(&matched(
        r#"\n  allowance=\$\(\((\d+) \* TLC_MEASURED_SECONDS\)\)\n  limit=\$\(\(allowance - began\)\)s\n  deadline "\$limit" "\$\{argv\[@\]\}" > "\$EVIDENCE/tlc\.txt""#,
        script,
    )[1]);
    times(factor, measured_run(script, "TLC"))
}

/// The TLC step's `timeout` is the lane's allowance and five minutes: the allowance counts from the lane's
/// start, and the five minutes are the stop's and the judgment's.
#[test]
fn the_tlc_run_deadline_ends_five_minutes_before_its_workflow_step() {
    let step = int(&matched(
        &format!(r"--kill-after=\d+s (\d+)m{SPACE}+bash scripts/rust-lane\.sh tlc "),
        &job("tlc"),
    )[1]);
    assert_eq!(
        tlc_allowance(&read(LANE_SCRIPT))
            .checked_add(5 * 60)
            .expect("the sum fits in i128"),
        times(step, 60)
    );
}

fn without_closing_comments(text: &str) -> String {
    let comments = compiled(&format!(r"((?:\n{SPACE}*#.*)+)\n?\z"));
    match comments.captures(text).and_then(|found| found.get(1)) {
        Some(lines) => format!("{}{}", &text[..lines.start()], &text[lines.end()..]),
        None => text.to_owned(),
    }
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
        let mut directories: BTreeSet<&str> = BTreeSet::new();
        for (step, constants) in added {
            let call = format!("bash scripts/rust-lane.sh {step}");
            let at = indices(&steps, |text| text.ends_with(&call));
            assert_eq!(at.len(), 1, "job {job}, step {step}: {steps:?}");
            let found = steps[at[0]].as_str();
            let own = format!("bash scripts/rust-lane.sh {job}");
            let lane = indices(&steps, |text| text.ends_with(&own));
            assert_eq!(lane.len(), 1, "job {job}, step {step}: {steps:?}");
            assert!(
                at[0] > lane[0],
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
                at[0] < upload[0],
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
                &format!(r"(?m)^{SPACE}*(?:step {NONSPACE}+ )?deadline{SPACE}+({NONSPACE}+)"),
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
                directories.insert(evidence[0]),
                "job {job}, step {step}: each added step writes its own evidence subdirectory"
            );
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
    let seconds = times(factor, measured_run(&script, "KANI"));
    nested.push(-(-seconds).div_euclid(60));
    assert_eq!(nested.len(), 3, "{nested:?}");
    let budgets = budgets(&job("kani"));
    assert_eq!(
        second(&budgets, "kani") - total(&nested),
        5,
        "{budgets:?} {nested:?}"
    );
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(members) => members
            .get(key)
            .unwrap_or_else(|| panic!("the object holds no member {key}")),
        other => panic!("{other:?} is no object, so it holds no member {key}"),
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
    let inventory = document("scripts/test-inventory.json");
    let listed = member(member(&inventory, "miri"), "controls");
    let controls = python::len(listed).unwrap_or_else(|| panic!("{listed:?} has no length"));
    let mut nested = setup.clone();
    nested.extend([listing, listing, judged]);
    nested.extend(std::iter::repeat_n(control, controls));
    assert_eq!(setup.len(), 1, "{nested:?}");
    assert!(controls >= 1, "{nested:?}");
    let budgets = budgets(&job("miri"));
    assert!(
        second(&budgets, "miri") - total(&nested) >= 5,
        "{budgets:?} {nested:?}"
    );
}

/// The install script's SPDK and DPDK commits are the workflow's pins, its `CONFIGURE` options are the
/// documented configure options other than the install prefix, and its make variables stand in the
/// documented make line.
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
    let block_words = words(&joined.join(" ")).collect::<Vec<_>>().join(" ");
    let options = matched(r"(?s)CONFIGURE=\((.*?)\)\n", &script);
    let configure: BTreeSet<&str> =
        words(options.get(1).expect("group 1 matched").as_str()).collect();
    let documented_options: BTreeSet<&str> = words(&block_words)
        .filter(|token| token.starts_with("--") && *token != "--prefix=/usr/local")
        .collect();
    assert_eq!(configure, documented_options);
    let variables = matched(
        &format!(r#"MAKE_VARIABLES=\(({NONSPACE}+){SPACE}+"DPDK_DRIVERS=([^"]*)"\)"#),
        &script,
    );
    let make = format!("make {} DPDK_DRIVERS=\"{}\"", &variables[1], &variables[2]);
    assert!(
        block_words.contains(&make),
        "{make} not found in {block_words}"
    );
}

#[test]
fn the_fuzz_host_s_guide_compares_the_patch_directory_the_install_script_lists() {
    let script = read("crates/spdk-sys/native/install.sh");
    let root = &matched(
        r#"(?m)^  applied=\$\("\$\{TOOL\[@\]\}" apply (\S+) "#,
        &script,
    )[1];
    let listed = format!("{root}/patches");
    let guide = read("docs/agents/sim-hosts.md");
    let command =
        format!("   git -C /data/fuzz-src diff --quiet BUILT HEAD -- crates/spdk-sys/{listed}\n");
    assert_eq!(
        guide.matches(&command).count(),
        1,
        "docs/agents/sim-hosts.md holds the line `{}` once",
        command.trim()
    );
    let flat = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_, host) = guide
        .split_once("\n## Fuzz host\n")
        .expect("the guide holds the fuzz host's section");
    let host = host
        .split_once("\n## ")
        .map_or(host, |(section, _)| section);
    let (_, rest) = host
        .split_once("\n2. Build and install the pinned native SPDK")
        .expect("the section's step 2 builds the install");
    let (install, rest) = rest
        .split_once("\n3. As `fuzz`")
        .expect("the section's step 3 follows its step 2");
    let (archive, rest) = rest
        .split_once("\n4. Install the unit")
        .expect("the section's step 4 follows its step 3");
    let (install, archive) = (flat(install), flat(archive));
    let place = |mark: &str| {
        archive
            .find(mark)
            .unwrap_or_else(|| panic!("step 3 of the fuzz host holds no {mark}:\n{archive}"))
    };
    let checkout = place("check out the revision to fuzz into `/data/fuzz-src`");
    let compared = place(command.trim());
    let built = place("campaign sim archive --output");
    assert!(
        checkout < compared && compared < built,
        "step 3 holds the comparison behind its checkout and ahead of its archive build:\n{archive}"
    );
    for statement in [
        "Exit status 0 means that the checked-out revision holds the install's patches.",
        "On exit status 1, or where the host holds no commit id for its install, build and install \
         the native SPDK again as step 2 states",
        "Any other exit status means that Git could not compare the two revisions, and stops the \
         build",
        "It holds for a clean checkout, whose patch directory holds its tracked files alone, and \
         for patches tracked as regular files",
    ] {
        assert!(
            archive.contains(statement),
            "step 3 of the fuzz host holds no {statement}:\n{archive}"
        );
    }
    for statement in [
        "Each build of the install starts from a fresh clone of the SPDK tree with its three \
         submodules checked out anew",
        "Take the patches from a clean checkout of the revision the first archive is built at",
        "as the install's once `make install` has exited 0",
        "A later build of the install deletes the kept id ahead of `make install`, its first \
         write under `/usr/local`, and keeps the id of the revision whose patches it applied once \
         `make install` has exited 0",
        "A host that holds no commit id for its install builds and installs the native SPDK again",
    ] {
        assert!(
            install.contains(statement),
            "step 2 of the fuzz host holds no {statement}:\n{install}"
        );
    }
    let following = "run step 3's comparison in the clean checkout of the new revision";
    assert!(
        flat(rest).contains(following),
        "the fuzz host's paragraph on following `main` holds no {following}"
    );
}

/// The one shell block of `text` that holds `mark`, without the indent of its fence.
fn guide_block(text: &str, mark: &str) -> String {
    let at = text
        .find(mark)
        .unwrap_or_else(|| panic!("the guide holds no `{mark}`"));
    let (ahead, behind) = text.split_at(at);
    let (before, first) = ahead.rsplit_once("```sh\n").expect("a shell block");
    let (last, _) = behind.split_once("```").expect("the block's end");
    let indent = before.rsplit('\n').next().expect("the fence's line");
    let block = format!("{first}{last}");
    let lines = block
        .lines()
        .map(|line| line.strip_prefix(indent).unwrap_or(line));
    lines.collect::<Vec<_>>().join("\n")
}

/// What a shell ends `script` with and prints, with `stand_ins`, each a name and the body of its script,
/// ahead of the host's own programs.
fn said_by(
    script: &str,
    stand_ins: &[(&str, &str)],
    variables: &[(&str, &str)],
) -> (Option<i32>, String) {
    let own = crate::scratch_support::Own::new();
    let programs = own.directory("bin", 0o700);
    for (name, body) in stand_ins {
        crate::stand_in::executable(&programs.join(name), &format!("#!/bin/sh\n{body}\n"));
    }
    let path = std::env::var("PATH").expect("a search path");
    let ran = std::process::Command::new("sh")
        .args(["-c", script])
        .env("PATH", format!("{}:{path}", programs.display()))
        .envs(variables.iter().copied())
        .current_dir(&own.0)
        .output()
        .expect("a shell");
    let said = String::from_utf8_lossy(&ran.stdout).into_owned();
    (ran.status.code(), said)
}

/// The publisher builds the archive of each head by itself and links the native SPDK into it, by the
/// compiler that its user has as the default. Its section of the guide names the native SPDK ahead of
/// the unit's start, and holds a comparison for each thing that a later head can ask for anew: the
/// patches of the install, in the directory that the install script lists, and the compiler's pin. The
/// section writes the workflow to a file in a directory of its own, looks at the end of that command, and
/// its own `sed` has to read the pin from that file. The case gives it a workflow with another pin than
/// the checkout's.
#[test]
fn the_publisher_s_guide_names_the_install_its_patches_and_the_compiler_pin() {
    let script = read("crates/spdk-sys/native/install.sh");
    let root = &matched(
        r#"(?m)^  applied=\$\("\$\{TOOL\[@\]\}" apply (\S+) "#,
        &script,
    )[1];
    let pin = ".github/workflows/agent-checks.yml";
    let guide = read("docs/agents/sim-hosts.md");
    let (_, section) = guide
        .split_once("\n### Prepare the publisher\n")
        .expect("the guide holds the publisher's section");
    let section = section
        .split_once("\n### ")
        .map_or(section, |(section, _)| section);
    let place = |mark: &str| {
        section
            .find(mark)
            .unwrap_or_else(|| panic!("the publisher's section holds no `{mark}`"))
    };
    let install = place("native SPDK");
    let unit = place("systemctl enable --now sim-host-publish.service");
    assert!(
        install < unit,
        "the install stands ahead of the unit's start"
    );
    place("`STABLE`");
    place("SPDK_PKG_CONFIG_PATH");
    let compared = format!("git diff --quiet BUILT \"$TARGET\" -- crates/spdk-sys/{root}/patches");
    let block = guide_block(section, &compared);
    place("/home/sim/.cargo/bin/rustc --version)\n");
    let (patches, rest) = block.split_once("\nfi\n").expect("the comparison's end");
    for code in ["0", "1", "128"] {
        let git = format!("exit {code}");
        let said = said_by(&format!("set -e\n{patches}\nfi"), &[("git", &git)], &[]);
        assert_eq!(said, (Some(0), format!("patches: exit {code}\n")));
    }
    let written = format!("git show \"$TARGET:{pin}\" > \"$WORK/workflow.yml\"");
    assert!(
        rest.starts_with(&format!(
            "WORK=$(mktemp -d) &&\n  {written}\necho \"workflow: exit $?\"\n"
        )),
        "the workflow is read outside a new directory, or with no look at the command's end: {rest}"
    );
    let (_, filter) = rest
        .split_once("workflow: exit $?\"\n")
        .expect("the filter");
    let (filter, _) = filter.split_once("\n(cd ").expect("the filter's end");
    let workflow = read(pin);
    let line = &matched(r#"(?m)^  STABLE: "[^"]+"\n"#, &workflow)[0];
    let other = "  STABLE: \"0.0.1-other\"\n";
    let own = crate::scratch_support::Own::new();
    let work = own.0.to_str().expect("a text path");
    let failing = "echo 0.0.1-other; exit 4";
    for (lines, sed, told) in [
        (other.to_owned(), None, "pin: exit 0 0.0.1-other\n"),
        (String::new(), None, "pin: exit 1 \n"),
        (
            other.repeat(2),
            None,
            "pin: exit 1 0.0.1-other\n0.0.1-other\n",
        ),
        (other.to_owned(), Some(failing), "pin: exit 4 0.0.1-other\n"),
    ] {
        std::fs::write(own.0.join("workflow.yml"), workflow.replace(line, &lines))
            .expect("the workflow");
        let sed: Vec<_> = sed.map(|sed| ("sed", sed)).into_iter().collect();
        assert_eq!(
            said_by(filter, &sed, &[("WORK", work)]),
            (Some(0), told.to_owned()),
            "the pin in {lines:?}, by a stand-in for sed: {sed:?}"
        );
    }
}

/// A suspect's build is checked by two sums. A sum that no command gave is not equal to one that a record
/// leaves empty: the guide's block then ends unchecked. The stand-ins answer for the store and for the
/// records, and `sha256sum` reads no file in each row but the first.
#[test]
fn the_guide_s_check_of_a_stored_build_takes_no_empty_sum() {
    let guide = read("docs/agents/sim-hosts.md");
    let block = guide_block(&guide, "[ -n \"${BUILD:-}\" ] &&");
    let jq = |campaign: &str| {
        format!("case \"$2\" in .campaign) echo '{campaign}';; .build) echo b;; *) echo r;; esac")
    };
    let sums = "case \"$1\" in archive/build) echo \"b  $1\";; *) echo \"c  $1\";; esac";
    let half = "case \"$1\" in archive/build) echo \"b  $1\";; *) exit 1;; esac";
    for (campaign, sum, code) in [
        ("c", sums, 0),
        ("", half, 1),
        ("c", half, 1),
        ("c", "exit 1", 1),
    ] {
        let jq = jq(campaign);
        let stand_ins = [
            ("aws", "exit 0"),
            ("tar", "exit 0"),
            ("chmod", "exit 0"),
            ("jq", jq.as_str()),
            ("sha256sum", sum),
        ];
        let (ended, said) = said_by(&block, &stand_ins, &[("BUILD", "b"), ("BUCKET", "s")]);
        assert_eq!(ended, Some(code), "{campaign:?} by `{sum}`: {said}");
        assert_eq!(said.contains("build b checked"), code == 0, "{said}");
    }
}

/// The lanes link the install a controlled build leaves, and the committed records hold no archive
/// digest that would catch a rewritten archive. The tools guide, the CI guide at its two sites and
/// the script's header state one trust model for that build: one user who owns PREFIX, root's one
/// act that makes the empty directory and gives it to that user, that user's processes inside the
/// trust boundary, and the operator's act that makes an install read-only for an account that
/// runs jobs. Root's act is `mkdir -m 0755`, which fails on a name that stands, and then
/// `chown -h` of that name: `install -d -o` sets the owner and the mode of a directory that stands
/// and of the directory a link at the name leads to, so none of the three holds it. None holds a
/// command of root on a finished install, and each `chown` they hold is the one of root's act.
#[test]
fn the_guides_and_the_install_script_state_one_trust_model_for_a_controlled_build() {
    let tools = read("docs/agents/tools.md");
    let (_, model) = tools
        .split_once("### Who the controlled build trusts\n")
        .expect("the tools guide holds the trust model");
    assert!(
        !model.contains("\n## ") && !model.contains("\n### "),
        "the trust model is the last part of the tool's section"
    );
    for statement in [
        "The build runs as one user, into a PREFIX that user owns.",
        "Root acts once, and only for a PREFIX whose parent is a directory of root",
        "`mkdir -m 0755 -- PREFIX` and then `chown -h -- <user> PREFIX`",
        "`mkdir` fails on a name that stands, a directory or a link",
        "root changes no owner under it, removes nothing and takes nothing back",
        "Each process of the build's user is inside the trust boundary.",
        "is outside what the checks hold",
        "by the operator, by the operator's own means, once `build` has exited 0",
        "stands outside `install.sh`",
        "an install made by hand from the SPDK tree",
        "`build` refuses it as occupied and changes nothing",
        "`install.sh record PREFIX`",
        "`SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig`",
        "`/usr/local`",
    ] {
        assert!(
            model.contains(statement),
            "the trust model holds no {statement}:\n{model}"
        );
    }
    let ci = read("docs/agents/ci.md");
    let link = "(tools.md#who-the-controlled-build-trusts)";
    let sites: Vec<String> = ci
        .split(link)
        .skip(1)
        .map(|rest| {
            let end = ["\n\n", "\n- "]
                .iter()
                .filter_map(|mark| rest.find(mark))
                .min()
                .unwrap_or(rest.len());
            rest[..end].split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect();
    assert_eq!(sites.len(), 2, "the CI guide's two sites");
    for (at, site) in sites.iter().enumerate() {
        for statement in [
            "into a PREFIX that user owns",
            "`mkdir -m 0755 -- ",
            "` and then `chown -h -- <user> ",
            "fails on a name that stands",
            "process of that user is inside the trust boundary",
            "by the operator's own means",
            "outside `install.sh`",
        ] {
            assert!(
                site.contains(statement),
                "site {at} of the CI guide holds no {statement}:\n{site}"
            );
        }
    }
    let script = read("crates/spdk-sys/native/install.sh");
    let (header, _) = script
        .split_once("\nset -euo pipefail\n")
        .expect("the script's header ends at its first command");
    let header = header.replace("\n# ", " ");
    for statement in [
        "`build` requires a PREFIX that its user owns and runs every step as that user.",
        "run `mkdir -m 0755 -- PREFIX` and then `chown -h -- <user> PREFIX` as root before running `build`",
        "`mkdir` fails on a name that stands, and `chown -h` changes the owner of the name itself",
        "processes running as the build user preserve the checked state between system calls",
        "the operator makes PREFIX read-only for that account after `build` exits 0",
    ] {
        assert!(
            header.contains(statement),
            "the script's header holds no {statement}"
        );
    }
    let section = tools
        .split_once("## The tool native-install\n")
        .expect("the tools guide holds the tool's section")
        .1;
    for (name, text) in [
        ("tools.md", section),
        ("ci.md", sites[0].as_str()),
        ("ci.md", sites[1].as_str()),
        ("install.sh", header.as_str()),
    ] {
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let beside_the_act = flat
            .replace("`chown -h -- <user> ", "")
            .replace("`chown -h` changes the owner of the name itself", "");
        assert!(
            !beside_the_act.contains("chown"),
            "{name} holds a `chown` other than `chown -h -- <user>` of root's one act"
        );
        for command in [
            "install -d",
            "sudo -u",
            "namei",
            "realpath -e",
            "rm -rf --one-file-system",
            "PREFIX.replaced",
            "provisioning account",
            "step 4",
        ] {
            assert!(
                !text.contains(command),
                "{name} holds `{command}`, a step of root's route on a finished install"
            );
        }
    }
}

/// `check --locked` is the workspace lane's first Cargo step that resolves the dependencies, so a manifest
/// that asks for more than the tracked `Cargo.lock` holds ends the lane there, and the reach build resolves
/// under `--locked` too.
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
    let builds: Vec<&str> = bounded(&compiled(r"cargo build [^|)\n]*"), &measure)
        .into_iter()
        .map(|found| found.get(0).expect("the whole match").as_str())
        .collect();
    assert_eq!(
        builds,
        [
            "cargo build --locked --release -p campaign-supervisor --message-format=json-render-diagnostics"
        ]
    );
}

/// The build override's debug level follows the ordinary one, so the workspace lane's last build step finds
/// the targets of the steps ahead of it built, and `clippy` checks on one Cargo job, so no two whole-tree
/// checks run at once.
#[test]
fn the_workspace_lane_builds_overrides_at_the_ordinary_debug_level_and_lints_on_one_job() {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    assert!(
        lane.contains(
            "\n  export CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=$CARGO_PROFILE_DEV_DEBUG\n"
        ),
        "{lane}"
    );
    assert!(
        compiled(
            r#"\n  step clippy deadline \d+m "\$\{STABLE_CARGO\[@\]\}" clippy --locked --workspace --all-targets --jobs 1 -- -D warnings\n"#
        )
        .is_match(lane),
        "{lane}"
    );
}

/// `measure_step` requires one `measure` step that checks `kestrike-measure` with the feature `measure` and
/// then runs its clippy with `-D warnings`, both in one shell under the step's deadline.
fn measure_step(lane: &str) -> Result<(), String> {
    let steps = lane.matches("\n  step measure ").count();
    if steps != 1 {
        return Err(format!("the lane holds {steps} steps measure"));
    }
    let step = compiled(concat!(
        r#"\n  step measure deadline \d+m bash --posix -c '\\unset -f cargo &&\n    "#,
        r#""\$@" check --locked -p kestrike --features measure "#,
        r#"--bin kestrike-measure &&\n    "\$@" clippy --locked -p kestrike --features measure "#,
        r#"--bin kestrike-measure -- -D warnings' bash \\\n    "\$\{STABLE_CARGO\[@\]\}"\n"#,
    ));
    if step.is_match(lane) {
        Ok(())
    } else {
        let (_, rest) = lane
            .split_once("\n  step measure ")
            .expect("the count found the step");
        Err(format!(
            "the step measure does not check and then lint the measure binary: {}",
            rest.lines().take(3).collect::<Vec<_>>().join("\n")
        ))
    }
}

/// The workspace lane's `measure` step checks and lints the `kestrike-measure` binary with the feature
/// `measure`. Clippy runs with `-D warnings`.
#[test]
fn the_workspace_measure_step_checks_and_then_lints_the_measure_binary_under_one_deadline() {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    assert_eq!(measure_step(lane), Ok(()), "{lane}");
    let check =
        "\"$@\" check --locked -p kestrike --features measure --bin kestrike-measure &&\n    ";
    let clippy = " &&\n    \"$@\" clippy --locked -p kestrike --features measure --bin kestrike-measure -- -D warnings'";
    for (taken, put) in [
        (check, ""),
        (clippy, "'"),
        (" -- -D warnings'", "'"),
        (
            "clippy --locked -p kestrike --features measure",
            "clippy --locked -p kestrike",
        ),
        (
            "check --locked -p kestrike --features measure",
            "check --locked -p kestrike",
        ),
        ("\n  step measure ", "\n  step measured "),
        (
            "step measure deadline 2m bash --posix -c ",
            "step measure deadline 2m bash -c ",
        ),
        ("'\\unset -f cargo &&\n    \"$@\" check", "'\"$@\" check"),
    ] {
        assert_eq!(
            lane.matches(taken).count(),
            1,
            "{taken:?} stands once in the lane"
        );
        let changed = lane.replacen(taken, put, 1);
        assert!(
            measure_step(&changed).is_err(),
            "a lane with {taken:?} put as {put:?} passed"
        );
    }
    let doubled = lane.replacen(
        "\n  step measure ",
        "\n  step measure x\n  step measure ",
        1,
    );
    assert!(
        measure_step(&doubled).is_err(),
        "a lane with two steps measure passed"
    );
}

/// `measure_shell` runs the `measure` step's shell text from `lane` under `shell` with a stand-in
/// `cargo` first on `PATH` and the exported functions `functions`, and returns the shell's status and
/// the stand-in's command lines.
fn measure_shell(lane: &str, shell: &[&str], functions: &[(&str, &str)]) -> (Option<i32>, String) {
    use std::os::unix::fs::DirBuilderExt;

    let (_, rest) = lane
        .split_once("\n  step measure deadline 2m bash --posix -c '")
        .expect("the lane holds the step measure");
    let (text, _) = rest
        .split_once("' bash \\\n")
        .expect("the step's shell text closes");
    let root = crate::scratch_support::scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let case = kestrike_tools::temp_dir::make_temp_dir("measure-shell-", &root)
        .expect("the scratch is made");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(case.join("bin"))
        .expect("the stand-in's directory is made");
    let log = case.join("log");
    crate::stand_in::executable_private(
        &case.join("bin/cargo"),
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$MEASURE_LOG\"\n",
    );
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut joined = case.join("bin").into_os_string();
    joined.push(":");
    joined.push(path);
    let mut command = std::process::Command::new(shell[0]);
    command
        .args(&shell[1..])
        .arg(text)
        .args(["bash", "cargo", "+stable"])
        .env("PATH", joined)
        .env("MEASURE_LOG", &log)
        .env_remove("BASH_ENV")
        .env_remove("ENV");
    for (name, body) in functions {
        command.env(format!("BASH_FUNC_{name}%%"), body);
    }
    let status = command.status().expect("bash starts");
    let lines = std::fs::read_to_string(&log).unwrap_or_default();
    std::fs::remove_dir_all(&case).expect("the scratch is removed");
    (status.code(), lines)
}

/// The `measure` step clears an inherited `cargo` function, then runs `check` and `clippy`. In posix
/// mode, the step fails with an inherited no-op `exec` function or with inherited no-op `unset` and
/// `cargo` functions together. In ordinary Bash, those `unset` and `cargo` functions make the step
/// succeed with neither command run.
#[test]
fn the_workspace_measure_step_runs_both_commands_beside_inherited_functions() {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    let check = "+stable check --locked -p kestrike --features measure --bin kestrike-measure\n";
    let clippy = "+stable clippy --locked -p kestrike --features measure --bin kestrike-measure -- -D warnings\n";
    let posix = ["bash", "--posix", "-c"];
    let shadowing = ("cargo", "() { return 0; }");
    assert_eq!(
        measure_shell(lane, &posix, &[shadowing]),
        (Some(0), format!("{check}{clippy}")),
        "an inherited function cargo"
    );
    let unsetting = ("unset", "() { return 0; }");
    for functions in [&[("exec", "() { return 0; }")][..], &[unsetting, shadowing]] {
        let (code, lines) = measure_shell(lane, &posix, functions);
        assert_ne!(code, Some(0), "inherited functions {functions:?}: {lines}");
        assert!(!lines.contains("clippy"), "{lines}");
    }
    let plain = ["bash", "-c"];
    assert_eq!(
        measure_shell(lane, &plain, &[unsetting, shadowing]),
        (Some(0), String::new()),
        "outside posix mode the inherited functions take the place of both commands"
    );
}

struct Judged {
    line: String,
    starts: Vec<(String, Option<String>)>,
}

/// `start` matches `"${STABLE_CARGO[@]}"`, or `cargo` with an optional `"+$NIGHTLY"` or `+%s`, then an
/// optional `miri` and one of the subcommands `test`, `check`, `clippy`, `build` and `tree`. Group 1 is
/// optional and captures the space after the subcommand and the token behind that space. [`bounded`]
/// checks the outer edges of the whole match.
fn start() -> Regex {
    compiled(&format!(
        r#"(?:"\$\{{STABLE_CARGO\[@\]\}}"|cargo(?: "\+\$NIGHTLY"| \+%s)?)(?: miri)? (?:test|check|clippy|build|tree)( {NONSPACE}+)?"#
    ))
}

const MESSAGE: &str = "sys.exit(f\"cargo check reported ";

fn judged(start: &Regex, text: &str) -> Vec<Judged> {
    lines(text)
        .into_iter()
        .filter(|line| {
            !line
                .trim_start_matches(|c: char| is_space(u32::from(c)))
                .starts_with('#')
                && !line.contains(MESSAGE)
        })
        .map(|line| {
            let starts = bounded(start, &line)
                .iter()
                .map(|found| {
                    (
                        found[0].to_owned(),
                        found.get(1).map(|flag| flag.as_str().to_owned()),
                    )
                })
                .collect();
            Judged { line, starts }
        })
        .collect()
}

fn unflagged(start: &Regex, text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for judged in judged(start, text) {
        for (_, flag) in &judged.starts {
            if flag.as_deref() != Some(" --locked") {
                lines.push(judged.line.clone());
            }
        }
    }
    lines
}

#[test]
fn each_resolving_cargo_command_of_the_lane_script_passes_locked_behind_its_subcommand() {
    let start = start();
    let script = read(LANE_SCRIPT);
    assert_eq!(unflagged(&start, &script), Vec::<String>::new());
    let mut spellings: BTreeMap<&str, usize> = BTreeMap::new();
    for (whole, _) in judged(&start, &script)
        .iter()
        .flat_map(|judged| &judged.starts)
    {
        let spelling = if whole.contains("STABLE_CARGO") {
            "STABLE_CARGO"
        } else if whole.contains("NIGHTLY") {
            "NIGHTLY"
        } else if whole.contains("+%s") {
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
            ("NIGHTLY", 9),
            ("STABLE_CARGO", 24),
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
    for edge in [
        "  xcargo test -p kestrike",
        "  cargo tests -p kestrike",
        r#"  "${STABLE_CARGO[@]}" checks x"#,
    ] {
        assert_eq!(unflagged(&start, edge), Vec::<String>::new(), "{edge}");
    }
}

/// The regular files under `directory`, links followed, whose names end in one of `suffixes`, in the order
/// of their paths. A directory, a FIFO or a dangling link of such a name is no source and is left unopened.
fn sources(directory: &Path, suffixes: &[&str]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = genmc::walk(directory)
        .unwrap_or_else(|error| panic!("{} lists: {error}", directory.display()))
        .into_iter()
        .filter(|path| {
            path.file_name().is_some_and(|name| {
                let name = name.as_encoded_bytes();
                suffixes
                    .iter()
                    .any(|suffix| name.ends_with(suffix.as_bytes()))
            }) && genmc::is_file(path)
                .unwrap_or_else(|error| panic!("{} is looked up: {error}", path.display()))
        })
        .collect();
    found.sort_by_cached_key(|path| {
        path.components()
            .map(|part| Text::from_os(part.as_os_str()))
            .collect::<Vec<_>>()
    });
    found
}

fn read_source(path: &Path) -> String {
    genmc::read_text(path)
        .unwrap_or_else(|error| panic!("{} reads as UTF-8: {error}", path.display()))
}

fn file_name(path: &Path) -> OsString {
    path.file_name()
        .unwrap_or_else(|| panic!("{} has a file name", path.display()))
        .to_owned()
}

/// The pinned nightly's rustdoc is the one check of the error code a `compile_fail` block states,
/// and the step `doctests` of the fuzz lanes runs the doctests of the packages it names. A package
/// whose documentation holds such a block and that the step leaves out states its codes unchecked,
/// so the step's `-p` words are exactly the packages under `crates/` with a fence that names
/// `compile_fail` in a Rust or Markdown file under `src/`, the files rustdoc takes doc text from.
///
/// The case reads text and asks rustdoc nothing: a block that a `#[doc = include_str!(..)]` or a
/// `#[path]` brings in from outside `src/` is outside it, and a fence in a string, a comment or a
/// file no library target documents counts as a block.
#[test]
fn the_doctest_step_names_exactly_the_packages_whose_sources_hold_a_compile_fail_block() {
    let script = read(LANE_SCRIPT);
    let step = matched(
        r#"(?m)^  step doctests deadline \d+m cargo "\+\$NIGHTLY" test --locked --doc((?: -p [a-z0-9_-]+)+)$"#,
        function(&script, "fuzz"),
    );
    let named: BTreeSet<String> = step[1].split(" -p ").skip(1).map(str::to_owned).collect();
    let fence = compiled(r"(?:```|~~~)[^\n]*compile_fail");
    let fenced = |path: &PathBuf| {
        let text = read_source(path);
        text.contains("compile_fail") && fence.is_match(&text)
    };
    let crates = top().join("crates");
    let mut holding = BTreeSet::new();
    for entry in std::fs::read_dir(&crates)
        .unwrap_or_else(|error| panic!("{} lists: {error}", crates.display()))
    {
        let package = entry
            .unwrap_or_else(|error| panic!("{} lists: {error}", crates.display()))
            .path();
        if sources(&package.join("src"), &[".rs", ".md"])
            .iter()
            .any(fenced)
        {
            let manifest = read_source(&package.join("Cargo.toml"));
            let table = manifest
                .strip_prefix("[package]\n")
                .or_else(|| manifest.split_once("\n[package]\n").map(|(_, rest)| rest))
                .unwrap_or_else(|| panic!("{} holds no [package] table", package.display()));
            let table = table.split_once("\n[").map_or(table, |(table, _)| table);
            holding.insert(matched(r#"(?m)^name = "([^"]+)"$"#, table)[1].to_owned());
        }
    }
    assert_eq!(named, holding);
}

/// The deepest nesting of `all`, `any` and `not` that [`holds`] judges; a deeper predicate fails the case
/// before the recursion can exhaust the test thread's stack.
const NESTING: usize = 490;

static FORM: LazyLock<Regex> = LazyLock::new(|| compiled(r"(?s)\A(all|any|not)\((.*)\)\z"));

fn holds(predicate: &str, clippy: bool) -> bool {
    nested_holds(predicate, clippy, 0)
}

fn nested_holds(predicate: &str, clippy: bool, level: usize) -> bool {
    let predicate = strip_str(predicate);
    if predicate == "test" || predicate == "clippy" {
        return predicate == "test" || clippy;
    }
    assert!(
        level < NESTING,
        "the cfg predicate nests more than {NESTING} levels of all, any and not"
    );
    let form = FORM.captures(predicate).unwrap_or_else(|| {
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
        .map(|part| nested_holds(part, clippy, level + 1))
        .collect();
    match operator {
        "not" => !*values
            .first()
            .unwrap_or_else(|| panic!("the predicate {predicate:?} gives not() no operand")),
        "all" => values.into_iter().all(|value| value),
        _ => values.into_iter().any(|value| value),
    }
}

#[test]
fn the_patterns_read_digits_and_word_characters_of_unicode_13() {
    let budget = compiled(r"--kill-after=\d+s (\d+)m");
    assert!(!budget.is_match("--kill-after=6\u{1ccf0}s 5m"));
    let found = budget
        .captures("--kill-after=6\u{660}s 5\u{663}m")
        .expect("Arabic-Indic digits are digits of Unicode 13.0");
    assert_eq!(int(&found[1]), 53);
    assert_eq!(int(&format!("{}5", "0".repeat(4299))), 5);
    let overlong = format!("{}5", "0".repeat(4300));
    assert!(std::panic::catch_unwind(|| int(&overlong)).is_err());
    let start = start();
    assert_eq!(
        unflagged(&start, "\u{1c89}cargo check x"),
        ["\u{1c89}cargo check x"]
    );
    assert_eq!(
        unflagged(&start, "\u{e9}cargo check x"),
        Vec::<String>::new()
    );
    assert_eq!(
        find_all(&format!("{NAME}+"), "a\u{e9}-x\u{1c89}b"),
        ["a\u{e9}-x", "b"]
    );
}

#[test]
fn the_cfg_predicate_reader_judges_its_forms_and_refuses_the_rest() {
    let rows = [
        ("test", true, true),
        ("clippy", false, true),
        ("not(clippy)", true, false),
        ("all(test, clippy)", false, true),
        ("any(test, clippy)", true, true),
        ("any(not(test), clippy)", false, true),
        (" all( test , any(clippy, not(test)) ) ", false, true),
        ("all()", true, true),
        ("any()", false, false),
        ("not(clippy, test)", true, false),
    ];
    for (predicate, without, with) in rows {
        assert_eq!(
            holds(predicate, false),
            without,
            "{predicate:?} without Clippy"
        );
        assert_eq!(holds(predicate, true), with, "{predicate:?} under Clippy");
    }
    for refused in [
        "feature = \"x\"",
        "not()",
        "any(test, unix)",
        "all(clippy, unix)",
        "not(test, unix)",
        "all(test",
        "test,",
    ] {
        assert!(
            std::panic::catch_unwind(|| holds(refused, false)).is_err(),
            "{refused:?}"
        );
    }
    let nested = |levels: usize| format!("{}test{}", "all(".repeat(levels), ")".repeat(levels));
    assert!(holds(&nested(490), false));
    let empty = |levels: usize| format!("{}all(){}", "all(".repeat(levels), ")".repeat(levels));
    assert!(holds(&empty(489), false));
    let deepest = empty(490);
    assert!(std::panic::catch_unwind(|| holds(&deepest, false)).is_err());
    let deeper = nested(491);
    assert!(std::panic::catch_unwind(|| holds(&deeper, false)).is_err());
}

/// Every `unit_test!` of the kernel crate's module tree hands its tests to one root macro.
#[test]
fn each_unit_test_of_the_kestrike_builds_in_exactly_one_target() {
    let source = top().join("crates/kestrike/src");
    let paths = sources(&source, &[".rs"]);
    let relative = |path: &Path| {
        path.strip_prefix(&source)
            .expect("a source lies under the crate's src")
            .to_owned()
    };
    assert!(
        paths
            .iter()
            .any(|path| relative(path).components().count() > 1),
        "the walk reaches the sources below the top of crates/kestrike/src"
    );
    let texts: Vec<(PathBuf, String)> = paths
        .into_iter()
        .map(|path| {
            let text = read_source(&path);
            (path, text)
        })
        .collect();
    let mut roots: BTreeMap<OsString, &str> = BTreeMap::new();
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
    .filter(|found| found.get(2).is_none())
    .map(|found| found.get(1).expect("group 1 matched").as_str())
    .collect();
    let mut expected: Vec<OsString> = ["lib.rs"]
        .into_iter()
        .chain(harnessed.iter().copied())
        .map(OsString::from)
        .collect();
    expected.sort_unstable();
    assert_eq!(
        roots.keys().cloned().collect::<Vec<_>>(),
        expected,
        "the library's root and each harnessed test target of its sources bring in the attribute"
    );
    let definition = compiled(r"(?ms)^ *macro_rules! unit_test \{\n(.*?)\n *\}$");
    let hand = compiled(&format!(
        r"\A *\(\$\(\$test:tt\)\*\) => \{{ \$crate::({WORD}+)! \{{ \$\(\$test\)\* \}} \}};\z"
    ));
    let mut groups: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for (path, text) in &texts {
        for body in guarded(&definition, "macro_rules! unit_test {\n", text) {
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
        groups
            .values()
            .flatten()
            .any(|path| path == Path::new("mod.rs")),
        "the tree's own `unit_test!` stands in mod.rs"
    );
    let keep = " #[::core::prelude::v1::test] $($test)* ";
    let attribute = compiled(&format!(
        r"#\[{SPACE}*(?:::)?(?:core|std)::prelude::{WORD}+::test{SPACE}*\]"
    ));
    assert!(
        !guarded(&attribute, "::prelude::", keep).is_empty(),
        "the attribute pattern finds the roots' own keeping form"
    );
    let around: BTreeMap<PathBuf, Vec<&str>> = texts
        .iter()
        .filter(|(path, _)| !roots.contains_key(&file_name(path)))
        .map(|(path, text)| (relative(path), guarded(&attribute, "::prelude::", text)))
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
    let targets = Value::Array(
        ["kestrike"]
            .into_iter()
            .chain(
                harnessed
                    .iter()
                    .map(|name| name.strip_suffix(".rs").unwrap_or(name)),
            )
            .map(|name| Value::String(name.into()))
            .collect(),
    );
    assert!(
        python::equal(unit_tests, &targets),
        "the inventory names the library's target and each harnessed target of its sources as unit_tests: \
         {unit_tests:?} against {targets:?}"
    );
    let patterns: BTreeMap<&str, (Regex, Regex)> = groups
        .keys()
        .map(|group| {
            let root_macro = compiled(&format!(
                r"(?m)^(?:#\[cfg\((.*)\)\]\n)?macro_rules! {group} \{{\n    \(\$\(\$test:tt\)\*\) => \{{(.*)\}};\n\}}$"
            ));
            let path_use = compiled(&format!(
                r"(?m)^(?:#\[cfg\(test\)\]\n)?pub\(crate\) use {group};$"
            ));
            (group.as_str(), (root_macro, path_use))
        })
        .collect();
    let mut keepers: BTreeMap<(&str, bool), Vec<OsString>> = BTreeMap::new();
    for clippy in [false, true] {
        for (group, paths) in &groups {
            let (root_macro, path_use) = &patterns[group.as_str()];
            let mut kept = Vec::new();
            for (root, text) in &roots {
                let name = Path::new(root).display();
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
                    kept.push(root.clone());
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
            keepers.insert((group.as_str(), clippy), kept.clone());
            if group == "command_unit_test" {
                assert_eq!(
                    kept,
                    [OsString::from("cell_unit.rs"), OsString::from("lib.rs")],
                    "the library's root and cell_unit's keep the commands {paths:?} hand to {group}! for \
                     clippy={clippy}"
                );
                continue;
            }
            assert_eq!(
                kept.len(),
                1,
                "exactly one root keeps the tests {paths:?} hand to {group}! for clippy={clippy}; these keep them: \
                 {kept:?}"
            );
        }
    }
    for group in groups.keys() {
        assert_eq!(
            keepers[&(group.as_str(), true)],
            keepers[&(group.as_str(), false)],
            "under Clippy the roots that keep the tests of {group}! are the ones that keep them in the compiler's \
             build"
        );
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
    assert_eq!(
        named,
        [
            "build",
            "build-net",
            "build-failover",
            "build-storage",
            "build-cell"
        ]
    );
    let measured = document("verification/asan/measurement.json");
    let count = python::decimal(jobs[0]).unwrap_or_else(|error| panic!("{error}"));
    let build_jobs = member(&measured, "build_jobs");
    assert!(
        python::equal(build_jobs, &Value::Integer(count.clone())),
        "build_jobs of the measurement is {build_jobs:?}, the lane's {count}"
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

#[test]
fn the_workspace_step_budget_holds_the_lints_the_builds_the_listings_the_suite_the_census_and_the_contract()
 {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    let named: Vec<_> = compiled(&format!(r"step ({NONSPACE}+) deadline (\d+)m "))
        .captures_iter(lane)
        .map(|row| (row[1].to_owned(), int(&row[2])))
        .collect();
    let listing = find_all(r"LIST=\(deadline (\d+)m ", lane);
    let judgment = find_all(r"judge (\d+)m --cfg ordinary", lane);
    let tool_build = find_all(
        r"\n  deadline (\d+)m bash scripts/tool\.sh classify-atomics --help ",
        lane,
    );
    assert_eq!(
        (listing.len(), judgment.len(), tool_build.len()),
        (1, 1, 1),
        "{lane}"
    );
    assert_eq!(
        named
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "fmt",
            "check",
            "measure",
            "clippy",
            "tool",
            "build-worker",
            "build-net",
            "build-failover",
            "build-storage",
            "build-cell",
            "build-library",
            "build-tools-library",
            "build",
            "census",
            "campaign-perf",
            "contract",
            "lab-clippy",
            "lab-test",
            "lab-doc",
            "lab-owner",
            "lab-line",
            "lab-refused-flags",
            "lab-refused-encoded",
            "lab-refused-empty",
        ]
    );
    let perf = concat!(
        "\n  peak_bound\n",
        "  step campaign-perf deadline Nm env -u CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG -u CARGO_PROFILE_DEV_CODEGEN_UNITS -u CARGO_INCREMENTAL bash --posix -c '\\unset -f cargo &&\n",
        "    \"$@\" clippy --locked --manifest-path campaign-perf/bench/Cargo.toml --all-targets -- -D warnings &&\n",
        "    \"$@\" test --locked --manifest-path campaign-perf/bench/Cargo.toml &&\n",
        "    \"$@\" clippy --locked --manifest-path campaign-perf/bench/check/Cargo.toml --all-targets -- -D warnings &&\n",
        "    \"$@\" test --locked --manifest-path campaign-perf/bench/check/Cargo.toml' bash \\\n",
        "    \"${STABLE_CARGO[@]}\"\n",
    );
    assert!(
        compiled(r"deadline \d+m")
            .replace_all(lane, "deadline Nm")
            .contains(perf),
        "the step campaign-perf changed: {lane}"
    );
    for exported in find_all(r"(?m)^  export ([^\n]*)$", lane) {
        for name in find_all(r"\b(CARGO_(?:PROFILE_[A-Z_]+|INCREMENTAL))=", exported) {
            let profile =
                ["CARGO_PROFILE_DEV_OPT_LEVEL", "CARGO_PROFILE_DEV_DEBUG"].contains(&name);
            assert!(
                profile || perf.contains(&format!(" -u {name} ")),
                "the lane exports {name}, which the check's build refuses, and the step campaign-perf leaves it set"
            );
        }
    }
    let recorded = |name| {
        format!(
            r#"  step {name} deadline \d+m env PEAK_RSS_RECORD="\$EVIDENCE/{name}-peak\.txt" "\$\{{built\[@\]\}}" "#
        )
    };
    let selection = r#""\$\{STABLE_CARGO\[@\]\}" test --locked --workspace"#;
    let build_and_list = [
        r"\n  step clippy [^\n]*\n(?:  #[^\n]*\n)*",
        r"  step tool deadline \d+m env PEAK_RSS_RECORD=/dev/null bash scripts/tool\.sh peak-rss run true\n",
        r"(?:  #[^\n]*\n)*",
        r"  built=\(bash scripts/tool\.sh peak-rss run ",
        selection,
        r" --no-run\)\n",
        r"  library=\(--exclude campaign-supervisor --exclude kept-threads --exclude kestrike-aws --exclude kestrike-c\n",
        r"    --exclude kestrike-tools --exclude sim-host --exclude source-anchors --exclude spdk-sys\n",
        r"    --exclude unit-test-attribute\)\n",
        r"  tools_library=\(--exclude campaign-supervisor --exclude kept-threads --exclude kestrike-aws --exclude kestrike-c\n",
        r"    --exclude sim-host --exclude spdk-sys --exclude unit-test-attribute\)\n",
        r"  same_features workspace\n",
        r#"  same_features build-library "\$\{library\[@\]\}"\n"#,
        r#"  same_features build-tools-library "\$\{tools_library\[@\]\}"\n"#,
        r#"  rm -f "\$EVIDENCE/build-worker-peak\.txt" "\$EVIDENCE/build-net-peak\.txt" "\$EVIDENCE/build-failover-peak\.txt" \\\n    "\$EVIDENCE/build-storage-peak\.txt" "\$EVIDENCE/build-cell-peak\.txt" "\$EVIDENCE/build-library-peak\.txt" \\\n    "\$EVIDENCE/build-tools-library-peak\.txt" "\$EVIDENCE/build-peak\.txt"\n"#,
        &recorded("build-worker"), r"--test sim_worker\n  compiler_bound build-worker\n",
        &recorded("build-net"), r"--test net_unit\n  compiler_bound build-net\n",
        &recorded("build-failover"), r"--test failover_unit\n  compiler_bound build-failover\n",
        &recorded("build-storage"), r"--test storage_unit\n  compiler_bound build-storage\n",
        &recorded("build-cell"), r"--test cell_unit\n  compiler_bound build-cell\n",
        &recorded("build-library"), r"--lib \\\n",
        r#"    "\$\{library\[@\]\}"\n  compiler_bound build-library\n"#,
        &recorded("build-tools-library"), r"\\\n",
        r#"    --lib "\$\{tools_library\[@\]\}"\n  compiler_bound build-tools-library\n"#,
        &recorded("build"), r"--message-format=json-render-diagnostics\n  compiler_bound build\n",
        r#"  record=\$\(bash scripts/tool\.sh lane-read build-record "\$EVIDENCE/build\.txt"\) \\\n    \|\| fail "[^\n]*"\n"#,
        r#"  cp -p --remove-destination "\$record" "\$EVIDENCE/build-record\.d" \\\n    \|\| fail "[^\n]*"\n"#,
        r#"  summary "[^\n]*"\n  record=\$EVIDENCE/build-record\.d\n"#,
        r"  LIST=\(deadline \d+m ",
        selection,
        r"\)\n  listings --cfg ordinary\n",
    ].concat();
    assert!(
        compiled(&build_and_list).is_match(lane),
        "the ordered build and listing commands changed: {lane}"
    );
    let manifest = read("crates/kestrike/Cargo.toml");
    assert_eq!(
        find_all(
            &format!(r#"(?m)^name = "({WORD}+)"\npath = "src/{WORD}+\.rs"$"#),
            &manifest
        ),
        [
            "sim_worker",
            "net_unit",
            "failover_unit",
            "storage_unit",
            "cell_unit"
        ]
    );
    assert!(lane.contains("\n  listings --cfg ordinary\n  unheld_case\n  suite_hold\n"));
    assert!(bounded(&compiled(r"deadline \d+s "), lane).is_empty());
    assert_eq!(
        bounded(&compiled(r"deadline \d+m "), lane).len(),
        named.len() + 2,
        "workspace minute deadlines belong to a named step, the listing template or the census tool's build"
    );
    let mut seconds = Vec::new();
    for name in ["unheld_case", "suite_hold"] {
        let helper = function(&script, name);
        let found = bounded(&compiled(r"deadline (\d+)s "), helper);
        assert_eq!(found.len(), 1, "{name} sets one deadline in seconds");
        assert!(
            bounded(&compiled(r"deadline \d+m "), helper).is_empty(),
            "{name} sets no deadline in minutes"
        );
        seconds.push(int(&found[0][1]));
    }
    // `same_features` lists one selection under its one deadline, and the lane calls it for the
    // whole selection and for each build step that excludes members.
    let listed = bounded(
        &compiled(r"deadline (\d+)s "),
        function(&script, "same_features"),
    );
    assert_eq!(
        listed.len(),
        1,
        "same_features sets one deadline in seconds"
    );
    let calls = lane.matches("\n  same_features ").count();
    assert_eq!(
        calls, 3,
        "the lane lists the whole selection and each of the two selections that exclude members"
    );
    let kinds = find_all(
        r"\n  for kind in ([a-z -]+); do\n",
        function(&script, "same_features"),
    );
    assert_eq!(
        kinds,
        ["features target-features"],
        "same_features lists each selection once for each kind of its one loop"
    );
    let listings = calls * kinds[0].split(' ').count();
    seconds.extend(std::iter::repeat_n(int(&listed[0][1]), listings));
    let judged =
        r#"judge \d+m --cfg ordinary --outcomes "\$EVIDENCE"\n(?:  #[^\n]*\n)*  step census "#;
    assert!(compiled(judged).is_match(lane));
    let (_, contract) = lane
        .split_once("  step contract ")
        .expect("workspace runs the contract step");
    for mark in [
        r#"RUSTFLAGS="--cfg protocol_contract""#,
        r#"CARGO_TARGET_DIR="$CARGO_TARGET_DIR-contract""#,
        r#"-- --exact "$CONTRACT_CASE""#,
        r#"grep -qxF "test $CONTRACT_CASE ... ok" "$EVIDENCE/contract.txt""#,
    ] {
        assert!(contract.contains(mark), "contract step is missing {mark:?}");
    }
    let cases = find_all(&format!(r"(?m)^CONTRACT_CASE=({NONSPACE}+)$"), &script);
    assert_eq!(cases.len(), 1, "{cases:?}");
    assert!(read("crates/kestrike/src/worker_contract.rs").contains(&format!("\"{}\"", cases[0])));
    let nested: Vec<_> = named
        .iter()
        .map(|(_, minutes)| *minutes)
        .chain([
            int(listing[0]),
            int(listing[0]),
            int(judgment[0]),
            int(tool_build[0]),
        ])
        .collect();
    let spent = times(total(&nested), 60)
        .checked_add(total(&seconds))
        .expect("the total fits in i128");
    let budgets = budgets(&job("workspace"));
    let step = second(&budgets, "workspace");
    let git = |name| {
        i128::try_from(function(&script, name).matches("deadline 60s git ").count())
            .expect("the count fits in i128")
    };
    assert_eq!(
        (
            lane.matches("\n  commit_record\n").count(),
            function(&script, "judge")
                .matches("\n  commit_check\n")
                .count(),
            script.matches("\ncommit_check\n").count(),
        ),
        (1, 1, 1),
        "the lane records its commit once and checks it behind the judgment and at its end"
    );
    let changes = git("commit_changes");
    let reads = total(&[
        git("commit_record"),
        changes,
        times(2, total(&[git("commit_check"), changes])),
    ]);
    let guide: String = read("docs/agents/ci.md")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let pattern = r"sum to (\d+) minutes\. With (\d+) Git reads of the lane's commit, each of up to 60 seconds, and (\d+) minutes of margin, they fill the workflow's (\d+)-minute step\.";
    assert_eq!(
        compiled(pattern).find_iter(&guide).count(),
        1,
        "the guide holds one sentence of the sum of the lane's deadlines"
    );
    let stated = matched(pattern, &guide);
    let margin = int(&stated[3]);
    assert!(margin >= 5, "{margin} minutes of margin");
    assert_eq!(
        (
            spent,
            reads,
            times(total(&[int(&stated[1]), reads, margin]), 60)
        ),
        (times(int(&stated[1]), 60), int(&stated[2]), times(step, 60)),
        "the workflow's step holds the lane's deadlines, its Git reads and the margin, as the guide states them: \
         workflow budgets {budgets:?}, lane deadlines {nested:?} minutes and {seconds:?} seconds"
    );
    assert_eq!(
        step,
        int(&stated[4]),
        "the guide states the workflow's step"
    );
    let premise = format!("whose main step has a limit of {step} minutes;");
    for path in [
        "verification/invariants/project.yaml",
        "verification/invariants/CLAIM.md",
    ] {
        assert!(read(path).contains(&premise), "{path} states {premise:?}");
    }
}

#[test]
fn each_build_step_s_deadline_holds_from_1_8_to_3_times_its_recorded_build_and_check_s_three_times_and_clippy_s_twice_theirs()
 {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    let guide: String = read("docs/agents/ci.md")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let deadline = |name: &str| {
        let minutes = &matched(&format!(r"\n  step {name} deadline (\d+)m "), lane)[1];
        times(int(minutes), 60)
    };
    let pattern = r"`check` took (\d+) s, `clippy` on its one job (\d+) s and the eight build steps (\d+) s, (\d+) s, (\d+) s, (\d+) s, (\d+) s, (\d+) s, (\d+) s and (\d+) s,";
    assert_eq!(
        compiled(pattern).find_iter(&guide).count(),
        1,
        "the guide holds one record of the lints and the eight build steps"
    );
    let record = matched(pattern, &guide);
    let steps = find_all(r"\n  step (build[a-z-]*) deadline \d+m ", lane);
    assert_eq!(
        steps,
        [
            "build-worker",
            "build-net",
            "build-failover",
            "build-storage",
            "build-cell",
            "build-library",
            "build-tools-library",
            "build",
        ],
        "the record lists the build steps in the lane's order"
    );
    for (index, name) in steps.into_iter().enumerate() {
        let (took, limit) = (int(&record[index + 3]), deadline(name));
        assert!(
            times(took, 9) <= times(limit, 5) && limit <= times(took, 3),
            "{name} has {limit} s for a build of {took} s"
        );
    }
    for (name, took, multiple) in [("check", &record[1], 3), ("clippy", &record[2], 2)] {
        let (took, limit) = (int(took), deadline(name));
        assert!(
            limit >= times(took, multiple),
            "{name} has {limit} s for a run of {took} s"
        );
    }
}

/// The deadline tests pair the first four durations with workspace steps by position and use the fifth for the
/// `lab-owner` build.
fn behind_the_suite() -> [i128; 5] {
    let guide: String = read("docs/agents/ci.md")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let pattern = r"`contract` took (\d+) s, `lab-clippy` (\d+) s, `lab-test` (\d+) s, `lab-doc` (\d+) s and `lab-owner` (\d+) s\.";
    assert_eq!(
        compiled(pattern).find_iter(&guide).count(),
        1,
        "the guide holds one record of the steps behind the suite"
    );
    let record = matched(pattern, &guide);
    std::array::from_fn(|at| int(&record[at + 1]))
}

#[test]
fn the_deadlines_of_the_contract_case_and_of_the_lab_step_s_first_three_commands_hold_from_1_8_to_3_times_their_recorded_runs()
 {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    let names = ["contract", "lab-clippy", "lab-test", "lab-doc"];
    for (name, took) in names.into_iter().zip(behind_the_suite()) {
        let minutes = &matched(&format!(r"\n  step {name} deadline (\d+)m "), lane)[1];
        let limit = times(int(minutes), 60);
        assert!(
            times(took, 9) <= times(limit, 5) && limit <= times(took, 3),
            "{name} has {limit} s for a run of {took} s"
        );
    }
}

#[test]
fn the_suite_s_watchdog_holds_the_multiple_it_reaches_and_the_owner_binary_s_lab_build_two_to_three_times_their_recorded_runs()
 {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    let comment = lane.replace("\n  # ", " ");
    let suite = matched(r"the suite took (\d+),(\d+) s:", &comment);
    let suite = int(&format!("{}{}", &suite[1], &suite[2]));
    let judged = r#"\n  judge (\d+)m --cfg ordinary --outcomes "\$EVIDENCE"\n"#;
    let watchdog = int(&matched(judged, lane)[1]);
    let [.., build] = behind_the_suite();
    let owner = int(&matched(r"\n  step lab-owner deadline (\d+)m ", lane)[1]);
    for (name, took, minutes, hundredths) in [
        ("the suite's watchdog", suite, watchdog, 184),
        ("lab-owner", build, owner, 200),
    ] {
        let limit = times(minutes, 60);
        assert!(
            times(took, hundredths) <= times(limit, 100) && limit <= times(took, 3),
            "{name} has {limit} s for a run of {took} s"
        );
    }
}

/// The lines of the lane function's text `lane`, outside its comment lines, that hold `return`, `exit` or `exec`
/// as a command: as the line's first word, behind `&&`, `||`, `!`, `{`, `(`, `then`, `do` or `else`, or behind a
/// word that ends with `;` or, as a pattern of `case` does, with `)`.
fn leaving(lane: &str) -> Vec<&str> {
    const AHEAD: [&str; 8] = ["&&", "||", "!", "{", "(", "then", "do", "else"];
    let leaves = |line: &&str| {
        let words: Vec<&str> = line.split_whitespace().collect();
        (0..words.len()).any(|at| {
            ["return", "exit", "exec"].contains(&words[at].trim_end_matches(';'))
                && (at == 0
                    || AHEAD.contains(&words[at - 1])
                    || words[at - 1].ends_with([';', ')']))
        })
    };
    lane.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter(leaves)
        .collect()
}

/// The lab step sets the lab cfg in one flags variable and the lab guard's marker in one more. Each of its two
/// commands stands behind `env` with `CARGO_ENCODED_RUSTFLAGS` unset, the marker, the step's `RUSTFLAGS`, color
/// and progress off and the
/// step's own directory as Cargo's target directory and as its build directory, and names the owner binary's
/// package with `-p`; the flags deny warnings and carry `lse` on
/// aarch64; the test command selects the binaries, so the step runs no doctest. The step's directory is the
/// run's: the lane makes it with `mktemp -d` under the checkout's `target`, behind a trap on the shell's exit
/// that removes it, and the two lines the lane prints ahead of the step name that directory. The lane prints the step's marker
/// and flags ahead of it and requires the passing line of each case of `LAB_CASES`, which are the `#[test]`
/// functions of three files of the owner binary, each file's in its order: its lab cases (`lab_tests.rs`);
/// the cases of its word `run` (`run/tests.rs`); and, from `supervise_tests.rs`, the cases of its words
/// `supervise`, `status` and `launch` and, behind them, of the exercise's four words, `start`, `kill`,
/// `supervised-restart` and `stop`, and, behind those, of its word `page`. A case of one of the three files
/// that the list lacks fails here.
/// The script's text holds the cfg's name once, in
/// the flags of that step, and the marker's name once, where the step assigns it; the case reads the script's
/// text and no value the shell could assemble. The lane case of the lab guard stands behind the step, and
/// `the_lane_case_of_the_lab_guard_starts_the_lab_built_binary_and_requires_three_refused_builds` holds it.
/// No command leaves the lane ahead of the two: comment lines alone stand between the protocol contract case's
/// check and the step, and outside its comment lines the lane's function holds no `return`, `exit` or `exec`
/// ([`leaving`]). A `return`, a conditional `exit`, a `return` behind a pattern of `case` and an `exec` planted
/// ahead of the step are each found.
/// The step runs a third command behind those two and behind the check of the lab cases: the kernel crate's
/// documentation cases, selected by the three names that hold the lab items' `compile_fail` blocks. It stands
/// behind an `env` of its own with `CARGO_ENCODED_RUSTFLAGS` and `CARGO_ENCODED_RUSTDOCFLAGS` unset, the marker
/// and the step's flags as `RUSTFLAGS` and as `RUSTDOCFLAGS`, names the kernel crate's package with `-p`, and the
/// lane prints its flags on a line of their own. So the step's own test command runs no doctest, and the third
/// command runs those blocks alone. The lane requires of each entry of `LAB_DOC_CASES` its count of passing
/// lines, which is the count of `compile_fail` blocks in the file the entry names.
#[test]
fn the_lab_step_sets_the_lab_cfg_in_three_commands_and_requires_each_lab_case_and_block() {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    let (ahead, lab) = lane
        .split_once("  lab_flags=")
        .expect("workspace runs the lab step");
    let (_, between) = ahead
        .rsplit_once("did not run and pass; see contract.txt in the evidence\"\n")
        .expect("the lab step stands behind the protocol contract case's check");
    assert!(
        between.lines().all(|line| line.starts_with("  # ")),
        "{between}"
    );
    assert_eq!(leaving(lane), Vec::<&str>::new());
    for plant in [
        "  return 0\n",
        "  [ \"$(uname -m)\" = x86_64 ] || exit 0\n",
        "  case $(uname -m) in x86_64) ;; *) return ;; esac\n",
        "  exec true\n",
    ] {
        let planted = lane.replacen("  lab_flags=", &format!("{plant}  lab_flags="), 1);
        assert_eq!(leaving(&planted), [plant.trim_end()], "{plant}");
    }
    let (lab, _) = lab
        .split_once("  rm -f -- \"$EVIDENCE/lab-owner.txt\" ")
        .expect("the lane case of the lab guard stands behind the lab step");
    let step = concat!(
        "\"--cfg kestrike_lab -D warnings\"\n",
        "  [ \"$(uname -m)\" != aarch64 ] || lab_flags+=\" -C target-feature=+lse\"\n",
        "  lab_marker=\"KESTRIKE_LAB_SETTER=workspace-lane\"\n",
        "  unset -v LAB_DIR\n",
        "  trap '[ -z \"${LAB_DIR-}\" ] || rm -rf \"$LAB_DIR\"' EXIT\n",
        "  LAB_DIR=$(mktemp -d \"$PWD/target/lab.XXXXXX\") || fail \"mktemp could not make the lab step's directory under target\"\n",
        "  lab_cargo=(CARGO_TERM_COLOR=never CARGO_TERM_PROGRESS_WHEN=never CARGO_TARGET_DIR=\"$LAB_DIR\"\n",
        "    CARGO_BUILD_BUILD_DIR=\"$LAB_DIR\" \"${STABLE_CARGO[@]}\")\n",
        "  lab=(env -u CARGO_ENCODED_RUSTFLAGS \"$lab_marker\" RUSTFLAGS=\"$lab_flags\" \"${lab_cargo[@]}\")\n",
        "  echo \"lab: $lab_marker and RUSTFLAGS=\\\"$lab_flags\\\" with CARGO_ENCODED_RUSTFLAGS unset, package kestrike-aws, target and build directory $LAB_DIR\"\n",
        "  lab_rustdoc=(env -u CARGO_ENCODED_RUSTFLAGS -u CARGO_ENCODED_RUSTDOCFLAGS \"$lab_marker\" RUSTFLAGS=\"$lab_flags\"\n",
        "    RUSTDOCFLAGS=\"$lab_flags\" \"${lab_cargo[@]}\")\n",
        "  echo \"lab: $lab_marker, RUSTFLAGS and RUSTDOCFLAGS=\\\"$lab_flags\\\" with their encoded forms unset, package kestrike (its documentation cases), target and build directory $LAB_DIR\"\n",
        "  step lab-clippy deadline Nm \"${lab[@]}\" clippy --locked -p kestrike-aws --all-targets\n",
        "  step lab-test deadline Nm \"${lab[@]}\" test --locked -p kestrike-aws --bins\n",
        "  for lab_case in \"${LAB_CASES[@]}\"; do\n",
        "    grep -qxF \"test $lab_case ... ok\" \"$EVIDENCE/lab-test.txt\" \\\n",
        "      || fail \"the lab case $lab_case did not run and pass; see lab-test.txt in the evidence\"\n",
        "  done\n",
        "  step lab-doc deadline Nm \"${lab_rustdoc[@]}\" test --locked -p kestrike --doc -- host::lab lab_client LabStop\n",
        "  for lab_doc in \"${LAB_DOC_CASES[@]}\"; do\n",
        "    passed=$(grep -F \"test ${lab_doc%:*} (line \" \"$EVIDENCE/lab-doc.txt\" | grep -cE '\\) - compile fail \\.\\.\\. ok$' || true)\n",
        "    [ \"$passed\" = \"${lab_doc##*:}\" ] \\\n",
        "      || fail \"of the lab documentation cases ${lab_doc%:*}, $passed ran and passed where ${lab_doc##*:} are required; see lab-doc.txt in the evidence\"\n",
        "  done\n",
    );
    assert_eq!(
        compiled(r"deadline \d+m").replace_all(lab, "deadline Nm"),
        step
    );
    assert_eq!(script.matches("kestrike_lab").count(), 1);
    assert_eq!(script.matches("KESTRIKE_LAB_SETTER").count(), 1);
    let listed = matched(r"(?m)^LAB_CASES=\(([^()]+)\)$", &script);
    let listed: Vec<&str> = listed
        .get(1)
        .expect("group 1 matched")
        .as_str()
        .split_whitespace()
        .collect();
    let owner = "crates/kestrike-aws/src/bin/kestrike-owner";
    let declared: Vec<String> = [
        ("lab_tests", "lab_tests.rs"),
        ("run::tests", "run/tests.rs"),
        ("run::ranges::tests", "run/ranges/tests.rs"),
        ("supervise_tests", "supervise_tests.rs"),
    ]
    .into_iter()
    .flat_map(|(module, file)| {
        let cases = read(&format!("{owner}/{file}"));
        let declared = find_all(&format!(r"(?m)^#\[test\]\nfn ({WORD}+)\("), &cases);
        assert!(!declared.is_empty(), "{cases}");
        let named = declared.iter().map(|case| format!("{module}::{case}"));
        named.collect::<Vec<String>>()
    })
    .collect();
    assert_eq!(listed, declared);
    // Each entry of LAB_DOC_CASES names a source and the module path of an item of it, and requires as many
    // passing lines as that source holds `compile_fail` blocks.
    let blocks = matched(r"(?m)^LAB_DOC_CASES=\(([^()]+)\)$", &script);
    let blocks = find_all(
        r#""([^"]+)""#,
        blocks.get(1).expect("group 1 matched").as_str(),
    );
    let held: Vec<(&str, usize)> = blocks
        .iter()
        .map(|entry| {
            let (head, count) = entry.rsplit_once(':').expect("a head and a count");
            let (source, _) = head.split_once(" - ").expect("a source and a path");
            assert_eq!(
                read(source).matches("```compile_fail").count(),
                count.parse::<usize>().expect("a count"),
                "{entry}"
            );
            (source, count.parse().expect("a count"))
        })
        .collect();
    assert_eq!(
        held,
        [
            ("crates/kestrike/src/soak/store.rs", 3),
            ("crates/kestrike/src/net/serving.rs", 1),
            ("crates/kestrike/src/host/lab.rs", 1)
        ]
    );
    let main = read("crates/kestrike-aws/src/bin/kestrike-owner/main.rs");
    assert!(
        main.contains("#[cfg(all(test, kestrike_lab))]\nmod lab_tests;\n"),
        "{main}"
    );
}

/// The lane case of the lab guard stands behind the lab step and ends the lane's commands under the lab cfg.
/// Behind its last probe the lane appends one line to `lab-test.txt`, which says that each of the lane's lab
/// commands returned 0, where the log's name
/// holds a regular file and no link, and fails where it cannot; `unheld_kept` alone stands behind that write.
/// The lane case builds the owner
/// binary under the step's environment, through `step` under `noclobber` behind a removal of the log's name, and
/// has Cargo start it under that environment through a target runner
/// that empties the program's environment, with no argument, and requires exit status 2 and the lab line as the
/// first line of its standard error: the line's words, which end with ` patches=`, and behind them a pair of
/// digests, which the tool holds to its form behind the word `pair`, so the lane's text states no digest.
/// It then runs three builds of the owner binary's package: with the marker
/// unset and the step's flags in `RUSTFLAGS`, with the marker unset and those flags in
/// `CARGO_ENCODED_RUSTFLAGS`, and with the marker empty, and requires of each Cargo's status for a failed build
/// and its own error line as the first error the build states. The start and the three builds each run as the
/// command of the tool `lane-probe`, through `step` under a deadline and under `noclobber` behind a removal of
/// the log's name: the lane gives the tool the status, the prefix a line starts with (none for the start, `error`
/// for a build) and the line, and the tool's cases hold what it does with them. Every Cargo command names the
/// one package and the step's directory. The lab line's words and the
/// guard's message the lane expects are the ones the sources hold: the lane takes the cfg's name from the
/// step's flags and the marker's name from the step's marker, and with those names its two texts are the words
/// of the owner binary's lab line and the message the gate's file holds for `env!` and for the assertion,
/// inside the guard's item.
/// The owner binary's file holds one `main`, its last item, and one lab line. Under the lab cfg `main` calls its
/// `answered` with the process's words, ahead of the default build's statements, and the literal below
/// holds `main` whole, so a default build's `main` reads no argument, calls no `answered` and names no item of
/// the kernel crate: under the negation of the lab cfg it sets the three signals a write can be answered with
/// ignored through the C library and returns status 2 where one cannot be set, and it then writes the refusal
/// and returns status 2. `answered`, which
/// answers the lab words, opens with the
/// setting of the write signals and, behind it, the one write of the lab line whole, its words, the pair the
/// lab module renders from the kernel crate's item and the line feed in one buffer, by its text: an `answered`
/// that hands the line to standard error in pieces, as a formatting write does on that unbuffered stream,
/// fails here, and so does one that writes the line ahead of the signals' setting. Behind that write the
/// literal holds `answered` to its end: the return where a signal's action could not be set, and the match on
/// the first word, whose arm on `format-set` calls the lab module's `format_set` with the words behind it and
/// whose other arm calls the lab module's `invoked`, and behind it the
/// `invoked` of the module `run`, then of the module `supervise` and then of the module `exercise`, and
/// behind the match the lab build's own
/// refusal line with the lab module's status for a refused command line, where no arm answers.
#[test]
fn the_lane_case_of_the_lab_guard_starts_the_lab_built_binary_and_requires_three_refused_builds() {
    let script = read(LANE_SCRIPT);
    let lane = function(&script, "workspace");
    let (_, case) = lane
        .split_once("  rm -f -- \"$EVIDENCE/lab-owner.txt\" ")
        .expect("the lane case of the lab guard stands behind the lab step");
    let commands = concat!(
        "2> /dev/null || true\n",
        "  set -o noclobber\n",
        "  step lab-owner deadline Nm \"${lab[@]}\" build --locked -p kestrike-aws --bin kestrike-owner\n",
        "  set +o noclobber\n",
        "  lab_cfg=${lab_flags#--cfg }\n",
        "  lab_cfg=${lab_cfg%% *}\n",
        "  lab_line=\"kestrike-owner: lab build: this binary was compiled under the cfg $lab_cfg; it stays on the lab host that built it and is no release artifact patches=\"\n",
        "  lab_guard=\"kestrike lab guard: the cfg $lab_cfg reached this build with no setter named in ${lab_marker%%=*}\"\n",
        "  lab_encoded=${lab_flags// /$'\\037'}\n",
        "  set -o noclobber\n",
        "  rm -f -- \"$EVIDENCE/lab-line.txt\" 2> /dev/null || true\n",
        "  step lab-line deadline Nm bash scripts/tool.sh lane-probe pair 2 '' \"$lab_line\" env \"$RUNNER=env -i nice -n 0\" \"${lab[@]}\" run --quiet --locked -p kestrike-aws --bin kestrike-owner\n",
        "  rm -f -- \"$EVIDENCE/lab-refused-flags.txt\" 2> /dev/null || true\n",
        "  step lab-refused-flags deadline Nm bash scripts/tool.sh lane-probe 101 error \"error: $lab_guard\" env -u \"${lab_marker%%=*}\" -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS=\"$lab_flags\" \"${lab_cargo[@]}\" build --locked -p kestrike-aws\n",
        "  rm -f -- \"$EVIDENCE/lab-refused-encoded.txt\" 2> /dev/null || true\n",
        "  step lab-refused-encoded deadline Nm bash scripts/tool.sh lane-probe 101 error \"error: $lab_guard\" env -u \"${lab_marker%%=*}\" -u RUSTFLAGS CARGO_ENCODED_RUSTFLAGS=\"$lab_encoded\" \"${lab_cargo[@]}\" build --locked -p kestrike-aws\n",
        "  rm -f -- \"$EVIDENCE/lab-refused-empty.txt\" 2> /dev/null || true\n",
        "  step lab-refused-empty deadline Nm bash scripts/tool.sh lane-probe 101 error \"error[E0080]: evaluation panicked: $lab_guard\" env -u CARGO_ENCODED_RUSTFLAGS \"${lab_marker%%=*}=\" RUSTFLAGS=\"$lab_flags\" \"${lab_cargo[@]}\" build --locked -p kestrike-aws\n",
        "  set +o noclobber\n",
        "  [ -f \"$EVIDENCE/lab-test.txt\" ] && [ ! -L \"$EVIDENCE/lab-test.txt\" ] \\\n",
        "    && printf '%s\\n' 'lab commands ended: every command returned 0' >> \"$EVIDENCE/lab-test.txt\" \\\n",
        "    || fail \"the lane could not write the end of its lab commands into lab-test.txt in the evidence\"\n",
        "  unheld_kept",
    );
    let unlimited = |text: &str| {
        compiled(r"deadline \d+m")
            .replace_all(text, "deadline Nm")
            .into_owned()
    };
    assert_eq!(unlimited(case), commands);
    // The line the lane writes is the one that the cases on the receipt's credit end a whole log with, and
    // the lane's function holds it once.
    let end = format!("printf '%s\\n' '{}' >> ", crate::mount_cases::END);
    assert_eq!(lane.matches(&end).count(), 1, "{end}");
    let named = |text: &str| {
        text.replace("$lab_cfg", "kestrike_lab")
            .replace("${lab_marker%%=*}", "KESTRIKE_LAB_SETTER")
    };
    let line = named(&matched(r#"\n  lab_line="([^"\n]+)"\n"#, case)[1]);
    let main = read("crates/kestrike-aws/src/bin/kestrike-owner/main.rs");
    assert!(
        main.contains(&format!(
            "#[cfg(kestrike_lab)]\nconst LAB: &str = \"{line}\";\n"
        )),
        "{line}"
    );
    let first = concat!(
        "fn answered(words: &[std::ffi::OsString]) -> Option<u8> {\n",
        "    let signals = kestrike::native::ignore_write_signals();\n",
        "    let _ = std::io::stderr()\n",
        "        .lock()\n",
        "        .write_all(format!(\"{LAB}{}\\n\", lab::pair(kestrike::native::PATCHES)).as_bytes());\n",
        "    if let Err(error) = signals {\n",
        "        let line = format!(\"kestrike-owner: the write signals: {error}\");\n",
        "        let _ = writeln!(std::io::stderr().lock(), \"{line}\");\n",
        "        return Some(lab::FAILED);\n",
        "    }\n",
        "    let answer = match words.first().and_then(|word| word.to_str()) {\n",
        "        Some(\"format-set\") => lab::format_set(words.iter().skip(1).cloned(), || {\n",
        "            kestrike::failover::rollout::print::word(\"kestrike-owner\")\n",
        "        }),\n",
        "        _ => lab::invoked(words)\n",
        "            .or_else(|| run::invoked(words))\n",
        "            .or_else(|| supervise::invoked(words))\n",
        "            .or_else(|| exercise::invoked(words)),\n",
        "    };\n",
        "    Some(answer.unwrap_or_else(|| {\n",
        "        let _ = writeln!(std::io::stderr().lock(), \"{UNANSWERED}\");\n",
        "        lab::REFUSED\n",
        "    }))\n",
        "}\n",
    );
    assert!(main.contains(first), "{main}");
    let whole = concat!(
        "fn main() -> ExitCode {\n",
        "    #[cfg(kestrike_lab)]\n",
        "    if let Some(status) = answered(&std::env::args_os().skip(1).collect::<Vec<_>>()) {\n",
        "        return ExitCode::from(status);\n",
        "    }\n",
        "    #[cfg(not(kestrike_lab))]\n",
        "    for signal in [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU] {\n",
        "        // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of\n",
        "        // `signal` alone.\n",
        "        if unsafe { libc::signal(signal, libc::SIG_IGN) } == libc::SIG_ERR {\n",
        "            return ExitCode::from(2);\n",
        "        }\n",
        "    }\n",
        "    let _ = writeln!(std::io::stderr().lock(), \"{REFUSAL}\");\n",
        "    ExitCode::from(2)\n",
        "}\n",
    );
    assert!(main.ends_with(whole), "{main}");
    assert_eq!(
        (
            main.matches("fn main(").count(),
            main.matches("const LAB").count(),
            main.matches("{LAB}").count()
        ),
        (1, 1, 1),
        "{main}"
    );
    let message = named(&matched(r#"\n  lab_guard="([^"\n]+)"\n"#, case)[1]);
    let gate = read("crates/kestrike/src/host/gate.rs");
    let (_, guard) = gate
        .split_once("\n#[cfg(kestrike_lab)]\nconst _: () = ::core::assert!(\n")
        .expect("the gate's file holds the lab guard");
    let (guard, _) = guard
        .split_once("\n);\n")
        .expect("the lab guard ends at the close of its assertion");
    assert_eq!(
        guard.matches(&format!("\"{message}\"")).count(),
        2,
        "{guard}"
    );
}

#[cfg(target_os = "linux")]
fn assert_usage(argument: &str, expected: &str) {
    let lane = crate::rust_lane::Lane::new();
    let step = lane.run(lane.lane(top(), Path::new(LANE_SCRIPT), &[argument]));
    assert_eq!(step.code, Some(2), "{step:?}");
    assert!(step.stderr.contains(expected), "{step:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_usage_names_the_quint_shards_and_the_join() {
    assert_usage("no-such-lane", "|quinttools|quint [0|1|join]|");
}

#[cfg(target_os = "linux")]
#[test]
fn the_usage_names_the_plants_lane_and_its_selection_rule() {
    assert_usage(
        "unknown",
        "|barriers|plants [ID...]|plants-due [BASE]|tag-compare-x86-64|",
    );
}

#[test]
fn rc11_requires_the_provisioned_checker_and_complete_receipt() {
    use crate::rust_lane_workflows::workflow::lane_calls;

    let workflow = read(WORKFLOW);
    let jobs = workflow_jobs(&workflow);
    let body = jobs.get("rc11");
    assert_eq!(
        lane_calls(body).collect::<Vec<_>>(),
        ["herdtools", "rc11", "summary"]
    );
    let timeout = compiled(r"--kill-after=(\d+)s (\d+)m");
    let limits: Vec<_> = timeout
        .captures_iter(body)
        .map(|pair| (pair.get(1).unwrap().as_str(), pair.get(2).unwrap().as_str()))
        .collect();
    assert_eq!(
        limits,
        [("60", "25"), ("30", "5"), ("30", "5"), ("60", "15")]
    );
    for mark in [
        "timeout-minutes: 60",
        "if: >-\n      github.event_name != 'pull_request' ||\n      github.event.pull_request.head.repo.full_name == github.repository",
        "- name: Summary\n        if: always()\n        run: bash scripts/rust-lane.sh summary rc11",
        "- name: Obligation receipt and credit\n        if: always()\n        run: >-\n          bash scripts/tool.sh verify-receipts credit --job rc11\n          --receipt evidence/receipt.json --evidence evidence",
        "- name: Evidence\n        if: always()",
        "if-no-files-found: error",
    ] {
        assert!(body.contains(mark), "RC11 job is missing {mark:?}");
    }
    assert!(workflow.contains("HERDTOOLS7: \"7.58\""));
    assert!(!body.contains("continue-on-error"));
    let install = |condition: &str, next: &str| {
        format!(
            "      - name: Pinned toolchain\n        if: {condition}\n        run: >-\n          exec timeout --kill-after=30s 5m\n          rustup toolchain install \"$STABLE\" --profile minimal\n      - name: {next}\n"
        )
    };
    assert!(body.contains(&install("always()", "Judge build")), "{body}");
    let join = jobs.get("quint");
    assert!(
        join.contains(&install(
            "always() && steps.checkout.outcome == 'success'",
            "Judge all Quint shards"
        )),
        "the quint job installs the pinned toolchain ahead of its judge step"
    );
    assert_eq!(
        join.matches("rustup toolchain install").count(),
        1,
        "one install serves the judge step and the credit behind it"
    );
    let needs = matched(r"needs: \[([^\]]+)\]", jobs.get("rust-gate"));
    assert!(needs[1].split(", ").any(|name| name == "rc11"));

    let script = read(LANE_SCRIPT);
    let checker = script
        .split_once("herdtools() {")
        .expect("herdtools is defined")
        .1
        .split_once("\nfuzz() {")
        .expect("fuzz follows RC11")
        .0;
    assert!(bounded(&compiled(r"(?:sudo|apt-get|opam|eval)"), checker).is_empty());
    assert!(checker.contains(r#"deadline 1m "${argv[@]}""#));
    let expected = document("verification/rc11/expected.json");
    assert_eq!(member(&expected, "herd7"), &Value::String("7.58".into()));
    let Value::Object(tests) = member(&expected, "tests") else {
        panic!("the RC11 declaration names a tests object");
    };
    assert!(
        tests.len() >= 23,
        "the declaration holds {} tests",
        tests.len()
    );
    let directory = top().join("verification/rc11/litmus");
    let mut names: Vec<_> = std::fs::read_dir(&directory)
        .expect("RC11 litmus directory lists")
        .map(|entry| entry.expect("RC11 litmus entry lists").path())
        .filter(|path| file_name(path).as_encoded_bytes().ends_with(b".litmus"))
        .map(|path| Text::from_os(path.file_stem().expect("a litmus file has a stem")))
        .collect();
    let mut declared: Vec<_> = tests.iter().map(|(name, _)| name.clone()).collect();
    names.sort_unstable();
    declared.sort_unstable();
    assert_eq!(names, declared);
}

fn guarded<'h>(regex: &Regex, literal: &str, text: &'h str) -> Vec<&'h str> {
    if text.contains(literal) {
        find_all_with(regex, text)
    } else {
        Vec::new()
    }
}
