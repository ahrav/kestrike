//! The client case of the end-to-end benchmark's comparison, the one case of the hardware
//! profile `end-to-end`: the cases of its run over stand-in children. The run itself refuses
//! every input.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::Duration;

use crate::bind::fixture::{executable_beside, temp_base};

/// The case's inputs, each the name behind `KESTRIKE_END_TO_END_`, in the manifest's order.
const INPUTS: &str =
    "PROGRAM SETTINGS SAMPLES OWNER TOOLS WORKLOAD TARGETS SUSTAINED_BITS BASELINE DIRECTORY";

/// The shares of the case's deadline in seconds: the program's, the pair program's and the
/// comparison's. No run has measured them.
const SHARES: [u64; 3] = [1500, 180, 30];

/// What a failed run leaves: its sentence and, where the program outlived its share, the
/// program, which still runs.
struct Failed {
    said: String,
    standing: Option<Child>,
}

/// Refuses every run.
fn held(
    _inputs: &[String; 10],
    _shares: [Duration; 3],
    _relay: &mut dyn FnMut(&str),
) -> Result<(), Failed> {
    Err(Failed {
        said: "the case is not written".to_owned(),
        standing: None,
    })
}

/// The lines of a program that closed its samples file: one line for each measured phase and
/// the line of the file's digest.
const PROGRAM: &str = "statuses load {}\nstatuses steady {}\nstatuses saturation {\"503\":2}\n\
                       samples_sha256 \
                       00000000000000000000000000000000000000000000000000000000000000ee\n";

/// The stand-in workload file, whose SHA-256 the recorded baseline states.
const WORKLOAD: &str = "{\"kind\": \"io2-served\"}\n";

/// A recorded artifact of the comparison's own cases, by its name.
macro_rules! recorded {
    ($name:literal) => {
        include_str!(concat!(
            "../../../../kestrike-tools/tests/measure_compare/",
            $name
        ))
    };
}

const PASSING: &str = recorded!("passing.lines");

/// The body of a stand-in that notes its words, prints `text` and ends at `status`.
fn printing(text: &str, status: u8) -> String {
    format!("echo \"$*\" >> \"${{0%/*}}/started\"\ncat <<'END'\n{text}END\nexit {status}\n")
}

/// The body of a stand-in that notes its words and stays a minute.
const STAYING: &str = "echo \"$*\" >> \"${0%/*}/started\"\nexec sleep 60\n";

/// Shares in milliseconds that no stand-in reaches.
const WIDE: [u64; 3] = [120_000; 3];

/// One run of the case over a new scratch directory: a stand-in program of the body
/// `program`, a stand-in tools binary whose pair program and comparison are the bodies `pair`
/// and `compare` and whose comparison keeps a copy of its lines file as `compared`, the
/// recorded targets file, `baseline` as the record where one is given, `workload` as the
/// workload file and `shares` in milliseconds. It gives the directory, the run's end, the
/// lines the run relayed and the lines of the stand-ins' starts.
fn ran(
    [program, pair, compare]: [&str; 3],
    (baseline, workload): (Option<&str>, &str),
    (owner, shares): (&str, [u64; 3]),
) -> (PathBuf, Result<(), Failed>, Vec<String>, String) {
    let dir = crate::scratch::own_dir(&temp_base(), "end-to-end", 0o700);
    let tools = format!(
        "#!/bin/sh\ncase \"$2\" in\nmeasure-pair)\n{pair};;\nmeasure-compare)\n\
         cp \"$5\" \"${{0%/*}}/compared\"\n{compare};;\nesac\n"
    );
    executable_beside(
        &dir.join("program"),
        &format!("#!/bin/sh\n{program}"),
        || {},
    );
    executable_beside(&dir.join("tools"), &tools, || {});
    fs::write(dir.join("workload.json"), workload).unwrap();
    fs::write(dir.join("targets.json"), recorded!("targets.json")).unwrap();
    fs::write(dir.join("baseline.json"), baseline.unwrap_or_default()).unwrap();
    if baseline.is_none() {
        fs::remove_file(dir.join("baseline.json")).unwrap();
    }
    fs::create_dir(dir.join("files")).unwrap();
    let names = "program settings samples - tools workload.json targets.json - baseline.json files";
    let at = |name: &str| dir.join(name).display().to_string();
    let mut inputs: Vec<String> = names.split(' ').map(at).collect();
    (inputs[3], inputs[7]) = (owner.to_owned(), "3750000000".to_owned());
    let inputs: [String; 10] = inputs.try_into().expect("ten inputs");
    let mut relayed = Vec::new();
    let mut relay = |line: &str| relayed.push(line.to_owned());
    let ended = held(&inputs, shares.map(Duration::from_millis), &mut relay);
    let started = fs::read_to_string(dir.join("started")).unwrap_or_default();
    (dir, ended, relayed, started)
}

/// The sentence of a run that failed.
fn said(ended: Result<(), Failed>) -> String {
    ended.expect_err("the run fails").said
}

/// The recorded baseline with the workload file whose SHA-256 it states.
const HELD: (Option<&str>, &str) = (Some(recorded!("baseline.json")), WORKLOAD);

/// A passing run starts the program with the owner's two digests, the pair program on the
/// samples file with the digest the program printed, and the comparison on a file of the
/// pair program's lines, and relays each line of the three in its order.
#[test]
fn a_passing_run_starts_its_three_children_in_turn_and_relays_each_line() {
    let report = recorded!("passing.out");
    let (program, pair, compare) = (
        printing(PROGRAM, 0),
        printing(PASSING, 0),
        printing(report, 0),
    );
    let owner = format!("{} {}", "a".repeat(64), "b".repeat(64));
    let (dir, ended, relayed, started) = ran([&program, &pair, &compare], HELD, (&owner, WIDE));
    assert!(ended.is_ok(), "{}", said(ended));
    assert_eq!(
        relayed,
        [PROGRAM, PASSING, report]
            .concat()
            .lines()
            .collect::<Vec<_>>()
    );
    let (top, started) = (dir.display(), started.lines().collect::<Vec<_>>());
    let digest = &PROGRAM.lines().last().unwrap()["samples_sha256 ".len()..];
    let pair = format!(
        "{top}/files measure-pair lines --workload {top}/workload.json --samples {top}/samples \
         --samples-sha256 {digest} --sustained-bits-per-second 3750000000 --targets \
         {top}/targets.json --record {top}/files/measure-pair-record."
    );
    let compare = format!("{top}/files measure-compare rows --lines {top}/files/measure-lines.");
    let inputs = format!(" --baseline {top}/baseline.json --targets {top}/targets.json");
    assert_eq!(started.len(), 3, "{started:?}");
    assert_eq!(started[0], format!("measure {top}/settings {owner}"));
    assert!(started[1].starts_with(&pair), "{started:?}");
    assert!(
        started[2].starts_with(&compare) && started[2].ends_with(&inputs),
        "{started:?}"
    );
    assert_eq!(fs::read_to_string(dir.join("compared")).unwrap(), PASSING);
    fs::remove_dir_all(dir).unwrap();
}

/// A run that the comparison fails fails the case behind the report's relayed lines, by the
/// comparison's name, its status and the file of its error stream: a worse run, and the
/// passing run against a record tightened past its figures. A row of the targets file that
/// the pair program printed no line for fails the case behind the comparison by the row's
/// name, where the comparison ends at status 1 and also where one ends at status 0.
#[test]
fn a_failed_comparison_and_a_row_the_pair_program_left_out_fail_the_case_behind_the_report() {
    let short = format!("{}\n", PASSING.lines().next().unwrap());
    let failed = "measure-compare ended at exit status: 1; its error stream is ";
    let left_out = "measure-pair printed no line for [\"io2-served.hit-throughput\"]; ";
    let runs = [
        (
            recorded!("worse.lines"),
            recorded!("worse.out"),
            1,
            failed.to_owned(),
        ),
        (PASSING, recorded!("tightened.out"), 1, failed.to_owned()),
        (
            short.as_str(),
            recorded!("short.out"),
            1,
            format!("{left_out}{failed}"),
        ),
        (
            short.as_str(),
            recorded!("passing.out"),
            0,
            format!("{left_out}the comparison passed"),
        ),
    ];
    for (lines, report, status, opening) in runs {
        let (pair, compare) = (printing(lines, 0), printing(report, status));
        let bodies: [&str; 3] = [&printing(PROGRAM, 0), &pair, &compare];
        let (dir, ended, relayed, started) = ran(bodies, HELD, ("none", WIDE));
        let said = said(ended);
        assert!(said.starts_with(&opening), "{said}");
        assert_eq!(
            relayed,
            [PROGRAM, lines, report]
                .concat()
                .lines()
                .collect::<Vec<_>>()
        );
        assert_eq!(started.lines().count(), 3, "{started}");
        fs::remove_dir_all(dir).unwrap();
    }
}

/// WORKLOAD HELD: a run whose workload file has another SHA-256 than the record states, and
/// a run with no record, each fail ahead of the first child, the first with both digests.
#[test]
fn a_run_of_another_workload_or_with_no_record_fails_and_starts_no_child() {
    let (pair, compare) = (printing(PASSING, 0), printing(recorded!("passing.out"), 0));
    let bodies: [&str; 3] = [&printing(PROGRAM, 0), &pair, &compare];
    let other = (HELD.0, "{\"kind\": \"io2\"}\n");
    let (dir, ended, relayed, started) = ran(bodies, other, ("none", WIDE));
    let differ = "the workload file's SHA-256 is \
                  c8fbef0bc32b468f059b3fd688715950efebb5d5cfdcbdafe1ecb4420a36b399, and the record \
                  states 262ce707e4201d3b965dec504476678d4067674cc2aa451c4b7af2111a849f6a";
    assert_eq!(
        (said(ended).as_str(), relayed.len(), started.as_str()),
        (differ, 0, "")
    );
    fs::remove_dir_all(dir).unwrap();
    let (dir, ended, relayed, started) = ran(bodies, (None, WORKLOAD), ("none", WIDE));
    let (said, absent) = (
        said(ended),
        format!("{}/baseline.json: No such file", dir.display()),
    );
    assert!(said.starts_with(&absent), "{said}");
    assert_eq!((relayed.len(), started.as_str()), (0, ""));
    fs::remove_dir_all(dir).unwrap();
}

/// NO ERROR STREAM RELAYED: a program that ends at status 2 with a path on its error stream
/// fails the case by its name, its status and the file of its error stream, which holds the
/// sentence at mode 0600; no relayed line and no word of the failure holds the path, and no
/// later child starts. A program that ends at status 0 with its three `statuses` lines and
/// no digest line fails the case as well, ahead of the pair program.
#[test]
fn a_program_s_error_stream_reaches_no_line_of_the_case_and_a_missing_digest_line_fails_it() {
    let sentence = "the hosted client did not start: /secret/mappings";
    let noted = "echo \"$*\" >> \"${0%/*}/started\"\necho 'statuses load {}'\n";
    let program = format!("{noted}echo '{sentence}' >&2\nexit 2\n");
    let (pair, compare) = (printing(PASSING, 0), printing("", 0));
    let (dir, ended, relayed, started) = ran([&program, &pair, &compare], HELD, ("none", WIDE));
    let files = fs::read_dir(dir.join("files")).unwrap();
    let files: Vec<PathBuf> = files.map(|entry| entry.unwrap().path()).collect();
    let [file] = &files[..] else {
        panic!("the directory holds other entries than the one error stream: {files:?}");
    };
    let ended_at = "kestrike-end-to-end ended at exit status: 2; its error stream is";
    let failure = format!("{ended_at} {}", file.display());
    assert_eq!(
        (said(ended), relayed),
        (failure, vec!["statuses load {}".to_owned()])
    );
    assert_eq!(fs::read_to_string(file).unwrap(), format!("{sentence}\n"));
    let mode = std::os::unix::fs::MetadataExt::mode(&fs::metadata(file).unwrap());
    assert_eq!((mode & 0o7777, started.lines().count()), (0o600, 1));
    fs::remove_dir_all(dir).unwrap();

    let undigested = printing(&PROGRAM[..PROGRAM.find("samples").unwrap()], 0);
    let (dir, ended, relayed, started) = ran([&undigested, &pair, &compare], HELD, ("none", WIDE));
    let owed = "kestrike-end-to-end printed 3 statuses lines and 0 digest lines, where it owes \
                three and one";
    assert_eq!(
        (said(ended).as_str(), relayed.len(), started.lines().count()),
        (owed, 3, 1)
    );
    fs::remove_dir_all(dir).unwrap();
}

/// NO SIGNAL TO THE PROGRAM: a program past its share fails the case with its process number
/// and still runs, until this case ends it, and no later child starts; a tool past its share
/// fails the case with its process number and is gone.
#[test]
fn a_program_past_its_share_is_left_standing_and_a_tool_past_its_share_is_gone() {
    let (program, lines, nothing) = (printing(PROGRAM, 0), printing(PASSING, 0), printing("", 0));
    let shares = ("none", [300, 120_000, 120_000]);
    let (dir, ended, _, started) = ran([STAYING, &lines, &nothing], HELD, shares);
    let failed = ended.expect_err("the run fails");
    let mut standing = failed.standing.expect("the program is handed back");
    let numbered = format!(
        "kestrike-end-to-end, process {}, did not end inside",
        standing.id()
    );
    assert!(failed.said.starts_with(&numbered), "{}", failed.said);
    assert!(
        matches!(standing.try_wait(), Ok(None)),
        "the program still runs"
    );
    assert!(!started.contains("measure-pair"), "{started}");
    standing.kill().and_then(|()| standing.wait()).unwrap();
    fs::remove_dir_all(dir).unwrap();

    let shares = ("none", [120_000, 300, 120_000]);
    let (dir, ended, _, started) = ran([&program, STAYING, &nothing], HELD, shares);
    let failed = ended.expect_err("the run fails");
    assert!(failed.standing.is_none(), "a tool is not handed back");
    let numbered = failed.said.strip_prefix("measure-pair, process ");
    let (process, rest) = numbered
        .and_then(|rest| rest.split_once(", "))
        .expect(&failed.said);
    let killed = "did not end inside its share of 300ms and was killed, Ok(";
    assert!(rest.starts_with(killed), "{}", failed.said);
    assert!(
        !Path::new(&format!("/proc/{process}")).exists(),
        "{process} stands"
    );
    assert!(!started.contains("measure-compare"), "{started}");
    fs::remove_dir_all(dir).unwrap();
}

/// The manifest's profile gives the case a deadline above the sum of its three shares, and
/// names as the case's inputs the variables that the case reads, in their order.
#[test]
fn the_manifest_s_deadline_holds_the_three_shares_and_its_inputs_are_the_case_s() {
    let manifest = include_str!("../../../../../scripts/hardware-profiles.json");
    let manifest: serde_json::Value = serde_json::from_str(manifest).unwrap();
    let case = &manifest["profiles"]["end-to-end"]["roles"]["client"]["cases"][0];
    let id = "the_client_holds_a_measured_run_against_the_baseline";
    assert_eq!(
        case["id"],
        format!("net::host_pair_tests::end_to_end::{id}")
    );
    let (shares, deadline) = (SHARES.iter().sum::<u64>(), case["deadline"].as_u64());
    assert!(
        deadline.is_some_and(|deadline| shares < deadline),
        "{shares} and {deadline:?}"
    );
    let names = INPUTS
        .split(' ')
        .map(|name| format!("KESTRIKE_END_TO_END_{name}"));
    assert_eq!(case["inputs"], serde_json::json!(names.collect::<Vec<_>>()));
}
