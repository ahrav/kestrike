use super::{Package, packages, parsed};
use crate::heap::limited;
use crate::test_run::Stop;
use crate::text::Text;

#[test]
fn an_output_that_finds_no_room_is_a_fault_and_an_output_that_is_no_json_is_a_reason() {
    let package = r#"{"name": "p", "version": "1.0.0", "manifest_path": "/t/Cargo.toml"}"#;
    let zeros = vec!["0"; 100_000].join(",");
    let limit = 1 << 20;
    assert!(zeros.len() < limit, "the output itself fits");
    let small = Text::from(format!("{{\"packages\": [{package}]}}"));
    let padded = Text::from(format!("{{\"pad\": [{zeros}], \"packages\": [{package}]}}"));
    let broken = Text::from("{");
    let fitting = limited(limit, || parsed(&small).map(packages));
    let refused = limited(limit, || parsed(&padded).map(packages));
    let unread = limited(limit, || parsed(&broken).map(packages));
    let whole = parsed(&padded).map(packages);
    let listed = Ok(Ok(vec![Package {
        name: Text::from("p"),
        version: Text::from("1.0.0"),
        manifest_path: Text::from("/t/Cargo.toml"),
        source: None,
    }]));
    assert_eq!(fitting, listed);
    assert_eq!(
        refused,
        Err(Stop::Fault(Text::from(
            "metadata: metadata.stdout does not fit in memory"
        )))
    );
    let Ok(Err(reason)) = unread else {
        panic!("an output that is no JSON is a reason: {unread:?}");
    };
    assert!(
        reason.to_string().starts_with("the output is no JSON: "),
        "{reason}"
    );
    assert_eq!(whole, listed);
}
