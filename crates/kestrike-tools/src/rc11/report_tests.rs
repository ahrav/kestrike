use std::fs;

use super::{Derived, derive};
use crate::environ::Environ;
use crate::json::{Object, Value};
use crate::python::hexdigest;
use crate::rc11::test_support::{Top, declaration, tests};
use crate::text::Text;

fn member<'v>(value: &'v Value, path: &[&str]) -> &'v Value {
    path.iter().fold(value, |value, key| match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("{key} stands")),
        _ => panic!("{key} is a member of an object"),
    })
}

fn derived(top: &Top, environ: &Environ) -> Derived {
    let revision = Text::from("0".repeat(40));
    derive(&top.path, &top.evidence, Some(&revision), true, environ)
        .unwrap_or_else(|failure| panic!("the judgment derives: {failure}"))
}

fn string(text: &str) -> Value {
    Value::String(text.into())
}

#[test]
fn a_credited_run_s_receipt_binds_every_input_and_executes_every_test() {
    let top = Top::new("rc11-receipt");
    top.evidence_for(&|_, text| text);
    let environ: Environ = vec![("GITHUB_RUN_ID".into(), "7".into())];
    let Derived {
        code,
        reason,
        report,
        receipt,
    } = derived(&top, &environ);
    assert_eq!((code, reason), (0, None));
    assert_eq!(member(&report, &["verdict"]), &string("credited"));
    let count = tests(&declaration()).len();
    assert_eq!(
        member(&receipt, &["executions"]),
        &Value::Integer(count.into())
    );
    assert_eq!(member(&receipt, &["completion"]), &string("completed"));
    assert_eq!(member(&receipt, &["ci", "GITHUB_RUN_ID"]), &string("7"));
    assert_eq!(member(&receipt, &["ci", "GITHUB_JOB"]), &Value::Null);
    assert_eq!(member(&receipt, &["revision"]), &string(&"0".repeat(40)));
    let Value::Object(inputs) = member(&receipt, &["inputs"]) else {
        panic!("the inputs are an object");
    };
    let pins = fs::read(top.evidence.join("pins.txt")).expect("reads");
    assert_eq!(inputs.get("pins.txt"), Some(&string(&hexdigest(&pins))));
    assert_eq!(inputs.get("report.json"), None);
    for key in [
        "identity.json",
        "verification/rc11/expected.json",
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
        "verification/rc11/litmus/L1-both-fences.litmus",
        "herd-L1-both-fences.argv",
    ] {
        assert!(inputs.get(key).is_some(), "{key}");
    }
    assert_eq!(inputs.len(), 2 + 3 * count + 4 + count);
    let executed = member(&receipt, &["executed"]);
    assert!(matches!(executed, Value::Array(names) if names.len() == count));
}

#[test]
fn a_refused_run_s_receipt_credits_nothing_and_names_its_completion() {
    let top = Top::new("rc11-refused");
    type Edit<'e> = &'e dyn Fn(&str, String) -> String;
    let rows: [(Edit<'_>, u8, &str); 3] = [
        (
            &|_, text| text.replace("Hash=0123abcd", ""),
            2,
            "tool failure",
        ),
        (
            &|_, text| text.replace("\nOk\n", "\nLoop Ok\n"),
            3,
            "exhausted",
        ),
        (&|_, text| text.replace("\nNo\n", "\nOk\n"), 1, "completed"),
    ];
    for (edit, wanted, completion) in rows {
        top.evidence_for(edit);
        let Derived {
            code,
            reason,
            report,
            receipt,
        } = derived(&top, &Environ::new());
        assert_eq!(code, wanted);
        assert_eq!(
            member(&report, &["reason"]),
            &string(reason.as_deref().expect("a reason"))
        );
        assert_eq!(member(&report, &["tests"]), &Value::Object(Object::new()));
        assert_eq!(member(&receipt, &["completion"]), &string(completion));
        assert_eq!(
            member(&receipt, &["executions"]),
            &Value::Integer(0u64.into())
        );
        assert_eq!(member(&receipt, &["executed"]), &Value::Array(Vec::new()));
        assert_eq!(
            member(&receipt, &["selection", "credited"]),
            &Value::Bool(false)
        );
    }
    top.evidence_for(&|_, text| text);
    fs::write(top.evidence.join("herd-L0-no-fences.exit"), "143\n").expect("writes");
    assert_eq!(
        member(&derived(&top, &Environ::new()).receipt, &["completion"]),
        &string("timeout")
    );
}

#[test]
fn evidence_or_a_declaration_of_another_shape_is_a_tool_failure_with_a_report() {
    let top = Top::new("rc11-shape");
    top.evidence_for(&|_, text| text);
    for text in [
        "[]".to_owned(),
        "{\"version\": 5}".to_owned(),
        "[".repeat(100_000),
    ] {
        fs::write(top.evidence.join("identity.json"), text).expect("writes");
        let Derived { code, reason, .. } = derived(&top, &Environ::new());
        assert_eq!(code, 2);
        assert!(
            reason
                .expect("a reason")
                .starts_with("malformed evidence: ")
        );
    }
    top.evidence_for(&|_, text| text);
    fs::write(top.evidence.join("pins.txt"), b"\xff\xfe").expect("writes");
    let receipt = derived(&top, &Environ::new()).receipt;
    assert_eq!(
        member(&receipt, &["tool", "provenance"]),
        &Value::Array(vec![string("\u{fffd}\u{fffd}")])
    );
    for root in ["[1]", "\"tests\"", "7", "true", "[]", "null"] {
        fs::write(top.path.join(crate::rc11::EXPECTED), root).expect("writes");
        let Derived {
            code,
            reason,
            receipt,
            ..
        } = derived(&top, &Environ::new());
        assert_eq!(
            (code, reason.as_deref()),
            (
                2,
                Some("relation defect: the declaration's tests are no object of test objects")
            )
        );
        assert_eq!(member(&receipt, &["bounds", "options"]), &Value::Null);
    }
}
