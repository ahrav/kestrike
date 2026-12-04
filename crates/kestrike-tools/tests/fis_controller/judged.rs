use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{Judgment, judge};
use kestrike_tools::hardware_lane::{self, judge_profile};
use kestrike_tools::hit_gate::{Form, Lane, Refusal, read_file};
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::{hexdigest, repr};
use kestrike_tools::readiness::{Cited, Context, Hardware, Registry, fis_episode, fis_grade};
use kestrike_tools::text::Text;

use crate::fis_support::lane_shape::mappings_format;
use crate::fis_support::process::{Fixture, LIMIT, Ran, Run, spawn, volume};
use crate::fis_support::role_aws::{get, object, string};
use crate::fis_support::{Scratch, member, member_mut, tree, value};
use crate::restart::shell_word as word;

use super::case_support::{observe, observe_with, script, verdict};
use super::judge::{IDENTITY, reasons, unarmed};

fn host_program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|directory| directory.join(name))
        .find(|program| {
            fs::metadata(program)
                .is_ok_and(|status| status.is_file() && status.permissions().mode() & 0o111 != 0)
        })
        .unwrap_or_else(|| panic!("{name} stands on this host's PATH"))
}

fn python() -> PathBuf {
    host_program("python3")
}

fn git() -> PathBuf {
    host_program("git")
}

fn host_path() -> OsString {
    let mut directories: Vec<PathBuf> = Vec::new();
    for program in [python(), git()] {
        let directory = program
            .parent()
            .expect("a program's directory")
            .to_path_buf();
        if !directories.contains(&directory) {
            directories.push(directory);
        }
    }
    std::env::join_paths(directories).expect("the directories join")
}

const REGISTRY: &str = r#"import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("hardware_lane", sys.argv[1])
lane = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lane)
with open(sys.argv[2]) as document:
    profiles = json.load(document)
try:
    lane.registry_rows(profiles)
except lane.Stop as stop:
    print(json.dumps({"refused": str(stop)}))
else:
    print(json.dumps({}))
"#;

fn judged(label: &str) -> Fixture {
    let python = word(&python());
    let fixture = Fixture::new(label);
    let host = fixture.at("host-bin");
    fs::create_dir(&host).expect("the host programs' directory is made");
    let log = word(&fixture.at("host-python3.log"));
    let logged = format!("#!/bin/sh\necho host >> {log}\nexec {python} \"$@\"\n");
    script(&host.join("python3"), &logged);
    fixture
}

fn run_judged(fixture: &mut Fixture) -> Ran {
    let before = fixture.logged("host-python3.log").len();
    let mut entries = vec![fixture.at("host-bin")];
    entries.extend(std::env::split_paths(&host_path()));
    let path = std::env::join_paths(entries).expect("the entries join");
    let ran = fixture.run_episode(Run {
        environ: vec![("PATH", Some(path))],
        ..Run::default()
    });
    assert_eq!(
        (
            fixture.logged("host-python3.log").len(),
            fixture.logged("python3.log")
        ),
        (before + 1, Vec::new()),
        "the controller started the host's python3 once and no stand-in"
    );
    ran
}

fn receipt_path(fixture: &Fixture) -> PathBuf {
    fixture.at("artifacts/fis-fis-read-latency-e1.json")
}

fn registry_check(fixture: &Fixture, profiles: &Value) -> Result<(), hardware_lane::Error> {
    let document = fixture
        .scratch
        .file("registry-profiles.json", json::line(profiles).as_bytes());
    let mut prefix = OsString::from("pycache_prefix=");
    prefix.push(fixture.at("registry-pycache"));
    let mut command = Command::new(python());
    command
        .args(["-I", "-B", "-X"])
        .arg(prefix)
        .args(["-c", REGISTRY])
        .arg(tree().join("scripts/hardware-lane.py"))
        .arg(&document)
        .env_clear()
        .env("PATH", host_path());
    let (status, stdout, stderr) = spawn(command).wait(LIMIT);
    fs::remove_file(&document).expect("the profiles document is removed");
    let line = stdout
        .strip_suffix('\n')
        .filter(|line| line.is_ascii() && !line.contains(['\n', '\r']));
    let reply = match line {
        Some(line) if status.success() => json::parse_unique(line).ok(),
        _ => None,
    };
    if let Some(Value::Object(reply)) = &reply {
        if reply.is_empty() {
            return Ok(());
        }
        if let (1, Some(Value::String(sentence))) = (reply.len(), reply.get("refused")) {
            return Err(hardware_lane::Error::Refused(sentence.clone()));
        }
    }
    Err(hardware_lane::Error::System(io::Error::other(format!(
        "the registry's check ended with {status:?}, standard output {stdout:?} and standard error {stderr:?}"
    ))))
}

fn bytes(path: &Path, what: &str) -> Vec<u8> {
    read_file(path, Form::Text, &Text::from(what), None).unwrap_or_else(refused)
}

fn parsed(path: &Path, what: &str) -> Value {
    let data = bytes(path, what);
    value(std::str::from_utf8(&data).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
}

fn read(path: &Text, what: &str) -> Result<(Vec<u8>, Text), Refusal> {
    let name = path
        .to_os()
        .unwrap_or_else(|| panic!("the path {} encodes", path.repr()));
    let data = read_file(Path::new(&name), Form::Text, &Text::from(what), None)?;
    let digest = Text::from(hexdigest(&data));
    Ok((data, digest))
}

fn refused<T>(refusal: Refusal) -> T {
    panic!("{}", refusal.sentence())
}

fn grade(fixture: &Fixture, pinned: &Path) -> (String, String) {
    let episode = receipt_path(fixture);
    let lane_receipt = member(
        &parsed(&episode, "episode receipt"),
        &["fis", "lane_receipt"],
    )
    .clone();
    let Value::String(lane_path) = &lane_receipt else {
        panic!("the episode names its lane receipt, not {lane_receipt:?}");
    };
    let lane_file = PathBuf::from(lane_path.to_os().expect("the lane receipt's path encodes"));
    let revision = match member(
        &parsed(&lane_file, "lane receipt"),
        &["hardware", "revision"],
    ) {
        Value::String(revision) => revision.clone(),
        other => panic!("the lane receipt names its revision, not {other:?}"),
    };
    let context = Context {
        files: vec![
            (
                "hardware_profiles_sha256",
                Some(bytes(&fixture.hardware_manifest, "hardware manifest")),
            ),
            (
                "fis_profiles_sha256",
                Some(bytes(pinned, "pinned profiles")),
            ),
        ],
        acceptance: Value::Null,
        acceptance_cited: Cited {
            sources: BTreeSet::new(),
            ids: BTreeSet::new(),
        },
        catalog: Object::new(),
        fis: parsed(&fixture.at("fis-profiles.json"), "fault-injection profiles"),
        gamedays: None,
        packages: None,
        root: PathBuf::new(),
    };
    let lane: &Lane<'_> = &|platforms, name, profile, receipts, sha256, revision| {
        judge_profile(platforms, name, profile, receipts, sha256, Some(revision))
    };
    let registry: &Registry<'_> = &|profiles| registry_check(fixture, profiles);
    let mut hardware = Hardware::new(lane, registry);
    let mut files = Object::new();
    files.insert("episode", Value::String(Text::from_os(episode.as_os_str())));
    files.insert("lane", lane_receipt);
    let evidence = fis_episode(
        &context,
        &mut hardware,
        &mut read,
        &Text::from("fis-read-latency"),
        &Value::Object(files),
        &revision,
    )
    .unwrap_or_else(refused);
    let graded = fis_grade(Some(&evidence), &revision).unwrap_or_else(refused);
    match (graded.get("grade"), graded.get("reason")) {
        (Some(Value::String(grade)), Some(Value::String(reason))) => {
            (grade.to_string(), reason.to_string())
        }
        other => panic!("a grade and a reason, not {other:?}"),
    }
}

fn rewritten(fixture: &Fixture, changes: Vec<(&str, Value)>) {
    let path = receipt_path(fixture);
    let mut receipt = value(&fs::read_to_string(&path).expect("the receipt reads"));
    let Value::Object(section) = member_mut(&mut receipt, &["fis"]) else {
        panic!("the receipt holds its section");
    };
    for (key, changed) in changes {
        section.insert(key, changed);
    }
    fs::write(&path, json::line(&receipt)).expect("the receipt is rewritten");
}

const BINDINGS: [&str; 4] = [
    "hardware_manifest",
    "lane_receipt_sha256",
    "profile_sha256",
    "fis_profiles_sha256",
];

fn lane_plan(changes: Vec<(&str, Value)>) -> Value {
    observe_with(&["timeout", "restored"], changes)
}

fn unjudged(fixture: &mut Fixture, name: &str, parts: &[&str]) {
    let ran = run_judged(fixture);
    assert_eq!(
        verdict(&ran),
        (Some(1), "INCONCLUSIVE".to_owned()),
        "{name}: {}",
        ran.out()
    );
    let failure = ran.text("first_failure");
    for part in parts {
        assert!(failure.contains(part), "{name}: {part}: {failure}");
    }
    assert_eq!(
        ran.get("release_proof"),
        Some(&Value::Bool(false)),
        "{name}: no release proof"
    );
    let named: Vec<&str> = BINDINGS
        .into_iter()
        .filter(|key| ran.get(key).is_some())
        .collect();
    assert_eq!(named, Vec::<&str>::new(), "{name}: no binding of a credit");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_credited_lane_receipt_holds_only_when_the_judge_validates_it_under_the_launched_identity() {
    let mut fixture = judged("judged-identity");
    let ran = run_judged(&mut fixture);
    assert_eq!(verdict(&ran), (Some(0), "HELD".to_owned()), "{}", ran.out());
    for key in BINDINGS {
        assert!(ran.get(key).is_some(), "the credited run names {key}");
    }
    let mappings_path = fixture.at("mappings").display().to_string();
    let mappings = object(vec![
        ("path", string(&mappings_path)),
        ("sha256", string(&"0".repeat(64))),
        ("format", string(&mappings_format())),
    ]);
    let shown = format!(
        "records mappings {}, not the launched",
        repr(&Value::Array(vec![mappings.clone()]))
    );
    let revision = "f".repeat(40);
    let names = |names: &[&str]| Value::Array(names.iter().map(|name| string(name)).collect());
    let cases: Vec<(&str, (&str, Value), String)> = vec![
        (
            "a credited flag beside a lacking witness",
            ("case", object(vec![("witness_counts", object(Vec::new()))])),
            "lacks witnesses".to_owned(),
        ),
        (
            "a credited flag beside a failed exit",
            (
                "case",
                object(vec![("exit", Value::Integer(101u64.into()))]),
            ),
            "exited 101".to_owned(),
        ),
        (
            "another episode",
            ("receipt", object(vec![("episode", string("e9"))])),
            "names episode 'e9', not the launched 'e1'".to_owned(),
        ),
        (
            "another revision",
            ("receipt", object(vec![("revision", string(&revision))])),
            format!("names revision '{revision}', not the launched"),
        ),
        (
            "another profile",
            ("receipt", object(vec![("profile", string("fis-write"))])),
            "names profile 'fis-write', not the launched 'fis-read'".to_owned(),
        ),
        (
            "another role",
            ("receipt", object(vec![("role", string("client"))])),
            "names role 'client', not the launched 'owner'".to_owned(),
        ),
        (
            "other mappings",
            ("case", object(vec![("mappings", mappings)])),
            shown,
        ),
        (
            "no identity",
            ("drop", names(&["profile", "role", "episode", "revision"])),
            "names profile None, not the launched".to_owned(),
        ),
    ];
    for (name, change, reason) in cases {
        fixture.plan(None, Some(lane_plan(vec![change])));
        let rejects = "the hardware judge rejects the case's lane receipt: ";
        unjudged(&mut fixture, name, &[rejects, &reason]);
    }
    let valid = fs::read(&fixture.hardware_manifest).expect("the hardware manifest reads");
    for (name, text) in [("unparsed", "{"), ("malformed", "{}")] {
        fs::write(&fixture.hardware_manifest, &valid).expect("the manifest is restored");
        fixture.plan(
            None,
            Some(lane_plan(vec![("corrupt_manifest", string(text))])),
        );
        let part = format!(
            "cannot be judged against the hardware manifest {}: ",
            fixture.hardware_manifest.display()
        );
        unjudged(&mut fixture, name, &[&part]);
    }
}

fn whole(document: &Value, path: &[&str]) -> i64 {
    match member(document, path) {
        Value::Integer(whole) => whole.to_string().parse().expect("a whole number"),
        other => panic!("a whole number at {path:?}, not {other:?}"),
    }
}

fn graded(grade: &str, reason: &str) -> (String, String) {
    (grade.to_owned(), reason.to_owned())
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_episode_with_its_timeout_restoration_and_credited_case_holds() {
    let mut fixture = judged("judged-held");
    let aws = object(vec![
        ("volumes", Value::Array(vec![volume(&[])])),
        ("initiating_seconds", Value::Float(0.5)),
    ]);
    fixture.plan(Some(aws), None);
    let manifest = fixture.hardware_manifest.clone();
    let link = fixture.at("hardware-link.json");
    std::os::unix::fs::symlink(&manifest, &link).expect("the link is made");
    fixture.hardware_manifest = link;
    let ran = run_judged(&mut fixture);
    assert_eq!(ran.code, Some(0), "{}", ran.out());
    let shown = |key: &str| ran.text(key);
    assert_eq!(
        (shown("verdict"), shown("status"), shown("experiment_id")),
        ("HELD".to_owned(), "COMPLETED".to_owned(), "EXP1".to_owned())
    );
    assert_eq!(shown("attachment"), "single");
    assert!(ran.flag("release_proof"), "{}", ran.out());
    let bytes = fs::read(&manifest).expect("the manifest reads");
    let resolved = manifest.canonicalize().expect("the manifest resolves");
    let named = object(vec![
        ("path", string(&resolved.display().to_string())),
        ("sha256", string(&hexdigest(&bytes))),
    ]);
    assert_eq!(ran.get("hardware_manifest"), Some(&named));
    let lane_receipt = PathBuf::from(shown("lane_receipt"));
    let lane_bytes = fs::read(&lane_receipt).expect("the lane receipt reads");
    let lane = value(&String::from_utf8_lossy(&lane_bytes));
    let mut command = Command::new(git());
    command.arg("-C").arg(tree()).args(["rev-parse", "HEAD"]);
    let (status, stdout, stderr) = spawn(command).wait(LIMIT);
    assert!(status.success(), "git rev-parse: {status:?}: {stderr}");
    let head = stdout.trim().to_owned();
    assert_eq!(member(&lane, &["hardware", "revision"]), &string(&head));
    let profile = member(&fixture.loaded, &["profiles", "fis-read-latency"]);
    assert_eq!(
        (shown("lane_receipt_sha256"), shown("profile_sha256")),
        (
            hexdigest(&lane_bytes),
            kestrike_tools::measurement_frame::canonical(profile)
        )
    );
    let profiles = fixture.at("fis-profiles.json");
    let verified = graded("VERIFIED", "the episode reads HELD");
    assert_eq!(grade(&fixture, &profiles), verified);
    let ran_under = fs::read(&profiles).expect("the profiles read");
    assert_eq!(shown("fis_profiles_sha256"), hexdigest(&ran_under));
    let mut relaxed = value(&String::from_utf8_lossy(&ran_under));
    let action = match member(&relaxed, &["profiles", "fis-read-latency", "action"]) {
        Value::String(action) => action.to_string(),
        other => panic!("an action, not {other:?}"),
    };
    if let Value::Array(types) = member_mut(&mut relaxed, &["eligible_types", &action]) {
        types.push(string("unlisted"));
    }
    let pinned = fixture.at("relaxed-profiles.json");
    fs::write(&pinned, json::line(&relaxed)).expect("the relaxed manifest is written");
    let (stale, reason) = grade(&fixture, &pinned);
    assert_eq!(stale, "STALE", "{reason}");
    assert!(
        reason.contains("ran under fault-injection manifest"),
        "{reason}"
    );
    let mappings = fixture.at("mappings");
    let facts = kestrike_tools::hardware_host::mappings_facts(mappings.as_os_str())
        .expect("the mappings file has facts");
    let fact = |key: &str| facts.get(key).cloned();
    let mapped = fs::read(&mappings).expect("the mappings read");
    assert_eq!(
        (fact("path"), fact("sha256"), fact("format")),
        (
            Some(string(&mappings.display().to_string())),
            Some(string(&hexdigest(&mapped))),
            Some(string(&mappings_format()))
        )
    );
    let Value::Array(cases) = member(&lane, &["hardware", "cases"]) else {
        panic!("the lane receipt holds its cases");
    };
    assert_eq!(get(&cases[0], "mappings"), Some(&Value::Object(facts)));
    let section = Value::Object(ran.section.clone());
    assert_eq!(
        member(&section, &["first_timeout", "name"]),
        &string("timeout")
    );
    let start = whole(&section, &["effect_window", "start_ordinal"]);
    assert!(whole(&section, &["first_timeout", "ordinal"]) > start);
    assert!(
        !fixture.at("artifacts/fis-e1.started").exists(),
        "the start mark is cleared after the case"
    );
    assert_eq!(ran.get("abort"), Some(&Value::Null));
    assert!(fixture.count("fis delete-experiment-template") >= 1);
    assert_eq!(
        (
            member(&section, &["effect_window", "start_time"]),
            member(&section, &["effect_window", "end_time"])
        ),
        (&string("t0"), &string("t1"))
    );
    assert!(start < whole(&section, &["effect_window", "end_ordinal"]));
    assert_eq!(
        fs::read_to_string(fixture.at("lane-ran")).expect("the lane ran"),
        "1000000",
        "the case's timeout sits below the delay"
    );
    let template = value(&fs::read_to_string(fixture.at("template.json")).expect("the template"));
    let parameter = |key: &str| member(&template, &["actions", "fault", "parameters", key]).clone();
    assert_eq!(
        member(&template, &["actions", "fault", "actionId"]),
        &string("aws:ebs:volume-io-latency")
    );
    assert_eq!(parameter("readIOLatencyMilliseconds"), string("2000"));
    assert_eq!(
        parameter("writeIOPercentage"),
        string("0.1"),
        "the action's least percentage"
    );
    assert_eq!(
        parameter("writeIOLatencyMilliseconds"),
        string("10"),
        "the action's least latency"
    );
    let arn = format!(
        "arn:aws:ec2:us-east-1:111122223333:volume/{}",
        crate::fis_support::VOLUME
    );
    assert_eq!(
        member(&template, &["targets", "Volumes", "resourceArns"]),
        &Value::Array(vec![string(&arn)])
    );
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn an_inconclusive_episode_rewritten_to_held_earns_no_readiness_credit() {
    let mut fixture = judged("judged-rewritten");
    let restored_early = lane_plan(vec![("after_end", Value::Array(Vec::new()))]);
    let cases: [(&str, Value, bool); 2] = [
        ("no restored bytes", observe(&["timeout"]), false),
        ("restored before the fault ended", restored_early, true),
    ];
    for (name, lane, moved) in cases {
        fixture.plan(None, Some(lane));
        let ran = run_judged(&mut fixture);
        assert_eq!(
            (
                ran.code,
                ran.text("status"),
                ran.text("verdict"),
                ran.get("release_proof").cloned()
            ),
            (
                Some(1),
                "COMPLETED".to_owned(),
                "INCONCLUSIVE".to_owned(),
                Some(Value::Bool(false))
            ),
            "{name}: {}",
            ran.out()
        );
        assert!(
            ran.text("first_failure")
                .contains("no restored bytes after the fault ended"),
            "{name}: {}",
            ran.out()
        );
        let profiles = fixture.at("fis-profiles.json");
        let unverified = graded("UNVERIFIED", "the episode reads INCONCLUSIVE");
        assert_eq!(grade(&fixture, &profiles), unverified, "{name}");
        let mut window = match ran.get("effect_window") {
            Some(Value::Object(window)) => window.clone(),
            other => panic!("{name}: an effect window, not {other:?}"),
        };
        if moved {
            let start = window.get("start_ordinal").cloned().expect("the start");
            window.insert("end_ordinal", start);
        }
        rewritten(
            &fixture,
            vec![
                ("verdict", string("HELD")),
                ("release_proof", Value::Bool(true)),
                ("first_failure", Value::Null),
                ("effect_window", Value::Object(window)),
            ],
        );
        let (regraded, reason) = grade(&fixture, &profiles);
        assert_eq!(regraded, "UNVERIFIED", "{name}: {reason}");
        assert!(reason.contains("fault window"), "{name}: {reason}");
    }
}

const SHARED_STREAM: &str = r#"import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("hardware_lane", sys.argv[1])
lane = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lane)
receipt, expected = json.loads(sys.stdin.buffer.read()), json.loads(sys.argv[3])
try:
    answer = lane.judge_launch(sys.argv[2], receipt, expected)
except (*lane.FAULTS, RecursionError, lane.Stop) as error:
    answer = {"raised": str(error)}
json.dump(answer, sys.stdout)
"#;

const LANE_FILE: &str = r#"SAID
FAULTS = (OSError, ValueError, KeyError, TypeError, AttributeError)
Stop = type("Stop", (Exception,), {})


def judge_launch(manifest, receipt, expected):
    SAID
    credited = receipt == {"hardware": {"credited": True}} and expected["episode"] == "e1"
    return [] if credited else [f"another launch of {manifest}"]
"#;

#[test]
fn a_lane_file_that_prints_at_its_load_is_judged_as_one_that_prints_nothing() {
    let python = python();
    let directory = python.parent().expect("python3 stands in a directory");
    let environ: Environ = vec![(OsString::from("PATH"), directory.into())];
    let receipt = br#"{"hardware": {"credited": true}}"#;
    let manifest = Path::new("/manifests/hardware.json");
    let identity = value(IDENTITY);
    for prints in [false, true] {
        let scratch = Scratch::new("judge-lane-prints");
        let said = if prints {
            "print('the lane says'); import os; os.write(1, b'raw\\n')"
        } else {
            "pass"
        };
        fs::create_dir(scratch.path().join("scripts")).expect("the scripts directory is made");
        let lane = scratch.file(
            "scripts/hardware-lane.py",
            LANE_FILE.replace("SAID", said).as_bytes(),
        );
        let judgment = Judgment {
            top: scratch.path(),
            hardware_manifest: manifest,
            identity: &identity,
            receipt,
            limit: Duration::from_secs(60),
            environ: &environ,
        };
        let judged = judge(&mut unarmed(), &judgment).expect("an unarmed record raises nothing");
        assert_eq!(judged, reasons(&[]), "prints: {prints}");
        let other = Judgment {
            receipt: b"{}",
            ..judgment
        };
        let judged = judge(&mut unarmed(), &other).expect("an unarmed record raises nothing");
        let refused = reasons(&["another launch of /manifests/hardware.json"]);
        assert_eq!(judged, refused, "prints: {prints}");

        let mut shared = Command::new(&python)
            .args(["-I", "-c", SHARED_STREAM])
            .arg(&lane)
            .arg(manifest)
            .arg(IDENTITY)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the control's child starts");
        let mut input = shared.stdin.take().expect("the control's input is piped");
        input.write_all(receipt).expect("the receipt is written");
        drop(input);
        let output = shared.wait_with_output().expect("the control's child ends");
        assert!(output.status.success(), "{output:?}");
        let answer = String::from_utf8(output.stdout).expect("UTF-8");
        let expected = if prints {
            "raw\nraw\nthe lane says\nthe lane says\n[]"
        } else {
            "[]"
        };
        assert_eq!(
            answer, expected,
            "an answer on the lane's stream holds its text"
        );
    }
}
