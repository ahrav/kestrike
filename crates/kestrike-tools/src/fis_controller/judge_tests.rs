use super::*;
use crate::host_stop::{Delivered, Signal};
use crate::paths::tests::Scratch;

fn field<'a>(value: &'a Value, key: &str) -> &'a Value {
    let Value::Object(object) = value else {
        panic!("expected an object for {key}")
    };
    object.get(key).unwrap_or_else(|| panic!("missing {key}"))
}

fn string(value: &Value) -> &str {
    let Value::String(value) = value else {
        panic!("expected a string")
    };
    value.to_str().expect("UTF-8 fixture")
}

#[test]
fn a_signal_after_registry_admission_precedes_the_local_judgment() {
    let table = json::parse(include_str!("../hardware_lane/judge_recorded.json")).unwrap();
    let Value::Array(launches) = field(&table, "judge_launch") else {
        panic!("expected launches")
    };
    let launch = launches
        .iter()
        .find(|row| string(field(row, "name")) == "the launched identity")
        .unwrap();
    let scratch = Scratch::new("completed-judgment");
    let manifest = scratch.0.join("manifest.json");
    std::fs::write(
        &manifest,
        string(field(field(&table, "manifests"), "plain")),
    )
    .unwrap();
    let receipt = json::text(field(
        field(&table, "receipts"),
        string(field(launch, "receipt_of")),
    ));
    let judgment = Judgment {
        top: &scratch.0,
        hardware_manifest: &manifest,
        receipt: receipt.as_bytes(),
        identity: field(launch, "expected"),
        environ: &vec![],
        limit: Duration::ZERO,
    };
    for armed in [false, true] {
        let store = Delivered::new();
        let mut record = Record::new(&store);
        if armed {
            record.arm();
        }
        let result = judge_with(&mut record, &judgment, |_, path, receipt| {
            let judged = judge_launch(path, receipt, judgment.identity, |_| Ok(()));
            assert!(matches!(&judged, Ok(reasons) if reasons.is_empty()));
            store.deliver(Signal::Terminate);
            judged
        });
        if armed {
            assert_eq!(result, Err(Interrupted(Signal::Terminate)));
        } else {
            assert_eq!(result, Ok(Judged::Reasons(vec![])));
            assert_eq!(store.stored(), Some(Signal::Terminate));
        }
    }
}
