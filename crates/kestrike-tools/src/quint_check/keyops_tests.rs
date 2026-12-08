use std::fs;
use std::path::Path;

use super::super::DISPATCH;
use super::super::case_tests::{array, fields, object, text};
use super::super::recorded_tests::{blobs, control, rows};
use super::*;
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("keyops_recorded.json");

#[test]
fn recorded_cases_keep_all_fields_input_digests_and_argv() {
    control(DOCUMENT, FAMILY_NAME, 72);
    assert!(pinned_provenance(DOCUMENT));
    let wrong = DOCUMENT.replacen(
        "8747df080ea10438b2836b802fe1524cc37038d0",
        "0747df080ea10438b2836b802fe1524cc37038d0",
        1,
    );
    assert!(!pinned_provenance(&wrong));
}

fn pinned_provenance(document: &str) -> bool {
    let doc = crate::json::parse_unique(document).unwrap();
    let header = object(object(&doc).get("recorded").unwrap());
    let pins = [
        ("commit", "7592e8ab22ec6810fe3fce64e2ad1d23224842c1"),
        ("blob", "8747df080ea10438b2836b802fe1524cc37038d0"),
        ("python", "3.9.25"),
        ("command", "LC_ALL=C.UTF-8 python3 -I -B -c \"$RECORDER\""),
    ];
    if !pins
        .into_iter()
        .all(|(field, id)| header.get(field).is_some_and(|value| text(value) == id))
    {
        return false;
    }
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    blobs(document).unwrap().into_iter().all(|(path, id)| {
        if path == "quint/keyops_check.py" {
            id == RECORDED_MODULE_BLOB
        } else {
            let bytes = fs::read(top.join(path)).unwrap();
            id == crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes)
        }
    })
}

#[test]
fn input_probes_keep_grouped_recipes_settings_and_mutation_refusals() {
    let source = Scratch::new("keyops-inputs");
    let probes = rows(DOCUMENT, "input_probes").unwrap();
    assert!(
        probes
            .iter()
            .map(|row| text(object(row).get("label").unwrap()))
            .eq([
                "unknown setting",
                "typecheck setting",
                "replay setting",
                "no recipe",
                "group repeated actions",
                "absent mutation target",
                "unique mutation target",
                "repeated mutation target",
            ])
    );
    for row in &probes {
        let row = object(row);
        let label = text(row.get("label").unwrap());
        fs::write(source.0.join(MODEL), text(row.get("model").unwrap())).unwrap();
        let case = Case::try_from(fields(row.get("case").unwrap())).unwrap();
        let got = DISPATCH.inputs(&case, &source.0);
        if let Some(refusal) = row.get("refusal") {
            assert_eq!(got.unwrap_err().to_string(), text(refusal), "{label}");
        } else {
            let wanted: Vec<_> = array(row.get("texts").unwrap())
                .iter()
                .map(|pair| {
                    let [file, body] = array(pair) else {
                        panic!("{label}: expected input pair")
                    };
                    (text(file).to_owned(), text(body).to_owned())
                })
                .collect();
            assert_eq!(got.unwrap(), wanted, "{label}");
        }
    }
}

#[test]
fn replay_binds_the_recorded_recipe_model_and_final_state_count() {
    let case = cases(None)
        .unwrap()
        .into_iter()
        .find(|case| case.fields().command == Command::Replay)
        .unwrap();
    let declared = DISPATCH.replay_traces(&case).unwrap().unwrap();
    let rows_of_declared = rows(DOCUMENT, "declarations").unwrap();
    let [row] = rows_of_declared.as_slice() else {
        panic!("expected one declaration")
    };
    let row = object(row);
    assert_eq!(declared.directory(), text(row.get("directory").unwrap()));
    assert_eq!(declared.key(), text(row.get("key").unwrap()));
    let traces = array(row.get("traces").unwrap());
    assert_eq!(declared.traces().len(), 8);
    assert_eq!(declared.traces().len(), traces.len());
    for (got, wanted) in declared.traces().iter().zip(traces) {
        let [name, model, meta] = array(wanted) else {
            panic!("expected trace triple")
        };
        assert_eq!(got.name(), text(name));
        assert_eq!(got.model(), text(model));
        assert_eq!(got.metadata(), object(meta));
    }

    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let probes = rows(DOCUMENT, "trace_probes").unwrap();
    assert!(
        probes
            .iter()
            .map(|row| text(object(row).get("defect").unwrap()))
            .eq(["clean", "missing", "extra", "short", "recipe", "digest",])
    );
    for probe in &probes {
        let row = object(probe);
        let defect = text(row.get("defect").unwrap());
        let scratch = Scratch::new("keyops-traces");
        let source = scratch.0.join("quint");
        let directory = scratch.0.join(declared.directory());
        fs::create_dir(&source).unwrap();
        fs::create_dir_all(&directory).unwrap();
        fs::copy(tree.join("quint").join(MODEL), source.join(MODEL)).unwrap();
        for trace in declared.traces() {
            let leaf = format!("{}.itf.json", trace.name());
            fs::copy(
                tree.join(declared.directory()).join(&leaf),
                directory.join(&leaf),
            )
            .unwrap();
        }
        damage(&directory, defect);
        let result = DISPATCH.inputs(&case, &source);
        match row.get("refusal").unwrap() {
            Value::Null => assert_eq!(result.unwrap().len(), 2),
            sentence => assert_eq!(result.unwrap_err().to_string(), text(sentence), "{defect}"),
        }
    }
}
fn damage(directory: &Path, defect: &str) {
    let first = directory.join("expiry.itf.json");
    match defect {
        "clean" => (),
        "missing" => fs::remove_file(first).unwrap(),
        "extra" => {
            fs::copy(first, directory.join("extra.itf.json")).unwrap();
        }
        "short" | "recipe" | "digest" => {
            let mut trace = crate::json::parse(&fs::read_to_string(&first).unwrap()).unwrap();
            let Value::Object(ref mut body) = trace else {
                panic!("expected trace object")
            };
            if defect == "short" {
                let Some(Value::Array(states)) = body.get_mut("states") else {
                    panic!("expected states array")
                };
                states.pop().unwrap();
            } else {
                let Some(Value::Object(meta)) = body.get_mut("#meta") else {
                    panic!("expected metadata object")
                };
                let Some(Value::Object(keyops)) = meta.get_mut(FAMILY_NAME) else {
                    panic!("expected keyops record")
                };
                if defect == "digest" {
                    keyops.insert("model_sha256", Value::String("0".repeat(64).into()));
                } else {
                    let Some(Value::Array(recipe)) = keyops.get_mut("recipe") else {
                        panic!("expected recipe array")
                    };
                    recipe[0] = Value::String("tick".into());
                }
            }
            fs::write(first, crate::json::dump(&trace)).unwrap();
        }
        _ => panic!("unknown defect {defect}"),
    }
}
