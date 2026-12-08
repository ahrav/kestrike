//! A recorded member is usable only with the script blob the caller expects.

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::case_tests::{array, fields, object, text};
use super::{Case, CaseFields, Command, DISPATCH, Dispatch, Family, InputTexts, Refusal, forms};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;

/// Returns the parsed recording and its `recorded.blob` once the head holds `commit` and `blob`
/// as Git object ids and `python` and `command` as nonblank text, checked in that order.
fn checked(document: &str) -> Result<(Object, String), String> {
    let Value::Object(doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("the recording must be an object".into());
    };
    let Some(Value::Object(head)) = doc.get("recorded") else {
        return Err("missing recorded head".into());
    };
    let field = |key| {
        if let Some(Value::String(text)) = head.get(key)
            && let Some(s) = text.to_str().filter(|s| !s.trim().is_empty())
        {
            return Ok(s);
        }
        Err(format!("recorded.{key} must be nonempty text"))
    };
    for key in ["commit", "blob"] {
        let id = field(key)?;
        if id.len() != 40 || !crate::git::is_object_id(id) {
            return Err(format!("recorded.{key} must be a Git object id"));
        }
    }
    field("python")?;
    field("command")?;
    let blob = field("blob")?.to_owned();
    Ok((doc, blob))
}

pub(super) fn rows(document: &str, blob: &str, member: &str) -> Result<Vec<Value>, String> {
    let (mut doc, found) = checked(document)?;
    if found != blob {
        return Err(format!("recorded.blob is {found}, expected {blob}"));
    }
    match doc.remove(member) {
        Some(Value::Array(rows)) => Ok(rows),
        _ => Err(format!("{member} must be a row array")),
    }
}

#[test]
fn rows_require_the_head_and_select_the_named_member() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let head = format!(r#"{{"commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record"}}"#);
    let make = |head: &str| format!(r#"{{"recorded":{head},"rows":[false],"names":[true]}}"#);
    let good = make(&head);
    assert_eq!(rows(&good, ID, "names").unwrap(), [Value::Bool(true)]);
    assert_eq!(rows(&good, ID, "rows").unwrap(), [Value::Bool(false)]);
    assert_eq!(
        rows(&good, ID, "absent").unwrap_err(),
        "absent must be a row array"
    );
    let other = "0123456789abcdef0123456789abcdef01234568";
    assert_eq!(
        rows(&good, other, "names").unwrap_err(),
        format!("recorded.blob is {ID}, expected {other}")
    );
    let refusal = |document: &str| rows(document, ID, "names").unwrap_err();
    assert_eq!(refusal("[]"), "the recording must be an object");
    for key in ["commit", "blob", "python", "command"] {
        let missing = make(&head.replace(key, "else"));
        assert_eq!(
            refusal(&missing),
            format!("recorded.{key} must be nonempty text")
        );
    }
    assert_eq!(refusal(&make("null")), "missing recorded head");
    for value in [r#""""#, r#""  ""#, "false"] {
        assert_eq!(
            refusal(&good.replace(r#""3.9.25""#, value)),
            "recorded.python must be nonempty text"
        );
    }
    for key in ["commit", "blob"] {
        for invalid in [
            "1".repeat(39),
            "1".repeat(64),
            "A".repeat(40),
            "g".repeat(40),
        ] {
            let bad = good.replace(
                &format!(r#""{key}":"{ID}""#),
                &format!(r#""{key}":"{invalid}""#),
            );
            assert_eq!(
                refusal(&bad),
                format!("recorded.{key} must be a Git object id")
            );
        }
    }
    assert_eq!(
        refusal(&good.replace("[true]", "true")),
        "names must be a row array"
    );
    assert_eq!(
        refusal(&good.replace("[true]", "[],\"names\":[true]")),
        "repeated member names"
    );
}

/// Returns the pairs of `recorded.blobs` in document order, each a repository path and the Git
/// blob id the recording read there.
pub(super) fn blobs(document: &str) -> Result<Vec<(String, String)>, String> {
    let (doc, _) = checked(document)?;
    let Some(Value::Object(head)) = doc.get("recorded") else {
        return Err("missing recorded head".into());
    };
    let Some(Value::Object(pairs)) = head.get("blobs") else {
        return Err("recorded.blobs must be an object".into());
    };
    pairs
        .iter()
        .map(|(path, id)| {
            let path = path
                .to_str()
                .filter(|p| !p.is_empty())
                .ok_or("a recorded.blobs path must be nonempty text")?;
            match id {
                Value::String(id)
                    if let Some(id) = id.to_str()
                        && id.len() == 40
                        && crate::git::is_object_id(id) =>
                {
                    Ok((path.into(), id.into()))
                }
                _ => Err(format!("recorded.blobs {path} must be a Git object id")),
            }
        })
        .collect()
}

#[test]
fn blobs_require_a_checked_head_and_object_ids_in_document_order() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let head = format!(r#""commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record""#);
    let make = |pairs: &str| format!(r#"{{"recorded":{{{head},"blobs":{pairs}}}}}"#);
    let good = make(&format!(r#"{{"b":"{ID}","a":"{ID}"}}"#));
    let pairs = blobs(&good).unwrap();
    assert_eq!(pairs, [("b".into(), ID.into()), ("a".into(), ID.into())]);
    for key in ["commit", "blob", "python", "command"] {
        assert_eq!(
            blobs(&good.replace(key, "else")).unwrap_err(),
            format!("recorded.{key} must be nonempty text")
        );
    }
    assert_eq!(
        blobs(&good.replacen(ID, "1", 1)).unwrap_err(),
        "recorded.commit must be a Git object id"
    );
    assert_eq!(
        blobs(&make("[]")).unwrap_err(),
        "recorded.blobs must be an object"
    );
    assert_eq!(blobs("{}").unwrap_err(), "missing recorded head");
    assert_eq!(
        blobs(&make(&format!(r#"{{"":"{ID}"}}"#))).unwrap_err(),
        "a recorded.blobs path must be nonempty text"
    );
    for id in [
        r#""ABC""#.into(),
        "1".into(),
        format!(r#""{}""#, "g".repeat(40)),
        format!(r#""{}""#, "a".repeat(64)),
    ] {
        assert_eq!(
            blobs(&make(&format!(r#"{{"a":{id}}}"#))).unwrap_err(),
            "recorded.blobs a must be a Git object id"
        );
    }
}

fn member<'v>(v: &'v Value, key: &str) -> Result<&'v Value, String> {
    object(v)
        .get(key)
        .ok_or_else(|| format!("a row has no {key}"))
}

const FIELDS: [&str; 16] = [
    "name",
    "command",
    "settings",
    "invariant",
    "temporal",
    "extra",
    "expected",
    "lasso",
    "family",
    "recipe",
    "mutations",
    "step",
    "trace",
    "depth",
    "after",
    "deadline",
];

pub(super) fn family(document: &str, name: &str) -> Result<(usize, bool), String> {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = top.join("quint");
    let read = |path: &str| fs::read(top.join(path)).map_err(|e| format!("{path}: {e}"));
    let blob = blob_id::<sha1::Sha1>(&read("quint/check.py")?);
    let cases = rows(document, &blob, "cases")?;
    let inputs = rows(document, &blob, "inputs")?;
    let model = format!("{name}.qnt");
    let model_path = format!("quint/{model}");
    let module_path = format!("quint/{name}_check.py");
    let pairs = blobs(document)?;
    let mut keys: Vec<_> = pairs.iter().map(|(path, _)| path.as_str()).collect();
    keys.sort_unstable();
    if keys != [model_path.as_str(), module_path.as_str()] {
        return Err("recorded.blobs names other files than the model and the family module".into());
    }
    let mut same = false;
    for (path, id) in &pairs {
        let found = blob_id::<sha1::Sha1>(&read(path)?);
        if *path == model_path {
            same = found == *id;
        } else if found != *id {
            return Err(format!("{path} is blob {found}, recorded {id}"));
        }
    }
    let entry = DISPATCH
        .family_checks(&forms::safety(name).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let reads = entry.module.witness_model.is_some();
    let reach = format!("{name}-reach-");
    let held = |f: &&CaseFields| same || !reads || !f.name.starts_with(&reach);
    let loaded = DISPATCH.load_cases(&source).map_err(|e| e.to_string())?;
    let listed: Vec<_> = loaded
        .cases()
        .iter()
        .filter(|c| c.fields().family == name)
        .cloned()
        .collect();
    let text_of_model = reads
        .then(|| read(&model_path))
        .transpose()?
        .map(|bytes| String::from_utf8(bytes).map_err(|e| format!("{model_path}: {e}")))
        .transpose()?
        .map(crate::text::newlines);
    let own = (entry.module.cases)(text_of_model.as_deref()).map_err(|e| e.to_string())?;
    if own != listed {
        return Err("the family's cases differ from the dispatch's listing".into());
    }
    for row in &cases {
        let mut keys: Vec<_> = object(row).iter().map(|(k, _)| k.to_str()).collect();
        keys.sort_unstable();
        let mut wanted: Vec<_> = FIELDS.iter().map(|&k| Some(k)).collect();
        wanted.sort_unstable();
        if keys != wanted {
            return Err("a case row holds other members than the sixteen fields".into());
        }
    }
    let recorded: Vec<CaseFields> = cases.iter().map(fields).collect();
    if !recorded
        .iter()
        .filter(held)
        .eq(listed.iter().map(Case::fields).filter(held))
    {
        return Err("the cases differ from the recorded rows".into());
    }
    if inputs.len() != recorded.len() {
        return Err("the recording holds one input row a case".into());
    }
    let quint = OsStr::new("quint");
    let directory = Path::new("/evidence");
    for (row, input) in recorded.iter().zip(&inputs) {
        let case = Case::try_from(row.clone()).map_err(|e| e.to_string())?;
        let n = &row.name;
        if text(member(input, "name")?) != n {
            return Err(format!("{n}: the input row names another case"));
        }
        let argv: Vec<OsString> = array(member(input, "argv")?)
            .iter()
            .map(|s| text(s).into())
            .collect();
        for got in [
            loaded.command(&case, quint, directory, Some(9999)),
            (entry.argv)(&case, quint, directory, Some(9999), None),
            (entry.argv)(
                &case,
                quint,
                directory,
                Some(9999),
                Some("  val witnessOther = 1\n"),
            ),
        ] {
            if got.map_err(|e| e.to_string())? != argv {
                return Err(format!("{n}: the argv differs from the recorded row"));
            }
        }
        let mut probe = row.clone();
        if !same {
            probe.mutations.clear();
        }
        let probe = Case::try_from(probe).map_err(|e| e.to_string())?;
        let texts = array(member(input, "texts")?);
        for got in [
            DISPATCH.inputs(&probe, &source),
            (entry.inputs)(&probe, &source),
        ] {
            let got = got.map_err(|e| e.to_string())?;
            if got.len() != texts.len() {
                return Err(format!("{n}: the input texts differ in count"));
            }
            for ((file, body), pair) in got.iter().zip(texts) {
                let [file_row, digest] = array(pair) else {
                    return Err(format!("{n}: an input text is no pair"));
                };
                if file != text(file_row) {
                    return Err(format!("{n}: the input texts differ in name"));
                }
                if (same || *file != model) && hexdigest(body.as_bytes()) != text(digest) {
                    return Err(format!("{n}: {file} differs from its recorded digest"));
                }
            }
        }
    }
    if !same {
        let reach = if reads {
            " and the reach declarations"
        } else {
            ""
        };
        println!(
            "{name}: the model's blob differs; passed over the {model} digest, the mutations' application{reach}"
        );
    }
    Ok((recorded.len(), same))
}

pub(super) fn control(document: &str, name: &str) {
    let count = family(document, name).unwrap().0;
    let model = format!("[\"{name}.qnt\", \"");
    let changes = [
        (
            r#""lasso": false"#,
            r#""lasso": true"#,
            "the cases differ from the recorded rows",
        ),
        (
            r#", "deadline": null"#,
            "",
            "a case row holds other members than the sixteen fields",
        ),
        (
            r#""--step", "recipe""#,
            r#""--step", "recipeX""#,
            ": the argv differs from the recorded row",
        ),
        (
            r#"["case.qnt", ""#,
            r#"["case.qnt", "0"#,
            ": case.qnt differs from its recorded digest",
        ),
        (
            &model,
            &format!("{model}0"),
            " differs from its recorded digest",
        ),
    ];
    let key = format!("\"quint/{name}.qnt\": \"");
    let at = document.find(&key).unwrap() + key.len();
    let replaced = if &document[at..at + 1] == "0" {
        "1"
    } else {
        "0"
    };
    let drifted = format!("{}{replaced}{}", &document[..at], &document[at + 1..]);
    assert_eq!(family(&drifted, name), Ok((count, false)));
    for (old, new, refusal) in changes {
        assert!(document.contains(old), "{name}: {old}");
        let error = family(&document.replacen(old, new, 1), name).unwrap_err();
        assert!(error.ends_with(refusal), "{name}: {old}: {error}");
        let under_drift = family(&drifted.replacen(old, new, 1), name);
        if old == model {
            assert_eq!(under_drift, Ok((count, false)), "{name}");
        } else {
            assert!(under_drift.unwrap_err().ends_with(refusal), "{name}: {old}");
        }
    }
}

fn tree() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

#[test]
fn the_listing_reads_the_witness_models_of_grace_lookup_reclaim_and_register_alone() {
    const MODELS: [(&str, &str, &[&str]); 4] = [
        (
            "grace",
            "  val witnessGraceB = 1\n  val witnessGraceA = 2\n  val witnessGraceB = 3\n",
            &["witnessGraceB", "witnessGraceA", "witnessGraceB"],
        ),
        ("lookup", "  val witnessLookup = 1\n", &["witnessLookup"]),
        ("reclaim", "  val witnessReclaim = 1\n", &["witnessReclaim"]),
        (
            "register",
            "  val witnessRegister = 1\n",
            &["witnessRegister"],
        ),
    ];
    let dir = Scratch::new("listing-models");
    for &(_, family) in DISPATCH.0 {
        if let Some(file) = family.module.witness_model
            && !MODELS
                .iter()
                .any(|(name, ..)| format!("{name}.qnt") == file)
        {
            fs::copy(tree().join(file), dir.0.join(file)).unwrap();
        }
    }
    let write =
        |name: &str, bytes: &[u8]| fs::write(dir.0.join(format!("{name}.qnt")), bytes).unwrap();
    for (name, text, _) in MODELS {
        write(name, text.as_bytes());
    }
    let cases = DISPATCH.cases(&dir.0).unwrap();
    for (name, _, expected) in MODELS {
        let prefix = format!("{name}-reach-");
        let reach: Vec<_> = cases
            .iter()
            .filter_map(|c| c.fields().name.strip_prefix(&prefix))
            .collect();
        assert_eq!(reach, expected);
        let safety = forms::safety(name).unwrap();
        assert_eq!(
            DISPATCH
                .family_cases(&safety, None)
                .unwrap_err()
                .to_string(),
            format!("{name}: the cases need the model's text")
        );
    }
    for name in ["burst", "gate", "settle", "watchdog"] {
        assert!(!dir.0.join(format!("{name}.qnt")).exists());
        assert!(cases.iter().any(|c| c.fields().family == name), "{name}");
    }
    for (name, text, _) in MODELS {
        let path = dir.0.join(format!("{name}.qnt"));
        fs::remove_file(&path).unwrap();
        for bytes in [None, Some(&b"  val witness\xff = 1\n"[..])] {
            if let Some(bytes) = bytes {
                write(name, bytes);
            }
            let error = DISPATCH.cases(&dir.0).unwrap_err().to_string();
            assert!(
                error.starts_with(&format!("{}: ", path.display())),
                "{error}"
            );
        }
        write(name, text.as_bytes());
    }
}

#[test]
fn registered_families_refuse_settings_they_take_none_of_and_keep_an_earlier_trace() {
    for &(name, family) in DISPATCH.0 {
        let mut f = forms::safety(name).unwrap().fields().clone();
        f.settings.insert("BOUNDS".into(), "9".into());
        assert_eq!(
            DISPATCH
                .inputs(&Case::try_from(f).unwrap(), &tree())
                .unwrap_err()
                .to_string(),
            format!("{name}-safety: settings ['BOUNDS'] name no {name} constant")
        );
        let Some(&(constant, _)) = family.constants.first() else {
            continue;
        };
        let mut f = forms::typecheck(name).unwrap().fields().clone();
        f.settings.insert(constant.into(), "9".into());
        assert_eq!(
            DISPATCH
                .inputs(&Case::try_from(f).unwrap(), &tree())
                .unwrap_err()
                .to_string(),
            format!("{name}-typecheck: a typecheck applies no settings")
        );
    }
    let mut early = Vec::new();
    for case in DISPATCH.cases(&tree()).unwrap() {
        let f = case.fields();
        let last = Integer::from(f.recipe.len() + 1);
        if let Some(trace) = f
            .trace
            .as_ref()
            .filter(|t| !f.recipe.is_empty() && **t != last)
        {
            assert!(
                Integer::from(2usize) <= *trace && *trace < last,
                "{}",
                f.name
            );
            early.push(f.name.clone());
        }
    }
    assert!(early.contains(&"watchdog-mutant-DeadlineFromOwnArm".into()));
}

#[test]
fn a_replay_named_for_the_detect_witnesses_requires_committed_traces_in_every_registered_family() {
    type Read = fn(&Case, &Path) -> Result<InputTexts, Refusal>;
    thread_local! {
        static READS: Cell<u32> = const { Cell::new(0) };
        static READ: Cell<Option<Read>> = const { Cell::new(None) };
    }
    fn counted(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
        READS.set(READS.get() + 1);
        READ.get().unwrap()(case, source)
    }
    let dir = Scratch::new("detect-replay");
    for &(name, family) in DISPATCH.0 {
        if family.binds_traces {
            continue;
        }
        let file = format!("{name}.qnt");
        fs::copy(tree().join(&file), dir.0.join(&file)).unwrap();
        READ.set(Some(family.inputs));
        let row: &'static Family = Box::leak(Box::new(Family {
            constants: family.constants,
            module: family.module,
            inputs: counted,
            argv: family.argv,
            binds_traces: false,
        }));
        let one = Dispatch(Box::leak(Box::new([(name, row)])));
        let replay = |case: &str| {
            let mut f = forms::safety(name).unwrap().fields().clone();
            f.name = case.into();
            f.command = Command::Replay;
            READS.set(0);
            let texts = one.inputs(&Case::try_from(f).unwrap(), &dir.0);
            (texts, READS.get())
        };
        let (refused, reads) = replay("detect-witness-replay");
        assert_eq!(
            refused.unwrap_err().to_string(),
            format!("detect-witness-replay: the {name} replay requires committed traces")
        );
        assert_eq!(reads, 0, "{name}");
        let (texts, reads) = replay(&format!("{name}-replay"));
        let names: Vec<_> = texts.unwrap().into_iter().map(|(n, _)| n).collect();
        assert_eq!((names, reads), (vec![file, "case.qnt".into()], 1));
    }
}
