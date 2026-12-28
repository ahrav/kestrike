use std::path::Path;

use super::super::third::Composed;
use super::Record;
use crate::measure::sha256;

const FIXTURES: &str =
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures";
const PHASES: &str = "[\"load\",\"steady\",\"saturation\",\"restart\",\"refill\"]";

fn golden(name: &str) -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = top.join(FIXTURES).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn third() -> Composed {
    let (composed, samples) = (golden("composed.jsonl"), golden("samples.jsonl"));
    let sealed = format!(
        "{composed}{{\"composed_sha256\":\"{}\",\"samples_sha256\":\"{}\"}}\n",
        sha256::hex(composed.as_bytes()),
        sha256::hex(samples.as_bytes())
    );
    Composed::read(sealed.as_bytes()).unwrap_or_else(|refused| panic!("{refused}"))
}

pub(in super::super) fn recorded(third: &Composed, journal: &str) -> String {
    let run = &third.run;
    format!(
        "{{\"authority\":\"fixture\",\"clock\":\"shipped\",\"commit\":\"0123456789abcdef0123456789abcdef01234567\",\"compare\":\"whole\",\"cut\":null,\"cycle\":1,\"executable_sha256\":\"5e1f00000000000000000000000000000000000000000000000000000000beef\",\"exit\":0,\"form\":1,\"journal\":\"{journal}\",\"kind\":\"{}\",\"opens\":[{{\"open\":\"cold\",\"us\":120}}],\"phases\":{PHASES},\"publications\":\"apart\",\"run\":\"{}\",\"samples_sha256\":\"{}\",\"seed\":{},\"shape\":{{\"queue_pairs\":2}},\"shape_product\":{{\"units\":64}},\"shape_run\":{{\"units\":64}},\"shape_selected\":true,\"workload_sha256\":\"{}\"}}\n",
        run.kind, run.run, third.sealed.samples_sha256, run.seed, run.workload_sha256
    )
}

fn changed(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

fn refused(record: &str) -> String {
    match Record::read(record.as_bytes(), &third()) {
        Ok(read) => panic!("the record is read: {read:?}"),
        Err(refused) => refused,
    }
}

#[test]
fn a_record_of_the_run_is_read_with_its_journal_and_one_of_another_run_or_end_is_refused_by_name() {
    let third = third();
    let record = recorded(&third, "open");
    let read = Record::read(record.as_bytes(), &third).unwrap();
    assert_eq!(read.journal, "open");
    let closed = Record::read(recorded(&third, "closed").as_bytes(), &third).unwrap();
    assert_eq!(closed.journal, "closed");

    let another =
        |key: &str| format!("the record states another {key} than the composed file's run line");
    let run = changed(&record, "\"run\":\"made-run-1\"", "\"run\":\"made-run-2\"");
    assert_eq!(refused(&run), another("run"));
    let seed = changed(&record, "\"seed\":34", "\"seed\":35");
    assert_eq!(refused(&seed), another("seed"));
    let kind = changed(&record, "\"kind\":\"made-composed\"", "\"kind\":\"made\"");
    assert_eq!(refused(&kind), another("kind"));
    let digest = &third.run.workload_sha256;
    let workload = changed(&record, digest, &"0".repeat(64));
    assert_eq!(refused(&workload), another("workload_sha256"));
    let samples = changed(&record, &third.sealed.samples_sha256, &"0".repeat(64));
    assert_eq!(
        refused(&samples),
        "the record states another samples_sha256 than the samples file's digest"
    );
    let stated = format!("\"{}\"", third.sealed.samples_sha256);
    assert_eq!(
        refused(&changed(&record, &stated, "null")),
        "the record: the member samples_sha256 is missing or of another form"
    );
    let cut = changed(&record, "\"cut\":null", "\"cut\":\"journal-full: room\"");
    assert_eq!(
        refused(&cut),
        "the record states the cut \"journal-full: room\""
    );
    let failed = changed(&record, "\"exit\":0", "\"exit\":1");
    assert_eq!(refused(&failed), "the record reads exit 1");
    let three = changed(&record, ",\"restart\",\"refill\"]", "]");
    assert_eq!(
        refused(&three),
        "the record's phases are other phases than the composed file's"
    );
}

#[test]
fn a_record_that_states_no_journal_or_lacks_a_member_or_holds_a_key_twice_is_refused() {
    let record = recorded(&third(), "open");
    let other = |key: &str| format!("the record: the member {key} is missing or of another form");
    let older = changed(&record, "\"journal\":\"open\",", "");
    assert_eq!(
        refused(&older),
        "the record states no journal: it is of a writer older than the member, and the samples of a writer older than the outcome mismatched can hold error for a completed read of other bytes"
    );
    let numbered = changed(&record, "\"journal\":\"open\"", "\"journal\":1");
    assert_eq!(refused(&numbered), other("journal"));
    let phases = format!("\"phases\":{PHASES},");
    for (member, text) in [
        (
            "commit",
            "\"commit\":\"0123456789abcdef0123456789abcdef01234567\",",
        ),
        ("cut", "\"cut\":null,"),
        ("exit", "\"exit\":0,"),
        ("phases", phases.as_str()),
        ("shape", "\"shape\":{\"queue_pairs\":2},"),
        ("shape_run", "\"shape_run\":{\"units\":64},"),
        ("shape_selected", "\"shape_selected\":true,"),
    ] {
        assert_eq!(refused(&changed(&record, text, "")), other(member));
    }
    let unread = changed(&record, "5e1f0000", "null0000");
    assert_eq!(refused(&unread), other("executable_sha256"));
    let unnamed = changed(
        &record,
        "\"5e1f00000000000000000000000000000000000000000000000000000000beef\"",
        "null",
    );
    assert_eq!(refused(&unnamed), other("executable_sha256"));
    let twice = changed(&record, "\"cycle\":1,", "\"cut\":null,");
    let repeats = refused(&twice);
    assert!(
        repeats.starts_with("the record: byte ") && repeats.ends_with("the key \"cut\" repeats"),
        "{repeats}"
    );
    assert_eq!(refused("[1]\n"), "the record is no JSON object");
    let short = refused(&record[..record.len() - 2]);
    assert!(short.starts_with("the record: byte "), "{short}");
}

#[test]
fn two_records_are_apart_in_the_first_member_of_the_build_the_shape_or_the_journal_they_state_otherwise()
 {
    let third = third();
    let record = recorded(&third, "open");
    let read = |text: &str| Record::read(text.as_bytes(), &third).unwrap();
    let own = read(&record);
    assert_eq!(own.apart(&read(&record)), None);
    let other = changed(&record, "\"clock\":\"shipped\"", "\"clock\":\"scripted\"");
    assert_eq!(own.apart(&read(&other)), None, "a member outside the pair");
    for (member, from, to) in [
        ("commit", "\"0123456789abcdef", "\"1123456789abcdef"),
        ("executable_sha256", "5e1f0000", "5e1f0001"),
        (
            "shape",
            "\"shape\":{\"queue_pairs\":2}",
            "\"shape\":{\"queue_pairs\":4}",
        ),
        (
            "shape_selected",
            "\"shape_selected\":true",
            "\"shape_selected\":false",
        ),
        (
            "shape_run",
            "\"shape_run\":{\"units\":64}",
            "\"shape_run\":{\"units\":65}",
        ),
        ("journal", "\"journal\":\"open\"", "\"journal\":\"closed\""),
    ] {
        assert_eq!(own.apart(&read(&changed(&record, from, to))), Some(member));
    }
    let both = changed(&record, "5e1f0000", "5e1f0001");
    let both = changed(&both, "\"journal\":\"open\"", "\"journal\":\"closed\"");
    assert_eq!(own.apart(&read(&both)), Some("executable_sha256"));
}

const SHAPES: [(&str, &str, &str); 3] = [
    ("shape", "\"shape\":{\"queue_pairs\":2}", "\"unknown\""),
    ("shape_selected", "\"shape_selected\":true", "\"unknown\""),
    ("shape_run", "\"shape_run\":{\"units\":64}", "[64]"),
];

#[test]
fn a_record_of_another_form_or_with_no_publications_apart_or_an_untyped_shape_member_is_refused_and_a_null_one_is_named()
 {
    let third = third();
    let record = recorded(&third, "open");
    let other = |key: &str| format!("the record: the member {key} is missing or of another form");
    let form = "the record states another form than 1";
    assert_eq!(
        refused(&changed(&record, "\"form\":1,", "\"form\":2,")),
        form
    );
    assert_eq!(
        refused(&changed(&record, "\"form\":1,", "\"form\":\"1\",")),
        form
    );
    assert_eq!(refused(&changed(&record, "\"form\":1,", "")), form);

    let repeated = "the record states no publications apart: it is of a run whose fill behind a miss could repeat the version of the object that an invalidation ended, so a hit behind them is held to neither object";
    let stated = "\"publications\":\"apart\",";
    for unstated in [
        "",
        "\"publications\":\"repeated\",",
        "\"publications\":null,",
        "\"publications\":true,",
    ] {
        assert_eq!(
            refused(&changed(&record, stated, unstated)),
            repeated,
            "{unstated}"
        );
    }

    let own = Record::read(record.as_bytes(), &third).unwrap();
    assert_eq!(own.unshaped(), None);
    for (member, stated, untyped) in SHAPES {
        let named = format!("\"{member}\":");
        let wrong = changed(&record, stated, &format!("{named}{untyped}"));
        assert_eq!(refused(&wrong), other(member), "{untyped}");
        let null = changed(&record, stated, &format!("{named}null"));
        let read = Record::read(null.as_bytes(), &third).unwrap();
        assert_eq!(read.unshaped(), Some(member));
        assert_eq!(own.apart(&read), Some(member));
    }
    let none = SHAPES.iter().fold(record, |record, (member, stated, _)| {
        changed(&record, stated, &format!("\"{member}\":null"))
    });
    let read = Record::read(none.as_bytes(), &third).unwrap();
    assert_eq!(read.unshaped(), Some("shape"), "the first of the three");
    assert_eq!(
        read.apart(&read),
        None,
        "two records that state no shape state the same"
    );
}
