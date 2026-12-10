use super::{Arguments, Checker};
use crate::chaos_contract::{Parameters, Table};
use crate::json::{self, Object, Text, Value};

fn value(document: &str) -> Value {
    json::parse(document).expect("JSON")
}

fn root(argument: Option<&str>) -> Option<Vec<u8>> {
    let args = Arguments {
        root: argument.map(Text::from),
        ..Arguments::default()
    };
    let checker = Checker::new(Object::new(), args);
    assert_eq!(checker.args().root, argument.map(Text::from));
    checker
        .root()
        .map(|root| root.as_os_str().as_encoded_bytes().to_vec())
}

#[test]
fn root_is_the_pure_form_of_a_given_argument_and_absent_for_an_absent_or_empty_one() {
    assert_eq!(root(None), None);
    assert_eq!(root(Some("")), None);
    assert_eq!(root(Some(".")), Some(b".".to_vec()));
    assert_eq!(root(Some("./repo//./")), Some(b"repo".to_vec()));
    assert_eq!(
        root(Some("./repo//./tree/../")),
        Some(b"repo/tree/..".to_vec())
    );
    assert_eq!(root(Some("//a")), Some(b"//a".to_vec()));
    assert_eq!(root(Some("///a/")), Some(b"/a".to_vec()));
}

#[test]
fn unknown_and_parameters_write_their_findings_in_the_order_the_validator_reads() {
    let mut checker = Checker::new(Object::new(), Arguments::default());
    let Value::Object(fence) = value(r#"{"z": 1, "id": "f", "b": 2}"#) else {
        panic!("an object");
    };
    checker.unknown(Some(&Text::from("f")), Table::Fence, &fence);
    checker.parameters(
        None,
        Parameters::LoadDelivery,
        &value(r#"{"y": -1, "x": "a"}"#),
    );
    checker.parameters(Some(&Text::new()), Parameters::Fault, &value("[]"));
    checker.parameters(
        Some(&Text::from("s")),
        Parameters::Fault,
        &value(r#"{"kind": " ", "target": "t", "rate": "1", "min_share": 0, "quantile": 1.5}"#),
    );
    let findings: Vec<String> = checker.findings().iter().map(Text::to_string).collect();
    assert_eq!(
        findings,
        [
            "f: unknown-field: fence field 'b' is not part of the schema",
            "f: unknown-field: fence field 'z' is not part of the schema",
            "ledger: bad-parameter: load_delivery.y is a number of at least 0",
            "ledger: bad-parameter: load_delivery.x must be a number; only no field may hold text",
            "ledger: bad-parameter: fault must be an object",
            "s: bad-parameter: fault.kind must be text",
            "s: bad-parameter: fault.rate must be a number; only kind, target may hold text",
            "s: bad-parameter: fault.min_share is a share: from 0 to 1, below 1 for a maximum and above 0 for a minimum, so that some run can miss it",
            "s: bad-parameter: fault.quantile is a quantile above 0 and at most 1",
        ]
    );
}
