use super::named;
use crate::heap::limited;
use crate::json::Value;
use crate::test_run::Stop;
use crate::text::Text;

#[test]
fn a_build_line_that_finds_no_room_is_a_fault_and_a_line_that_is_no_json_is_skipped() {
    let artifact = r#"{"reason": "compiler-artifact", "executable": "/t/lib", "profile": {"test": true}, "target": {"kind": ["lib"]}}"#;
    let long = format!("{{\"pad\": [{}]}}", vec!["0"; 100_000].join(","));
    let limit = 1 << 20;
    assert!(long.len() < limit, "the line itself fits");
    let small = Text::from(format!("no JSON\n{artifact}\n"));
    let padded = Text::from(format!("no JSON\n{artifact}\n{long}\n"));
    let fitting = limited(limit, || named(&small));
    let refused = limited(limit, || named(&padded));
    let whole = named(&padded);
    let executables = Ok(vec![Value::String(Text::from("/t/lib"))]);
    assert_eq!(fitting, executables);
    assert_eq!(
        refused,
        Err(Stop::Fault(Text::from(
            "build: line 3 of build.stdout does not fit in memory"
        )))
    );
    assert_eq!(whole, executables);
}
