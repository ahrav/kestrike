use std::fs;

use super::{Derived, derive};
use crate::environ::Environ;
use crate::json::{Object, Value};
use crate::python::hexdigest;
use crate::rc11::test_support::{Top, declaration, tests};
use crate::rc11::{AARCH64, RC11};
use crate::text::Text;

fn member<'v>(value: &'v Value, path: &[&str]) -> &'v Value {
    path.iter().fold(value, |value, key| match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("{key} stands")),
        _ => panic!("{key} is a member of an object"),
    })
}

fn derived(top: &Top, environ: &Environ) -> Derived {
    let revision = Text::from("0".repeat(40));
    derive(
        &top.path,
        &RC11,
        &top.evidence,
        Some(&revision),
        true,
        environ,
    )
    .unwrap_or_else(|failure| panic!("the judgment derives: {failure}"))
}

use super::string;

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
    let mut names: Vec<Value> = tests(&declaration())
        .iter()
        .map(|(name, _)| Value::String(name.clone()))
        .collect();
    names.sort_by_key(crate::json::text);
    assert_eq!(member(&receipt, &["executed"]), &Value::Array(names));
    assert_eq!(
        member(&receipt, &["selection", "credited"]),
        &Value::Bool(true)
    );
    assert_eq!(member(&receipt, &["selection", "reason"]), &Value::Null);
}

#[test]
fn a_refused_run_s_receipt_credits_nothing_and_names_its_completion() {
    let top = Top::new("rc11-refused");
    type Edit<'e> = &'e dyn Fn(&str, String) -> String;
    let rows: [(Edit<'_>, u8, &str, &str); 3] = [
        (
            &|_, text| text.replace("Hash=0123abcd", ""),
            2,
            "tool failure",
            "C0-cutoff-production-pin-first prints 0 Hash lines",
        ),
        (
            &|_, text| text.replace("\nOk\n", "\nLoop Ok\n"),
            3,
            "exhausted",
            "C1-cutoff-read-first reports Loop Ok: the unrolling bound cut the exploration",
        ),
        (
            &|_, text| text.replace("\nNo\n", "\nOk\n"),
            1,
            "completed",
            "C0-cutoff-production-pin-first Never needs No with zero positives over a nonempty domain, not Ok 0 3",
        ),
    ];
    for (edit, wanted, completion, words) in rows {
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
        assert_eq!(reason.as_deref(), Some(words));
        assert_eq!(member(&receipt, &["detail"]), &string(words));
        assert_eq!(member(&receipt, &["selection", "reason"]), &string(words));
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

#[test]
fn the_receipt_binds_the_bytes_the_judgment_read() {
    let top = Top::new("rc11-reads");
    top.evidence_for(&|_, text| text);
    let path = top.evidence.join("herd-L1-both-fences.txt");
    let judged = fs::read(&path).expect("reads");
    let mut reads = crate::rc11::reads::Reads::new();
    assert_eq!(reads.bytes(&path).expect("reads"), judged.as_slice());
    fs::write(&path, b"changed").expect("writes");
    assert_eq!(reads.digest(&path).expect("digests"), hexdigest(&judged));
    let litmus = top.litmus("L1-both-fences");
    let committed = fs::read(&litmus).expect("reads");
    fs::write(&path, &judged).expect("writes");
    let expected = crate::json::parse(
        &fs::read_to_string(top.path.join(crate::rc11::EXPECTED)).expect("reads"),
    )
    .expect("parses");
    let mut reads = crate::rc11::reads::Reads::new();
    super::judge(&top.path, &RC11, &top.evidence, &expected, true, &mut reads).expect("credited");
    fs::write(&path, b"changed").expect("writes");
    fs::write(&litmus, b"changed").expect("writes");
    let inputs =
        super::inputs(&top.path, &RC11, &top.evidence, &mut reads).expect("the inputs read");
    assert_eq!(
        inputs.get("herd-L1-both-fences.txt"),
        Some(&string(&hexdigest(&judged)))
    );
    assert_eq!(
        inputs.get("verification/rc11/litmus/L1-both-fences.litmus"),
        Some(&string(&hexdigest(&committed)))
    );
}

#[test]
fn a_credited_receipt_holds_the_fixed_fields_and_each_digest_of_its_inputs() {
    let top = Top::new("rc11-fields");
    top.evidence_for(&|_, text| text);
    let receipt = derived(&top, &Environ::new()).receipt;
    for (key, value) in [
        ("job", "rc11"),
        ("lane", "rc11"),
        ("replay", "bash scripts/rust-lane.sh rc11"),
    ] {
        assert_eq!(member(&receipt, &[key]), &string(value), "{key}");
    }
    for key in ["module", "violation", "detail"] {
        assert_eq!(member(&receipt, &[key]), &Value::Null, "{key}");
    }
    assert_eq!(member(&receipt, &["failed"]), &Value::Array(Vec::new()));
    assert_eq!(
        member(&receipt, &["assumptions"]),
        &Value::Array(vec![
            string("finite C11/RC11 litmus evidence for the inventoried encodings only"),
            string("the Rust translation, compiler and hardware obligations stay separate"),
        ])
    );
    assert_eq!(
        crate::json::text(member(&receipt, &["bounds", "options"])),
        r#"["-model","rc11.cat","-speedcheck","false"]"#
    );
    let Value::Object(inputs) = member(&receipt, &["inputs"]) else {
        panic!("the inputs are an object");
    };
    for (name, digest) in inputs.iter() {
        let name = name.to_str().expect("ASCII");
        let path = if name.contains('/') {
            top.path.join(name)
        } else {
            top.evidence.join(name)
        };
        assert_eq!(
            digest,
            &string(&hexdigest(&fs::read(&path).expect("reads"))),
            "{name}"
        );
    }
    let tests = member(&receipt, &["bounds", "tests", "L1-both-fences"]);
    assert_eq!(
        crate::json::text(tests),
        r#"{"outcome":"Never","positive":0,"negative":3,"states":4}"#
    );
}

#[test]
fn a_declaration_with_a_non_finite_option_gets_a_report_and_a_receipt() {
    let top = Top::new("rc11-nan");
    top.evidence_for(&|_, text| text);
    let declared = fs::read_to_string(top.path.join(crate::rc11::EXPECTED)).expect("reads");
    let planted = declared.replacen("\"-model\",", "NaN, \"-model\",", 1);
    assert_ne!(planted, declared);
    fs::write(top.path.join(crate::rc11::EXPECTED), planted).expect("writes");
    let evidence = top.evidence.display().to_string();
    let args: Vec<std::ffi::OsString> = [
        "judge",
        "--evidence",
        &evidence,
        "--revision",
        &"0".repeat(40),
    ]
    .iter()
    .map(Into::into)
    .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = crate::rc11::command::command(&top.path, &args, &Environ::new(), &mut out, &mut err);
    assert_eq!(code, 2, "{}", String::from_utf8_lossy(&err));
    let receipt =
        fs::read_to_string(top.evidence.join("receipt.json")).expect("the receipt stands");
    assert!(receipt.contains("\"options\": [\n      NaN,"), "{receipt}");
}

#[test]
fn derive_binds_the_bytes_its_own_judgment_read() {
    let top = Top::new("rc11-derive-reads");
    top.evidence_for(&|_, text| text);
    let path = top.evidence.join("herd-L1-both-fences.txt");
    let pins = top.evidence.join("pins.txt");
    let (judged, pinned) = (
        fs::read(&path).expect("reads"),
        fs::read(&pins).expect("reads"),
    );
    let mut reads = crate::rc11::reads::Reads::new();
    let revision = Text::from("0".repeat(40));
    super::derive_reading(
        &top.path,
        &RC11,
        &top.evidence,
        Some(&revision),
        true,
        &Environ::new(),
        &mut reads,
    )
    .unwrap_or_else(|failure| panic!("{failure}"));
    fs::write(&path, b"changed").expect("writes");
    fs::write(&pins, b"- changed\n").expect("writes");
    let Derived { receipt, code, .. } = super::derive_reading(
        &top.path,
        &RC11,
        &top.evidence,
        Some(&revision),
        true,
        &Environ::new(),
        &mut reads,
    )
    .unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(code, 0);
    assert_eq!(
        member(&receipt, &["inputs", "herd-L1-both-fences.txt"]),
        &string(&hexdigest(&judged))
    );
    assert_eq!(
        member(&receipt, &["inputs", "pins.txt"]),
        &string(&hexdigest(&pinned))
    );
    assert_eq!(
        member(&receipt, &["tool", "provenance"]),
        &Value::Array(vec![string(
            std::str::from_utf8(&pinned).expect("UTF-8").trim_end()
        )])
    );
}

#[test]
fn a_link_at_an_evidence_name_is_refused_with_the_file_s_name() {
    let top = Top::new("rc11-links");
    top.evidence_for(&|_, text| text);
    let identity = top.evidence.join("identity.json");
    let inside = top.evidence.join("identity-target.json");
    fs::rename(&identity, &inside).expect("moves");
    std::os::unix::fs::symlink(&inside, &identity).expect("links");
    let Derived { code, reason, .. } = derived(&top, &Environ::new());
    assert_eq!(
        (code, reason),
        (
            2,
            Some(format!("{} is a symbolic link", identity.display()))
        )
    );
    fs::remove_file(&identity).expect("removes");
    fs::rename(&inside, &identity).expect("moves");
    let run = top.evidence.join("herd-L1-both-fences.exit");
    let outside = top.path.join("exit-elsewhere");
    fs::rename(&run, &outside).expect("moves");
    std::os::unix::fs::symlink(&outside, &run).expect("links");
    let Derived { code, reason, .. } = derived(&top, &Environ::new());
    assert_eq!(
        (code, reason),
        (2, Some(format!("{} is a symbolic link", run.display())))
    );
    fs::remove_file(&run).expect("removes");
    fs::rename(&outside, &run).expect("moves");
    assert_eq!(derived(&top, &Environ::new()).code, 0);
}

#[test]
fn a_link_at_pins_txt_is_refused_and_binds_no_target_s_lines_or_digest() {
    let top = Top::new("rc11-pins-link");
    top.evidence_for(&|_, text| text);
    let pins = top.evidence.join("pins.txt");
    let target = top.path.join("pins-elsewhere.txt");
    fs::write(&target, "- target\n").expect("writes");
    fs::remove_file(&pins).expect("removes");
    std::os::unix::fs::symlink(&target, &pins).expect("links");
    let Derived {
        code,
        reason,
        receipt,
        ..
    } = derived(&top, &Environ::new());
    assert_eq!(
        (code, reason),
        (2, Some(format!("{} is a symbolic link", pins.display())))
    );
    assert_eq!(
        member(&receipt, &["tool", "provenance"]),
        &Value::Array(Vec::new())
    );
    let Value::Object(inputs) = member(&receipt, &["inputs"]) else {
        panic!("the inputs are an object");
    };
    assert_eq!(inputs.get("pins.txt"), None);
    fs::remove_file(&pins).expect("removes");
    fs::copy(&target, &pins).expect("copies");
    let Derived { code, receipt, .. } = derived(&top, &Environ::new());
    assert_eq!(code, 0);
    assert_eq!(
        member(&receipt, &["tool", "provenance"]),
        &Value::Array(vec![string("- target")])
    );
    assert_eq!(
        member(&receipt, &["inputs", "pins.txt"]),
        &string(&hexdigest(b"- target\n"))
    );
}

#[test]
fn a_pins_txt_past_its_lines_or_its_bytes_is_a_tool_failure_that_states_no_provenance() {
    let top = Top::new("rc11-pins-bounds");
    top.evidence_for(&|_, text| text);
    let pins = top.evidence.join("pins.txt");
    let at = "- pin\n".repeat(4096);
    fs::write(&pins, &at).expect("writes");
    let Derived { code, receipt, .. } = derived(&top, &Environ::new());
    assert_eq!(code, 0);
    assert_eq!(
        member(&receipt, &["tool", "provenance"]),
        &Value::Array(vec![string("- pin"); 4096])
    );
    for (text, bound) in [
        (format!("{at}- pin\n"), "more than 4096 lines"),
        ("\u{1}".repeat((1 << 20) + 1), "more than 1048576 bytes"),
    ] {
        fs::write(&pins, &text).expect("writes");
        let Derived {
            code,
            reason,
            receipt,
            ..
        } = derived(&top, &Environ::new());
        assert_eq!(
            (code, reason),
            (2, Some(format!("pins.txt holds {bound}"))),
            "{bound}"
        );
        assert_eq!(
            member(&receipt, &["completion"]),
            &string("tool failure"),
            "{bound}"
        );
        assert_eq!(
            member(&receipt, &["tool", "provenance"]),
            &Value::Array(Vec::new()),
            "{bound}"
        );
    }
}

#[test]
fn a_refused_evidence_name_gets_no_digest_in_the_receipt() {
    let top = Top::new("rc11-refused-digest");
    top.evidence_for(&|_, text| text);
    let identity = top.evidence.join("identity.json");
    let inside = top.evidence.join("identity-target.json");
    fs::rename(&identity, &inside).expect("moves");
    std::os::unix::fs::symlink(&inside, &identity).expect("links");
    let Derived { code, receipt, .. } = derived(&top, &Environ::new());
    assert_eq!(code, 2);
    let Value::Object(inputs) = member(&receipt, &["inputs"]) else {
        panic!("the inputs are an object");
    };
    assert_eq!(inputs.get("identity.json"), None);
    assert!(inputs.get("identity-target.json").is_none());
    fs::remove_file(&identity).expect("removes");
    fs::rename(&inside, &identity).expect("moves");
    let run = top.evidence.join("herd-L1-both-fences.exit");
    let outside = top.path.join("exit-elsewhere");
    fs::rename(&run, &outside).expect("moves");
    std::os::unix::fs::symlink(&outside, &run).expect("links");
    let Derived { code, receipt, .. } = derived(&top, &Environ::new());
    assert_eq!(code, 2);
    let Value::Object(inputs) = member(&receipt, &["inputs"]) else {
        panic!("the inputs are an object");
    };
    assert_eq!(inputs.get("herd-L1-both-fences.exit"), None);
    assert!(inputs.get("herd-L1-both-fences.txt").is_some());
    fs::remove_file(&run).expect("removes");
    fs::rename(&outside, &run).expect("moves");
    let Derived { code, receipt, .. } = derived(&top, &Environ::new());
    assert_eq!(code, 0);
    let bytes = fs::read(&run).expect("reads");
    assert_eq!(
        member(&receipt, &["inputs", "herd-L1-both-fences.exit"]),
        &string(&hexdigest(&bytes))
    );
}

#[test]
fn a_receipt_of_the_aarch64_set_names_its_module_and_binds_that_set_s_declaration_and_litmus_files()
{
    let top = Top::of(&AARCH64, "rc11-aarch64-receipt");
    top.evidence_for(&|_, text| text);
    let revision = Text::from("0".repeat(40));
    let Derived { code, receipt, .. } = derive(
        &top.path,
        &AARCH64,
        &top.evidence,
        Some(&revision),
        true,
        &Environ::new(),
    )
    .unwrap_or_else(|failure| panic!("the judgment derives: {failure}"));
    assert_eq!(code, 0);
    for (key, value) in [
        ("job", "rc11"),
        ("lane", "rc11"),
        ("module", "aarch64"),
        ("replay", "bash scripts/rust-lane.sh rc11"),
    ] {
        assert_eq!(member(&receipt, &[key]), &string(value), "{key}");
    }
    assert_eq!(
        member(&receipt, &["assumptions"]),
        &Value::Array(vec![
            string(
                "finite litmus evidence under herd7's aarch64.cat for the declared instruction sequences only"
            ),
            string(
                "the emitted machine code, the kernel and the processor obligations stay separate"
            ),
        ])
    );
    assert_eq!(
        crate::json::text(member(&receipt, &["bounds", "options"])),
        r#"["-model","aarch64.cat","-speedcheck","false"]"#
    );
    let names = [
        "K0-clock-writer-fenced",
        "K1-clock-writer-fence-dropped",
        "K2-clock-opening-barrier-dropped",
        "K3-clock-closing-barrier-dropped",
        "K4-clock-even-store-plain",
        "K5-clock-writer-load-fence",
        "K6-clock-writer-fenced-two-updates",
        "K7-clock-second-update-load-fence",
    ];
    assert_eq!(
        member(&receipt, &["executed"]),
        &Value::Array(names.into_iter().map(string).collect())
    );
    let Value::Object(inputs) = member(&receipt, &["inputs"]) else {
        panic!("the inputs are an object");
    };
    let committed: Vec<&str> = inputs
        .iter()
        .filter_map(|(name, _)| name.to_str())
        .filter(|name| name.contains('/'))
        .collect();
    let mut wanted = vec![
        "scripts/test-inventory.json".to_owned(),
        "scripts/test-registry.json".to_owned(),
        "verification/obligations.json".to_owned(),
        "verification/aarch64/expected.json".to_owned(),
    ];
    wanted.extend(
        names
            .iter()
            .map(|name| format!("verification/aarch64/litmus/{name}.litmus")),
    );
    assert_eq!(committed, wanted);
    for name in committed {
        assert_eq!(
            inputs.get(name),
            Some(&string(&hexdigest(
                &fs::read(top.path.join(name)).expect("reads")
            ))),
            "{name}"
        );
    }
}
