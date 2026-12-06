use super::{Problem, Targets};
use crate::measure::reader::FaultKind;

fn refused(text: &str) -> (String, Problem) {
    let refusal = Targets::read(text.as_bytes(), "ebs").expect_err("the file is refused");
    (refusal.path().to_owned(), refusal.problem().clone())
}

#[test]
fn a_file_with_two_rows_holds_their_ids_in_order_and_reads_no_other_member() {
    let text = r#"{"kind": "ebs", "targets": [
        {"id": "ebs.origin-load", "value": 3, "note": "the owner's"},
        {"target": "ebs.refill-time", "id": "ebs.hit-latency-p50"},
        {"id": "ebs.raw-write-rate"}
    ]}"#;
    let targets = Targets::read(text.as_bytes(), "ebs").expect("the file reads");
    assert_eq!(targets.kind(), "ebs");
    assert_eq!(
        targets.ids(),
        [
            "ebs.origin-load",
            "ebs.hit-latency-p50",
            "ebs.raw-write-rate"
        ]
    );
    assert!(targets.holds("ebs.origin-load"));
    assert!(!targets.holds("ebs.raw-read-p50"));
    assert!(!targets.holds("ebs.refill-time"));
    let other = Targets::read(br#"{"kind": "nvme", "targets": []}"#, "ebs");
    assert_eq!(
        other.map_err(|refusal| (refusal.path().to_owned(), refusal.problem().clone())),
        Err(("kind".to_owned(), Problem::Kind))
    );
    let empty = Targets::read(br#"{"kind": "ebs", "targets": []}"#, "ebs").expect("reads");
    assert!(empty.ids().is_empty());
}

#[test]
fn each_refusal_names_the_path_of_its_key() {
    let cases = [
        ("[]", "", Problem::Type("an object")),
        (r#"{"kind": "ebs"}"#, "targets", Problem::Missing),
        (r#"{"targets": []}"#, "kind", Problem::Missing),
        (r#"{"kind": "", "targets": []}"#, "kind", Problem::Empty),
        (
            r#"{"kind": 1, "targets": []}"#,
            "kind",
            Problem::Type("a string"),
        ),
        (
            r#"{"kind": "ebs", "targets": {}}"#,
            "targets",
            Problem::Type("an array"),
        ),
        (
            r#"{"kind": "ebs", "targets": [], "x": 1}"#,
            "\"x\"",
            Problem::Unknown,
        ),
        (
            r#"{"kind": "ebs", "targets": [7]}"#,
            "targets[0]",
            Problem::Type("an object"),
        ),
        (
            r#"{"kind": "ebs", "targets": [{}]}"#,
            "targets[0].id",
            Problem::Missing,
        ),
        (
            r#"{"kind": "ebs", "targets": [{"target": "ebs.origin-load"}]}"#,
            "targets[0].id",
            Problem::Missing,
        ),
        (
            r#"{"kind": "ebs", "targets": [{"id": 1}]}"#,
            "targets[0].id",
            Problem::Type("a string"),
        ),
        (
            r#"{"kind": "ebs", "targets": [{"id": "nvme.origin-load"}]}"#,
            "targets[0].id",
            Problem::Target,
        ),
        (
            r#"{"kind": "ebs", "targets": [{"id": "ebs.fill-rate"}]}"#,
            "targets[0].id",
            Problem::Target,
        ),
        (
            r#"{"kind": "ebs", "targets": [{"id": "ebsorigin-load"}]}"#,
            "targets[0].id",
            Problem::Target,
        ),
        (
            r#"{"kind": "ebs", "targets": [{"id": "ebs.origin-load"}, {"id": "ebs.origin-load"}]}"#,
            "targets[1].id",
            Problem::Repeated,
        ),
        (
            r#"{"kind": "ebs", "targets": [{"id": 1, "target": "ebs.origin-load"}]}"#,
            "targets[0].id",
            Problem::Type("a string"),
        ),
        (
            r#"{"kind": "ebs", "targets": [{"target": "ebs.origin-load", "id": "ebs.fill-rate"}]}"#,
            "targets[0].id",
            Problem::Target,
        ),
    ];
    for (text, path, problem) in cases {
        let (got_path, got) = refused(text);
        assert_eq!(got_path, path, "{text}");
        assert_eq!(got, problem, "{text}");
    }
    let (path, problem) = refused(r#"{"kind": "ebs", "kind": "ebs", "targets": []}"#);
    assert_eq!(path, "");
    let Problem::Unreadable(fault) = problem else {
        panic!("a repeated key is unreadable: {problem:?}");
    };
    assert_eq!(*fault.kind(), FaultKind::RepeatedKey("kind".to_owned()));
    assert_eq!(fault.at(), 16);
}
