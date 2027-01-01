//! The split of a targets file for a judge run of the measure.

use super::super::io2::relay::{CAPTURED, Copied, NONE, REPEATED, RETIRED, SUFFIX as CAPTURE};
use super::rows::{FILL, HIT, ROWS, copy_of, id};

/// The hit row of the measure with a figure that a double rounds, an integer past a double's 53 bits and an escaped text.
const OWN: &str = r#""measure": "below", "value": 0.10500000000000000001, "n": 18446744073709551615, "limit": {"terms": [{"on": true}, {"by": null}], "why": "a \"rate\""}"#;
/// The fill row of the measure, which shares no member's value with the hit row.
const FILLS: &str = r#""measure": "above", "value": 1.25, "n": 370, "limit": {"terms": [], "why": "a transfer"}, "runs": 5"#;

fn file(rows: &[String]) -> Vec<u8> {
    format!("{{\"kind\": \"io2\", \"targets\": [{}]}}", rows.join(", ")).into_bytes()
}

fn row(id: &str, members: &str) -> String {
    format!("{{\"id\": \"{id}\", {members}}}")
}

/// The copy for a row of the measure holds that row alone, under the judge's name and with each figure as the file spells
/// it, out of a file that holds each id of the kind's sealed rows, a row of another module and rows whose ids stand near the
/// measure's own. Out of a file with both rows of the measure each copy holds the figures of its own row, which differ in
/// every member. So it routes no sealed id, and the io2 module's two copies of a file hold the same bytes with either row
/// of the measure in it, or both, as with none. A copy that asks no row holds none.
#[test]
fn the_split_routes_each_row_of_the_measure_and_no_sealed_id() {
    let sealed = NONE.iter().map(|name| format!("io2.{name}"));
    let twins = CAPTURED.iter().map(|name| format!("io2.{name}{CAPTURE}"));
    let near = [
        "hit-latency-p99-duties",
        "hit-latency-p50-duties-capture",
        "fill-latency-p99-journal",
    ];
    let near = near.iter().map(|name| format!("io2.{name}"));
    let others: Vec<String> = (sealed.chain(twins).chain(near))
        .map(|id| row(&id, r#""value": 1"#))
        .collect();
    let (first, last) = others.split_at(4);
    let own = row("io2.hit-latency-p99-duties-capture", OWN);
    let whole = file(&[first, std::slice::from_ref(&own), last].concat());
    let copy = String::from_utf8(copy_of(&whole, &[HIT]).unwrap()).unwrap();
    let expected = concat!(
        r#"{"kind":"io2","targets":[{"id":"io2.hit-latency-p99","measure":"below","value":0.10500000000000000001,"#,
        r#""n":18446744073709551615,"limit":{"terms":[{"on":true},{"by":null}],"why":"a \"rate\""}}]}"#
    );
    assert_eq!(copy, expected);
    let fills = concat!(
        r#"{"kind":"io2","targets":[{"id":"io2.fill-latency-p99","measure":"above","value":1.25,"n":370,"#,
        r#""limit":{"terms":[],"why":"a transfer"},"runs":5}]}"#
    );
    let fill = row("io2.fill-latency-p99-duties-capture", FILLS);
    let both = file(&[others.as_slice(), &[own, fill]].concat());
    for (name, expected) in [(HIT, expected), (FILL, fills)] {
        let copy = String::from_utf8(copy_of(&both, &[name]).unwrap()).unwrap();
        assert_eq!(copy, expected);
    }
    let without = file(&others);
    for rows in [copy_of(&both, &[]), copy_of(&without, &ROWS)] {
        assert_eq!(rows.unwrap(), br#"{"kind":"io2","targets":[]}"#);
    }
    for arm in [Copied::None, Copied::Capture] {
        let copy = |file: &[u8]| super::super::io2::relay::copy_of(file, arm).unwrap();
        for file in [&whole, &both] {
            assert_eq!(copy(file), copy(&without), "{arm:?}");
        }
    }
    for name in ROWS {
        assert!(!others.contains(&row(&id("io2", name), r#""value": 1"#)));
    }
}

/// A file that the judge would refuse whole gives no copy, whichever of its rows is at fault: an id that stands twice, the
/// measure's own among them, a row with the retired member, a row of another kind, and a text that is no targets file.
#[test]
fn a_targets_file_that_the_judge_refuses_gives_no_copy() {
    let own = || row("io2.hit-latency-p99-duties-capture", OWN);
    let other = |id: &str, members: &str| file(&[own(), row(id, members)]);
    for (targets, named) in [
        (file(&[own(), own()]), REPEATED),
        (other("io2.other", r#""target": 1"#), RETIRED),
        (
            other("hdd.hit-latency-p99", r#""value": 1"#),
            "no object of a kind",
        ),
        (b"[]".to_vec(), "no object of a kind"),
    ] {
        let why = copy_of(&targets, &ROWS).expect_err(named);
        assert!(why.contains(named), "{why}");
    }
}
