use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use super::super::super::super::dispatch::Module;
use super::super::super::super::{
    Command, Declaration, Dispatch, Family, InputTexts, Refusal, Trace, Traces,
};
use super::*;

static INPUTS: LazyLock<Value> =
    LazyLock::new(|| json::parse_unique(include_str!("run_dispatch_inputs.json")).unwrap());

const MODULE: Module = Module {
    witness_model: None,
    cases: |_| Ok(Vec::new()),
};

static DECLARATIONS: LazyLock<Dispatch> = LazyLock::new(|| {
    let mut families: Vec<(&str, &Family)> = Vec::new();
    for (name, values) in section("constants").iter() {
        let constants: Vec<_> = object(values)
            .iter()
            .map(|(key, value)| (key.to_str().unwrap(), text(value)))
            .collect();
        let family = Family {
            constants: constants.leak(),
            module: &MODULE,
            inputs,
            argv,
            binds_traces: Traces::Bound(traces),
        };
        families.push((name.to_str().unwrap(), Box::leak(Box::new(family))));
    }
    families.sort_unstable_by_key(|(name, _)| *name);
    Dispatch(families.leak())
});

fn section(name: &str) -> &'static Object {
    object(object(&INPUTS).get(name).unwrap())
}

fn recipe(case: &Case) -> &[Value] {
    array(
        section("cases")
            .get(&case.fields().name)
            .expect("fixture case"),
    )
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let mut files = Vec::new();
    for (name, edit) in object(&recipe(case)[0]).iter() {
        let name = name.to_str().unwrap();
        let [raw, patches] = array(edit) else {
            panic!("input recipe")
        };
        let original = if *raw == Value::Bool(true) {
            crate::text::newlines(crate::quint_check::sweep_tests::source_text(source, name))
        } else {
            String::new()
        };
        let original: Vec<_> = original.split_inclusive('\n').collect();
        let mut remainder = 0;
        let mut result = String::new();
        for patch in array(patches) {
            let [start, end, added] = array(patch) else {
                panic!("input splice")
            };
            let index = |value: &Value| match value {
                Value::Integer(value) => value.to_string().parse::<usize>().unwrap(),
                _ => panic!("input splice index"),
            };
            result.extend(original[remainder..index(start)].iter().copied());
            result.push_str(text(added));
            remainder = index(end);
        }
        result.extend(original[remainder..].iter().copied());
        files.push((name.to_owned(), result));
    }
    Ok(files)
}

fn argv(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    _: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    Ok(array(&recipe(case)[1])
        .iter()
        .map(|arg| match text(arg) {
            "QUINT_STANDIN" => quint.to_owned(),
            "/CASE_DIRECTORY/tlc.json" => directory.join("tlc.json").into_os_string(),
            "127.0.0.1:31337" => format!("127.0.0.1:{}", port.unwrap()).into(),
            literal => literal.into(),
        })
        .collect())
}

fn traces(case: &Case) -> Result<Declaration, Refusal> {
    let item = section("traces")
        .get(&case.fields().name)
        .expect("fixture replay declaration");
    let [directory, key, entries] = array(item) else {
        panic!("replay declaration")
    };
    declared(text(directory), text(key), object(entries))
}

fn declared(directory: &str, key: &str, entries: &Object) -> Result<Declaration, Refusal> {
    let single = |name: &&str| crate::paths::single(OsStr::new(name));
    if !directory.split('/').all(|part| single(&part)) {
        let refusal = format!("{directory:?} is no relative directory of file names");
        return Err(Refusal(refusal));
    }
    let traces = entries
        .iter()
        .map(|(name, value)| {
            let [model, metadata] = array(value) else {
                panic!("trace declaration")
            };
            let (name, model) = (name.to_str().unwrap(), text(model));
            if let Some(bad) = [name, model].into_iter().find(|leaf| !single(leaf)) {
                return Err(Refusal(format!("{bad:?} is no single file name")));
            }
            Trace::new(name, model, object(metadata).clone())
        })
        .collect::<Result<Vec<_>, _>>()?;
    Declaration::new(directory, key, traces)
}

#[test]
fn a_recorded_directory_or_name_that_is_no_path_of_file_names_is_refused() {
    let entries = |name: &str, model: &str| {
        let text = format!(r#"{{"{name}": ["{model}", {{"steps": 1}}]}}"#);
        object(&json::parse_unique(&text).unwrap()).clone()
    };
    let nested = "crates/kestrike/src/failover/tenure_replay_fixtures";
    let built = declared(nested, "tenure", &entries("t", "tenure.qnt")).unwrap();
    assert_eq!(built.directory(), nested);
    let refusal = |built: Result<Declaration, Refusal>| built.map(|_| ()).unwrap_err().to_string();
    for directory in [
        "",
        "/outside",
        "../outside",
        "crates/../../outside",
        "crates//fixtures",
        "crates/./fixtures",
        "crates/fixtures/",
    ] {
        assert_eq!(
            refusal(declared(directory, "k", &entries("t", "m.qnt"))),
            format!("{directory:?} is no relative directory of file names")
        );
    }
    for (name, model, bad) in [
        ("../t", "m.qnt", "../t"),
        ("a/t", "m.qnt", "a/t"),
        ("", "m.qnt", ""),
        ("t", "../m.qnt", "../m.qnt"),
        ("t", "/m.qnt", "/m.qnt"),
        ("t", "..", ".."),
    ] {
        assert_eq!(
            refusal(declared(nested, "k", &entries(name, model))),
            format!("{bad:?} is no single file name")
        );
    }
}
pub(super) fn dispatch_for(case: &Case, active: &Dispatch) -> Option<&'static Dispatch> {
    let unregistered = active.family_checks(case).is_err();
    let replay_without_traces =
        case.fields().command == Command::Replay && active.replay_traces(case).is_err();
    (unregistered || replay_without_traces).then(|| &*DECLARATIONS)
}

pub(in super::super) fn fault_source(
    case: &Case,
    fault: &str,
    top: &Path,
    scratch: &Path,
) -> Option<PathBuf> {
    if !fault.ends_with("-trace") {
        return None;
    }
    let declared = traces(case).unwrap();
    let tree = scratch.join("broken-tree");
    let source = tree.join("quint");
    let fixtures = tree.join(declared.directory());
    fs::create_dir(&tree).unwrap();
    fs::create_dir(&source).unwrap();
    fs::create_dir_all(&fixtures).unwrap();
    for trace in declared.traces() {
        let path = source.join(trace.model());
        if !path.exists() {
            crate::quint_check::sweep_tests::staged(&top.join("quint"), trace.model(), &source)
                .unwrap();
        }
        let name = format!("{}.itf.json", trace.name());
        crate::quint_check::sweep_tests::staged(&top.join(declared.directory()), &name, &fixtures)
            .unwrap();
    }
    let path = fixtures.join(format!("{}.itf.json", declared.traces()[0].name()));
    match fault {
        "missing-trace" => fs::remove_file(path).unwrap(),
        "unreadable-trace" => fs::write(path, b"\xff\n").unwrap(),
        "malformed-trace" => fs::write(path, b"{}\n").unwrap(),
        "drifted-trace" | "short-trace" => {
            let value = json::parse_unique(&fs::read_to_string(&path).unwrap()).unwrap();
            let mut record = object(&value).clone();
            if fault == "short-trace" {
                let mut states = array(record.get("states").unwrap()).to_vec();
                assert!(states.pop().is_some());
                record.insert("states", Value::Array(states));
            } else {
                let mut meta = object(record.get("#meta").unwrap()).clone();
                let mut body = object(meta.get(declared.key()).unwrap()).clone();
                body.insert("model_sha256", Value::String("0".repeat(64).into()));
                meta.insert(declared.key(), Value::Object(body));
                record.insert("#meta", Value::Object(meta));
            }
            fs::write(path, json::dump(&Value::Object(record))).unwrap();
        }
        _ => panic!("unknown trace fault {fault}"),
    }
    Some(source)
}
