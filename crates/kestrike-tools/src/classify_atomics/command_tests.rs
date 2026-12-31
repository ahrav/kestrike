use std::ffi::OsString;
use std::io::{self, Write};

use super::command;
use crate::classify_atomics::test_support::{member, top};
use crate::json::{self, Value};
use crate::text::Text;

struct Broken;

impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("refused"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn ran(args: &[&str]) -> (u8, String, String) {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(&top(), &args, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// The committed inventory is named in its option here, and the replay's rows take it by default:
/// the check declares it either way, so no witness of a record's own list is left unplaced.
#[cfg(target_os = "linux")]
#[test]
fn the_check_command_reports_needs_kernel_surfaces_without_credit() {
    let inventory = top().join("scripts/test-inventory.json");
    let (code, out, err) = ran(&["check", "--inventory", inventory.to_str().unwrap()]);
    assert_eq!((code, err.as_str()), (0, ""));
    let document = json::parse(&out).unwrap();
    assert_eq!(member(&document, "refusals"), &Value::Array(Vec::new()));
    let reported = matches!(member(&document, "reported"), Value::Array(r) if !r.is_empty());
    assert_eq!(member(&document, "credited"), &Value::Bool(!reported));
    assert!(
        out.starts_with("{\n \"command\": \"check\",\n \"refusals\": [],\n \"dispositions\": {\n")
    );
    assert!(out.ends_with("\n}\n"));
}

#[test]
fn a_usage_fault_writes_the_usage_and_returns_2() {
    let usage = "usage: classify-atomics [-h] [--census CENSUS] [--catalog CATALOG]\n";
    let rows = [
        (
            vec![],
            "classify-atomics: error: the following arguments are required: command\n",
        ),
        (
            vec!["nope"],
            "classify-atomics: error: argument command: invalid choice: 'nope' (choose from 'check')\n",
        ),
        (
            vec!["check", "--bogus"],
            "classify-atomics: error: unrecognized arguments: --bogus\n",
        ),
        (
            vec!["check", "--c", "x"],
            "classify-atomics: error: ambiguous option: --c could match --census, --catalog\n",
        ),
    ];
    for (args, last) in rows {
        let (code, out, err) = ran(&args);
        assert_eq!((code, out.as_str()), (2, ""), "{args:?}");
        assert!(
            err.starts_with(usage) && err.ends_with(last),
            "{args:?}: {err}"
        );
    }
    let (code, out, err) = ran(&["--help"]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.starts_with(usage) && out.contains("  --inventory INVENTORY\n"));
}

#[test]
fn an_input_that_cannot_be_read_writes_the_error_line_and_returns_2() {
    let missing = top().join("verification/atomics/no-such-census.json");
    let missing = missing.to_str().unwrap();
    let not_json = top().join("Cargo.toml");
    let not_json = not_json.to_str().unwrap();
    for args in [
        vec!["check", "--census", missing],
        vec!["check", "--catalog", not_json],
        vec!["--inventory", missing, "check"],
    ] {
        let (code, out, err) = ran(&args);
        assert_eq!((code, err.as_str()), (2, ""), "{args:?}");
        let line = json::parse(&out).unwrap();
        assert_eq!(member(&line, "command"), &Value::String("check".into()));
        assert!(
            matches!(member(&line, "error"), Value::String(e) if e.to_string().starts_with(args[args.len() - 1]) || e.to_string().starts_with(args[1]))
        );
        assert!(
            out.ends_with("}\n") && out.matches('\n').count() == 1,
            "{out}"
        );
    }
}

/// A record's job that is a list ends the witness reader with an end that names the job, ahead of any
/// read of the sources. The control arm gives the same test a job that is a text: the reader is asked
/// for that test and job with no module, since the record names none.
#[test]
fn a_record_s_job_that_is_a_list_ends_the_witness_reader() {
    use crate::classify_atomics::judge::Lane;
    use crate::classify_atomics::{End, Witness};

    let test = Value::String("no_such_witness_test".into());
    let listed = Value::Array(vec![Value::String("workspace".into())]);
    let mut asked = Vec::new();
    let mut cited = |test: &Text, job: &Text, module: Option<&Text>| {
        asked.push((test.clone(), job.clone(), module.cloned()));
        Ok(String::new())
    };
    let lane = |job| Some(Lane { job, module: None });
    let ended = super::witness(&mut cited, &test, lane(&listed));
    assert!(
        matches!(&ended, Err(End::Witness(reason)) if reason == "the record's job ['workspace'] is a list or an object")
    );
    let named = Value::String("workspace".into());
    let read = super::witness(&mut cited, &test, lane(&named));
    assert!(matches!(read, Ok(Witness::Text(text)) if text.is_empty()));
    let once = (
        Text::from("no_such_witness_test"),
        Text::from("workspace"),
        None,
    );
    assert_eq!(asked, [once]);
}

/// A declaration takes an inventory that the selector's schema admits. One in which targets of two
/// crates hold one job ends the check with the schema's reason, where the last holder read would
/// otherwise give the witness its text.
#[test]
fn an_inventory_with_two_holders_of_a_job_ends_the_check() {
    let held = |name: &str| {
        format!(
            r#""{name}": {{"targets": ["{name}"], "required": {{"{name}":
                {{"catalog": "workspace", "modules": ["m"], "tests": ["{name}::t"]}}}}}}"#
        )
    };
    let scoped = r#"{"crate": "one", "target": "one", "tests": ["m::t"]}"#;
    let baseline = "0".repeat(40);
    let inventory = |ordinary: &str| {
        let text = format!(
            r#"{{"baseline": "{baseline}", "loom": {{}}, "miri": {scoped}, "qemu": {scoped},
                "miri_sweep": {{"seeds": 1, "tests": ["m::t"]}}, "ordinary": {{{ordinary}}}}}"#
        );
        json::parse(&text).unwrap()
    };
    let catalog = json::parse(r#"{"records": []}"#).unwrap();
    let ended = |ordinary: &str| {
        let declared = super::declared(&top(), &catalog, &inventory(ordinary));
        declared.unwrap_err().to_string()
    };
    let twice = ended(&format!("{}, {}", held("one"), held("two")));
    let words = "targets one and two both hold the catalog's workspace tests";
    assert!(twice.contains(words), "{twice}");
    let once = ended(&held("one"));
    assert!(
        once.contains("the qualified entry needs a map of lanes"),
        "{once}"
    );
}

#[test]
fn an_end_of_the_judgment_writes_one_line_and_returns_1() {
    let census = top().join("verification/atomics/census.json");
    let (code, out, err) = ran(&["check", "--catalog", census.to_str().unwrap()]);
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            1,
            "",
            "classify-atomics: the catalog's records cannot be read\n"
        )
    );
}

#[test]
fn a_failed_write_returns_120() {
    let args = [OsString::from("--help")];
    let mut err = Vec::new();
    assert_eq!(command(&top(), &args, &mut Broken, &mut err), 120);
    assert!(
        String::from_utf8(err)
            .unwrap()
            .starts_with("classify-atomics: standard output: ")
    );
    let mut out = Vec::new();
    assert_eq!(command(&top(), &[], &mut out, &mut Broken), 120);
    assert!(out.is_empty());
}

/// The committed census passes where its witnesses are read, which the check does on Linux alone.
#[cfg(target_os = "linux")]
#[test]
fn a_path_option_reads_as_its_pure_form_and_reports_the_census_obligations() {
    let census = top().join("verification/atomics/census.json");
    let plain = census.to_str().unwrap().to_owned();
    let (code, out, err) = ran(&["check", "--census", &plain]);
    assert_eq!((code, err.as_str()), (0, ""));
    for spelled in [format!("{plain}/"), format!("{plain}/.")] {
        assert_eq!(
            ran(&["check", "--census", &spelled]),
            (0, out.clone(), String::new())
        );
    }
    let document = json::parse(&out).unwrap();
    let committed = json::parse(&std::fs::read_to_string(&census).unwrap()).unwrap();
    let Value::Array(surfaces) = member(&committed, "surfaces") else {
        panic!("surfaces")
    };
    let expected: Vec<Value> = surfaces
        .iter()
        .filter(|s| member(s, "disposition") == &Value::String("needs-kernel".into()))
        .map(|s| {
            let mut entry = crate::json::Object::new();
            entry.insert("surface", member(s, "surface").clone());
            for key in ["observation", "actor", "fault"] {
                entry.insert(key, member(member(s, "obligation"), key).clone());
            }
            Value::Object(entry)
        })
        .collect();
    assert_eq!(member(&document, "reported"), &Value::Array(expected));
}
