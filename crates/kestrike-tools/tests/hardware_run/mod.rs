//! These tests invoke the library's `run` for each hardware role in a separate process using
//! [`fixture::State`] and pass the resulting receipts to the library's `judge`.
#![cfg(target_os = "linux")]

mod fixture;
mod run_files;
mod ways_out;

use std::fs;
use std::path::{Path, PathBuf};

use fixture::{FUNCTION, ROW, State, at, parsed, text};
use kestrike_tools::fis_controller::MAPPINGS_BYTES;
use kestrike_tools::json::{Object, Value};
use kestrike_tools::python::hexdigest;

use crate::process_support::marker;

const CYCLE: &str = "storage::device::spdk::hardware_tests::warm_cycle::";
const RESET: &str = "a_controller_reset_after_a_quiesced_close_keeps_the_retained_set_warm";
const KILLED: &str = "a_killed_owner_keeps_the_retained_set_warm_for_its_restart";
const RETAINED: &str = "retained S 23/23 bytes 1012 omitted 1 installed 23 covered-miss true reserved 41 overlapping 0";
const EVIDENCE: &str = "KESTRIKE_ABRUPT_DEATH_EVIDENCE";
const PENDING: &str = "the profile's disposition on platform row x86_64-nitro-ebs is pending";

struct Package {
    profile: &'static str,
    case: String,
    fault: &'static str,
    witness: &'static str,
}

fn packages() -> [Package; 2] {
    [
        Package {
            profile: "cr1-controller-reset",
            case: format!("{CYCLE}{RESET}"),
            fault: "controller-reset cc 0x460000 csts 0x0 after captured slot 0",
            witness: "observe: controller-reset cc ",
        },
        Package {
            profile: "pk1-process-kill",
            case: format!("{CYCLE}{KILLED}"),
            fault: "process-kill signal 9 pid 7 after captured slot 0",
            witness: "observe: process-kill signal 9 ",
        },
    ]
}

fn package_lines() -> [String; 2] {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/recovery-package-lines.json");
    let lines = parsed(&fs::read_to_string(fixture).expect("the package lines read"));
    ["residual", "persisted"].map(|name| match lines.get(name) {
        Some(Value::String(line)) => line.to_string(),
        other => panic!("the fixture's {name} is a text, not {other:?}"),
    })
}

fn member(object: &Object, name: &str) -> Value {
    object.get(name).cloned().unwrap_or(Value::Null)
}

fn first_case(section: &Object) -> Object {
    match section.get("cases") {
        Some(Value::Array(cases)) => match cases.first() {
            Some(Value::Object(case)) => case.clone(),
            other => panic!("the section's first case is an object, not {other:?}"),
        },
        other => panic!("the section holds its cases, not {other:?}"),
    }
}

fn evidenced(state: &mut State) {
    fs::write(state.at("evidence.json"), "{}").expect("the evidence is written");
    let path = state.at("evidence.json");
    let path = path
        .to_str()
        .expect("the evidence path is UTF-8")
        .to_owned();
    state.environment.push((EVIDENCE.to_owned(), path));
}

/// The committed manifest holds both warm-cycle packages pending on every row, so a supported row
/// and a run that prints every witness leave each Inconclusive. Under `runs` each earns credit only
/// with every declared witness printed: a missing fault witness or one member short of the
/// retained set leaves that witness missing, and the process-kill package is unrun without the
/// abrupt-death evidence. The judge refuses a credited receipt once the profile is pending again
/// or the row is unsupported. Every run takes the observer directory of the default place, where
/// the judge reads each credited case's exit event.
#[test]
fn the_reset_and_kill_packages_credit_only_the_whole_retained_set_under_a_supported_row() {
    let mut state = State::new();
    evidenced(&mut state);
    let observer = state.observer();
    let observed = ["--observer", observer.as_str()];
    let [residual, persisted] = package_lines();
    let whole = |fault: &'static str| [fault, RETAINED, residual.as_str(), persisted.as_str()];
    for package in packages() {
        state.plan(&package.case, &whole(package.fault));
        let ran = state.lane(package.profile, &observed);
        assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
        let failure = format!("Inconclusive: {PENDING}");
        assert_eq!(member(&ran.section(), "first_failure"), text(&failure));
    }
    let mut receipts: Vec<(&'static str, PathBuf)> = Vec::new();
    for package in packages() {
        state.disposition(package.profile, "runs");
    }
    for package in packages() {
        state.plan(&package.case, &whole(package.fault));
        let ran = state.lane(package.profile, &observed);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let receipt = ran.receipt_path();
        let (code, line) = state.judge(package.profile, &[&receipt]);
        let credited = format!("{}: credited on platform row {ROW}\n", package.profile);
        assert_eq!((code, line), (0, credited));
        receipts.push((package.profile, receipt));
    }
    let short = RETAINED.replace("23/23", "22/23");
    for package in packages() {
        let unfaulted = [RETAINED, residual.as_str(), persisted.as_str()];
        let one_short = [
            package.fault,
            short.as_str(),
            residual.as_str(),
            persisted.as_str(),
        ];
        for (observe, missing) in [
            (&unfaulted[..], package.witness),
            (&one_short[..], "observe: retained S 23/23 "),
        ] {
            state.plan(&package.case, observe);
            let ran = state.lane(package.profile, &observed);
            assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
            let case = first_case(&ran.section());
            assert_eq!(
                member(&case, "missing_witnesses"),
                Value::Array(vec![text(missing)])
            );
        }
    }
    state.environment.retain(|(name, _)| name != EVIDENCE);
    let [_, killed] = packages();
    state.plan(&killed.case, &whole(killed.fault));
    let ran = state.lane(killed.profile, &observed);
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    let Value::String(failure) = member(&ran.section(), "first_failure") else {
        panic!("the run records its first failure: {}", ran.out);
    };
    let unrun = format!("unrun: no abrupt-death evidence named by {EVIDENCE}");
    assert!(failure.to_string().contains(&unrun), "{failure}");
    for (profile, receipt) in &receipts {
        state.disposition(profile, "pending");
        let (code, line) = state.judge(profile, &[receipt]);
        assert_ne!(code, 0, "{line}");
        assert!(line.contains(PENDING), "{line}");
        state.disposition(profile, "runs");
    }
    at(at(&mut state.manifest, "platforms"), ROW).insert("supported", Value::Bool(false));
    for (profile, receipt) in &receipts {
        let (code, line) = state.judge(profile, &[receipt]);
        assert_ne!(code, 0, "{line}");
        assert!(
            line.contains(&format!("platform row unsupported: {ROW}")),
            "{line}"
        );
    }
}

fn names(object: &Object) -> Vec<String> {
    let mut names: Vec<String> = object.iter().map(|(name, _)| name.to_string()).collect();
    names.sort();
    names
}

fn sorted(names: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
    names.sort();
    names
}

fn integer(value: u64) -> Value {
    Value::Integer(value.into())
}

fn case_of_the_credited_role(section: &Object, id: &str, root: &str) {
    let case = first_case(section);
    let command = [
        &format!("{root}/kestrike-stand-in"),
        "--exact",
        id,
        "--test-threads=1",
        "--ignored",
        "--nocapture",
    ];
    let inputs = parsed(&format!(r#"{{"KESTRIKE_MAPPINGS":"{root}/mappings"}}"#));
    for (name, value) in [
        ("id", text(id)),
        ("expected", integer(1)),
        ("listed", integer(1)),
        ("ignored", integer(1)),
        ("executed", integer(1)),
        ("exit", integer(0)),
        ("registry_cause", text("hardware")),
        ("missing_witnesses", Value::Array(Vec::new())),
        ("closed", Value::Null),
        ("inputs", Value::Object(inputs)),
        ("command", Value::Array(command.map(text).to_vec())),
    ] {
        assert_eq!(member(&case, name), value, "{name}");
    }
    let Value::Object(mappings) = member(&case, "mappings") else {
        panic!("the case records its mappings file: {case:?}");
    };
    assert_eq!(
        member(&mappings, "functions"),
        Value::Array(vec![text(FUNCTION)])
    );
    let bytes = fs::read(format!("{root}/mappings")).expect("the mappings file reads");
    assert_eq!(member(&mappings, "sha256"), text(&hexdigest(&bytes)));
    assert_eq!(member(&case, "mappings_after"), member(&mappings, "sha256"));
    let Value::Array(observed) = member(&case, "observed") else {
        panic!("the case records its observations: {case:?}");
    };
    assert_eq!(observed.len(), 4);
    for event in ["start", "end"] {
        assert!(matches!(member(&case, event), Value::Object(_)), "{event}");
    }
}

#[test]
fn a_credited_role_exits_0_and_its_receipt_records_the_tree_the_host_the_build_and_the_case() {
    let (mut state, reset, root) = reset_role();
    let observer = format!("{root}/observer");
    let ran = state.lane(
        reset.profile,
        &["--observer", &observer, "--run-id", "ci-7"],
    );
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let verdict = format!("{}/owner: credited on platform row {ROW}\n", reset.profile);
    assert_eq!(ran.out, verdict);
    let receipt =
        format!("{root}/artifacts/ci-7-1-hardware-cr1-controller-reset-owner/receipt.json");
    assert_eq!(ran.err, format!("receipt: {receipt}\n"));
    let whole = parsed(&fs::read_to_string(&receipt).expect("the receipt reads"));
    assert_eq!(names(&whole), ["envelope", "hardware"]);
    let envelope = parsed(r#"{"section":"hardware","version":1}"#);
    assert_eq!(member(&whole, "envelope"), Value::Object(envelope));
    let section = ran.section();
    let members = [
        "artifacts",
        "attempts_allowed",
        "build_environment",
        "cases",
        "credited",
        "dependencies",
        "dirty",
        "environment_file",
        "episode",
        "executable",
        "first_failure",
        "host",
        "manifest_sha256",
        "platform",
        "profile",
        "retries",
        "revision",
        "role",
        "toolchain",
        "untracked",
    ];
    assert_eq!(names(&section), sorted(&members));
    let manifest = fs::read(state.at("manifest.json")).expect("the manifest reads");
    let stand_in = fs::read(state.at("kestrike-stand-in")).expect("the stand-in reads");
    let executable = parsed(&format!(
        r#"{{"path":"{root}/kestrike-stand-in","sha256":"{}"}}"#,
        hexdigest(&stand_in)
    ));
    let toolchain =
        parsed(r#"{"cargo":"cargo 1.99.0 (stand-in)","rustc":"rustc 1.99.0 (stand-in)"}"#);
    for (name, value) in [
        ("profile", text(reset.profile)),
        ("role", text("owner")),
        ("episode", text("e7")),
        ("attempts_allowed", integer(1)),
        ("retries", integer(0)),
        ("first_failure", Value::Null),
        ("credited", Value::Bool(true)),
        ("environment_file", Value::Null),
        ("manifest_sha256", text(&hexdigest(&manifest))),
        ("revision", text(&state.revision)),
        ("dirty", Value::Bool(false)),
        ("untracked", Value::Array(Vec::new())),
        ("artifacts", text("../artifacts")),
        ("build_environment", Value::Object(Object::new())),
        ("toolchain", Value::Object(toolchain)),
        ("dependencies", Value::Array(vec![text("kestrike 0.1.0")])),
        ("executable", Value::Object(executable)),
    ] {
        assert_eq!(member(&section, name), value, "{name}");
    }
    let Value::Object(platform) = member(&section, "platform") else {
        panic!("the section records its platform row");
    };
    assert_eq!(member(&platform, "row"), text(ROW));
    assert_eq!(member(&platform, "supported"), Value::Bool(true));
    let Value::Object(host) = member(&section, "host") else {
        panic!("the section records its host");
    };
    assert_eq!(member(&host, "machine"), text("x86_64"));
    let devices = parsed(&format!(r#"{{"{FUNCTION}":"0x1d0f:0x8061"}}"#));
    assert_eq!(member(&host, "devices"), Value::Object(devices));
    case_of_the_credited_role(&section, &reset.case, &root);
    let log = fs::read_to_string(format!("{observer}/e7.jsonl")).expect("the observer log reads");
    let events: Vec<Object> = log.lines().map(parsed).collect();
    let kinds: Vec<Value> = events.iter().map(|event| member(event, "kind")).collect();
    let wanted = [
        "start", "observed", "observed", "observed", "observed", "exit", "end",
    ];
    assert_eq!(kinds, wanted.map(text));
    assert_eq!(member(&events[6], "status"), integer(0));
}

fn fixture_line(name: &str) -> String {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/recovery-package-lines.json");
    let lines = parsed(&fs::read_to_string(fixture).expect("the package lines read"));
    match lines.get(name) {
        Some(Value::String(line)) => line.to_string(),
        other => panic!("the fixture's {name} is a text, not {other:?}"),
    }
}

fn package_campaign(state: &mut State, name: &str) -> String {
    let manifest = fs::read(state.manifest_path()).expect("the manifest reads");
    let seed = format!("{}/{name}/{}", hexdigest(&manifest), state.revision);
    format!("package-{}", &hexdigest(seed.as_bytes())[..16])
}

fn package_judged(state: &mut State, campaign: &Object) -> Object {
    let manifest = state.manifest_path();
    let written = state.at("campaign.json");
    let receipt = state.at("package-receipt.json");
    let _ = fs::remove_file(&receipt);
    let text = kestrike_tools::json::text(&Value::Object(campaign.clone()));
    fs::write(&written, text).expect("the campaign is written");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kestrike-tools"))
        .arg(env!("CARGO_MANIFEST_DIR"))
        .args(["recovery-packages", "judge", "--manifest"])
        .arg(&manifest)
        .arg("--campaign")
        .arg(&written)
        .arg("--output")
        .arg(&receipt)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the package judge starts");
    let shown = String::from_utf8_lossy(&output.stdout).into_owned();
    let said = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        (output.status.code(), said.as_str()),
        (Some(1), ""),
        "{shown}"
    );
    parsed(&fs::read_to_string(&receipt).expect("the package receipt reads"))
}

/// The package judge reads a receipt the lane wrote: under the committed pending disposition the
/// repeat is missing with the lane's reason, and under `runs` the repeat is admitted and retention,
/// progress and residuals pass from the receipt's lines.
#[test]
fn the_package_judge_reads_the_receipts_the_lane_writes() {
    let mut state = State::new();
    evidenced(&mut state);
    let observer = state.at("observer");
    let observer = observer.to_str().expect("UTF-8").to_owned();
    let mappings = format!("format=4\nnvme.volume=vol-0pkg\nnvme.bdf={FUNCTION}\n");
    fs::write(state.at("mappings"), mappings).expect("the mappings are written");
    for (name, package, fault) in [
        ("CR-1", &packages()[0], "controller-reset"),
        ("PK-1", &packages()[1], "process-kill"),
    ] {
        let lines = [fault, "retained", "residual", "persisted"].map(fixture_line);
        let observe: Vec<&str> = lines.iter().map(String::as_str).collect();
        state.disposition(package.profile, "pending");
        let campaign = package_campaign(&mut state, name);
        let episode = format!("{campaign}-{name}-r1");
        state.plan(&package.case, &observe);
        let words = [
            "--episode",
            episode.as_str(),
            "--observer",
            observer.as_str(),
        ];
        let ran = state.lane(package.profile, &words);
        assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
        let receipt = ran.receipt_path();
        let run = |campaign: &str, receipt: &Path, revision: &str| {
            parsed(&format!(
                r#"{{"campaign":"{campaign}","package":"{name}","revision":"{revision}",
                "runs":[{{"repeat":1,"receipt":"{}"}}],
                "stopped":{{"repeat":1,"reason":"a repeat the lane leaves uncredited"}}}}"#,
                receipt.display()
            ))
        };
        let revision = state.revision.clone();
        let held = package_judged(&mut state, &run(&campaign, &receipt, &revision));
        assert_eq!(member(&held, "verdict"), text("inconclusive"));
        let Value::Array(repeats) = member(&held, "repeats") else {
            panic!("the receipt holds its repeats: {held:?}");
        };
        let Some(Value::Object(repeat)) = repeats.first() else {
            panic!("the receipt holds one repeat: {held:?}");
        };
        let missing = format!("{:?}", member(repeat, "missing"));
        assert!(missing.contains(PENDING), "{missing}");
        state.disposition(package.profile, "runs");
        let campaign = package_campaign(&mut state, name);
        let episode = format!("{campaign}-{name}-r1");
        let retained = lines[1].replace(" episode e", &format!(" episode {episode}"));
        state.plan(
            &package.case,
            &[observe[0], retained.as_str(), observe[2], observe[3]],
        );
        let words = [
            "--episode",
            episode.as_str(),
            "--observer",
            observer.as_str(),
        ];
        let ran = state.lane(package.profile, &words);
        assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
        let receipt = ran.receipt_path();
        let mut admitted = run(&campaign, &receipt, &revision);
        admitted.remove("stopped");
        let safety = parsed(&format!(
            r#"{{"tag":{{"key":"kestrike-campaign","value":"{campaign}"}},"owner":"qualification",
            "budget_usd":10,"deadline":"2031-01-01T00:00:00Z","teardown_on_failure":true,
            "preexisting":[],"resources":[],"teardown":[],"standing":["i-stand-in","vol-0pkg"],"residue":[]}}"#
        ));
        admitted.insert("safety", Value::Object(safety));
        let judged = package_judged(&mut state, &admitted);
        assert_eq!(
            member(&judged, "reasons"),
            Value::Array(Vec::new()),
            "{judged:?}"
        );
        let verdicts = parsed(
            r#"{"containment":"inconclusive","progress":"pass","residuals":"pass","retention":"pass",
            "safety":"pass"}"#,
        );
        assert_eq!(member(&judged, "verdicts"), Value::Object(verdicts));
        assert_eq!(member(&judged, "verdict"), text("inconclusive"));
    }
}

/// `reset_role` gives a state whose stand-in passes the reset package's case with every witness,
/// under the disposition `runs`, with that package and the state's path as text.
fn reset_role() -> (State, Package, String) {
    let mut state = State::new();
    let [reset, _] = packages();
    state.disposition(reset.profile, "runs");
    let [residual, persisted] = package_lines();
    state.plan(&reset.case, &[reset.fault, RETAINED, &residual, &persisted]);
    let root = state.path.to_str().expect("the scratch path is UTF-8");
    let root = root.to_owned();
    (state, reset, root)
}

/// `shown` is `path` as the lane prints a path in a sentence.
fn shown(path: &Path) -> String {
    kestrike_tools::text::Text::from_os(path.as_os_str()).repr()
}

/// `past_the_limit` is one byte more than the mappings format's byte limit. It panics, which fails
/// the calling case alone, where the soft file size limit of the test process admits no file of
/// that length. The lane and the stand-in a case starts inherit that limit, and a file extended
/// past it raises SIGXFSZ, whose default action ends the extending process.
fn past_the_limit() -> u64 {
    let past = u64::try_from(MAPPINGS_BYTES).expect("the limit fits 64 bits") + 1;
    crate::pre_push_checks::file_size::soft_file_size_at_least(past);
    past
}

/// The control runs the role over the state's own mappings file: the role is credited and the
/// stand-in's run of the case writes its mark. With the file's length set one byte past the
/// format's byte limit, the added bytes reading as zeros and none of them written, the lane
/// leaves the case unstarted: the stand-in writes no mark, the role's first failure names the file
/// and the cause, and the case records a null mappings and no command, no start and no exit. The
/// same holds where the case names no input and the path comes from its role's environment alone.
/// The lane lists the case through the stand-in ahead of its read of the file, so the mark tells
/// a run of the case from a listing. The lane gives a run its word ahead of the preparation of
/// its first case and not where a case starts, so the run directory of each unstarted case
/// holds the file `invocation` beside the receipt. The case reads the file through the bounded
/// reader of a regular file and holds it to one line of text within the judge's 128 bytes,
/// with no carriage return. The stand-in's first listing of a run writes down each file of a
/// run's word that stands under the artifacts directory then, with the bytes it holds, and the
/// case holds the run's
/// own file to that record, for the control's run and for each unstarted case: a lane that
/// writes the word behind a case's two listings and ahead of its read of the mappings file
/// leaves the file at the run's end and not at its first listing, and one that makes the file
/// ahead of the listing and writes the word into it behind it leaves no word in that record.
#[test]
fn an_oversized_mappings_file_ahead_of_a_case_leaves_the_case_unstarted_and_the_stand_in_not_run() {
    let past = past_the_limit();
    let (mut state, reset, root) = reset_role();
    let mark = state.at("ran");
    // The stand-in's first listing of a run writes down each file of a run's word that stands
    // under the artifacts directory then: the file's path on a line, and its bytes behind it.
    let listed = state.at("listed");
    let stand_in = state.at("kestrike-stand-in");
    let lists = "if [ \"$1\" = --list ]; then\n";
    let records = format!(
        "{lists}    [ -e '{root}/listed' ] ||\n        for word in '{root}'/artifacts/*/invocation; do\n            [ -f \"$word\" ] && echo \"$word\" && /usr/bin/cat \"$word\"\n        done > '{root}/listed' 2> /dev/null\n"
    );
    let stands = fs::read_to_string(&stand_in).expect("the stand-in reads");
    assert!(
        stands.contains(lists),
        "the stand-in lists a case: {stands}"
    );
    crate::restart::executable(&stand_in, &stands.replacen(lists, &records, 1));
    let worded = |ran: &fixture::Lane, named_by: &str| {
        let receipt = ran.receipt_path();
        let run = receipt.parent().expect("the receipt stands in a directory");
        let held = marker(&run.join("invocation"));
        let held = held.unwrap_or_else(|error| panic!("{named_by}: the run's word: {error}"));
        let word = String::from_utf8(held).expect("the run's word is text");
        let line = word.strip_suffix('\n').filter(|line| !line.is_empty());
        assert!(
            line.is_some_and(|line| !line.contains(['\n', '\r'])) && word.len() <= 128,
            "{named_by}: the run's word is one line within the judge's bound: {word:?}"
        );
        let first = fs::read_to_string(&listed);
        let first = first.unwrap_or_else(|error| panic!("{named_by}: the first listing: {error}"));
        let own =
            |line: &&str| Path::new(line).parent().and_then(Path::file_name) == run.file_name();
        let lines: Vec<&str> = first.lines().collect();
        let stood = lines.iter().position(own).and_then(|at| lines.get(at + 1));
        assert_eq!(
            stood.copied(),
            line,
            "{named_by}: the run's word stood whole at its first listing, which found {first:?}"
        );
        fs::remove_file(&listed).expect("the first listing's record goes");
    };
    fs::write(state.at("plan.then"), format!("echo ran > '{root}/ran'\n"))
        .expect("the stand-in's mark is planned");
    let ran = state.lane(reset.profile, &[]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    assert!(mark.exists(), "the stand-in ran the control's case");
    worded(&ran, "the control");
    fs::remove_file(&mark).expect("the control's mark goes");
    let mappings = fs::File::options()
        .write(true)
        .open(state.at("mappings"))
        .expect("the mappings file opens");
    mappings
        .set_len(past)
        .expect("the mappings file is extended");
    let refused = format!(
        "{} names a mappings file at {} that is longer than 3276766 bytes",
        reset.case,
        shown(&state.at("mappings"))
    );
    let unstarted = |ran: fixture::Lane, named_by: &str| {
        assert!(!mark.exists(), "{named_by}: the stand-in ran no case");
        let section = ran.section();
        assert_eq!(
            member(&section, "first_failure"),
            text(&refused),
            "{named_by}"
        );
        assert_eq!(ran.code, 1, "{named_by}: {}{}", ran.out, ran.err);
        let case = first_case(&section);
        assert_eq!(case.get("mappings"), Some(&Value::Null), "{named_by}");
        for unrecorded in ["command", "start", "exit"] {
            assert_eq!(case.get(unrecorded), None, "{named_by}: {unrecorded}");
        }
        worded(&ran, named_by);
    };
    unstarted(state.lane(reset.profile, &[]), "the case's input");
    let role = at(
        at(
            at(at(&mut state.manifest, "profiles"), reset.profile),
            "roles",
        ),
        "owner",
    );
    let mut env = Object::new();
    env.insert("KESTRIKE_MAPPINGS", text(&format!("{root}/mappings")));
    role.insert("env", Value::Object(env));
    let Some(Value::Array(cases)) = role.get_mut("cases") else {
        panic!("the role holds its cases");
    };
    for case in cases {
        let Value::Object(case) = case else {
            panic!("a case is an object");
        };
        case.insert("inputs", Value::Array(Vec::new()));
    }
    unstarted(
        state.lane(reset.profile, &[]),
        "the role's environment alone",
    );
}

/// The exit event of the case `id` in the observer's log of the episode `e7` under the observer
/// directory `observer`: the one event of kind `exit` there that names the case.
fn logged_exit(observer: &str, id: &str) -> Object {
    let log = Path::new(observer).join("e7.jsonl");
    let events = fs::read_to_string(&log).expect("the observer's log reads");
    let exits = events.lines().map(parsed);
    let mut exits = exits
        .filter(|event| member(event, "kind") == text("exit") && member(event, "case") == text(id));
    match (exits.next(), exits.next()) {
        (Some(exit), None) => exit,
        _ => panic!("the log holds one exit event of {id}: {events}"),
    }
}

/// The stand-in sets the mappings file's length one byte past the format's byte limit while its
/// case runs; the added bytes read as zeros and none of them is written. The case starts over the
/// file as it stood, whose digest it records, and passes, and the lane's read behind it refuses
/// the file: the role's first failure names the file and the cause, and the case records a null
/// digest behind its run, under the word `refused`. The case's exit event in the observer's log
/// holds the same word, and the entry's `end` is that event: the case names `KESTRIKE_MAPPINGS`
/// and is no release, so a lane that writes its word into the exit events of releases alone
/// leaves this event without one.
#[test]
fn a_mappings_file_that_grows_past_the_limit_while_its_case_runs_fails_the_case() {
    let past = past_the_limit();
    let (mut state, reset, root) = reset_role();
    let before = fs::read(state.at("mappings")).expect("the mappings file reads");
    let grow = format!("/usr/bin/truncate -s {past} '{root}/mappings'\n");
    fs::write(state.at("plan.then"), grow).expect("the stand-in's growth is planned");
    let observer = state.observer();
    let ran = state.lane(reset.profile, &["--observer", &observer]);
    let section = ran.section();
    let refused = format!(
        "{} ended with a mappings file at {} that is longer than 3276766 bytes",
        reset.case,
        shown(&state.at("mappings"))
    );
    assert_eq!(member(&section, "first_failure"), text(&refused));
    assert_eq!(ran.code, 1, "{}{}", ran.out, ran.err);
    let case = first_case(&section);
    let Value::Object(mappings) = member(&case, "mappings") else {
        panic!("the case records the mappings file it started over: {case:?}");
    };
    assert_eq!(member(&mappings, "sha256"), text(&hexdigest(&before)));
    assert_eq!(member(&case, "exit"), integer(0));
    assert_eq!(case.get("mappings_after"), Some(&Value::Null));
    assert_eq!(member(&case, "mappings_unread"), text("refused"));
    let exit = logged_exit(&observer, &reset.case);
    assert_eq!(member(&exit, "mappings_unread"), text("refused"));
    assert_eq!(member(&case, "end"), Value::Object(exit));
    let grown = fs::metadata(state.at("mappings")).expect("the mappings file stands");
    assert_eq!(grown.len(), past);
}

/// The stand-in rewrites the mappings file while its case runs, with other bytes of the same
/// length and within the format's byte limit. The lane's second read is a read of the file as it
/// then stands: the case records the digest of the first bytes ahead of its run and the digest of
/// the second bytes behind it, each computed here from the case's own copy, and the role stays
/// credited, since the lane fails nothing where the two digests differ. Beside a digest the case
/// records no `mappings_unread`.
#[test]
fn a_mappings_file_rewritten_within_the_limit_while_its_case_runs_records_both_digests() {
    let (mut state, reset, root) = reset_role();
    let before = fs::read_to_string(state.at("mappings")).expect("the mappings file reads");
    let after = before.replace("nvme.kind=ebs", "nvme.kind=hdd");
    assert_ne!(after, before, "the rewrite changes the bytes");
    assert_eq!(after.len(), before.len(), "the rewrite keeps the length");
    fs::write(state.at("next"), &after).expect("the second bytes are planted");
    let rewrite = format!("/usr/bin/cat '{root}/next' > '{root}/mappings'\n");
    fs::write(state.at("plan.then"), rewrite).expect("the stand-in's rewrite is planned");
    let ran = state.lane(reset.profile, &[]);
    assert_eq!(ran.code, 0, "{}{}", ran.out, ran.err);
    let case = first_case(&ran.section());
    let Value::Object(mappings) = member(&case, "mappings") else {
        panic!("the case records the mappings file it started over: {case:?}");
    };
    assert_eq!(
        member(&mappings, "sha256"),
        text(&hexdigest(before.as_bytes())),
        "the digest ahead of the case is the first bytes'"
    );
    assert_eq!(
        member(&case, "mappings_after"),
        text(&hexdigest(after.as_bytes())),
        "the digest behind the case is the second bytes'"
    );
    assert_eq!(case.get("mappings_unread"), None);
}

/// `ends_with_no_mappings_file` runs the reset role with its observer's log at the default place
/// and a stand-in that runs the shell text `then` while its case runs, each `{root}` of it read
/// as the state's path; `then` leaves no regular file at the mappings path. The lane fails
/// nothing for it: the role ends credited by the lane's own word, with no first failure, and the
/// case records the digest of the file it started over, computed here from the case's own copy,
/// its exit, a null digest behind its run and `unread` as the lane's word for that read. The
/// case's exit event in the observer's log holds that word as well, and the entry's `end` is
/// that event: the case is no release, so a lane that writes its word into the exit events of
/// releases alone leaves this event without one. The
/// judge credits no such receipt: its line names
/// the first defect of the receipt's own values, the digest at the case's end, and the judge then
/// reads no file of the run. The observer's log stands at its default place so that a lane which
/// records the first digest again where its second read finds no file meets no other refusal and
/// earns the judge's credit.
fn ends_with_no_mappings_file(then: &str, unread: &str) {
    let (mut state, reset, root) = reset_role();
    let before = fs::read(state.at("mappings")).expect("the mappings file reads");
    fs::write(state.at("plan.then"), then.replace("{root}", &root))
        .expect("the stand-in's step is planned");
    let observer = state.observer();
    let ran = state.lane(reset.profile, &["--observer", &observer]);
    let credited = format!("{}/owner: credited on platform row {ROW}\n", reset.profile);
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, credited.as_str()),
        "{}",
        ran.err
    );
    let section = ran.section();
    assert_eq!(member(&section, "first_failure"), Value::Null);
    let case = first_case(&section);
    let Value::Object(mappings) = member(&case, "mappings") else {
        panic!("the case records the mappings file it started over: {case:?}");
    };
    assert_eq!(member(&mappings, "sha256"), text(&hexdigest(&before)));
    assert_eq!(member(&case, "exit"), integer(0));
    assert_eq!(case.get("mappings_after"), Some(&Value::Null));
    assert_eq!(member(&case, "mappings_unread"), text(unread));
    let exit = logged_exit(&observer, &reset.case);
    assert_eq!(
        member(&exit, "mappings_unread"),
        text(unread),
        "the exit event of a case that is no release holds the lane's word"
    );
    assert_eq!(member(&case, "end"), Value::Object(exit));
    assert!(
        !state.at("mappings").is_file(),
        "no regular file stands at the mappings path"
    );
    let refused = format!(
        "{}: not credited: role owner uncredited by its evidence: {} names a mappings file that \
         has another digest at the case's end than before it, or none\n",
        reset.profile, reset.case
    );
    let receipt = ran.receipt_path();
    assert_eq!(state.judge(reset.profile, &[&receipt]), (1, refused));
}

/// The stand-in unlinks the mappings file while its case runs, so the lane's read behind the case
/// finds no entry at the path.
#[test]
fn a_mappings_file_removed_while_its_case_runs_ends_with_a_null_digest_the_judge_does_not_credit() {
    ends_with_no_mappings_file("/usr/bin/unlink '{root}/mappings'\n", "absent");
}

/// The stand-in unlinks the mappings file while its case runs and makes a directory at its path,
/// so the lane's read behind the case finds an entry there that is no regular file.
#[test]
fn a_directory_in_the_mappings_file_s_place_ends_with_a_null_digest_the_judge_does_not_credit() {
    ends_with_no_mappings_file(
        "/usr/bin/unlink '{root}/mappings' && /usr/bin/mkdir '{root}/mappings'\n",
        "failed",
    );
}
