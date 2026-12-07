use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Ran, Scratch, body, declaration, lane_script, listed, ran, top};

const STABLE: &str = "1.99.0";
const LISTINGS: [&str; 3] = ["list.txt", "ignored.txt", "selection.json"];
const EARLIER: [&str; 2] = ["pins.txt", "build.txt"];
const FUNCTIONS: [&str; 7] = [
    "deadline",
    "fail",
    "summary",
    "standing",
    "mount_cases",
    "unheld_lines",
    "unheld_case",
];

const STAND_IN_CARGO: &str = r#"#!/bin/bash
{
  printf 'required\t%s\n' "${KESTRIKE_REQUIRE_BODY-unset}"
  printf 'runners\t%s\n' "$(env | grep -c '^CARGO_TARGET_.*_RUNNER=')"
  for argument in "$@"; do printf 'arg\t%s\n' "$argument"; done
} >> "$STAND_IN_CALLS"
cat "$STAND_IN_OUTPUT"
for name in ${STAND_IN_REPLACES-}; do echo planted > "$EVIDENCE/$name"; done
for name in ${STAND_IN_REMOVES-}; do rm "$EVIDENCE/$name"; done
if [ -n "${STAND_IN_LINKS-}" ]; then
  mv "$EVIDENCE/$STAND_IN_LINKS" "$EVIDENCE/$STAND_IN_LINKS.aside"
  ln -s "$EVIDENCE/$STAND_IN_LINKS.aside" "$EVIDENCE/$STAND_IN_LINKS"
fi
exit "$STAND_IN_EXIT"
"#;

fn function(script: &str, name: &str) -> String {
    let head = format!("\n{name}() {{");
    let (_, rest) = script
        .split_once(&head)
        .unwrap_or_else(|| panic!("the lane script defines {name}"));
    let (lines, _) = rest
        .split_once("\n}\n")
        .unwrap_or_else(|| panic!("{name} closes"));
    format!("{name}() {{{lines}\n}}\n")
}

fn program(script: &str, declared: &str) -> String {
    let functions: String = FUNCTIONS
        .iter()
        .map(|name| function(script, name))
        .collect();
    format!(
        "set -Eeuo pipefail\nSTABLE_CARGO=(cargo \"+$STABLE\")\n{declared}\nCHILD= TIMER=\n\
         stop_group() {{ echo 'the stand-in cargo ran past the deadline' >&2; exit 97; }}\n\
         {functions}unheld_case\n[ -z \"${{KESTRIKE_REQUIRE_BODY+set}}\" ]\necho started > \"$SUITE\"\n"
    )
}

fn output(outcomes: &[String], bodies: &[String]) -> String {
    let mut text = format!("\nrunning {} tests\n", outcomes.len());
    for outcome in outcomes {
        text.push_str(&format!("test {outcome}\n"));
    }
    text.push_str("\nsuccesses:\n\n");
    for case in bodies {
        text.push_str(&format!("---- {case} stdout ----\n{}\n\n", body(case)));
    }
    text
}

fn passing(cases: &[String]) -> Vec<String> {
    cases.iter().map(|case| format!("{case} ... ok")).collect()
}

struct Plan<'p> {
    declared: Option<String>,
    output: String,
    exit: i32,
    act: Option<(&'p str, &'p str)>,
    lacking: Option<&'p str>,
    before: Option<&'p dyn Fn(&Path)>,
}

impl Plan<'_> {
    fn printing(output: String) -> Self {
        Self {
            declared: None,
            output,
            exit: 0,
            act: None,
            lacking: None,
            before: None,
        }
    }
}

struct Lane {
    scratch: Scratch,
    ran: Ran,
}

impl Lane {
    fn evidence(&self) -> PathBuf {
        self.scratch.0.join("evidence")
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.scratch.0.join(name)).ok()
    }

    fn started(&self) -> bool {
        self.scratch.0.join("suite").exists()
    }
}

fn lane(plan: &Plan<'_>) -> Lane {
    let script = lane_script();
    let scratch = Scratch::new();
    let at = |name: &str| scratch.0.join(name);
    fs::create_dir(at("bin")).expect("the stand-ins' directory is made");
    fs::write(at("bin/cargo"), STAND_IN_CARGO).expect("the stand-in cargo is written");
    fs::set_permissions(at("bin/cargo"), fs::Permissions::from_mode(0o755))
        .expect("the stand-in cargo is made executable");
    fs::create_dir(at("evidence")).expect("the evidence directory is made");
    for name in LISTINGS.into_iter().chain(EARLIER) {
        if plan.lacking != Some(name) {
            fs::write(
                at("evidence").join(name),
                format!("{name} as its step left it\n"),
            )
            .expect("a file of the evidence is written");
        }
    }
    fs::write(at("output"), &plan.output).expect("the stand-in's output is written");
    if let Some(before) = plan.before {
        before(&scratch.0);
    }
    let declared = match &plan.declared {
        Some(declared) => declared.clone(),
        None => declaration(&script).to_owned(),
    };
    let path = std::env::var_os("PATH").expect("the host names a PATH");
    let mut paths = vec![at("bin")];
    paths.extend(std::env::split_paths(&path));
    let mut command = Command::new("bash");
    command
        .arg("-c")
        .arg(program(&script, &declared))
        .current_dir(&scratch.0)
        .env_remove("KESTRIKE_REQUIRE_BODY")
        .env_remove("STAND_IN_REPLACES")
        .env_remove("STAND_IN_REMOVES")
        .env_remove("STAND_IN_LINKS")
        .env("PATH", std::env::join_paths(paths).expect("the paths join"))
        .env("STABLE", STABLE)
        .env("EVIDENCE", at("evidence"))
        .env("GITHUB_STEP_SUMMARY", at("summary.md"))
        .env("SUITE", at("suite"))
        .env("STAND_IN_CALLS", at("calls"))
        .env("STAND_IN_OUTPUT", at("output"))
        .env("STAND_IN_EXIT", plan.exit.to_string());
    if let Some((act, names)) = plan.act {
        command.env(format!("STAND_IN_{act}"), names);
    }
    let ran = ran(&mut command, &scratch.0);
    Lane { scratch, ran }
}

fn behind_the_run_s_line(out: &str) -> &str {
    let (line, rest) = out
        .split_once('\n')
        .unwrap_or_else(|| panic!("the lane printed no line: {out:?}"));
    let seconds = line
        .strip_prefix("unheld took ")
        .and_then(|rest| rest.strip_suffix(" s of its 60s deadline"))
        .unwrap_or_else(|| panic!("the lane's first line is the run's: {out:?}"));
    assert!(seconds.bytes().all(|byte| byte.is_ascii_digit()), "{line}");
    rest
}

fn assert_fails_ahead_of_the_suite(lane: &Lane, reason: &str, shown: &str) {
    let Ran { code, out, err } = &lane.ran;
    assert_eq!((*code, err.as_str()), (Some(1), ""), "{out}");
    assert_eq!(out, &format!("{shown}::error::{reason}\n"));
    assert_eq!(
        lane.read("evidence/failure.txt"),
        Some(format!("{reason}\n"))
    );
    assert_eq!(lane.read("summary.md"), Some(format!("- red: {reason}\n")));
    assert!(!lane.started(), "the lines behind the run started");
}

fn assert_fails_for(plan: &Plan<'_>, reason: &str) {
    let lane = lane(plan);
    let rest = behind_the_run_s_line(&lane.ran.out).to_owned();
    let Ran { code, err, .. } = &lane.ran;
    assert_eq!((*code, err.as_str()), (Some(1), ""), "{rest}");
    assert_eq!(rest, format!("{}::error::{reason}\n", plan.output));
    assert_eq!(
        lane.read("evidence/unheld.txt").as_deref(),
        Some(plan.output.as_str())
    );
    assert_eq!(
        lane.read("evidence/failure.txt"),
        Some(format!("{reason}\n"))
    );
    assert_eq!(lane.read("summary.md"), Some(format!("- red: {reason}\n")));
    assert!(!lane.started(), "the lines behind the run started");
}

fn unrun(case: &str, exit: i32) -> String {
    format!(
        "the case {case} did not run its body and pass once outside the hold, in a run that exited \
         {exit}; see unheld.txt in the evidence"
    )
}

fn cases() -> Vec<String> {
    let cases = listed(&lane_script());
    assert_eq!(cases.len(), 5, "{cases:?}");
    cases
}

#[test]
fn the_five_cases_run_once_with_the_body_required_and_the_lines_behind_the_run_start() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let lane = lane(&Plan::printing(green.clone()));
    let Ran { code, out, err } = &lane.ran;
    assert_eq!((*code, err.as_str()), (Some(0), ""), "{out}");
    assert_eq!(behind_the_run_s_line(out), "");
    assert_eq!(lane.read("evidence/unheld.txt"), Some(green));
    let lines: String = cases
        .iter()
        .map(|case| {
            format!(
                "- {case}, a case that mounts, ran its body outside the hold, through no runner, and \
                 passed\n"
            )
        })
        .collect();
    assert_eq!(lane.read("summary.md"), Some(lines));
    assert!(lane.started(), "the lines behind the run did not start");
    assert_eq!(lane.read("evidence/failure.txt"), None);
    for name in LISTINGS.into_iter().chain(EARLIER) {
        assert_eq!(
            lane.read(&format!("evidence/{name}")),
            Some(format!("{name} as its step left it\n"))
        );
    }
    let mut words = vec!["required\t1".to_owned(), "runners\t0".to_owned()];
    let before = [
        &format!("+{STABLE}")[..],
        "test",
        "--locked",
        "--workspace",
        "--lib",
        "--",
        "--exact",
    ];
    words.extend(before.iter().map(|word| format!("arg\t{word}")));
    words.extend(cases.iter().map(|case| format!("arg\t{case}")));
    words.push("arg\t--show-output".to_owned());
    let calls = lane
        .read("calls")
        .expect("the stand-in cargo recorded its call");
    assert_eq!(calls.lines().collect::<Vec<_>>(), words);
}

#[test]
fn the_lane_sets_the_variable_on_the_run_outside_the_hold_alone_and_places_that_run() {
    let script = lane_script();
    assert_eq!(script.matches("KESTRIKE_REQUIRE_BODY").count(), 1);
    let (_, workspace) = script
        .split_once("\nworkspace() {")
        .expect("the lane script defines workspace");
    let (workspace, _) = workspace.split_once("\n}\n").expect("workspace closes");
    assert_eq!(workspace.matches("unheld_case").count(), 1);
    assert!(workspace.contains("\n  listings --cfg ordinary\n  unheld_case\n  suite_hold\n"));
    let run = function(&script, "unheld_case");
    for word in ["HELD", "RUNNER"] {
        assert!(!run.contains(word), "unheld_case names {word}");
    }
    let at = |text: &str| {
        run.find(text)
            .unwrap_or_else(|| panic!("unheld_case holds {text}"))
    };
    assert!(at("\n  mount_cases\n") < at("listed=$(standing)"));
    assert!(at("listed=$(standing)") < at("rm -f \"$EVIDENCE/unheld.txt\"\n  deadline 60s env "));
    assert!(at("deadline 60s env ") < run.rfind("standing").expect("a second listing"));
}

#[test]
fn each_listed_case_is_a_library_test_that_mounts_and_runs_through_run_body() {
    for case in cases() {
        let (module, name) = case.rsplit_once("::").expect("a case is a path");
        let file = format!("crates/kestrike/src/{}.rs", module.replace("::", "/"));
        let source =
            fs::read_to_string(top().join(&file)).unwrap_or_else(|error| panic!("{file}: {error}"));
        let head = format!("\n#[test]\nfn {name}() {{\n    run_body(\n        \"{case}\",\n");
        assert_eq!(source.matches(&head).count(), 1, "{case}");
        assert!(
            source.contains("libc::mount(") || source.contains("mounted("),
            "{case}"
        );
    }
}

#[test]
fn a_listed_case_absent_from_the_run_fails_the_lane_with_its_name() {
    let cases = cases();
    for absent in &cases {
        let kept: Vec<String> = cases
            .iter()
            .filter(|case| *case != absent)
            .cloned()
            .collect();
        let plan = Plan::printing(output(&passing(&kept), &kept));
        assert_fails_for(&plan, &unrun(absent, 0));
    }
}

#[test]
fn a_listed_case_that_passes_under_another_name_fails_the_lane_with_the_listed_name() {
    let cases = cases();
    let mut shown = cases.clone();
    shown[1].push_str("_renamed");
    let plan = Plan::printing(output(&passing(&shown), &shown));
    assert_fails_for(&plan, &unrun(&cases[1], 0));
}

#[test]
fn a_listed_case_that_fails_for_its_skipped_body_fails_the_lane_with_its_name() {
    let cases = cases();
    let mut outcomes = passing(&cases);
    outcomes[2] = format!("{} ... FAILED", cases[2]);
    let bodies: Vec<String> = cases
        .iter()
        .filter(|case| **case != cases[2])
        .cloned()
        .collect();
    let plan = Plan {
        exit: 101,
        ..Plan::printing(output(&outcomes, &bodies))
    };
    assert_fails_for(&plan, &unrun(&cases[2], 101));
}

#[test]
fn a_listed_case_that_passes_with_no_line_of_its_body_fails_the_lane_with_its_name() {
    let cases = cases();
    let bodies: Vec<String> = cases
        .iter()
        .filter(|case| **case != cases[3])
        .cloned()
        .collect();
    let plan = Plan::printing(output(&passing(&cases), &bodies));
    assert_fails_for(&plan, &unrun(&cases[3], 0));
}

#[test]
fn a_listed_case_whose_passing_line_or_body_line_stands_twice_fails_the_lane_with_its_name() {
    let cases = cases();
    let mut outcomes = passing(&cases);
    outcomes.push(outcomes[4].clone());
    assert_fails_for(
        &Plan::printing(output(&outcomes, &cases)),
        &unrun(&cases[4], 0),
    );
    let mut bodies = cases.clone();
    bodies.push(cases[0].clone());
    assert_fails_for(
        &Plan::printing(output(&passing(&cases), &bodies)),
        &unrun(&cases[0], 0),
    );
}

#[test]
fn a_run_that_fails_behind_five_passing_cases_fails_the_lane_with_its_exit() {
    let cases = cases();
    let plan = Plan {
        exit: 101,
        ..Plan::printing(output(&passing(&cases), &cases))
    };
    let reason = "the run of the cases that mount outside the hold exited 101; see unheld.txt in the evidence";
    assert_fails_for(&plan, reason);
}

#[test]
fn a_run_that_passes_another_case_as_well_fails_the_lane_with_the_count_of_lines() {
    let cases = cases();
    let mut outcomes = passing(&cases);
    outcomes.push("bind::another::case ... ok".to_owned());
    let reason = "unheld.txt holds 11 outcome and body lines, more than one of each for each of the 5 \
                  cases that mount; see unheld.txt in the evidence";
    assert_fails_for(&Plan::printing(output(&outcomes, &cases)), reason);
}

#[test]
fn a_run_that_changes_removes_or_replaces_a_standing_file_fails_the_lane_with_five_passing_cases() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let rows = [
        ("REPLACES", "ignored.txt", "ignored.txt", Some("planted\n")),
        ("REPLACES", "pins.txt", "pins.txt", Some("planted\n")),
        (
            "REPLACES",
            "pins.txt ignored.txt",
            "ignored.txt, pins.txt",
            Some("planted\n"),
        ),
        ("REMOVES", "pins.txt", "pins.txt", None),
        ("REMOVES", "build.txt list.txt", "build.txt, list.txt", None),
        (
            "LINKS",
            "pins.txt",
            "pins.txt",
            Some("pins.txt as its step left it\n"),
        ),
    ];
    for (act, names, gone, left) in rows {
        let plan = Plan {
            act: Some((act, names)),
            ..Plan::printing(green.clone())
        };
        let mut lane = lane(&plan);
        lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
        let reason = format!(
            "the run of the cases that mount outside the hold changed, removed or replaced {gone} in the \
             evidence"
        );
        assert_fails_ahead_of_the_suite(&lane, &reason, "");
        assert_eq!(
            lane.read("evidence/unheld.txt"),
            Some(green.clone()),
            "{act} {names}"
        );
        for name in names.split(' ') {
            assert_eq!(
                lane.read(&format!("evidence/{name}")).as_deref(),
                left,
                "{act} {name}"
            );
            let linked = fs::symlink_metadata(lane.evidence().join(name))
                .is_ok_and(|entry| entry.is_symlink());
            assert_eq!(linked, act == "LINKS", "{act} {name}");
        }
    }
}

#[test]
fn a_listing_that_does_not_stand_ahead_of_the_run_fails_the_lane_ahead_of_it() {
    let cases = cases();
    let reason = "the listings are not in the evidence ahead of the run of the cases that mount outside the hold";
    for listing in LISTINGS {
        let plan = Plan {
            lacking: Some(listing),
            ..Plan::printing(output(&passing(&cases), &cases))
        };
        let lane = lane(&plan);
        assert_fails_ahead_of_the_suite(&lane, reason, "");
        assert_eq!(
            lane.read("calls"),
            None,
            "the stand-in cargo started without {listing}"
        );
        assert_eq!(lane.read("evidence/unheld.txt"), None);
    }
}

#[test]
fn an_unheld_txt_of_an_earlier_run_credits_no_case_of_this_run() {
    let cases = cases();
    let stale = output(&passing(&cases), &cases);
    let earlier = move |scratch: &Path| {
        fs::write(scratch.join("evidence/unheld.txt"), &stale)
            .expect("the earlier file is written");
    };
    let plan = Plan {
        before: Some(&earlier),
        ..Plan::printing(output(&passing(&cases[1..]), &cases[1..]))
    };
    assert_fails_for(&plan, &unrun(&cases[0], 0));
}

#[test]
fn a_link_under_the_name_unheld_txt_is_replaced_by_a_file_of_this_run() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let linked = |scratch: &Path| {
        fs::write(scratch.join("earlier.txt"), "an earlier run's lines\n")
            .expect("the target is written");
        symlink(
            scratch.join("earlier.txt"),
            scratch.join("evidence/unheld.txt"),
        )
        .expect("the link is made");
    };
    let plan = Plan {
        before: Some(&linked),
        ..Plan::printing(green.clone())
    };
    let lane = lane(&plan);
    assert_eq!(lane.ran.code, Some(0), "{}{}", lane.ran.out, lane.ran.err);
    let entry =
        fs::symlink_metadata(lane.evidence().join("unheld.txt")).expect("unheld.txt stands");
    assert!(
        entry.file_type().is_file(),
        "unheld.txt is {:?}",
        entry.file_type()
    );
    assert_eq!(lane.read("evidence/unheld.txt"), Some(green));
    assert_eq!(
        lane.read("earlier.txt").as_deref(),
        Some("an earlier run's lines\n")
    );
}

#[test]
fn a_list_that_is_not_five_test_paths_each_once_fails_the_lane_ahead_of_the_run() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let with = |last: &str| [&cases[..4], &[last.to_owned()]].concat();
    let rows = [
        (
            cases[..4].to_vec(),
            "MOUNT_CASES lists 4 cases that mount, not five".to_owned(),
        ),
        (
            [&cases[..], &["bind::another::case".to_owned()]].concat(),
            "MOUNT_CASES lists 6 cases that mount, not five".to_owned(),
        ),
        (
            with(&cases[1]),
            format!("MOUNT_CASES lists {} twice", cases[1]),
        ),
        (
            with("a case"),
            "MOUNT_CASES lists 'a case', which is no exact name of a test".to_owned(),
        ),
        (
            with("a_case"),
            "MOUNT_CASES lists 'a_case', which is no exact name of a test".to_owned(),
        ),
    ];
    for (names, reason) in rows {
        let lines: String = names.iter().map(|name| format!("  '{name}'\n")).collect();
        let plan = Plan {
            declared: Some(format!("MOUNT_CASES=(\n{lines})")),
            ..Plan::printing(green.clone())
        };
        let lane = lane(&plan);
        assert_fails_ahead_of_the_suite(&lane, &reason, "");
        assert_eq!(
            lane.read("calls"),
            None,
            "the stand-in cargo started under {names:?}"
        );
        assert_eq!(lane.read("evidence/unheld.txt"), None);
    }
}
