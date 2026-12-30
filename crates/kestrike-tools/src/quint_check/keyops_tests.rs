use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::case_tests::{array, fields, object, text};
use super::super::recorded_tests::{blobs, control, frozen_module_blob, rows};
use super::super::{DISPATCH, InputTexts};
use super::*;
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("keyops_recorded.json");

#[test]
fn recorded_cases_keep_all_fields_input_digests_and_argv() {
    pinned_provenance(DOCUMENT).unwrap();
    let path = "quint/keyops.qnt";
    let bytes = crate::quint_check::sweep_tests::read_bytes(&top(), path).unwrap();
    check_pin(path, &blob_id::<sha1::Sha1>(&bytes), MODEL_BLOB).unwrap();
    control(DOCUMENT, FAMILY_NAME, 72);
}

const MODEL_BLOB: &str = "357dd8fbdf12144ec37c371a614e2a9457f9c901";
const MODULE_PATH: &str = "quint/keyops_check.py";
const RUNNER_BLOB: &str = "8747df080ea10438b2836b802fe1524cc37038d0";

fn top() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn check_pin(field: &str, found: &str, wanted: &str) -> Result<(), String> {
    if found == wanted {
        Ok(())
    } else {
        Err(format!("{field}: found {found:?}, expected {wanted:?}"))
    }
}

#[test]
fn the_recording_refuses_a_changed_runner_model_or_module_identity() {
    for (field, pin) in [
        ("recorded.blob", RUNNER_BLOB),
        ("quint/keyops.qnt", MODEL_BLOB),
        (MODULE_PATH, frozen_module_blob(MODULE_PATH).unwrap()),
    ] {
        let wrong = "0000000000000000000000000000000000000000";
        let changed = DOCUMENT.replacen(pin, wrong, 1);
        assert_ne!(changed, DOCUMENT);
        assert_eq!(
            pinned_provenance(&changed),
            Err(format!("{field}: found {wrong:?}, expected {pin:?}"))
        );
    }
}

fn pinned_provenance(document: &str) -> Result<(), String> {
    let doc = crate::json::parse_unique(document).unwrap();
    let header = object(object(&doc).get("recorded").unwrap());
    let pins = [
        ("commit", "7592e8ab22ec6810fe3fce64e2ad1d23224842c1"),
        ("blob", RUNNER_BLOB),
        ("python", "3.9.25"),
        ("command", "LC_ALL=C.UTF-8 python3 -I -B -c \"$RECORDER\""),
    ];
    for (field, wanted) in pins {
        let found = header.get(field).map_or("<missing>", text);
        check_pin(&format!("recorded.{field}"), found, wanted)?;
    }
    let pairs = blobs(document)?;
    for (path, wanted) in [
        ("quint/keyops.qnt", MODEL_BLOB),
        (MODULE_PATH, frozen_module_blob(MODULE_PATH).unwrap()),
    ] {
        let found = pairs
            .iter()
            .find(|(name, _)| name == path)
            .map_or("<missing>", |(_, id)| id.as_str());
        check_pin(path, found, wanted)?;
    }
    Ok(())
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
fn the_detect_replay_name_cannot_bind_keyops_traces() {
    let source = top().join("quint");
    let replay = cases(None)
        .unwrap()
        .into_iter()
        .find(|case| case.fields().command == Command::Replay)
        .unwrap();
    assert_eq!(DISPATCH.inputs(&replay, &source).unwrap().len(), 2);
    assert_eq!(
        DISPATCH.replay_steps(&replay).unwrap().unwrap(),
        [23usize, 21, 19, 15, 15, 24, 18, 8].map(Integer::from)
    );
    let mut fields = replay.fields().clone();
    fields.name = DETECT_WITNESS_REPLAY.into();
    let reserved = Case::try_from(fields.clone()).unwrap();
    let keyops = crate::quint_check::Dispatch(&[("keyops", &FAMILY)]);
    let refusal = "detect-witness-replay: the keyops replay requires committed traces";
    assert_eq!(
        keyops.inputs(&reserved, &source).unwrap_err().to_string(),
        refusal
    );
    assert_eq!(
        keyops.replay_traces(&reserved).unwrap_err().to_string(),
        refusal
    );
    assert_eq!(
        keyops.replay_steps(&reserved).unwrap_err().to_string(),
        refusal
    );
    let absent = Scratch::new("keyops-reserved-name");
    assert_eq!(
        keyops
            .inputs(&reserved, &absent.0.join("quint"))
            .unwrap_err()
            .to_string(),
        refusal
    );

    let loaded = DISPATCH.load_cases(&source).unwrap();
    let detect = loaded
        .cases()
        .iter()
        .find(|case| case.fields().name == DETECT_WITNESS_REPLAY)
        .unwrap();
    assert_eq!(detect.fields().family, "detect");
    let witness = DISPATCH.replay_traces(detect).unwrap().unwrap();
    let bound = DISPATCH.replay_traces(&reserved).unwrap().unwrap();
    assert_eq!(bound, witness);
    assert_ne!(bound, DISPATCH.replay_traces(&replay).unwrap().unwrap());
    assert_eq!(DISPATCH.replay_steps(&reserved).unwrap(), Some(Vec::new()));
    assert_eq!(
        DISPATCH.inputs(&reserved, &source),
        DISPATCH.inputs(&replay, &source)
    );
    fields.command = Command::Tlc;
    fields.invariant = Some("safety".into());
    let check = Case::try_from(fields).unwrap();
    assert_eq!(DISPATCH.inputs(&check, &source).unwrap().len(), 2);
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

    let tree = top();
    let fixtures = Scratch::new("keyops-read-only-traces");
    let original = tree.join(declared.directory());
    for trace in declared.traces() {
        let leaf = format!("{}.itf.json", trace.name());
        let candidate = fixtures.0.join(&leaf);
        crate::quint_check::sweep_tests::staged(&original, &leaf, &fixtures.0).unwrap();
        fs::set_permissions(candidate, fs::Permissions::from_mode(0o444)).unwrap();
    }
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
        let first = ("expiry", FAMILY_NAME, MODEL);
        let result = planted(&case, &fixtures.0, first, defect);
        match row.get("refusal").unwrap() {
            Value::Null => assert_eq!(result.unwrap().len(), 2),
            sentence => assert_eq!(result.unwrap_err().to_string(), text(sentence), "{defect}"),
        }
    }
}

/// Holds the inputs of `replay`, a case of the family `key` over the model file `model`, to the committed
/// directory it declares: they stand only where that directory holds the declared traces and no other, each
/// with its declared recipe, its steps and the digest of the model beside it. Each defect is planted on the
/// trace `first`.
pub(in crate::quint_check) fn bound(replay: &Case, (first, key, model): (&str, &str, &str)) {
    let declared = DISPATCH.replay_traces(replay).unwrap().unwrap();
    let committed = top().join(declared.directory());
    let own = committed.file_name().unwrap().to_str().unwrap();
    let names = format!("{own}: fixture names differ from the declaration");
    let drifted = format!("{first}: fixture model, recipe or bounds drifted");
    let short = format!("{first}: fixture stopped before its final action");
    // The replay reads its model and a case text, or its model and the sources that its traces pin beside it.
    let texts = 1 + declared.traces()[0].sources().len().max(1);
    for (defect, refusal) in [
        ("clean", None),
        ("missing", Some(&names)),
        ("extra", Some(&names)),
        ("short", Some(&short)),
        ("recipe", Some(&drifted)),
        ("digest", Some(&drifted)),
    ] {
        let inputs = planted(replay, &committed, (first, key, model), defect);
        match refusal {
            None => assert_eq!(inputs.unwrap().len(), texts),
            Some(sentence) => assert_eq!(inputs.unwrap_err().to_string(), *sentence, "{defect}"),
        }
    }
}

/// The inputs of `replay`, a case of the family `key` over the model file `model`, beside a copy of that model, of the
/// sources that its traces pin beside it and of the traces it declares, taken from the directory `traces`, with `defect`
/// planted on the trace `first`.
fn planted(
    replay: &Case,
    traces: &Path,
    (first, key, model): (&str, &str, &str),
    defect: &str,
) -> Result<InputTexts, Refusal> {
    let declared = DISPATCH.replay_traces(replay).unwrap().unwrap();
    let scratch = Scratch::new(&format!("{key}-traces"));
    let source = scratch.0.join("quint");
    let directory = scratch.0.join(declared.directory());
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(&directory).unwrap();
    crate::quint_check::sweep_tests::staged(&top().join("quint"), model, &source).unwrap();
    for pinned in declared.traces()[0].sources() {
        crate::quint_check::sweep_tests::staged(&top().join("quint"), pinned.file, &source)
            .unwrap();
    }
    for trace in declared.traces() {
        let leaf = format!("{}.itf.json", trace.name());
        let candidate = directory.join(&leaf);
        crate::quint_check::sweep_tests::staged(traces, &leaf, &directory).unwrap();
        fs::set_permissions(candidate, fs::Permissions::from_mode(0o600)).unwrap();
    }
    damage(&directory, (first, key), defect);
    DISPATCH.inputs(replay, &source)
}

/// Plants `defect` in the committed traces copied to `directory`: on the trace `first`, whose record
/// stands under `key` of its `#meta`, or as a file beside it.
fn damage(directory: &Path, (first, key): (&str, &str), defect: &str) {
    let first = directory.join(format!("{first}.itf.json"));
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
            match defect {
                "short" => {
                    let Some(Value::Array(states)) = body.get_mut("states") else {
                        panic!("expected states array")
                    };
                    states.pop().unwrap();
                }
                "digest" => {
                    recorded(body, key)
                        .insert("model_sha256", Value::String("0".repeat(64).into()));
                }
                "recipe" => {
                    let Some(Value::Array(recipe)) = recorded(body, key).get_mut("recipe") else {
                        panic!("expected recipe array")
                    };
                    recipe[0] = Value::String("tick".into());
                }
                _ => unreachable!(),
            }
            fs::write(first, crate::json::dump(&trace)).unwrap();
        }
        _ => panic!("unknown defect {defect}"),
    }
}

fn recorded<'b>(body: &'b mut Object, key: &str) -> &'b mut Object {
    let Some(Value::Object(meta)) = body.get_mut("#meta") else {
        panic!("expected metadata object")
    };
    let Some(Value::Object(record)) = meta.get_mut(key) else {
        panic!("expected the writer's record")
    };
    record
}
