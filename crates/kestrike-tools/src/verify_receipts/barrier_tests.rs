//! Each case plants a barrier lane's evidence beside a scratch checkout that holds the
//! committed declaration, and reads the receipt and the refusals the judgment gives it.

#[cfg(target_os = "linux")]
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::{barrier_judgment, barrier_receipt};
use crate::json::{self, Object, Text, Value};
#[cfg(target_os = "linux")]
use crate::measurement_frame::test_support::Opens;
use crate::paths::tests::Scratch;
use crate::verify_receipts::domains::BARRIERS;
use crate::verify_receipts::shared::{Crash, READ_LIMIT};
use crate::verify_receipts::test_support::{fifo_at, unwaited};

const SHA: &str = "abababababababababababababababababababababababababababababababab";

/// The honest lane: a scan of four passing sites, the build identity the report embeds, and a
/// saved receipt equal to the derived one.
pub(crate) struct Lane {
    pub(crate) scratch: Scratch,
    report: Object,
    extents: Object,
    identity: Object,
}

fn object(text: &str) -> Object {
    match json::parse(text).unwrap() {
        Value::Object(object) => object,
        _ => panic!("no object"),
    }
}

fn no_gap(_: &[Text]) -> Result<Vec<Text>, Crash> {
    Ok(Vec::new())
}

impl Lane {
    pub(crate) fn new() -> Self {
        let scratch = Scratch::new("barrier");
        let declaration = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(BARRIERS);
        let planted = scratch.0.join(BARRIERS);
        fs::create_dir_all(planted.parent().unwrap()).unwrap();
        fs::copy(declaration, planted).unwrap();
        fs::create_dir(scratch.0.join("evidence")).unwrap();
        let extent = r#"{"address": "0x1000", "size": 8, "words": ["0xd5033fbf", "0xd65f03c0"], "calls": []}"#;
        // The segment-attempt declaration requires at least three acquire barriers.
        let attempt = r#"{"address": "0x2000", "size": 16, "words": ["0xd50339bf", "0xd50339bf", "0xd50339bf", "0xd65f03c0"], "calls": []}"#;
        let extents = object(&format!(
            r#"{{"machine": "aarch64", "sha256": "{SHA}", "sites": {{"sequence-begin": {extent},
                "sequence-terminate": {extent}, "fill-run": {extent}, "segment-attempt": {attempt}}}}}"#
        ));
        let identity = object(&format!(
            r#"{{"sha256": "{SHA}", "revision": "r1", "executable": "target/barriers",
                "ci": {{"GITHUB_RUN_ID": "77", "GITHUB_RUN_ATTEMPT": "2", "GITHUB_JOB": "barriers"}}}}"#
        ));
        let mut lane = Self {
            scratch,
            report: Object::new(),
            extents,
            identity,
        };
        // The honest report holds the scan the judgment derives from the extents record.
        lane.report = object(r#"{"credited": true, "executable": "target/barriers"}"#);
        lane.report
            .insert("identity", Value::Object(lane.identity.clone()));
        lane.report
            .insert("ci", lane.identity.get("ci").cloned().unwrap());
        lane.write();
        let (_, refusals) = lane.judged(None);
        assert_eq!(refusals, ["raw-scan-mismatch"]);
        let declared = lane.scratch.0.join(BARRIERS);
        let declaration = fs::read(&declared).unwrap();
        let sites = crate::scan_barriers::declared_in(&declared, &declaration)
            .unwrap_or_else(|_| panic!("the committed declaration holds its sites"));
        let extents = Ok(Value::Object(lane.extents.clone()));
        let scan = super::barrier_scan(&sites, &extents).unwrap().unwrap();
        for (name, value) in scan.into_members() {
            lane.report.insert(name, value);
        }
        lane.write();
        lane
    }

    pub(crate) fn evidence(&self) -> PathBuf {
        self.scratch.0.join("evidence")
    }

    fn write(&self) {
        for (name, value) in [
            ("report.json", &self.report),
            ("extents.json", &self.extents),
            ("identity.json", &self.identity),
        ] {
            let text = json::line(&Value::Object(value.clone()));
            fs::write(self.evidence().join(name), text).unwrap();
        }
        fs::write(self.evidence().join("commit.txt"), "r1\n").unwrap();
        fs::write(self.evidence().join("end.txt"), "0\n").unwrap();
    }

    /// The derived receipt and the codes of its refusals at the revision `r1`.
    fn judged(&self, saved: Option<&Value>) -> (Value, Vec<&'static str>) {
        let (receipt, refusals) = barrier_judgment(
            &self.scratch.0,
            &self.evidence(),
            &Text::from("r1"),
            saved,
            &no_gap,
        )
        .unwrap();
        (
            receipt,
            refusals.into_iter().map(|refused| refused.code).collect(),
        )
    }
}

#[test]
fn an_honest_lane_derives_a_completed_receipt_of_its_passing_sites() {
    let lane = Lane::new();
    let (receipt, refusals) = lane.judged(None);
    assert_eq!(refusals, [] as [&str; 0]);
    let Value::Object(members) = &receipt else {
        panic!("the receipt is no object");
    };
    let line = |name: &str| json::line(members.get(name).unwrap());
    assert_eq!(line("completion"), r#""completed""#);
    assert_eq!(line("executions"), "4");
    assert_eq!(
        line("executed"),
        r#"["fill-run", "segment-attempt", "sequence-begin", "sequence-terminate"]"#
    );
    assert_eq!(line("revision"), r#""r1""#);
    assert_eq!(line("ci"), json::line(lane.identity.get("ci").unwrap()));
    let Some(Value::Object(inputs)) = members.get("inputs") else {
        panic!("the inputs are no object");
    };
    let mut bound: Vec<&str> = inputs
        .iter()
        .map(|(name, _)| name.to_str().unwrap())
        .collect();
    bound.sort_unstable();
    assert_eq!(
        bound,
        ["extents.json", "identity.json", "report.json", BARRIERS]
    );
    // The saved receipt credits only where it is the derived one, of the expected revision.
    assert_eq!(lane.judged(Some(&receipt)).1, [] as [&str; 0]);
    let mut other = members.clone();
    other.insert("executions", json::parse("4.0").unwrap());
    assert_eq!(
        lane.judged(Some(&Value::Object(other))).1,
        ["unbound-input"]
    );
    let (_, refusals) = barrier_judgment(
        &lane.scratch.0,
        &lane.evidence(),
        &Text::from("r2"),
        None,
        &no_gap,
    )
    .unwrap();
    let reasons: Vec<String> = refusals
        .iter()
        .map(|refused| format!("{}: {}", refused.code, json::line(&refused.reason)))
        .collect();
    assert_eq!(
        reasons,
        [
            r#"unbound-revision: "the scan's revision 'r1', expected r2""#,
            r#"unbound-revision: "the lane run is held to no commit it ran on: its commit.txt holds \"r1\\n\", and the judged commit is r2""#,
        ]
    );
    fs::remove_file(lane.evidence().join("commit.txt")).unwrap();
    assert_eq!(lane.judged(None).1, ["unbound-revision"]);
}

#[test]
fn a_credited_report_stands_only_beside_its_lane_s_end_of_0_and_no_failure() {
    let lane = Lane::new();
    let end = lane.evidence().join("end.txt");
    let failure = lane.evidence().join("failure.txt");
    let codes = || lane.judged(None).1;
    assert_eq!(codes(), [] as [&str; 0]);
    fs::write(&failure, "the barrier scan exited 120; see report.json\n").unwrap();
    assert_eq!(codes(), ["tool-failure"], "a failed lane");
    fs::remove_file(&failure).unwrap();
    fs::write(&end, "120\n").unwrap();
    assert_eq!(codes(), ["tool-failure"], "an end other than 0");
    fs::remove_file(&end).unwrap();
    assert_eq!(codes(), ["tool-failure"], "a lane that was killed");
}

#[test]
fn each_planted_defect_of_the_scan_or_its_identity_earns_its_refusal() {
    type Plant = fn(&mut Lane);
    let cases: [(&str, Plant, &[&str]); 11] = [
        (
            "an uncredited report",
            |lane| lane.report.insert("credited", Value::Bool(false)),
            &["raw-failed"],
        ),
        (
            "a report of another digest than the extents record",
            |lane| {
                lane.report
                    .insert("sha256", Value::String("cd".repeat(32).into()))
            },
            &["raw-scan-mismatch"],
        ),
        (
            "a report with a site verdict the record does not derive",
            |lane| lane.report.insert("sites", Value::Array(Vec::new())),
            &["raw-scan-mismatch"],
        ),
        (
            "an extents record of another machine",
            |lane| {
                lane.extents
                    .insert("machine", Value::String("x86_64".into()))
            },
            &["unbound-input", "identity"],
        ),
        (
            "an extents record that fails a site",
            |lane| {
                let Some(Value::Object(sites)) = lane.extents.get_mut("sites") else {
                    panic!()
                };
                sites.remove("fill-run");
            },
            &["raw-scan-mismatch"],
        ),
        (
            "a scan whose run differs from its build identity's",
            |lane| {
                lane.report
                    .insert("ci", json::parse(r#"{"GITHUB_RUN_ID": "78"}"#).unwrap())
            },
            &["identity"],
        ),
        (
            "an identity file that differs from the embedded one",
            |lane| lane.identity.insert("revision", Value::String("r0".into())),
            &["identity"],
        ),
        (
            "a build identity that hashed another executable",
            |lane| {
                let digest = Value::String("cd".repeat(32).into());
                lane.identity.insert("sha256", digest.clone());
                let Some(Value::Object(embedded)) = lane.report.get_mut("identity") else {
                    panic!()
                };
                embedded.insert("sha256", digest);
            },
            &["identity"],
        ),
        (
            "a build identity with no digest",
            |lane| {
                lane.identity.insert("sha256", Value::Null);
                let Some(Value::Object(embedded)) = lane.report.get_mut("identity") else {
                    panic!()
                };
                embedded.insert("sha256", Value::Null);
            },
            &["identity"],
        ),
        (
            "a scan of another executable than the identity names",
            |lane| {
                lane.report
                    .insert("executable", Value::String("target/other".into()))
            },
            &["identity"],
        ),
        (
            "a report with no build identity",
            |lane| {
                lane.report.remove("identity");
            },
            &[
                "identity",
                "identity",
                "identity",
                "identity",
                "unbound-revision",
            ],
        ),
    ];
    for (what, plant, wanted) in cases {
        let mut lane = Lane::new();
        plant(&mut lane);
        lane.write();
        assert_eq!(lane.judged(None).1, wanted, "{what}");
    }
    // A missing extents record or identity file is the lane's own refusal, and a gap of the
    // declared callers' run stands ahead of the scan's.
    let lane = Lane::new();
    fs::remove_file(lane.evidence().join("extents.json")).unwrap();
    assert_eq!(lane.judged(None).1, ["unbound-input", "identity"]);
    let lane = Lane::new();
    fs::remove_file(lane.evidence().join("identity.json")).unwrap();
    assert_eq!(lane.judged(None).1, ["identity"]);
    let gaps = |names: &[Text]| -> Result<Vec<Text>, Crash> {
        assert_eq!(names.len(), 4);
        Ok(vec![
            "the callers exited 1".into(),
            "no ok line for x".into(),
        ])
    };
    let (_, refusals) = barrier_receipt(&lane.scratch.0, &lane.evidence(), &gaps).unwrap();
    assert_eq!(refusals[0].code, "raw-failed");
    assert_eq!(
        json::line(&refusals[0].reason),
        r#""the declared callers' run: the callers exited 1; no ok line for x""#
    );
}

#[test]
fn a_fifo_at_the_barriers_file_ends_the_receipt_with_no_wait_for_a_writer() {
    let lane = Lane::new();
    let declared = lane.scratch.0.join(BARRIERS);
    fs::remove_file(&declared).unwrap();
    fifo_at(&declared);
    let (top, evidence) = (lane.scratch.0.clone(), lane.evidence());
    let fault = unwaited(&declared, move || {
        let receipt = barrier_receipt(&top, &evidence, &no_gap);
        receipt.unwrap_err().to_string()
    });
    assert_eq!(
        fault,
        format!(
            "Crash: unreadable declaration {}: it is no regular file",
            declared.display()
        )
    );
}

#[test]
fn the_receipt_binds_the_digest_of_the_declaration_bytes_its_sites_and_callers_came_from() {
    let lane = Lane::new();
    let declared = lane.scratch.0.join(BARRIERS);
    let judged = fs::read(&declared).unwrap();
    let mut later = judged.clone();
    later.push(b'\n');
    let swapped = |_: &[Text]| {
        fs::write(&declared, &later).unwrap();
        Ok(Vec::new())
    };
    let (receipt, _) = barrier_receipt(&lane.scratch.0, &lane.evidence(), &swapped).unwrap();
    assert_eq!(fs::read(&declared).unwrap(), later);
    let Value::Object(members) = &receipt else {
        panic!("the receipt is no object");
    };
    let Some(Value::Object(inputs)) = members.get("inputs") else {
        panic!("the inputs are no object");
    };
    let bound = json::line(inputs.get(BARRIERS).unwrap());
    assert_eq!(bound, format!("{:?}", crate::python::hexdigest(&judged)));
}

#[test]
fn the_receipt_binds_the_digest_of_the_record_bytes_its_scan_was_judged_from() {
    let lane = Lane::new();
    let at = |name: &str| lane.evidence().join(name);
    let judged = ["extents.json", "report.json", "identity.json"].map(|name| {
        let mut bytes = fs::read(at(name)).unwrap();
        bytes.extend_from_slice(b" \n");
        fs::write(at(name), &bytes).unwrap();
        (name, bytes)
    });
    let rewritten = |_: &[Text]| {
        let mut failing = lane.extents.clone();
        let Some(Value::Object(sites)) = failing.get_mut("sites") else {
            panic!("the extents record holds no sites");
        };
        sites.remove("fill-run");
        fs::write(at("extents.json"), json::line(&Value::Object(failing))).unwrap();
        fs::write(at("report.json"), r#"{"credited": false}"#).unwrap();
        Ok(Vec::new())
    };
    let (receipt, refusals) =
        barrier_receipt(&lane.scratch.0, &lane.evidence(), &rewritten).unwrap();
    assert!(refusals.is_empty(), "the lane is refused");
    let Value::Object(members) = &receipt else {
        panic!("the receipt is no object");
    };
    assert_eq!(
        json::line(members.get("executed").unwrap()),
        r#"["fill-run", "segment-attempt", "sequence-begin", "sequence-terminate"]"#
    );
    let Some(Value::Object(inputs)) = members.get("inputs") else {
        panic!("the inputs are no object");
    };
    for (name, bytes) in judged {
        let rewritten = fs::read(at(name)).unwrap() != bytes;
        assert_eq!(rewritten, name != "identity.json", "{name}");
        let bound = json::line(inputs.get(name).unwrap());
        assert_eq!(
            bound,
            format!("{:?}", crate::python::hexdigest(&bytes)),
            "{name}"
        );
    }
}

#[test]
fn a_link_at_a_record_s_name_is_a_fault_ahead_of_the_callers_run() {
    let unstarted = |_: &[Text]| -> Result<Vec<Text>, Crash> {
        panic!("the callers ran behind a record that is a link")
    };
    for name in ["report.json", "extents.json"] {
        for target in ["kept.json", "gone.json"] {
            let lane = Lane::new();
            let path = lane.evidence().join(name);
            fs::rename(&path, lane.evidence().join("kept.json")).unwrap();
            std::os::unix::fs::symlink(target, &path).unwrap();
            let fault = barrier_receipt(&lane.scratch.0, &lane.evidence(), &unstarted).unwrap_err();
            assert_eq!(
                fault.to_string(),
                format!("OSError: {}: '{name}' is a symbolic link", path.display()),
                "{name} -> {target}"
            );
        }
    }
    let lane = Lane::new();
    let path = lane.evidence().join("identity.json");
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("gone.json", &path).unwrap();
    let fault = barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap).unwrap_err();
    assert_eq!(
        fault.to_string(),
        format!(
            "OSError: {}: 'identity.json' is a symbolic link",
            path.display()
        )
    );
}

#[test]
fn an_entry_that_is_no_regular_file_is_no_record_and_bytes_that_are_no_json_keep_their_digest() {
    type Plant = fn(&Path);
    let plants: [(&str, Plant, &str); 4] = [
        (
            "no entry",
            |_| (),
            "[Errno 2] No such file or directory: '{path}'",
        ),
        (
            "a directory",
            |path| fs::create_dir(path).unwrap(),
            "[Errno 21] Is a directory: '{path}'",
        ),
        ("a FIFO", fifo_at, "it is no regular file"),
        (
            "a socket",
            crate::genmc::case::tests::socket_at,
            "it is no regular file",
        ),
    ];
    let leads = [
        (
            "extents.json",
            "the lane holds no extents.json to judge its scan from: ",
        ),
        ("identity.json", "the lane left no build identity to read: "),
    ];
    for (what, plant, reason) in plants {
        for (name, lead) in leads {
            let lane = Lane::new();
            let path = lane.evidence().join(name);
            fs::remove_file(&path).unwrap();
            plant(&path);
            let (top, evidence) = (lane.scratch.0.clone(), lane.evidence());
            let (receipt, refusals) = unwaited(&path, move || {
                barrier_receipt(&top, &evidence, &no_gap).unwrap()
            });
            let shown = path.display().to_string();
            let wanted = format!(
                "{lead}unreadable {shown}: {}",
                reason.replace("{path}", &shown)
            );
            let reasons: Vec<String> = refusals
                .iter()
                .map(|refused| json::line(&refused.reason))
                .collect();
            assert!(
                reasons.contains(&format!("{wanted:?}")),
                "{what} at {name}: {reasons:?}"
            );
            assert!(
                !json::line(&receipt).contains(&format!("{name:?}")),
                "{what} at {name} is bound"
            );
        }
    }
    let lane = Lane::new();
    fs::write(lane.evidence().join("extents.json"), "{").unwrap();
    let (receipt, refusals) = barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap).unwrap();
    assert_eq!(refusals[0].code, "unbound-input");
    let Value::Object(members) = &receipt else {
        panic!("the receipt is no object");
    };
    let Some(Value::Object(inputs)) = members.get("inputs") else {
        panic!("the inputs are no object");
    };
    assert_eq!(
        json::line(inputs.get("extents.json").unwrap()),
        format!("{:?}", crate::python::hexdigest(b"{"))
    );
}

#[test]
fn a_declaration_the_scan_refuses_is_the_fault_ahead_of_a_link_at_the_extents_record() {
    let lane = Lane::new();
    let declared = lane.scratch.0.join(BARRIERS);
    fs::write(&declared, "{}").unwrap();
    let extents = lane.evidence().join("extents.json");
    fs::remove_file(&extents).unwrap();
    std::os::unix::fs::symlink("gone.json", &extents).unwrap();
    let fault = barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap).unwrap_err();
    let fault = fault.to_string();
    assert!(!fault.contains("is a symbolic link"), "{fault}");
    assert!(fault.contains(&declared.display().to_string()), "{fault}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_receipt_opens_each_file_it_binds_for_reading_once() {
    let lane = Lane::new();
    fs::write(lane.evidence().join("pins.txt"), "pin\n").unwrap();
    let declared = lane.scratch.0.join(BARRIERS);
    let mut records = Opens::own(&lane.evidence());
    let mut declaration = Opens::own(declared.parent().unwrap());
    barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap).unwrap();
    let once = |names: &[&str]| -> BTreeMap<String, usize> {
        names.iter().map(|name| ((*name).to_owned(), 1)).collect()
    };
    assert_eq!(
        records.counted(),
        once(&["extents.json", "identity.json", "pins.txt", "report.json"])
    );
    assert_eq!(declaration.counted(), once(&["expected.json"]));
}

#[test]
fn a_declaration_past_the_read_limit_ends_the_receipt_at_its_first_read() {
    let lane = Lane::new();
    let declared = lane.scratch.0.join(BARRIERS);
    let longest = usize::try_from(READ_LIMIT + 1).unwrap();
    crate::fixtures::fits(longest).expect("RLIMIT_FSIZE admits a file one byte over the limit");
    let file = fs::File::options().write(true).open(&declared).unwrap();
    file.set_len(READ_LIMIT + 1).unwrap();
    let fault = barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap).unwrap_err();
    assert_eq!(
        fault.to_string(),
        format!(
            "Crash: unreadable declaration {}: it holds more than {READ_LIMIT} bytes",
            declared.display()
        )
    );
}

#[test]
fn a_report_that_is_no_object_and_a_failed_callers_start_are_faults() {
    let lane = Lane::new();
    let failed = |_: &[Text]| {
        Err(Crash::new(Text::from(
            "scan-tag-compare callers-gaps was stopped",
        )))
    };
    let fault = barrier_receipt(&lane.scratch.0, &lane.evidence(), &failed).unwrap_err();
    assert_eq!(
        fault.to_string(),
        "Crash: scan-tag-compare callers-gaps was stopped"
    );
    fs::write(lane.evidence().join("report.json"), "[]").unwrap();
    let fault = barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap).unwrap_err();
    assert!(
        fault
            .to_string()
            .ends_with("report.json holds no JSON object"),
        "{fault}"
    );
    fs::write(lane.evidence().join("report.json"), r#"{"identity": [1]}"#).unwrap();
    let fault = barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap).unwrap_err();
    assert_eq!(
        fault.to_string(),
        "AttributeError: 'list' object has no attribute 'get'"
    );
    lane.write();
    fs::remove_file(lane.scratch.0.join(BARRIERS)).unwrap();
    let fault = barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap).unwrap_err();
    assert!(
        fault
            .to_string()
            .starts_with("Crash: unreadable declaration "),
        "{fault}"
    );
}

/// A valid list of gaps whose parse finds no room is a crash of the read, which names the
/// start and the reservation, and no run that printed another document. The stand-in prints
/// one array of 16,384 texts. Under the thread's limit the reader is refused the one
/// reservation that takes the array past 4,096 values, room for one more value, and with the
/// limit lifted the same output is the list. The control is an output that is no JSON ahead
/// of its wide array, which is the crash of a run that printed no list under the limit, on no
/// refused request, and without it. A reader on the parser that takes no refusal ends the
/// test executable at the refused reservation, through the allocation error handler. The
/// crash carries the mark of a refused reservation (`Crash::found_no_room`) and the
/// control's carries none; a start that builds its crash with no mark fails.
#[test]
fn a_list_of_gaps_whose_parse_finds_no_room_is_a_crash_of_the_read_and_no_other_list() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::starts_tests::stand_in;
    use crate::verify_receipts::test_support::{ROOM, WIDE, no_room, wide};

    let scratch = Scratch::new("barrier-gaps-no-room");
    let starts = stand_in(&scratch, "cat \"$0.printed\"\n");
    let printed = scratch.0.join("supervisor.printed");
    let evidence = scratch.0.join("evidence");
    let names = [Text::from("a::caller")];
    let gaps = |first: &str| wide(first, r#""a""#);
    let read = || {
        let gaps = super::callers_gaps(&starts, &evidence, &names);
        gaps.map(|gaps| gaps.len())
            .map_err(|crash| (crash.to_string(), crash.found_no_room()))
    };

    fs::write(&printed, gaps(r#""a""#)).unwrap();
    let fault = format!(
        "scan-tag-compare callers-gaps --evidence={} -- a::caller printed an output whose read \
         found no room: {}",
        evidence.display(),
        no_room(&gaps(r#""a""#))
    );
    assert_eq!(refusals(|| limited(ROOM, read)), (Err((fault, true)), 1));
    assert_eq!(read(), Ok(WIDE));

    fs::write(&printed, gaps("NaN")).unwrap();
    let blamed = "scan-tag-compare callers-gaps printed no list of gaps".to_owned();
    let blamed = Err((blamed, false));
    assert_eq!(refusals(|| limited(ROOM, read)), (blamed.clone(), 0));
    assert_eq!(read(), blamed);
}

/// An extents record or a build identity whose read finds no room is the fault of that read,
/// and no record the lane fails to hold. Each record stands as the honest lane wrote it with
/// one member more, an array of 16,384 numbers. Under the thread's limit the reader is
/// refused the one reservation that takes the array past 4,096 values, room for one more
/// value, and the receipt ends with the crash that names the file and that reservation. With
/// the limit lifted the same record is read and the receipt is derived. A receipt that takes
/// every crash of the read as a record it cannot read is derived under the limit, with the
/// refusal `unbound-input` for the extents record and `identity` for the build identity.
#[test]
fn a_record_whose_read_finds_no_room_is_the_fault_of_the_read_and_no_record_the_lane_lacks() {
    use crate::heap::{limited, refusals};
    use crate::verify_receipts::test_support::{ROOM, no_room, wide};

    for name in ["extents.json", "identity.json"] {
        let lane = Lane::new();
        let path = lane.evidence().join(name);
        let honest = fs::read_to_string(&path).unwrap();
        let widened = honest.replacen('{', &format!(r#"{{"samples": {}, "#, wide("0", "0")), 1);
        fs::write(&path, &widened).unwrap();
        let receipt = || {
            let derived = barrier_receipt(&lane.scratch.0, &lane.evidence(), &no_gap);
            derived
                .map(|(_, refusals)| refusals.len())
                .map_err(|fault| (fault.to_string(), fault.found_no_room()))
        };
        let fault = format!(
            "Crash: unreadable {}: {}",
            path.display(),
            no_room(&widened)
        );
        let under = refusals(|| limited(ROOM, receipt));
        assert_eq!(under, (Err((fault, true)), 1), "{name}");
        assert!(
            receipt().is_ok(),
            "{name}: with room the receipt is derived"
        );
    }
}
