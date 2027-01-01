use std::fs;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::python::hexdigest;
use rustix::fs::{CWD, FileType, Mode, mknodat};

use super::{Ran, Scratch, body, cases, declaration, lane_script, made, ran, ran_within, top};
use crate::pre_push_checks::push::BINARY;
use crate::rust_lane::tool::supervising;

const STABLE: &str = "1.99.0";
const LISTINGS: [&str; 3] = ["list.txt", "ignored.txt", "selection.json"];
const FUNCTIONS: [&str; 6] = [
    "deadline",
    "fail",
    "summary",
    "standing",
    "unheld_case",
    "unheld_kept",
];

const STAND_IN_CARGO: &str = r#"#!/bin/bash
{
  printf 'required\t%s\n' "${KESTRIKE_REQUIRE_BODY-unset}"
  printf 'runners\t%s\n' "$(env | grep -c '^CARGO_TARGET_.*_RUNNER=')"
  for argument in "$@"; do printf 'arg\t%s\n' "$argument"; done
} >> "$STAND_IN_CALLS"
cat "$STAND_IN_OUTPUT"
if [ -n "${STAND_IN_REPLACES-}" ]; then echo planted > "$EVIDENCE/$STAND_IN_REPLACES"; fi
exit "$STAND_IN_EXIT"
"#;

/// The stand-in launcher starts the tools binary `STAND_IN_TOOLS` names, with the lane's working
/// directory as the checkout's top.
const STAND_IN_LAUNCHER: &str = "#!/bin/bash\nexec \"$STAND_IN_TOOLS\" \"$PWD\" \"$@\"\n";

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

fn program(script: &str, declared: &str, after: &str) -> String {
    let functions: String = FUNCTIONS
        .iter()
        .map(|name| function(script, name))
        .collect();
    format!(
        "umask 002\nset -Eeuo pipefail\nSTABLE_CARGO=(cargo \"+$STABLE\")\n{declared}\nCHILD= STARTING= LAUNCHER=$PWD/scripts/tool.sh\n\
         {functions}unheld_case\n[ -z \"${{KESTRIKE_REQUIRE_BODY+set}}\" ]\necho started > \"$SUITE\"\n{after}\n\
         unheld_kept\n"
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

/// The lines of `output` that the lane's `tail -n 40` prints for a failed run.
fn tail(output: &str) -> String {
    let lines: Vec<&str> = output.split_inclusive('\n').collect();
    lines[lines.len().saturating_sub(40)..].concat()
}

struct Plan<'p> {
    declared: Option<String>,
    output: String,
    exit: i32,
    replaces: Option<&'p str>,
    before: Option<&'p dyn Fn(&Path)>,
    tools: &'p str,
    /// Shell text the program runs between the suite's marker and `unheld_kept`.
    after: &'p str,
}

impl Plan<'_> {
    fn printing(output: String) -> Self {
        Self {
            declared: None,
            output,
            exit: 0,
            replaces: None,
            before: None,
            tools: BINARY,
            after: "",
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
    let scratch = made();
    let at = |name: &str| scratch.0.join(name);
    fs::create_dir(at("bin")).expect("the stand-ins' directory is made");
    stand_in(&scratch.0, "cargo", STAND_IN_CARGO);
    fs::create_dir(at("evidence")).expect("the evidence directory is made");
    for listing in LISTINGS {
        fs::write(
            at("evidence").join(listing),
            format!("{listing} as the listings left it\n"),
        )
        .expect("a listing is written");
    }
    fs::write(at("output"), &plan.output).expect("the stand-in's output is written");
    if let Some(before) = plan.before {
        before(&scratch.0);
    }
    let declared = match &plan.declared {
        Some(declared) => declared.clone(),
        None => declaration(&script).to_owned(),
    };
    fs::create_dir(at("scripts")).expect("the scripts' directory is made");
    fs::write(at("scripts/tool.sh"), supervising(STAND_IN_LAUNCHER))
        .expect("the stand-in launcher is written");
    fs::write(at("scripts/rust-lane.sh"), format!("{declared}\n"))
        .expect("the declaration is written");
    let path = std::env::var_os("PATH").expect("the host names a PATH");
    let mut paths = vec![at("bin")];
    paths.extend(std::env::split_paths(&path));
    let mut command = Command::new("bash");
    command
        .arg("-c")
        .arg(program(&script, &declared, plan.after))
        .current_dir(&scratch.0)
        .env_remove("KESTRIKE_REQUIRE_BODY")
        .env_remove("STAND_IN_REPLACES")
        .env("PATH", std::env::join_paths(paths).expect("the paths join"))
        .env("STABLE", STABLE)
        .env("EVIDENCE", at("evidence"))
        .env("GITHUB_STEP_SUMMARY", at("summary.md"))
        .env("SUITE", at("suite"))
        .env("STAND_IN_CALLS", at("calls"))
        .env("STAND_IN_OUTPUT", at("output"))
        .env("STAND_IN_TOOLS", plan.tools)
        .env("STAND_IN_EXIT", plan.exit.to_string());
    if let Some(listing) = plan.replaces {
        command.env("STAND_IN_REPLACES", listing);
    }
    // The workspace lane starts this test executable under a Cargo runner variable of its own, so
    // the stand-in counts the runner variables `unheld_case` adds.
    for (name, _) in std::env::vars_os() {
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b"CARGO_TARGET_") && bytes.ends_with(b"_RUNNER") {
            command.env_remove(&name);
        }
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
    assert_eq!(rest, format!("{}::error::{reason}\n", tail(&plan.output)));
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

#[test]
fn the_listed_cases_run_once_with_the_body_required_and_the_lines_behind_the_run_start() {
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
    for listing in LISTINGS {
        assert_eq!(
            lane.read(&format!("evidence/{listing}")),
            Some(format!("{listing} as the listings left it\n"))
        );
    }
    let mut words = vec!["required\t1".to_owned(), "runners\t0".to_owned()];
    let before = [
        &format!("+{STABLE}")[..],
        "test",
        "--locked",
        "--workspace",
        "--lib",
        "--test",
        "tools",
        "--exclude",
        "kestrike-c",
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
    // `program` declares `STABLE_CARGO` for the case, so this holds nothing of the lane script's
    // own declaration of it.
    let quoted = format!(
        "the command's words behind `cargo`, `+$STABLE {}`, the listed names and `--show-output`",
        before[1..].join(" ")
    );
    let guide = fs::read_to_string(top().join("docs/agents/tools.md")).expect("the guide reads");
    assert_eq!(
        guide.matches(&quoted).count(),
        1,
        "the tools guide holds once: {quoted}"
    );
}

#[test]
fn the_lane_sets_the_variable_on_the_run_outside_the_hold_alone_and_places_that_run() {
    let script = lane_script();
    let sets: Vec<&str> = script
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter(|line| line.contains("KESTRIKE_REQUIRE_BODY"))
        .collect();
    assert_eq!(sets.len(), 1, "{sets:?}");
    assert!(sets[0].starts_with("  deadline 60s env KESTRIKE_REQUIRE_BODY=1 "));
    let (_, workspace) = script
        .split_once("\nworkspace() {")
        .expect("the lane script defines workspace");
    let (workspace, _) = workspace.split_once("\n}\n").expect("workspace closes");
    assert_eq!(workspace.matches("unheld_case").count(), 1);
    assert!(workspace.contains("\n  listings --cfg ordinary\n  unheld_case\n  suite_hold\n"));
    assert!(workspace.ends_with("\n  unheld_kept"), "{workspace}");
    assert_eq!(workspace.matches("unheld_kept").count(), 1);
    let run = function(&script, "unheld_case");
    for word in ["HELD", "RUNNER"] {
        assert!(!run.contains(word), "unheld_case names {word}");
    }
    let at = |text: &str| {
        run.find(text)
            .unwrap_or_else(|| panic!("unheld_case holds {text}"))
    };
    assert!(
        at("$(standing)")
            < at(
                "rm -f \"$EVIDENCE/unheld.txt\"\n  set -o noclobber\n  mask=$(umask)\n  made=$(mktemp -u \"$EVIDENCE/unheld.txt.XXXXXXXXXX\" 2> /dev/null) && [[ ! -e $made && ! -L $made ]] && {\n    umask 077\n    { exec {log}> \"$made\"; } 2> /dev/null && [ -f \"/proc/self/fd/$log\" ] && [ ! -s \"/proc/self/fd/$log\" ] && opened=1\n    umask \"$mask\"\n  }\n"
            )
    );
    assert!(
        at("ln -LT -- \"/proc/self/fd/$log\" \"$EVIDENCE/unheld.txt\" 2> /dev/null && linked=1\n")
            < at("\n  deadline 60s env ")
    );
    let behind = run.rfind("standing").expect("a second listing");
    assert!(at("deadline 60s env ") < behind);
    assert!(
        run.contains("--show-output >&\"$log\" 2>&1 {log}>&- || code=$?\n"),
        "{run}"
    );
    let tail = format!("tail -n 40 \"/proc/self/fd/$log\" || echo \"{UNREAD}\"");
    assert_eq!(run.matches(&tail).count(), 2, "{run}");
    assert_eq!(run.matches("\"$EVIDENCE/unheld.txt\"").count(), 6, "{run}");
    assert!(run.starts_with("unheld_case() {\n  local -\n"), "{run}");
    let read = "\n  gap=$(bash scripts/tool.sh lane-read unheld \"/proc/self/fd/$log\") || {\n";
    assert_eq!(run.matches("tool.sh lane-read").count(), 1, "{run}");
    assert!(behind < at(read));
    assert!(
        at(
            "\n  MOUNT_LOG_SHA256=$(sha256sum < \"/proc/self/fd/$log\" | LC_ALL=C tr '\\000' '?' && printf .) \\\n    && [[ $MOUNT_LOG_SHA256 =~ ^([0-9a-f]{64})\\ \\ -$'\\n'\\.$ ]] \\\n    || fail \""
        ) < at(read)
    );
    assert!(at("\n  MOUNT_LOG_SHA256=${BASH_REMATCH[1]}\n") < at(read));
    let kept = function(&script, "unheld_kept");
    assert!(
        kept.contains("lane-read unheld-kept \"$EVIDENCE/unheld.txt\" \"$MOUNT_LOG_SHA256\" \\\n"),
        "{kept}"
    );
    assert!(at(read) < at("\n  [ \"$code\" -eq 0 ] || {\n"));
}

#[test]
fn each_listed_case_is_a_test_that_mounts_and_prints_that_its_body_ran() {
    for case in cases() {
        let (module, name) = case.rsplit_once("::").expect("a case is a path");
        let file = source_path(module);
        let source =
            fs::read_to_string(top().join(&file)).unwrap_or_else(|error| panic!("{file}: {error}"));
        let opening = format!("\n#[test]\nfn {name}()");
        let own: Vec<&str> = source
            .split(&opening)
            .skip(1)
            .map(|behind| behind.split_once("\n}\n").map_or(behind, |(body, _)| body))
            .collect();
        assert_eq!(own.len(), 1, "{case}");
        assert!(
            source.contains("libc::mount(")
                || source.contains("mounted(")
                || source.contains("mount_code(")
                || source.contains("mount_fuse(")
                || source.contains("covered(")
                || source.contains("over_mount(")
                || source.contains("Command::new(\"mount\")"),
            "{case}"
        );
        let flat = on_one_line(own[0]);
        if module == KEPT_THREADS {
            let inline = flat.contains("if !mount_namespace() { return; }")
                && flat.contains("println!(\"body ran {id}\");");
            assert!(
                flat.contains(&format!("let id = \"{case}\";"))
                    && (inline || flat.contains("under_mounts(id, ")),
                "{case}"
            );
            continue;
        }
        if SUPERVISOR.iter().any(|(own, _)| *own == module) {
            assert!(
                flat.contains(&format!("const ID: &str = \"{case}\";"))
                    && flat.contains("in_a_mount_namespace(ID) { return; }")
                    && flat.ends_with("println!(\"body ran {ID}\");"),
                "{case}"
            );
            continue;
        }
        if TOOLS.contains(&module) {
            assert!(
                flat.contains(&format!("const ID: &str = \"{case}\";"))
                    && flat.contains(".mount_kept(")
                    && flat.contains("println!(\"body ran {ID}\");"),
                "{case}"
            );
            continue;
        }
        let reconciler = RECONCILER.contains(&module);
        let head = if reconciler {
            format!("\"{case}\";\n    if !in_a_mount_namespace(ID) {{\n        return;\n    }}\n")
        } else {
            format!("\n#[test]\nfn {name}() {{\n    run_body(\n        \"{case}\",\n")
        };
        assert_eq!(source.matches(&head).count(), 1, "{case}");
        assert_eq!(
            own[0].contains("const ID: &str =") && own[0].contains(&head),
            reconciler,
            "{case}"
        );
    }
}

fn on_one_line(text: &str) -> String {
    let joined: String = text.split("\\\n").map(str::trim_start).collect();
    joined.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn mounting(modules: &[&str], guards: &[&str]) -> Vec<String> {
    let mut mounting = Vec::new();
    for module in modules {
        let file = source_path(module);
        let source =
            fs::read_to_string(top().join(&file)).unwrap_or_else(|error| panic!("{file}: {error}"));
        let found = source
            .split("\n#[test]\nfn ")
            .skip(1)
            .filter(|test| {
                let body = test.split_once("\n}\n").map_or(*test, |(body, _)| body);
                guards.iter().any(|guard| body.contains(guard))
            })
            .filter_map(|test| test.split_once("()"))
            .map(|(name, _)| format!("{module}::{name}"));
        mounting.extend(found);
    }
    mounting.sort();
    mounting
}

fn listed_of(modules: &[&str]) -> Vec<String> {
    let mut listed: Vec<String> = cases()
        .into_iter()
        .filter(|case| {
            modules
                .iter()
                .any(|module| case.rsplit_once("::").map(|(own, _)| own) == Some(*module))
        })
        .collect();
    listed.sort();
    listed
}

#[test]
fn each_case_of_the_reconciler_s_library_that_runs_in_a_mount_namespace_is_listed() {
    let mounting = mounting(&RECONCILER, &["in_a_mount_namespace("]);
    assert_eq!(mounting.len(), 10, "{mounting:?}");
    assert_eq!(listed_of(&RECONCILER), mounting);
}

#[test]
fn each_case_of_the_supervisor_s_and_the_thread_keeper_s_library_that_mounts_in_a_namespace_is_listed()
 {
    let supervisor = SUPERVISOR.map(|(module, _)| module);
    let mounting_supervisor = mounting(&supervisor, &["in_a_mount_namespace("]);
    assert_eq!(mounting_supervisor.len(), 4, "{mounting_supervisor:?}");
    assert_eq!(listed_of(&supervisor), mounting_supervisor);
    let kept = mounting(&[KEPT_THREADS], &["mount_namespace()", "under_mounts("]);
    assert_eq!(kept.len(), 7, "{kept:?}");
    assert_eq!(listed_of(&[KEPT_THREADS]), kept);
}

const RECONCILER: [&str; 2] = ["state::tests", "status::tests"];

const KEPT_THREADS: &str = "child::tests::descriptor";

const SUPERVISOR: [(&str, &str); 2] = [
    ("store::publish_tests", "store/publish_tests"),
    ("campaign::seeds::fuzz::tests", "campaign/seeds/fuzz_tests"),
];

const TOOLS: [&str; 3] = [
    "rust_lane_fuzz",
    "rust_lane_tsan",
    "rust_lane_checkers::kani::batches",
];

#[test]
fn each_case_of_the_lane_scripts_that_runs_a_lane_over_a_mount_is_listed() {
    let mounting = mounting(&TOOLS, &[".mount_kept("]);
    assert_eq!(mounting.len(), 3, "{mounting:?}");
    assert_eq!(listed_of(&TOOLS), mounting);
}

pub(crate) fn source_path(module: &str) -> String {
    if TOOLS.contains(&module) {
        let file = module.replace("::", "/");
        return format!("crates/kestrike-tools/tests/{file}.rs");
    }
    if module == KEPT_THREADS {
        return "crates/kept-threads/src/descriptor_tests.rs".to_owned();
    }
    if let Some((_, file)) = SUPERVISOR.iter().find(|(own, _)| *own == module) {
        return format!("crates/campaign-supervisor/src/{file}.rs");
    }
    if let Some(name) = RECONCILER
        .iter()
        .find(|own| **own == module)
        .and_then(|own| own.strip_suffix("::tests"))
    {
        return format!("crates/kestrike-reconciler/src/{name}_tests.rs");
    }
    let own = module.replace("::", "/");
    if top().join(format!("crates/kestrike/src/{own}.rs")).exists() {
        return format!("crates/kestrike/src/{own}.rs");
    }
    let named = match (
        module.strip_suffix("::tests"),
        module.rsplit_once("::tests::"),
    ) {
        (Some(parent), _) => format!("{}_tests", parent.replace("::", "/")),
        (None, Some((parent, child))) => format!("{}_{child}_tests", parent.replace("::", "/")),
        (None, None) => own,
    };
    format!("crates/kestrike/src/{named}.rs")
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
fn a_run_that_fails_behind_the_listed_passing_cases_fails_the_lane_with_its_exit() {
    let cases = cases();
    let plan = Plan {
        exit: 101,
        ..Plan::printing(output(&passing(&cases), &cases))
    };
    let reason = "the run of the cases that mount outside the hold exited 101; see unheld.txt in the evidence";
    assert_fails_for(&plan, reason);
}

#[test]
fn a_run_that_changes_a_listing_fails_the_lane_with_the_listed_passing_cases() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let plan = Plan {
        replaces: Some("ignored.txt"),
        ..Plan::printing(green.clone())
    };
    let mut lane = lane(&plan);
    lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
    let reason = "the run of the cases that mount outside the hold changed, removed or replaced \
                  ignored.txt in the evidence";
    assert_fails_ahead_of_the_suite(&lane, reason, "");
    assert_eq!(lane.read("evidence/unheld.txt"), Some(green));
    assert_eq!(
        lane.read("evidence/ignored.txt").as_deref(),
        Some("planted\n")
    );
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

fn behind_the_run(gap: &str) -> String {
    format!("{gap}, in a run that exited 0; see unheld.txt in the evidence")
}

#[test]
fn a_list_that_is_not_fifty_four_test_paths_each_once_fails_the_lane_with_the_tool_s_line() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let with = |last: &str| [&cases[..53], &[last.to_owned()]].concat();
    let quoted = format!("'{}'", cases[53]);
    let rows = [
        (
            cases[..53].to_vec(),
            "MOUNT_CASE lists 53 cases that mount, not fifty-four".to_owned(),
        ),
        (
            [&cases[..], &["bind::another::case".to_owned()]].concat(),
            "MOUNT_CASE lists 55 cases that mount, not fifty-four".to_owned(),
        ),
        (
            with(&cases[1]),
            format!("MOUNT_CASE lists {} twice", cases[1]),
        ),
        (
            with("a case"),
            "scripts/rust-lane.sh names no MOUNT_CASE, the cases that mount".to_owned(),
        ),
        (
            with("a_case"),
            "MOUNT_CASE lists 'a_case', which is no exact name of a test".to_owned(),
        ),
        (
            with(&quoted),
            format!("MOUNT_CASE lists '{quoted}', which is no exact name of a test"),
        ),
    ];
    for (names, gap) in rows {
        let lines: String = names.iter().map(|name| format!("  {name}\n")).collect();
        let plan = Plan {
            declared: Some(format!("MOUNT_CASE=(\n{lines})")),
            ..Plan::printing(green.clone())
        };
        assert_fails_for(&plan, &behind_the_run(&gap));
    }
}

#[test]
fn a_tool_that_fails_with_no_line_fails_the_lane_ahead_of_the_suite() {
    let cases = cases();
    let plan = Plan {
        tools: "/bin/false",
        ..Plan::printing(output(&passing(&cases), &cases))
    };
    assert_fails_for(
        &plan,
        &behind_the_run("the tool lane-read did not read unheld.txt"),
    );
}

const UNREAD: &str = "unheld: the lane could not read the log it opened";

const REPLACED: &str = "the replaced file's line";

const REPLACE: &str = "cp -- replacement.txt \"$EVIDENCE/replacing.txt\"\n\
                       mv -f -- \"$EVIDENCE/replacing.txt\" \"$EVIDENCE/unheld.txt\"";

fn stand_in(scratch: &Path, name: &str, text: &str) {
    crate::stand_in::executable(&scratch.join("bin").join(name), text);
}

fn replacement(scratch: &Path) {
    fs::write(scratch.join("replacement.txt"), format!("{REPLACED}\n"))
        .expect("the replacement is written");
}

fn failing_tail(scratch: &Path) {
    stand_in(scratch, "tail", "#!/bin/sh\nexit 1\n");
}

/// `unread` formats the expected standard error line when `lane-read unheld-kept` fails to read
/// `unheld.txt` as a regular file.
fn unread(lane: &Lane, reason: &str) -> String {
    let name = lane.evidence().join("unheld.txt");
    format!("lane-read: {}: {reason}\n", name.display())
}

/// `other_bytes` formats the expected standard error line when `lane-read unheld-kept` reads
/// `held` from `unheld.txt` and those bytes differ from the log bytes (`read`) the lane read.
fn other_bytes(lane: &Lane, held: &str, read: &str) -> String {
    let name = lane.evidence().join("unheld.txt");
    format!(
        "lane-read: {} holds bytes of the SHA-256 {}, not {}\n",
        name.display(),
        hexdigest(held.as_bytes()),
        hexdigest(read.as_bytes())
    )
}

/// The stand-in exits with status 1 for the opened log's argument-free digest call and delegates
/// calls with arguments to `sha256sum`.
fn failing_digest(scratch: &Path) {
    stand_in(
        scratch,
        "sha256sum",
        "#!/bin/bash\n[ \"$#\" -ne 0 ] || exit 1\nPATH=${PATH#*:} exec sha256sum \"$@\"\n",
    );
}

type Setup = fn(&Path);

fn empty_digest(scratch: &Path) {
    stand_in(
        scratch,
        "sha256sum",
        "#!/bin/bash\n[ \"$#\" -ne 0 ] || exit 0\nPATH=${PATH#*:} exec sha256sum \"$@\"\n",
    );
}

#[test]
fn a_digest_read_that_fails_on_the_opened_log_ends_the_lane_with_the_run_s_exit() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let rows: [(i32, Setup); 3] = [
        (0, failing_digest),
        (101, failing_digest),
        (0, empty_digest),
    ];
    for (exit, digest) in rows {
        let plan = Plan {
            exit,
            before: Some(&digest),
            ..Plan::printing(green.clone())
        };
        let mut lane = lane(&plan);
        lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
        let reason = format!(
            "the lane could not take the digest of unheld.txt, in a run that exited {exit}; see \
             unheld.txt in the evidence"
        );
        assert_fails_ahead_of_the_suite(&lane, &reason, "");
        assert_eq!(lane.read("evidence/unheld.txt"), Some(green.clone()));
    }
}

#[test]
fn a_digest_record_that_is_not_one_line_of_64_digits_ends_the_lane_ahead_of_the_suite() {
    // A command substitution drops each NUL and every trailing line feed, so the last five rows
    // differ from the record of `sha256sum` in bytes or in exit status that the substitution's
    // text does not show: a second line feed, no line feed, a NUL ahead of the line feed and
    // behind it, and the record from a `sha256sum` that exits 1.
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let rows = [
        "printf '%s\\nextra\\n' \"$record\"",
        "printf '%s\\n%s\\n' \"$record\" \"$record\"",
        "printf '%sextra  -\\n' \"${record%  -}\"",
        "printf '%s\\n' \"${record%  -}\"",
        "printf '%s\\n' \"${record:1}\"",
        "printf '%s\\n' \"${record^^}\"",
        "printf ' %s\\n' \"$record\"",
        "printf '%s\\n\\n' \"$record\"",
        "printf '%s' \"$record\"",
        "printf '%s\\0\\n' \"$record\"",
        "printf '%s\\n\\0' \"$record\"",
        "printf '%s\\n' \"$record\"; exit 1",
    ];
    for form in rows {
        let before = move |scratch: &Path| {
            stand_in(
                scratch,
                "sha256sum",
                &format!(
                    "#!/bin/bash\n[ \"$#\" -eq 0 ] || PATH=${{PATH#*:}} exec sha256sum \"$@\"\n\
                     record=$(PATH=${{PATH#*:}} sha256sum)\n{form}\n"
                ),
            );
        };
        let plan = Plan {
            before: Some(&before),
            ..Plan::printing(green.clone())
        };
        let mut lane = lane(&plan);
        lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
        let reason = "the lane could not take the digest of unheld.txt, in a run that exited 0; \
                      see unheld.txt in the evidence";
        assert_fails_ahead_of_the_suite(&lane, reason, "");
        assert_eq!(
            lane.read("evidence/unheld.txt"),
            Some(green.clone()),
            "{form}"
        );
    }
}

#[test]
fn a_tail_that_fails_on_the_opened_log_prints_the_lane_s_line_behind_the_failed_read() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let rows = [
        (
            "/bin/false",
            0,
            behind_the_run("the tool lane-read did not read unheld.txt"),
        ),
        (
            BINARY,
            101,
            "the run of the cases that mount outside the hold exited 101; see unheld.txt in the \
             evidence"
                .to_owned(),
        ),
    ];
    for (tools, exit, reason) in rows {
        let plan = Plan {
            tools,
            exit,
            before: Some(&failing_tail),
            ..Plan::printing(green.clone())
        };
        let mut lane = lane(&plan);
        lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
        assert_fails_ahead_of_the_suite(&lane, &reason, &format!("{UNREAD}\n"));
        assert_eq!(lane.read("evidence/unheld.txt"), Some(green.clone()));
    }
}

#[test]
fn a_log_name_replaced_behind_the_open_ends_the_lane_with_none_of_the_replaced_file_s_lines() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let shown = "unheld.txt in the evidence is a link or a file this step did not create";
    let rows = [
        (REPLACE, 101),
        (REPLACE, 0),
        (
            "ln -sfn -- \"$PWD/replacement.txt\" \"$EVIDENCE/unheld.txt\"",
            101,
        ),
        (
            "mv -- \"$EVIDENCE/unheld.txt\" \"$EVIDENCE/kept.txt\"\n\
             ln -s kept.txt \"$EVIDENCE/unheld.txt\"",
            101,
        ),
    ];
    for (put, exit) in rows {
        let reason =
            format!("{shown}, in a run that exited {exit}; see unheld.txt in the evidence");
        let before = move |scratch: &Path| {
            replacement(scratch);
            stand_in(
                scratch,
                "cargo",
                &format!("#!/bin/bash\ncat \"$STAND_IN_OUTPUT\"\n{put}\nexit {exit}\n"),
            );
        };
        let plan = Plan {
            before: Some(&before),
            ..Plan::printing(green.clone())
        };
        let mut lane = lane(&plan);
        lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
        let line = format!("unheld: {shown}; the lane prints none of its lines\n");
        assert_fails_ahead_of_the_suite(&lane, &reason, &line);
    }
}

/// The stand-in tool replaces the log path before either `tail` runs.
#[test]
fn a_log_name_replaced_by_the_tool_s_read_leaves_each_tail_on_the_opened_log() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let rows = [
        (
            1,
            0,
            behind_the_run("the tool lane-read did not read unheld.txt"),
        ),
        (
            0,
            101,
            "the run of the cases that mount outside the hold exited 101; see unheld.txt in the \
             evidence"
                .to_owned(),
        ),
    ];
    for (read, exit, reason) in rows {
        let before = move |scratch: &Path| {
            replacement(scratch);
            let read = if read == 0 {
                format!("exec '{BINARY}' \"$@\"")
            } else {
                format!("exit {read}")
            };
            stand_in(
                scratch,
                "tool",
                &format!("#!/bin/bash\n{REPLACE}\n{read}\n"),
            );
        };
        let plan = Plan {
            tools: "./bin/tool",
            exit,
            before: Some(&before),
            ..Plan::printing(green.clone())
        };
        let mut lane = lane(&plan);
        lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
        assert_fails_ahead_of_the_suite(&lane, &reason, &tail(&green));
        assert_eq!(
            lane.read("evidence/unheld.txt"),
            Some(format!("{REPLACED}\n"))
        );
    }
}

#[test]
fn an_unheld_txt_the_lane_cannot_open_ends_the_lane_ahead_of_the_run() {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    if unsafe { libc::geteuid() } == 0 {
        println!("skipped: the superuser writes a directory of any mode");
        return;
    }
    let cases = cases();
    let locked = |scratch: &Path| {
        fs::set_permissions(scratch.join("evidence"), fs::Permissions::from_mode(0o500))
            .expect("the evidence directory's mode is set");
    };
    let plan = Plan {
        before: Some(&locked),
        ..Plan::printing(output(&passing(&cases), &cases))
    };
    let lane = lane(&plan);
    fs::set_permissions(lane.evidence(), fs::Permissions::from_mode(0o700))
        .expect("the evidence directory's mode is set");
    let reason = "the lane could not open unheld.txt in the evidence for the run of the cases \
                  that mount outside the hold";
    assert_eq!(lane.ran.code, Some(1), "{}{}", lane.ran.out, lane.ran.err);
    assert_eq!(lane.ran.out, format!("::error::{reason}\n"));
    assert!(!lane.ran.err.contains("unheld.txt"), "{}", lane.ran.err);
    assert_eq!(lane.read("calls"), None, "the stand-in cargo ran");
    assert_eq!(lane.read("evidence/unheld.txt"), None);
    assert!(!lane.started(), "the lines behind the run started");
}

/// A stand-in `rm` removes the name and then puts an entry at it ahead of the lane's open.
#[test]
fn an_entry_put_at_unheld_txt_behind_its_removal_is_left_as_it_stands_and_ends_the_lane() {
    let cases = cases();
    let rows = [
        "printf 'planted\\n' > \"$EVIDENCE/unheld.txt\"",
        "ln -s -- \"$PWD/outside.txt\" \"$EVIDENCE/unheld.txt\"",
        "ln -s -- \"$PWD/absent.txt\" \"$EVIDENCE/unheld.txt\"",
        "mkfifo -- \"$EVIDENCE/unheld.txt\"",
    ];
    for put in rows {
        let before = move |scratch: &Path| {
            fs::write(scratch.join("outside.txt"), "outside\n").expect("the target is written");
            stand_in(
                scratch,
                "rm",
                &format!(
                    "#!/bin/bash\nPATH=/usr/bin:/bin rm \"$@\"\n\
                     case \" $* \" in *\"/unheld.txt \"*) {put} ;; esac\n"
                ),
            );
        };
        let plan = Plan {
            before: Some(&before),
            ..Plan::printing(output(&passing(&cases), &cases))
        };
        let lane = lane(&plan);
        let reason = "the lane could not open unheld.txt in the evidence for the run of the cases \
                      that mount outside the hold";
        assert_eq!(
            lane.ran.code,
            Some(1),
            "{put}: {}{}",
            lane.ran.out,
            lane.ran.err
        );
        assert_eq!(lane.ran.out, format!("::error::{reason}\n"), "{put}");
        assert_eq!(lane.read("calls"), None, "{put}: the stand-in cargo ran");
        assert_eq!(
            lane.read("outside.txt").as_deref(),
            Some("outside\n"),
            "{put}"
        );
        assert_eq!(lane.read("absent.txt"), None, "{put}");
        if put.starts_with("printf") {
            assert_eq!(
                lane.read("evidence/unheld.txt").as_deref(),
                Some("planted\n")
            );
        }
        if put.starts_with("mkfifo") {
            let kind = fs::symlink_metadata(lane.evidence().join("unheld.txt"))
                .expect("the FIFO stands")
                .file_type();
            assert!(kind.is_fifo(), "{kind:?}");
        }
        assert!(!lane.started(), "the lines behind the run started");
    }
}

/// A run that ends with 124 leaves links at exit.txt and failure.txt and replaces the log's name.
#[test]
fn links_a_run_leaves_at_the_lane_s_records_are_replaced_and_their_targets_kept() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let before = |scratch: &Path| {
        replacement(scratch);
        for name in ["outside-exit.txt", "outside-failure.txt"] {
            fs::write(scratch.join(name), "outside\n").expect("the target is written");
        }
        stand_in(
            scratch,
            "cargo",
            &format!(
                "#!/bin/bash\ncat \"$STAND_IN_OUTPUT\"\n\
                 ln -s -- \"$PWD/outside-exit.txt\" \"$EVIDENCE/exit.txt\"\n\
                 ln -s -- \"$PWD/outside-failure.txt\" \"$EVIDENCE/failure.txt\"\n\
                 {REPLACE}\nexit 124\n"
            ),
        );
    };
    let plan = Plan {
        before: Some(&before),
        ..Plan::printing(green)
    };
    let mut lane = lane(&plan);
    lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
    let shown = "unheld.txt in the evidence is a link or a file this step did not create";
    let reason = format!("{shown}, in a run that exited 124; see unheld.txt in the evidence");
    let line = format!("unheld: {shown}; the lane prints none of its lines\n");
    assert_fails_ahead_of_the_suite(&lane, &reason, &line);
    for name in ["outside-exit.txt", "outside-failure.txt"] {
        assert_eq!(lane.read(name).as_deref(), Some("outside\n"), "{name}");
    }
    let exit = fs::symlink_metadata(lane.evidence().join("exit.txt")).expect("exit.txt stands");
    assert!(
        exit.file_type().is_file(),
        "exit.txt is {:?}",
        exit.file_type()
    );
    assert_eq!(lane.read("evidence/exit.txt").as_deref(), Some("124\n"));
}

#[test]
fn a_link_at_failure_txt_behind_the_run_is_replaced_by_the_closing_refusal() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let before = |scratch: &Path| {
        fs::write(scratch.join("outside-late.txt"), "outside\n").expect("the target is written");
    };
    let after = "ln -s -- \"$PWD/outside-late.txt\" \"$EVIDENCE/failure.txt\"\n\
                 printf 'test extra ... ok\\n' >> \"$EVIDENCE/unheld.txt\"";
    let plan = Plan {
        before: Some(&before),
        after,
        ..Plan::printing(green.clone())
    };
    let lane = lane(&plan);
    let Ran { code, out, err } = &lane.ran;
    let extended = format!("{green}test extra ... ok\n");
    let line = other_bytes(&lane, &extended, &green);
    assert_eq!((*code, err.as_str()), (Some(1), line.as_str()), "{out}");
    let reason = "unheld.txt in the evidence holds other bytes than the log the lane read for the \
                  run of the cases that mount outside the hold";
    assert_eq!(behind_the_run_s_line(out), format!("::error::{reason}\n"));
    assert!(lane.started(), "the lines behind the run did not start");
    assert_eq!(lane.read("outside-late.txt").as_deref(), Some("outside\n"));
    let status =
        fs::symlink_metadata(lane.evidence().join("failure.txt")).expect("failure.txt stands");
    assert!(status.file_type().is_file(), "{:?}", status.file_type());
    assert_eq!(
        lane.read("evidence/failure.txt"),
        Some(format!("{reason}\n"))
    );
}

#[test]
fn a_link_at_failure_txt_ahead_of_a_refusal_behind_the_run_is_replaced_and_its_target_kept() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let before = |scratch: &Path| {
        fs::write(scratch.join("outside-late.txt"), "outside\n").expect("the target is written");
    };
    let reason = "a refusal of the lane behind the run";
    let rows = [
        "ln -s -- \"$PWD/outside-late.txt\" \"$EVIDENCE/failure.txt\"",
        "ln -- \"$PWD/outside-late.txt\" \"$EVIDENCE/failure.txt\"",
        "ln -s -- \"$PWD/absent.txt\" \"$EVIDENCE/failure.txt\"",
    ];
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for put in rows {
        let after = format!("{put}\nfail '{reason}'");
        let plan = Plan {
            before: Some(&before),
            after: &after,
            ..Plan::printing(green.clone())
        };
        let lane = lane(&plan);
        let Ran { code, out, err } = &lane.ran;
        assert_eq!((*code, err.as_str()), (Some(1), ""), "{put}: {out}");
        assert_eq!(
            behind_the_run_s_line(out),
            format!("::error::{reason}\n"),
            "{put}"
        );
        let status =
            fs::symlink_metadata(lane.evidence().join("failure.txt")).expect("failure.txt stands");
        ended.push((
            put,
            lane.read("outside-late.txt"),
            lane.read("absent.txt"),
            status.file_type().is_file(),
            status.nlink(),
            lane.read("evidence/failure.txt"),
        ));
        expected.push((
            put,
            Some("outside\n".to_owned()),
            None,
            true,
            1,
            Some(format!("{reason}\n")),
        ));
    }
    assert_eq!(ended, expected);
}

/// `refusing` starts the lane script's `fail` alone, with `evidence` as `EVIDENCE`, under a limit
/// of 20 seconds, and returns `None` for a `fail` that still ran at the limit.
fn refusing(scratch: &Path, evidence: &Path, reason: &str) -> Option<Ran> {
    refusing_behind(scratch, evidence, reason, "", None)
}

/// `refusing_behind` runs `prelude` before defining `fail`, and puts `bin`, where given, ahead of
/// the inherited `PATH`.
fn refusing_behind(
    scratch: &Path,
    evidence: &Path,
    reason: &str,
    prelude: &str,
    bin: Option<&Path>,
) -> Option<Ran> {
    let program = format!(
        "umask 002\nset -Eeuo pipefail\n{prelude}{}fail \"$1\"\n",
        function(&lane_script(), "fail")
    );
    let mut command = Command::new("bash");
    command
        .args(["-c", &program, "bash", reason])
        .current_dir(scratch)
        .env("EVIDENCE", evidence)
        .env("GITHUB_STEP_SUMMARY", scratch.join("summary.md"));
    if let Some(bin) = bin {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(bin.to_path_buf()).chain(std::env::split_paths(&inherited)),
        )
        .expect("the stand-ins' directory joins the inherited PATH");
        command.env("PATH", path);
    }
    ran_within(&mut command, scratch, Duration::from_secs(20))
}

fn refusing_with_an_owned_summary(scratch: &Path, evidence: &Path, reason: &str) -> Ran {
    let prelude = "OWN_SUMMARY=$EVIDENCE/summary.md\n";
    refusing_behind(scratch, evidence, reason, prelude, None).expect("fail ended within 20 seconds")
}

#[track_caller]
fn assert_summary_line(line: Option<&str>, lead: &str, evidence: &Path) {
    let named = evidence.join("summary.md").display().to_string();
    assert!(
        line.is_some_and(|line| line.starts_with(lead) && line.contains(&named)),
        "{line:?}"
    );
}

#[test]
fn a_fifo_at_an_owned_summary_that_the_unlink_leaves_ends_fail_with_its_line_and_no_write() {
    // SAFETY: `geteuid` takes no argument and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: uid 0 unlinks an entry of a directory of mode 0500");
        return;
    }
    let scratch = made();
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let fifo = evidence.join("summary.md");
    mknodat(CWD, &fifo, FileType::Fifo, Mode::from_raw_mode(0o600), 0).expect("the FIFO is made");
    fs::set_permissions(&evidence, fs::Permissions::from_mode(0o500))
        .expect("the evidence directory loses its write bit");
    let reason = "a refusal of the lane";
    let Ran { code, out, err } = refusing_with_an_owned_summary(&scratch.0, &evidence, reason);
    fs::set_permissions(&evidence, fs::Permissions::from_mode(0o700))
        .expect("the evidence directory takes its write bit back");
    assert_eq!((code, out), (Some(1), format!("::error::{reason}\n")));
    assert_eq!(err.lines().count(), 2, "{err}");
    let lead = "rust-lane.sh: the lane could not unlink summary.md in the evidence and wrote no \
                line there: ";
    assert_summary_line(err.lines().nth(1), lead, &evidence);
    let status = fs::symlink_metadata(&fifo).expect("the FIFO stands");
    assert!(status.file_type().is_fifo(), "{:?}", status.file_type());
    assert!(!scratch.0.join("summary.md").exists(), "{err}");
}

#[test]
fn an_owned_summary_that_fail_cannot_create_ends_fail_with_its_line() {
    let scratch = made();
    let evidence = scratch.0.join("absent");
    let reason = "a refusal of the lane";
    let Ran { code, out, err } = refusing_with_an_owned_summary(&scratch.0, &evidence, reason);
    assert_eq!((code, out), (Some(1), format!("::error::{reason}\n")));
    assert_eq!(err.lines().count(), 2, "{err}");
    let lead = "rust-lane.sh: the lane could not create summary.md in the evidence for its \
                refusal: ";
    assert_summary_line(err.lines().nth(1), lead, &evidence);
    assert!(!evidence.exists(), "the evidence directory was made");
    assert!(!scratch.0.join("summary.md").exists(), "{err}");
}

pub(crate) fn entry(path: &Path) -> String {
    match fs::symlink_metadata(path) {
        Err(error) => format!("no entry ({})", error.kind()),
        Ok(status) if status.file_type().is_fifo() => "a FIFO".to_owned(),
        Ok(status) if status.file_type().is_symlink() => match fs::read_link(path) {
            Ok(target) => format!("a link to {}", target.display()),
            Err(error) => format!("a link that does not read ({})", error.kind()),
        },
        Ok(status) if status.is_file() => match fs::read_to_string(path) {
            Ok(text) => format!("a file of {} links holding {text:?}", status.nlink()),
            Err(error) => format!("a file that does not read ({})", error.kind()),
        },
        Ok(status) => format!("another entry ({:?})", status.file_type()),
    }
}

/// Under `noclobber` Bash opens a FIFO for writing, and the open of a FIFO that no reader holds
/// waits. The evidence directory's mode refuses the unlink, so the FIFO stands at the write.
/// Root unlinks in a directory of mode 0500, so the case does not apply to uid 0 and says so.
#[test]
fn a_fifo_at_failure_txt_that_the_unlink_leaves_ends_fail_with_its_line_and_no_write() {
    // SAFETY: `geteuid` takes no argument and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: uid 0 unlinks an entry of a directory of mode 0500");
        return;
    }
    let scratch = made();
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let fifo = evidence.join("failure.txt");
    mknodat(CWD, &fifo, FileType::Fifo, Mode::from_raw_mode(0o600), 0).expect("the FIFO is made");
    fs::set_permissions(&evidence, fs::Permissions::from_mode(0o500))
        .expect("the evidence directory loses its write bit");
    let reason = "a refusal of the lane";
    let ended = refusing(&scratch.0, &evidence, reason);
    fs::set_permissions(&evidence, fs::Permissions::from_mode(0o700))
        .expect("the evidence directory takes its write bit back");
    let Ran { code, out, err } = ended.expect("fail ended within 20 seconds");
    assert_eq!((code, out), (Some(1), format!("::error::{reason}\n")));
    let lead = "rust-lane.sh: the lane could not unlink failure.txt in the evidence and wrote no \
                line there: ";
    let named = fifo.display().to_string();
    assert!(err.starts_with(lead) && err.contains(&named), "{err}");
    assert_eq!(err.lines().count(), 1, "{err}");
    let status = fs::symlink_metadata(&fifo).expect("the FIFO stands");
    assert!(status.file_type().is_fifo(), "{:?}", status.file_type());
    assert_eq!(
        fs::read_to_string(scratch.0.join("summary.md")).ok(),
        Some(format!("- red: {reason}\n"))
    );
}

/// `rm -f` exits 0 for a name under an absent directory, so the create is the step that fails.
#[test]
fn a_failure_txt_that_fail_cannot_create_ends_fail_with_its_line_and_the_summary_s() {
    let scratch = made();
    let evidence = scratch.0.join("absent");
    let reason = "a refusal of the lane";
    let Ran { code, out, err } =
        refusing(&scratch.0, &evidence, reason).expect("fail ended within 20 seconds");
    assert_eq!((code, out), (Some(1), format!("::error::{reason}\n")));
    let lead = "rust-lane.sh: the lane could not create failure.txt in the evidence for its \
                refusal: ";
    let named = evidence.join("failure.txt").display().to_string();
    assert!(err.starts_with(lead) && err.contains(&named), "{err}");
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(!evidence.exists(), "the evidence directory was made");
    assert_eq!(
        fs::read_to_string(scratch.0.join("summary.md")).ok(),
        Some(format!("- red: {reason}\n"))
    );
}

/// The `command` wrapper puts the row's entry at failure.txt right after `fail`'s `rm` of that
/// name succeeds. Under `noclobber` Bash opens an existing FIFO or a link to a device, so a `fail`
/// that opens failure.txt by name blocks on the FIFO or writes its line into the null device. Each
/// row's `fail` must exit 1 with one standard error line that begins with `lead`. The evidence
/// directory must contain only the unchanged planted `failure.txt`, and `outside.txt` must retain
/// its original bytes.
#[test]
fn an_entry_put_at_failure_txt_behind_fail_s_unlink_stays_and_fail_ends_with_the_create_line() {
    let reason = "a refusal of the lane";
    let lead = "rust-lane.sh: the lane could not create failure.txt in the evidence for its \
                refusal: ";
    let rows = [
        "mkfifo -- \"$EVIDENCE/failure.txt\"",
        "ln -s -- /dev/null \"$EVIDENCE/failure.txt\"",
        "ln -s -- \"$PWD/outside.txt\" \"$EVIDENCE/failure.txt\"",
        "ln -- \"$PWD/outside.txt\" \"$EVIDENCE/failure.txt\"",
        "ln -s -- \"$PWD/absent.txt\" \"$EVIDENCE/failure.txt\"",
        "printf 'planted\\n' > \"$EVIDENCE/failure.txt\"",
    ];
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for put in rows {
        let scratch = made();
        let evidence = scratch.0.join("evidence");
        fs::create_dir(&evidence).expect("the evidence directory is made");
        let outside = scratch.0.join("outside.txt");
        fs::write(&outside, "outside\n").expect("the outside file is written");
        let prelude = format!(
            "command() {{\n  builtin command \"$@\" || return\n  \
             if [[ $# -ge 4 && $1 == -p && $2 == rm && ${{!#}} == */failure.txt ]]; then\n    \
             {put}\n  fi\n}}\n"
        );
        let ran = refusing_behind(&scratch.0, &evidence, reason, &prelude, None);
        let named = evidence.join("failure.txt");
        let stands = entry(&named);
        // A reader's open releases a writer that still waits in its open of the FIFO.
        if stands == "a FIFO" {
            drop(
                fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&named),
            );
        }
        let mut names: Vec<String> = fs::read_dir(&evidence)
            .expect("the evidence directory lists")
            .map(|name| {
                let name = name.expect("an evidence entry reads").file_name();
                name.to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        ended.push((
            put,
            ran.map(|Ran { code, out, err }| {
                (code, out, err.starts_with(lead) && err.lines().count() == 1)
            }),
            stands,
            fs::read_to_string(&outside).ok(),
            scratch.0.join("absent.txt").exists(),
            names,
            fs::read_to_string(scratch.0.join("summary.md")).ok(),
        ));
        let put_entry = match put {
            _ if put.starts_with("mkfifo") => "a FIFO".to_owned(),
            _ if put.starts_with("ln -s -- /dev/null") => "a link to /dev/null".to_owned(),
            _ if put.starts_with("ln -s -- \"$PWD/outside.txt\"") => {
                format!("a link to {}", outside.display())
            }
            _ if put.starts_with("ln -s -- \"$PWD/absent.txt\"") => {
                format!("a link to {}", scratch.0.join("absent.txt").display())
            }
            _ if put.starts_with("ln --") => "a file of 2 links holding \"outside\\n\"".to_owned(),
            _ => "a file of 1 links holding \"planted\\n\"".to_owned(),
        };
        expected.push((
            put,
            Some((Some(1), format!("::error::{reason}\n"), true)),
            put_entry,
            Some("outside\n".to_owned()),
            false,
            vec!["failure.txt".to_owned()],
            Some(format!("- red: {reason}\n")),
        ));
    }
    assert_eq!(ended, expected);
}

/// On Bash 5.1, `command -p` looks a name up in the command hash before the standard path; Bash
/// 5.2 searches the standard path. The stand-in `rm` on `PATH` appends its arguments to
/// rm-calls.txt. Invoking the stand-in by name before `fail` caches its path under `rm` in Bash's
/// command hash. If `fail` resolves `rm` to the cached stand-in, the stale `failure.txt` remains,
/// and rm-calls.txt names that file. With `owned`, `fail` owns `summary.md` in the evidence
/// directory. If `fail` resolves `rm` to the cached stand-in for `summary.md`, the stale
/// `summary.md` remains, and rm-calls.txt names that file.
fn assert_fail_unlinks_by_the_standard_path_s_rm(owned: bool) {
    let scratch = made();
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    fs::write(evidence.join("failure.txt"), "stale\n").expect("the stale record is written");
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the stand-ins' directory is made");
    stand_in(
        &scratch.0,
        "rm",
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$PWD/rm-calls.txt\"\n",
    );
    let reason = "a refusal of the lane";
    let mut prelude = "rm -f -- \"$EVIDENCE/primed\"\n".to_owned();
    if owned {
        fs::write(evidence.join("summary.md"), "- a stale line\n")
            .expect("the stale summary is written");
        prelude.push_str("OWN_SUMMARY=$EVIDENCE/summary.md\n");
    }
    let Ran { code, out, err } =
        refusing_behind(&scratch.0, &evidence, reason, &prelude, Some(&bin))
            .expect("fail ended within 20 seconds");
    assert_eq!(
        (code, out, err),
        (Some(1), format!("::error::{reason}\n"), String::new())
    );
    assert_eq!(
        fs::read_to_string(scratch.0.join("rm-calls.txt")).ok(),
        Some(format!("-f -- {}\n", evidence.join("primed").display()))
    );
    assert_eq!(
        entry(&evidence.join("failure.txt")),
        format!("a file of 1 links holding {:?}", format!("{reason}\n"))
    );
    if owned {
        assert_eq!(
            entry(&evidence.join("summary.md")),
            format!(
                "a file of 1 links holding {:?}",
                format!("- red: {reason}\n")
            )
        );
    }
}

#[test]
fn a_path_rm_the_shell_ran_by_name_ahead_of_fail_unlinks_no_failure_txt() {
    assert_fail_unlinks_by_the_standard_path_s_rm(false);
}

#[test]
fn a_path_rm_the_shell_ran_by_name_ahead_of_fail_unlinks_no_owned_summary() {
    assert_fail_unlinks_by_the_standard_path_s_rm(true);
}

/// `staging` is a `command` function for `refusing_behind`: it records in staged.txt the name
/// that `command -p mktemp` prints, runs `ahead` on that name before printing it, and runs
/// `behind` after a `command -p ln` that links failure.txt.
fn staging(ahead: &str, behind: &str) -> String {
    format!(
        "command() {{\n  if [[ $1 == -p && $2 == mktemp ]]; then\n    local staged\n    \
         staged=$(builtin command \"$@\") || return\n    printf '%s\\n' \"$staged\" > \"$PWD/staged.txt\"\n    \
         {ahead}\n    printf '%s\\n' \"$staged\"\n    return\n  fi\n  builtin command \"$@\" || return\n  \
         if [[ $1 == -p && $2 == ln && ${{!#}} == */failure.txt ]]; then\n    {behind}\n  fi\n}}\n"
    )
}

#[test]
fn an_entry_at_the_staging_name_of_failure_txt_stays_and_fail_ends_with_the_create_line() {
    let reason = "a refusal of the lane";
    let lead = "rust-lane.sh: the lane could not create failure.txt in the evidence for its \
                refusal: an entry stands at the staging name ";
    let rows = [
        "mkfifo -- \"$staged\"",
        "ln -s -- /dev/null \"$staged\"",
        "ln -s -- \"$PWD/outside.txt\" \"$staged\"",
        "ln -- \"$PWD/outside.txt\" \"$staged\"",
    ];
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for put in rows {
        let scratch = made();
        let evidence = scratch.0.join("evidence");
        fs::create_dir(&evidence).expect("the evidence directory is made");
        let outside = scratch.0.join("outside.txt");
        fs::write(&outside, "outside\n").expect("the outside file is written");
        let prelude = staging(put, ":");
        let ran = refusing_behind(&scratch.0, &evidence, reason, &prelude, None);
        let staged = fs::read_to_string(scratch.0.join("staged.txt"))
            .expect("the stand-in recorded the staging name");
        let staged = Path::new(staged.trim_end());
        let stands = entry(staged);
        if stands == "a FIFO" {
            drop(
                fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(staged),
            );
        }
        ended.push((
            put,
            ran.map(|Ran { code, out, err }| {
                (code, out, err.starts_with(lead) && err.lines().count() == 1)
            }),
            stands,
            entry(&evidence.join("failure.txt")),
            fs::read_to_string(&outside).ok(),
            fs::read_to_string(scratch.0.join("summary.md")).ok(),
        ));
        let planted = match put {
            _ if put.starts_with("mkfifo") => "a FIFO".to_owned(),
            _ if put.starts_with("ln -s -- /dev/null") => "a link to /dev/null".to_owned(),
            _ if put.starts_with("ln -s") => format!("a link to {}", outside.display()),
            _ => "a file of 2 links holding \"outside\\n\"".to_owned(),
        };
        expected.push((
            put,
            Some((Some(1), format!("::error::{reason}\n"), true)),
            planted,
            "no entry (entity not found)".to_owned(),
            Some("outside\n".to_owned()),
            Some(format!("- red: {reason}\n")),
        ));
    }
    assert_eq!(ended, expected);
}

#[test]
fn a_file_moved_onto_the_staging_name_of_failure_txt_behind_its_link_stays_as_it_stands() {
    let scratch = made();
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    fs::write(scratch.0.join("other.txt"), "another writer's file\n")
        .expect("the other file is written");
    let reason = "a refusal of the lane";
    let prelude = staging(
        ":",
        "mv -f -- \"$PWD/other.txt\" \"$(< \"$PWD/staged.txt\")\"",
    );
    let Ran { code, out, err } = refusing_behind(&scratch.0, &evidence, reason, &prelude, None)
        .expect("fail ended within 20 seconds");
    let staged = fs::read_to_string(scratch.0.join("staged.txt"))
        .expect("the stand-in recorded the staging name");
    let published = evidence.join("failure.txt");
    assert_eq!(
        (
            code,
            out,
            err,
            entry(&published),
            fs::symlink_metadata(&published)
                .ok()
                .map(|status| status.mode() & 0o7777),
            entry(Path::new(staged.trim_end())),
        ),
        (
            Some(1),
            format!("::error::{reason}\n"),
            String::new(),
            format!("a file of 1 links holding {:?}", format!("{reason}\n")),
            Some(0o600),
            "a file of 1 links holding \"another writer's file\\n\"".to_owned(),
        )
    );
}

/// The `umask` function sets a file size limit of 0 with `SIGXFSZ` ignored in the command
/// substitution of `fail`, so the write of the reason fails with `EFBIG`.
#[test]
fn a_failed_write_of_the_reason_leaves_failure_txt_in_place_and_fail_ends_with_the_create_line() {
    let scratch = made();
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let reason = "a refusal of the lane";
    let prelude = "umask() {\n  builtin umask \"$@\" && trap '' XFSZ && ulimit -f 0\n}\n";
    let Ran { code, out, err } = refusing_behind(&scratch.0, &evidence, reason, prelude, None)
        .expect("fail ended within 20 seconds");
    let lead =
        "rust-lane.sh: the lane could not create failure.txt in the evidence for its refusal: ";
    let published = evidence.join("failure.txt");
    let mut names: Vec<String> = fs::read_dir(&evidence)
        .expect("the evidence lists")
        .map(|name| {
            let name = name.expect("an evidence entry reads").file_name();
            name.to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(
        (
            code,
            out,
            err.starts_with(lead) && err.ends_with("printf: write error: File too large\n"),
            err.lines().count(),
            entry(&published),
            fs::symlink_metadata(&published)
                .ok()
                .map(|status| status.mode() & 0o7777),
            names,
            fs::read_to_string(scratch.0.join("summary.md")).ok(),
        ),
        (
            Some(1),
            format!("::error::{reason}\n"),
            true,
            1,
            "a file of 1 links holding \"\"".to_owned(),
            Some(0o600),
            vec!["failure.txt".to_owned()],
            Some(format!("- red: {reason}\n")),
        ),
        "{err}"
    );
}

/// The stand-in tool replaces the log's name and then reads the opened log with the real tool.
#[test]
fn a_log_name_replaced_during_the_read_of_a_passing_run_ends_the_lane() {
    let cases = cases();
    let before = |scratch: &Path| {
        replacement(scratch);
        stand_in(
            scratch,
            "tool",
            &format!("#!/bin/bash\n{REPLACE}\nexec '{BINARY}' \"$@\"\n"),
        );
    };
    let plan = Plan {
        tools: "./bin/tool",
        before: Some(&before),
        ..Plan::printing(output(&passing(&cases), &cases))
    };
    let mut lane = lane(&plan);
    lane.ran.out = behind_the_run_s_line(&lane.ran.out).to_owned();
    let reason = "unheld.txt in the evidence is a link or a file this step did not create, behind \
                  the read of the run's lines";
    assert_fails_ahead_of_the_suite(&lane, reason, "");
}

#[test]
fn an_opened_log_that_is_no_new_empty_file_ends_the_lane_ahead_of_the_run() {
    let cases = cases();
    let rows = [
        ("mkfifo -- \"$EVIDENCE/made\"", "a FIFO"),
        (
            "printf 'planted\\n' > \"$EVIDENCE/made\"",
            "a file of 1 links holding \"planted\\n\"",
        ),
        (
            "ln -s -- \"$PWD/outside.txt\" \"$EVIDENCE/made\"",
            "a link to outside.txt",
        ),
        (
            "ln -- \"$PWD/outside.txt\" \"$EVIDENCE/made\"",
            "a file of 2 links holding \"\"",
        ),
        (
            "ln -s -- \"$PWD/absent.txt\" \"$EVIDENCE/made\"",
            "a link to absent.txt",
        ),
    ];
    let reason = "the lane could not open unheld.txt in the evidence for the run of the cases that \
                  mount outside the hold";
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for (put, stands) in rows {
        let before = move |scratch: &Path| {
            fs::write(scratch.join("outside.txt"), "").expect("the outside file is written");
            stand_in(
                scratch,
                "mktemp",
                &format!("#!/bin/bash\n{put}\nprintf '%s\\n' \"$EVIDENCE/made\"\n"),
            );
        };
        let plan = Plan {
            before: Some(&before),
            ..Plan::printing(output(&passing(&cases), &cases))
        };
        let lane = lane(&plan);
        let top = format!("{}/", lane.scratch.0.display());
        ended.push((
            put,
            lane.ran.code,
            lane.ran.out.clone(),
            lane.read("calls").is_some(),
            entry(&lane.evidence().join("unheld.txt")).replace(&top, ""),
            entry(&lane.evidence().join("made")).replace(&top, ""),
            lane.read("outside.txt"),
            lane.read("absent.txt"),
            lane.started(),
        ));
        expected.push((
            put,
            Some(1),
            format!("::error::{reason}\n"),
            false,
            "no entry (entity not found)".to_owned(),
            stands.to_owned(),
            Some(String::new()),
            None,
            false,
        ));
    }
    assert_eq!(ended, expected);
}

#[test]
fn a_file_moved_onto_the_staging_name_of_unheld_txt_behind_its_link_stays_as_it_stands() {
    let cases = cases();
    let before = |scratch: &Path| {
        fs::write(scratch.join("other.txt"), "another writer's file\n")
            .expect("the other file is written");
        stand_in(
            scratch,
            "mktemp",
            "#!/bin/bash\nprintf '%s\\n' \"$EVIDENCE/made\"\n",
        );
        stand_in(
            scratch,
            "ln",
            "#!/bin/bash\nPATH=${PATH#*:} ln \"$@\" || exit\ncase \"${!#}\" in\n  \
             */unheld.txt) mv -f -- \"$PWD/other.txt\" \"$EVIDENCE/made\" ;;\nesac\n",
        );
    };
    let plan = Plan {
        before: Some(&before),
        ..Plan::printing(output(&passing(&cases), &cases))
    };
    let lane = lane(&plan);
    let held = lane.evidence().join("unheld.txt");
    assert_eq!(
        (
            lane.ran.code,
            lane.ran.err.as_str(),
            entry(&lane.evidence().join("made")),
            lane.read("evidence/unheld.txt").as_deref(),
            fs::symlink_metadata(&held)
                .ok()
                .map(|status| status.mode() & 0o7777),
            lane.started(),
        ),
        (
            Some(0),
            "",
            "a file of 1 links holding \"another writer's file\\n\"".to_owned(),
            Some(plan.output.as_str()),
            Some(0o600),
            true,
        ),
        "{}",
        lane.ran.out
    );
}

#[test]
fn an_unheld_txt_whose_bytes_change_behind_the_read_ends_the_lane_behind_the_suite() {
    let cases = cases();
    let green = output(&passing(&cases), &cases);
    let outcomes: String = green
        .lines()
        .filter(|line| line.starts_with("test "))
        .map(|line| format!("{line}\n"))
        .collect();
    let rows: [(&str, Result<String, &str>); 6] = [
        (
            "rm -f -- \"$EVIDENCE/unheld.txt\"\n\
             sed -n '/^test /p' \"$STAND_IN_OUTPUT\" > \"$EVIDENCE/unheld.txt\"",
            Ok(outcomes),
        ),
        (
            "printf 'test extra ... ok\\n' >> \"$EVIDENCE/unheld.txt\"",
            Ok(format!("{green}test extra ... ok\n")),
        ),
        (
            "printf 'a line the reader passes\\n' >> \"$EVIDENCE/unheld.txt\"",
            Ok(format!("{green}a line the reader passes\n")),
        ),
        (
            "rm -f -- \"$EVIDENCE/unheld.txt\"\nmkfifo -- \"$EVIDENCE/unheld.txt\"",
            Err("it is no regular file"),
        ),
        (
            "cp -- \"$EVIDENCE/unheld.txt\" \"$EVIDENCE/copy.txt\"\n\
             rm -f -- \"$EVIDENCE/unheld.txt\"\nln -s copy.txt \"$EVIDENCE/unheld.txt\"",
            Err("[Errno 40] Too many levels of symbolic links"),
        ),
        (
            "rm -f -- \"$EVIDENCE/unheld.txt\"",
            Err("[Errno 2] No such file or directory"),
        ),
    ];
    let reason = "unheld.txt in the evidence holds other bytes than the log the lane read for the \
                  run of the cases that mount outside the hold";
    for (after, held) in rows {
        let plan = Plan {
            after,
            ..Plan::printing(green.clone())
        };
        let lane = lane(&plan);
        let Ran { code, out, err } = &lane.ran;
        let line = match held {
            Ok(held) => other_bytes(&lane, &held, &green),
            Err(kind) => unread(&lane, kind),
        };
        assert_eq!(
            (*code, err.as_str()),
            (Some(1), line.as_str()),
            "{after}: {out}"
        );
        assert_eq!(
            behind_the_run_s_line(out),
            format!("::error::{reason}\n"),
            "{after}"
        );
        assert_eq!(
            lane.read("evidence/failure.txt"),
            Some(format!("{reason}\n")),
            "{after}"
        );
        let summary = lane.read("summary.md").expect("the summary is written");
        assert!(
            summary.ends_with(&format!("passed\n- red: {reason}\n")),
            "{after}: {summary}"
        );
        assert!(
            lane.started(),
            "{after}: the lines behind the run did not start"
        );
    }
}
