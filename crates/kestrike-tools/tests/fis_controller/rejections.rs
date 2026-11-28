//! Each row of the rejection table, run through the checks in the controller's order, stops at the
//! sentence the row records, and the base inputs pass every check, so each row's rejection comes from its
//! change. Each check is a function of the decoded inputs that returns before any call, process or
//! clock reading of the controller, so a rejected input precedes every call.

use kestrike_tools::fis_controller::{
    Error, check_attachments, check_grace, check_manifest, check_operator, positive_seconds,
};
use kestrike_tools::json::Text;

use super::{Check, Stop, checks};
use crate::fis_support::Input::{Grace, Operator, Profiles};
use crate::fis_support::rejections::REJECTIONS;
use crate::fis_support::{Inputs, hardware_manifest, operator, value};

#[test]
fn each_row_of_the_rejection_table_stops_the_checks_with_its_sentence() {
    for row in REJECTIONS {
        let stopped = checks(&Inputs::changed(row.changes), &hardware_manifest());
        match stopped {
            Err((_, Stop::Rejected(sentence))) => {
                assert_eq!(sentence, row.sentence, "{}", row.case);
            }
            other => panic!("{}: {other:?}", row.case),
        }
    }
}

#[test]
fn the_base_inputs_pass_every_check() {
    assert_eq!(checks(&Inputs::base(), &hardware_manifest()), Ok(()));
}

/// A part of each of the controller's twenty rejections and of the poll's refusal, with the check that
/// gives it.
const SENTENCES: [(&str, Check); 21] = [
    ("is not a duration above zero", Check::Poll),
    ("is not an episode name of letters", Check::Manifest),
    ("declares attachment mode", Check::Manifest),
    (
        "which the manifest's eligible_types does not list",
        Check::Manifest,
    ),
    ("not a JSON boolean", Check::Manifest),
    ("enables no direction", Check::Manifest),
    ("not a whole number of milliseconds", Check::Manifest),
    ("one volume serves one mode", Check::Attachments),
    (
        "a multi-attach-one profile takes exactly one instance",
        Check::Attachments,
    ),
    ("too long for the template's episode tag", Check::Episode),
    ("too long for the receipt file name", Check::Episode),
    ("the hardware manifest names no lane role for", Check::Grace),
    ("before its case ends", Check::Profiles),
    (
        "s kill grace; lower effect_timeout_seconds or --aws-seconds",
        Check::Grace,
    ),
    ("the operator contract is", Check::Operator),
    ("operator contract keys [", Check::Operator),
    ("is not a string", Check::Operator),
    ("is not an IAM role ARN", Check::Operator),
    ("is not a list of strings", Check::Operator),
    (
        "is not a map from volume ID to a list of instance IDs",
        Check::Operator,
    ),
    ("is not a positive whole number of seconds", Check::Operator),
];

#[test]
fn the_table_holds_each_rejection_at_the_check_that_gives_it() {
    let stopped: Vec<_> = REJECTIONS
        .iter()
        .map(|row| checks(&Inputs::changed(row.changes), &hardware_manifest()))
        .collect();
    for (part, check) in SENTENCES {
        let found = stopped.iter().any(|stopped| {
            matches!(stopped, Err((at, Stop::Rejected(sentence)))
                if *at == check && sentence.to_string().contains(part))
        });
        assert!(found, "no row gives {part:?} at {check:?}");
    }
}

/// The base's phases take 889 s and its cleanup with the close-out 590 s: a case of exactly 889 s and a
/// kill grace of exactly 590 s admit the run, and a case a float's step below 889 s is rejected.
#[test]
fn a_case_at_its_phase_bound_and_a_grace_at_its_cleanup_pass() {
    let at_bounds = Inputs::changed(&[
        (
            Profiles,
            &["profiles", "fis-read-latency", "case_seconds"],
            Some("889"),
        ),
        (Grace, &[], Some("590.0")),
    ]);
    assert_eq!(checks(&at_bounds, &hardware_manifest()), Ok(()));
    let below = Inputs::changed(&[(
        Profiles,
        &["profiles", "fis-read-latency", "case_seconds"],
        Some("888.9999999999999"),
    )]);
    assert_eq!(
        checks(&below, &hardware_manifest()),
        Err((
            Check::Profiles,
            Stop::Rejected(Text::from(
                "profile fis-read-latency needs up to 889 s before its case ends, past its \
                 888.9999999999999 s case; lower effect_timeout_seconds"
            ))
        ))
    );
}

/// The poll's reader returns the seconds the text spells, the smallest float above zero included.
#[test]
fn a_poll_above_zero_reads_as_its_seconds() {
    for (poll, seconds) in [("2.5", 2.5), ("5e-324", 5e-324), (" 7 ", 7.0)] {
        let read = positive_seconds(&Text::from(poll));
        assert_eq!(read.ok(), Some(seconds), "{poll:?}");
    }
}

fn ready_and_case(ready: &'static str, case: &'static str) -> Inputs {
    Inputs::changed(&[
        (
            Profiles,
            &["profiles", "fis-read-latency", "ready_seconds"],
            Some(ready),
        ),
        (
            Profiles,
            &["profiles", "fis-read-latency", "case_seconds"],
            Some(case),
        ),
    ])
}

#[test]
fn a_fractional_phase_bound_is_above_the_whole_case_of_its_floor() {
    assert_eq!(
        checks(&ready_and_case("300.5", "889"), &hardware_manifest()),
        Err((
            Check::Profiles,
            Stop::Rejected(Text::from(
                "profile fis-read-latency needs up to 889.5 s before its case ends, past its 889 s \
                 case; lower effect_timeout_seconds"
            ))
        ))
    );
    assert_eq!(
        checks(&ready_and_case("300.5", "890"), &hardware_manifest()),
        Ok(())
    );
    assert_eq!(
        checks(&ready_and_case("300", "889"), &hardware_manifest()),
        Ok(())
    );
}

/// The phase bound is the float 9007199254741036; the whole case one below it rounds to the same float.
#[test]
fn a_whole_case_past_the_floats_precision_compares_exactly_with_the_phase_bound() {
    let large = |case: &'static str| {
        let mut inputs = Inputs::changed(&[
            (
                Profiles,
                &["profiles", "fis-read-latency", "ready_seconds"],
                Some("9007199254740992"),
            ),
            (
                Profiles,
                &["profiles", "fis-read-latency", "duration_seconds"],
                Some("1"),
            ),
            (Operator, &["effect_timeout_seconds"], Some("1")),
            (
                Profiles,
                &["profiles", "fis-read-latency", "case_seconds"],
                Some(case),
            ),
        ]);
        inputs.aws_seconds = 0.0;
        checks(&inputs, &hardware_manifest())
    };
    assert_eq!(
        large("9007199254741035"),
        Err((
            Check::Profiles,
            Stop::Rejected(Text::from(
                "profile fis-read-latency needs up to 9.0072e+15 s before its case ends, past its \
                 9007199254741035 s case; lower effect_timeout_seconds"
            ))
        ))
    );
    assert_eq!(large("9007199254741036"), Ok(()));
}

#[test]
fn the_attachment_and_grace_checks_reject_a_name_the_profiles_file_does_not_declare() {
    let contract = check_operator(&operator("2")).expect("the contract is admitted");
    let profiles = crate::fis_support::profiles();
    let manifest = check_manifest(&profiles).expect("the profiles file is admitted");
    let names = [Text::from("fis-nobody")];
    let sentence = Text::from("the FIS profiles file declares no profile 'fis-nobody'");
    let attachments = check_attachments(&manifest, &names, &contract);
    assert_eq!(
        attachments.map_err(|error| error.sentence().clone()),
        Err(sentence.clone())
    );
    match check_grace(
        &manifest,
        &names,
        &contract,
        60.0,
        900.0,
        &hardware_manifest(),
    ) {
        Err(Error::Rejected(rejected)) => assert_eq!(rejected.sentence(), &sentence),
        other => panic!("{other:?}"),
    }
}

/// The rejection sentence preserves U+0378, an unassigned Unicode code point, after JSON decoding.
#[test]
fn an_unassigned_code_point_stands_as_itself_in_a_sentence() {
    let inputs = Inputs::changed(&[(
        Operator,
        &["role_arn"],
        Some("\"arn:aws:iam::1:user/\\u0378\""),
    )]);
    assert_eq!(
        checks(&inputs, &hardware_manifest()),
        Err((
            Check::Operator,
            Stop::Rejected(Text::from(
                "role_arn 'arn:aws:iam::1:user/\u{378}' is not an IAM role ARN; the target ARNs take \
                 its partition"
            ))
        ))
    );
}

#[test]
fn the_admitted_contract_keeps_each_field_in_document_order() {
    let admitted = check_operator(&value(
        r#"{"account": "111122223333", "region": "eu-west-2",
            "role_arn": "arn:aws:iam::444455556666:role/chaos", "volumes": ["vol-b", "vol-a"],
            "attachments": {"vol-b": ["i-2"], "vol-a": ["i-1", "i-3"]},
            "effect_timeout_seconds": 7, "stop_alarms": ["alarm-z", "alarm-a"]}"#,
    ))
    .expect("the contract is admitted");
    let texts = |items: &[&str]| items.iter().copied().map(Text::from).collect::<Vec<_>>();
    assert_eq!(admitted.account(), &Text::from("111122223333"));
    assert_eq!(admitted.region(), &Text::from("eu-west-2"));
    assert_eq!(
        admitted.role_arn(),
        &Text::from("arn:aws:iam::444455556666:role/chaos")
    );
    assert_eq!(admitted.volumes(), texts(&["vol-b", "vol-a"]).as_slice());
    assert_eq!(
        admitted.attachments(),
        [
            (Text::from("vol-b"), texts(&["i-2"])),
            (Text::from("vol-a"), texts(&["i-1", "i-3"])),
        ]
        .as_slice()
    );
    assert_eq!(admitted.effect_timeout_seconds().to_string(), "7");
    assert_eq!(
        admitted.stop_alarms(),
        texts(&["alarm-z", "alarm-a"]).as_slice()
    );
    for (list, expected) in [
        ("[]", true),
        ("[\"a\", \"b\"]", true),
        ("[\"a\", 1]", false),
        ("\"a\"", false),
    ] {
        assert_eq!(
            kestrike_tools::fis_controller::strings(&value(list)),
            expected,
            "{list}"
        );
    }
}
