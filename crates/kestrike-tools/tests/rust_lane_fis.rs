//! FIS lane cases route controller invocations through a test-supplied `scripts/tool.sh`.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use regex::Regex;

use crate::pre_push_checks::push::{top, which};
use crate::restart::{executable, shell_word};
use crate::rust_lane::fixture::{INIT, git, git_env, stop_at};
use crate::rust_lane::tool::supervising;
use crate::rust_lane::{Lane, STUB_CARGO};
use crate::rust_lane_hosts::{lane_copy, new_dir, new_file};
use crate::rust_lane_workflows::workflow::{self, HARDWARE_WORKFLOW, MARGIN_MINUTES};

const SCRIPT: &str = "scripts/rust-lane.sh";
const BUILD: &str = "    Finished `test` profile\n";
const BUILD_CALL: &str = "encoded unset +1.99.0 test --locked -p kestrike --lib --no-run";

fn step_text(job: &str, lane: &str) -> Result<String, String> {
    let lines = workflow::lines(job);
    let indentation = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let mut found = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let indent = indentation(line);
        let Some(value) = line[indent..].strip_prefix("run: ") else {
            continue;
        };
        let mut body: Vec<&str> = lines[index + 1..]
            .iter()
            .map(String::as_str)
            .take_while(|below| below.trim().is_empty() || indentation(below) > indent)
            .collect();
        while body.last().is_some_and(|last| last.trim().is_empty()) {
            body.pop();
        }
        let words: Vec<&str> = body.iter().map(|part| part.trim()).collect();
        let first = body.first().map_or(0, |first| indentation(first));
        let block = value.starts_with(['|', '>']);
        let sound = if !block && !body.is_empty() {
            Err("the run value continues on a deeper line")
        } else if block && value != ">-" {
            Err("the run block is no `>-` block")
        } else if words.iter().any(|part| part.is_empty()) {
            Err("a blank line stands inside the run block")
        } else if body.iter().any(|part| indentation(part) != first) {
            Err("a continuation line is indented other than the block's first line")
        } else if body.iter().any(|part| {
            part.trim_start_matches(' ')
                .starts_with(char::is_whitespace)
        }) {
            Err("a content line opens with whitespace behind the block's spaces")
        } else {
            Ok(())
        };
        let own = (!block).then_some(value);
        let words: Vec<&str> = own
            .into_iter()
            .chain(words)
            .filter(|part| !part.is_empty())
            .collect();
        let step = (words.join(" "), sound);
        if workflow::lane_calls(&step.0).any(|called| called == lane) {
            found.push(step);
        }
    }
    let [(text, sound)] = <[_; 1]>::try_from(found)
        .map_err(|found| format!("{} run blocks start the lane", found.len()))?;
    sound.map(|()| text).map_err(str::to_owned)
}

#[test]
fn a_fis_run_block_with_a_blank_line_or_an_uneven_continuation_is_refused() {
    let job = |run: &[&str]| {
        let head = "    steps:\n      - name: FIS qualification episodes\n";
        format!("{head}{}\n      - name: Evidence\n", run.join("\n"))
    };
    let (open, first, second) = (
        "        run: >-",
        "          exec timeout --kill-after=900s 225m",
        "          bash scripts/rust-lane.sh fis",
    );
    let folded = "exec timeout --kill-after=900s 225m bash scripts/rust-lane.sh fis";
    for sound in [
        &[open, first, second][..],
        &[open, first, second, "", "   "],
        &[&format!("        run: {folded}")],
    ] {
        assert_eq!(step_text(&job(sound), "fis"), Ok(folded.to_owned()));
    }
    let deeper = format!("  {second}");
    for (refused, refusal) in [
        (
            &[open, first, "", second][..],
            "a blank line stands inside the run block",
        ),
        (
            &[open, first, "   ", second],
            "a blank line stands inside the run block",
        ),
        (
            &[open, first, &deeper],
            "a continuation line is indented other than the block's first line",
        ),
        (
            &[open, first, &second[1..]],
            "a continuation line is indented other than the block's first line",
        ),
        (
            &[open, first, "          \tbash scripts/rust-lane.sh fis"],
            "a content line opens with whitespace behind the block's spaces",
        ),
        (
            &[open, first, "          \u{a0}bash scripts/rust-lane.sh fis"],
            "a content line opens with whitespace behind the block's spaces",
        ),
        (
            &["        run: exec timeout --kill-after=900s 225m", second],
            "the run value continues on a deeper line",
        ),
        (
            &[
                "        run: exec timeout --kill-after=900s 225m",
                "",
                "         bash scripts/rust-lane.sh fis",
            ],
            "the run value continues on a deeper line",
        ),
        (
            &[&format!("        run: {folded}"), "         true"],
            "the run value continues on a deeper line",
        ),
        (
            &["        run: |", first, second],
            "the run block is no `>-` block",
        ),
        (
            &["        run: >", first, second],
            "the run block is no `>-` block",
        ),
        (
            &[
                open,
                first,
                "          bash scripts/rust-lane.sh toolchains",
            ],
            "0 run blocks start the lane",
        ),
        (
            &[open, first, second, open, first, second],
            "2 run blocks start the lane",
        ),
    ] {
        assert_eq!(
            step_text(&job(refused), "fis"),
            Err(refusal.to_owned()),
            "{refused:?}"
        );
    }
}

#[test]
fn cancelled_fis_step_leaves_no_process() {
    let fis = Fis::new(concat!(
        "[ \"$1 $2\" != 'fis-controller --help' ] || exit 0\n",
        "trap 'echo \"$$\" >> \"$STUB_PIDS.stopped\"; sleep 1; exit 130' INT TERM\n",
        "echo 'fixture campaign started'\necho \"$$\" >> \"$STUB_PIDS\"\nwhile :; do sleep 0.1; done\n",
    ));
    let jobs = workflow::workflow_jobs(&workflow::read(HARDWARE_WORKFLOW));
    let run = step_text(jobs.get("fis"), "fis")
        .unwrap_or_else(|refusal| panic!("the FIS step: {refusal}"));
    let form =
        Regex::new(r"\Aexec timeout --kill-after=[0-9]+s [0-9]+m bash scripts/rust-lane\.sh fis\z")
            .unwrap();
    assert!(form.is_match(&run), "unsupported FIS run command: {run:?}");
    let script = fis.lane.path("step.sh");
    new_file(&script, format!("{run}\n").as_bytes());
    let mut command = fis.lane.command("env");
    command
        .current_dir(&fis.root)
        .args([
            "--default-signal=INT",
            "bash",
            "--noprofile",
            "--norc",
            "-eo",
            "pipefail",
        ])
        .arg(&script);
    git_env(&mut command);
    command
        .env("GIT_CEILING_DIRECTORIES", fis.lane.dir())
        .env("MODULE", "credit_model")
        .env("HOME", fis.lane.path("home"))
        .env("KESTRIKE_FIS_OPERATOR", fis.lane.path("operator.json"))
        .env("STUB_RUN", fis.lane.path("run"));
    let step = stop_at(&fis.lane, command, &fis.lane.path("pids"), libc::SIGINT);
    assert_eq!(step.code, Some(143), "{step:?}");
    let started = fis.lane.read("pids");
    let stopped = fis.lane.read("pids.stopped");
    assert!(
        started
            .split_whitespace()
            .all(|pid| stopped.split_whitespace().any(|line| line == pid)),
        "started: {started}; stopped: {stopped}"
    );
    assert_eq!(fis.lane.read("evidence/exit.txt"), "143\n");
    let summary = fis.lane.read("summary.md");
    assert!(
        summary.contains("### FIS: interrupted\nfixture campaign started\n"),
        "{summary}"
    );
}

#[test]
fn the_fis_lane_builds_the_library_tests_before_its_campaign() {
    let fis = Fis::new(concat!(
        "if [ \"$1 $2\" = 'fis-controller --help' ]; then\n",
        "  { printf 'help behind:\\n'; cat \"$STUB_ENV\" 2>/dev/null; } > \"$STUB_HELP\"\n",
        "  exit \"${STUB_TOOL_EXIT:-0}\"\nfi\n",
        "cp \"$STUB_ENV\" \"$STUB_AT_CAMPAIGN\" 2>/dev/null || : > \"$STUB_AT_CAMPAIGN\"\n",
        "printf '%s\\n' \"$* target=$CARGO_TARGET_DIR toolchain=$RUSTUP_TOOLCHAIN\" >> \"$STUB_AT_CAMPAIGN\"\n",
        "exit \"${STUB_CAMPAIGN_EXIT:-0}\"\n",
    ));
    let command = || {
        let mut command = fis.command(&fis.root);
        command
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env("RUSTUP_TOOLCHAIN", "unexpected-fixture-toolchain");
        for (name, file) in [
            ("STUB_ENV", "cargo-calls"),
            ("STUB_ENV_DUMP", "cargo-env"),
            ("STUB_AT_CAMPAIGN", "at-campaign"),
            ("STUB_HELP", "help"),
        ] {
            command.env(name, fis.lane.path(file));
        }
        command
    };
    let step = fis.lane.run(command());
    assert_eq!(step.code, Some(0), "{step:?}");
    let calls = fis.lane.read("at-campaign");
    assert!(calls.lines().any(|line| line == BUILD_CALL), "{calls}");
    assert!(fis.lane.read("help").lines().any(|line| line == BUILD_CALL));
    let campaign = calls
        .lines()
        .find(|line| line.starts_with("fis-controller campaign"))
        .unwrap();
    let env = fis.lane.read("cargo-env");
    let target = env
        .lines()
        .find_map(|line| line.strip_prefix("CARGO_TARGET_DIR="))
        .unwrap();
    assert!(target.ends_with("-fis"), "{target}");
    assert!(
        campaign.contains(&format!("target={target} toolchain=1.99.0")),
        "{campaign}"
    );
    for (failed, value, reason) in [
        (
            "STUB_EXIT",
            "101",
            "the kestrike library tests did not build before the campaign; see fis-build.txt",
        ),
        (
            "STUB_TOOL_EXIT",
            "127",
            "the fis-controller tool did not build before the campaign; see fis-build.txt",
        ),
        (
            "STUB_CAMPAIGN_EXIT",
            "127",
            "the fis-controller tool did not build for the campaign; see fis.txt",
        ),
        (
            "STUB_CAMPAIGN_EXIT",
            "126",
            "the fis-controller tool did not build for the campaign; see fis.txt",
        ),
    ] {
        for file in ["at-campaign", "evidence/failure.txt"] {
            match fs::remove_file(fis.lane.path(file)) {
                Ok(()) => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => panic!("{file}: {error}"),
            }
        }
        let mut command = command();
        command.env(failed, value);
        if failed == "STUB_EXIT" {
            command.env_remove("STUB_RUN");
        }
        let step = fis.lane.run(command);
        assert_eq!(step.code, Some(1), "{failed}: {step:?}");
        assert_eq!(
            fis.lane.path("at-campaign").exists(),
            failed == "STUB_CAMPAIGN_EXIT",
            "{failed}"
        );
        assert!(
            fis.lane.read("evidence/failure.txt").contains(reason),
            "{failed}: {step:?}"
        );
    }
}

#[test]
fn a_fis_host_without_an_operator_contract_is_red() {
    let fis = Fis::new("exit 99\n");
    let mut command = fis.command(&fis.root);
    command.env_remove("KESTRIKE_FIS_OPERATOR");
    let step = fis.lane.run(command);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(
        fis.lane
            .read("evidence/failure.txt")
            .contains("no operator contract")
    );
    assert!(fis.lane.read("summary.md").contains("### FIS: unrun"));
}

#[test]
fn a_fis_host_naming_no_platform_row_is_red_before_the_build() {
    for row in [None, Some("no-such-row")] {
        let fis = Fis::new(concat!(
            "[ \"$1 $2\" != 'hardware-lane platform' ] || { echo 'no platform row' >&2; exit 1; }\n",
            "exit 99\n",
        ));
        let mut command = fis.command(&fis.root);
        if let Some(row) = row {
            command.env("KESTRIKE_HARDWARE_PLATFORM", row);
        } else {
            command.env_remove("KESTRIKE_HARDWARE_PLATFORM");
        }
        let step = fis.lane.run(command);
        assert_eq!(step.code, Some(1), "{row:?}: {step:?}");
        assert!(
            fis.lane
                .read("evidence/failure.txt")
                .contains("cannot run the hardware lane: no platform row")
        );
        assert!(!fis.lane.path("evidence/fis-build.txt").exists());
    }
}

fn numbers<const N: usize>(pattern: &str, text: &str) -> [i128; N] {
    let regex = Regex::new(pattern).unwrap();
    let found = regex
        .captures(text)
        .unwrap_or_else(|| panic!("missing {pattern:?} in {text:?}"));
    let (_, words) = found.extract::<N>();
    words.map(|word| word.parse().unwrap())
}

#[test]
fn the_fis_campaign_budget_is_what_the_build_left_of_the_step() {
    let script = workflow::read(SCRIPT);
    let [step_seconds] = numbers(r"(?m)^FIS_STEP_SECONDS=(\d+)$", &script);
    let jobs = workflow::workflow_jobs(&workflow::read(HARDWARE_WORKFLOW));
    let job = jobs.get("fis");
    let [kill_after, minutes] = numbers(
        r"--kill-after=(\d+)s (\d+)m\s+bash scripts/rust-lane\.sh fis",
        job,
    );
    let [timeout] = numbers(r"timeout-minutes: (\d+)", job);
    let [grace] = numbers(r"(?m)^FIS_KILL_GRACE_SECONDS=(\d+)$", &script);
    let [toolchains_kill, toolchains] = numbers(
        r"--kill-after=(\d+)s (\d+)m\s+bash scripts/rust-lane\.sh toolchains",
        job,
    );
    assert_eq!(step_seconds, minutes.checked_mul(60).unwrap());
    let timeout = timeout.checked_mul(60).unwrap();
    assert!(timeout >= step_seconds.checked_add(kill_after).unwrap());
    assert_eq!(grace, kill_after);
    let occupied = [
        step_seconds,
        kill_after,
        toolchains_kill,
        toolchains.checked_mul(60).unwrap(),
        crate::rust_lane_workflows::revision_bound(job)
            .checked_mul(60)
            .unwrap(),
        MARGIN_MINUTES * 60,
    ]
    .into_iter()
    .try_fold(0_i128, i128::checked_add)
    .unwrap();
    assert!(timeout >= occupied);

    let date = shell_word(&which("date"));
    let fis = Fis::new(&format!(
        "[ \"$1 $2\" != 'fis-controller --help' ] || {{ sleep 2; exit 0; }}\nprintf '%s\\n' \"$*\" >> \"$STUB_AT_CAMPAIGN\"\n[ \"${{2:-}}\" != campaign ] || {date} +%s > \"$STUB_AT_CAMPAIGN.second\"\n",
    ));
    let (_, cargo) = STUB_CARGO.split_once('\n').unwrap();
    executable(
        &fis.lane.bin().join("cargo"),
        &format!("#!/usr/bin/env bash\nsleep 2\n{cargo}"),
    );
    let at = fis.lane.path("at-campaign");
    new_file(&at, b"");
    let began = i128::from(
        fs::metadata(&at)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    );
    let mut command = fis.command(&fis.root);
    command.env("STUB_AT_CAMPAIGN", &at);
    let step = fis.lane.run(command);
    assert_eq!(step.code, Some(0), "{step:?}");
    let campaign = fis.lane.read("at-campaign");
    let [budget] = numbers(r"--budget-seconds (\d+)", &campaign);
    let allowance = step_seconds.checked_sub(120).unwrap();
    assert!(
        budget <= allowance.checked_sub(4).unwrap(),
        "both builds consume two seconds: {campaign}"
    );
    let reached: i128 = fis.lane.read("at-campaign.second").trim().parse().unwrap();
    let spent = reached.checked_sub(began).unwrap();
    assert!(
        budget >= allowance.checked_sub(spent).unwrap(),
        "{campaign}"
    );
    assert!(
        campaign.contains(&format!("--kill-grace-seconds {grace}")),
        "{campaign}"
    );
}

/// The lane's `sleep` is a stand-in that writes its first argument to `STUB_LIMITS` and becomes
/// the host's `sleep`, so the file holds each limit `deadline` gave its timer, as whole seconds with
/// the suffix `s`, in the order of the starts. The stand-ins of the launcher and of Cargo sleep by a
/// bare number, which the reader leaves out, and each waits for its own timer's line before it
/// sleeps.
#[test]
fn the_platform_check_and_both_builds_share_the_builds_allowance() {
    let script = workflow::read(SCRIPT);
    let [step_seconds] = numbers(r"(?m)^FIS_STEP_SECONDS=(\d+)$", &script);
    let [least] = numbers(r"(?m)^FIS_LEAST_BUDGET_SECONDS=(\d+)$", &script);
    let allowance = step_seconds - 120 - least;
    let sleep = shell_word(&which("sleep"));
    let supervised = format!(
        "if [ \"$1\" = lane-supervise ]; then\n  printf '%s\\n' \"$2\" >> \"$STUB_LIMITS\"\n  \
         exec {} . \"$@\"\nfi\n",
        shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools")))
    );
    let timed = format!(
        "timed() {{\n  until [ \"$(grep -c 's$' \"$STUB_LIMITS\" 2>/dev/null)\" -ge \"$1\" ]; do\n    {sleep} 0.05\n  done\n}}\n"
    );
    let tool = format!(
        "{supervised}{timed}case \"$1 $2\" in\n'hardware-lane platform')\n  timed 1\n  sleep \"$STUB_PLATFORM_SECONDS\"\n  : > \"$STUB_PLATFORM_ENDED\" ;;\n'fis-controller --help') timed 3 ;;\nesac\nexit 0\n"
    );
    let (_, cargo) = STUB_CARGO.split_once('\n').unwrap();
    let slow = format!(
        "#!/usr/bin/env bash\n{timed}case \" $* \" in\n*' --no-run '*)\n  timed 2\n  sleep 2 ;;\nesac\n{cargo}"
    );
    let started = |fis: &Fis, platform: &str| {
        executable(&fis.lane.bin().join("cargo"), &slow);
        let mut command = fis.command(&fis.root);
        command
            .env("STUB_LIMITS", fis.lane.path("limits"))
            .env("STUB_PLATFORM_SECONDS", platform)
            .env("STUB_PLATFORM_ENDED", fis.lane.path("platform-ended"));
        fis.lane.run(command)
    };

    let fis = Fis::new(&tool);
    let step = started(&fis, "2");
    assert_eq!(step.code, Some(0), "{step:?}");
    assert!(fis.lane.path("platform-ended").exists());
    let limits: Vec<i128> = fis
        .lane
        .read("limits")
        .lines()
        .filter_map(|limit| limit.strip_suffix('s')?.parse().ok())
        .collect();
    let [platform, library, controller] = limits[..] else {
        panic!("the check and the two builds each run under a deadline: {limits:?}");
    };
    assert_eq!(platform, allowance);
    assert!(
        library <= allowance - 2,
        "the check took two seconds: {limits:?}"
    );
    assert!(
        controller <= library - 2,
        "the build took two seconds: {limits:?}"
    );

    let step_line = format!("FIS_STEP_SECONDS={step_seconds}\n");
    let short = format!("FIS_STEP_SECONDS={}\n", 120 + least + 2);
    let fis = Fis::with_swaps(&tool, &[(&step_line, &short)]);
    let step = started(&fis, "30");
    assert_eq!(step.code, Some(1), "{step:?}");
    assert_eq!(
        fis.lane.read("evidence/failure.txt"),
        "the platform check reached the builds' deadline of 2 s\n",
        "{step:?}"
    );
    assert!(fis.lane.read("summary.md").contains("### FIS: unrun"));
    assert!(!fis.lane.path("platform-ended").exists());
    assert!(!fis.lane.path("evidence/fis-build.txt").exists());
}

struct Fis {
    lane: Lane,
    root: PathBuf,
}

impl Fis {
    fn new(tool: &str) -> Self {
        Self::with_swaps(tool, &[])
    }

    fn with_swaps(tool: &str, swaps: &[(&str, &str)]) -> Self {
        let lane = Lane::new();
        let root = lane.path("root");
        lane_copy(&root, swaps);
        let path = Path::new("scripts/hardware-profiles.json");
        new_file(&root.join(path), &fs::read(top().join(path)).unwrap());
        let tool = if tool.contains("platform") {
            tool.to_owned()
        } else {
            format!("[ \"$1 $2\" != 'hardware-lane platform' ] || exit 0\n{tool}")
        };
        new_file(&root.join("scripts/tool.sh"), supervising(&tool).as_bytes());
        new_file(&lane.path("run"), BUILD.as_bytes());
        Self { lane, root }
    }

    fn command(&self, cwd: &Path) -> Command {
        let mut command = self.lane.lane(cwd, Path::new(SCRIPT), &["fis"]);
        git_env(&mut command);
        command
            .env("GIT_CEILING_DIRECTORIES", self.lane.dir())
            .env("HOME", self.lane.path("home"))
            .env("KESTRIKE_FIS_OPERATOR", self.lane.path("operator.json"))
            .env("STUB_RUN", self.lane.path("run"));
        command
    }
}

#[test]
fn the_fis_step_writes_only_under_the_artifacts_directory_the_cases_accept() {
    for (aliased, stray) in [(false, false), (true, false), (false, true)] {
        let missing = [(
            "--artifacts \"$EVIDENCE\" --observer",
            "--artifacts missing/first/second --observer",
        )];
        let fis = Fis::with_swaps(
            concat!(
                "[ \"$1 $2\" != 'fis-controller --help' ] || exit 0\n",
                "artifacts= previous=\nfor argument; do\n",
                "  if [ \"$previous\" = --artifacts ]; then artifacts=$argument; fi\n",
                "  previous=$argument\ndone\n",
                "artifacts=$(realpath --canonicalize-missing --relative-to=. \"$artifacts\") || exit 1\n",
                "status=$(git status --porcelain --untracked-files=all) || exit 1\n",
                "stray=\nwhile IFS= read -r line; do\n",
                "  [[ $line == '?? '* ]] || continue\n",
                "  path=${line:3}\n",
                "  [[ $path == \"$artifacts/\"* ]] || stray+=$path$'\\n'\n",
                "done <<< \"$status\" || exit 1\nstray=${stray%$'\\n'}\n",
                "echo \"stray [$stray]\"\n[ -z \"$stray\" ]\n",
            ),
            if stray { &missing } else { &[] },
        );
        for args in [&INIT[..], &["add", "."], &["commit", "-q", "-m", "lane"]] {
            git(&fis.lane, &fis.root, args);
        }
        let cwd = if aliased {
            let alias = fis.lane.path("alias");
            symlink(&fis.root, &alias).unwrap();
            alias
        } else {
            fis.root.clone()
        };
        let evidence = cwd.join("evidence");
        new_dir(&evidence);
        new_file(&evidence.join("toolchains.txt"), b"installed\n");
        let mut command = fis.command(&cwd);
        command.env("EVIDENCE", &evidence);
        let step = fis.lane.run(command);
        let log = fis.lane.read_path(&fis.root.join("evidence/fis.txt"));
        assert_eq!(step.code, Some(i32::from(stray)), "{step:?}; {log:?}");
        let expected = if stray {
            "stray [evidence/fis-build.txt\nevidence/fis.txt\nevidence/toolchains.txt]\n"
        } else {
            "stray []\n"
        };
        assert_eq!(log, expected);
    }
}
