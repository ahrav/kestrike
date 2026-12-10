//! Opening validates the whole record. Reading a field materializes that field from the
//! captured bytes; a full read can still fail where a single-field read fits.

use super::{INVALID, RECORD_LEVELS, Record, Verdict, parse_within, unparsed};
use crate::json::{Text, Value};

#[test]
fn opening_checks_even_the_values_no_judge_requests() {
    for bytes in [
        br#"{"extension":[{"a":1,"\u0061":2}]}"#.as_slice(),
        br#"{"key":1,"key":2,"unread":[3,]}"#,
        br#"{"x":1,"x":2} extra"#,
        br#"{"unused":{"x":1,"x":2},}"#,
        br#"{"unused":["\u12xy"]}"#,
        b"{\"x\":false,}\xff",
    ] {
        let reference = parse_within(bytes, RECORD_LEVELS).expect_err("an invalid document");
        assert_eq!(
            Record::read(bytes.to_vec()).unwrap_err(),
            unparsed("run.json", &reference)
        );
    }
}

#[test]
fn every_key_remains_observable_and_a_second_field_read_borrows_the_first_value() {
    let bytes = br#"{"\ud800":["\udc00"],"extra":{"n":-0.0},"mode":"live"}"#;
    let record = Record::read(bytes.to_vec()).unwrap();
    let surrogate = Text::from_code_points([0xd800]).unwrap();
    let first = record.get(&surrogate).unwrap().unwrap();
    let Value::Array(items) = first else {
        panic!("the extension is a list")
    };
    assert_eq!(
        items,
        &[Value::String(Text::from_code_points([0xdc00]).unwrap())]
    );
    assert!(std::ptr::eq(
        first,
        record.get(&surrogate).unwrap().unwrap()
    ));
    assert_eq!(record.get(&Text::from("absent")), Ok(None));
    let Value::Object(expected) = parse_within(bytes, RECORD_LEVELS).unwrap() else {
        panic!("a record")
    };
    assert_eq!(*record.whole().unwrap(), expected);
}

#[test]
fn a_refused_whole_record_or_field_leaves_its_bytes_available_for_a_later_read() {
    let bytes = format!("{{\"many\":[{}0],\"small\":42}}", "1,".repeat(8192)).into_bytes();
    let record = Record::read(bytes).unwrap();
    let many = Text::from("many");
    let small = Text::from("small");
    let (one, field, whole) = crate::heap::limited(1 << 16, || {
        (
            record.get(&small).unwrap().cloned(),
            record.get(&many).map(drop),
            record.whole().map(drop),
        )
    });
    let fault = Verdict::new(super::INVALID, "judge fault: MemoryError: ");
    assert_eq!(one, Some(Value::Integer(42u64.into())));
    assert_eq!(field, Err(fault.clone()));
    assert_eq!(whole, Err(fault));
    assert!(matches!(record.get(&many).unwrap(), Some(Value::Array(items)) if items.len() == 8193));
    assert_eq!(
        record.whole().unwrap().get("many"),
        record.get(&many).unwrap()
    );
}

#[test]
fn a_record_of_arrays_opens_to_its_verdict_where_each_request_past_256_bytes_is_refused() {
    let nested =
        |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels)).into_bytes();
    for levels in [1, 3, RECORD_LEVELS - 1] {
        let bytes = nested(levels);
        let opened = crate::heap::limited(256, || Record::read(bytes).err());
        assert_eq!(
            opened,
            Some(Verdict::new(INVALID, "run.json is not a JSON object")),
            "{levels} arrays"
        );
    }
}
