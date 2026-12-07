//! A recorded member is usable only with the script blob the caller expects.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::case_tests::{array, fields, object, text};
use super::{Case, CaseFields, DISPATCH, forms};
use crate::json::{self, Value};
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;

pub(super) fn rows(document: &str, blob: &str, member: &str) -> Result<Vec<Value>, String> {
    let Value::Object(mut doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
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
    let found = field("blob")?;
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
    let Value::Object(doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("the recording must be an object".into());
    };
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
fn blobs_require_object_ids_in_document_order() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let make = |pairs: &str| format!(r#"{{"recorded":{{"blobs":{pairs}}}}}"#);
    let good = make(&format!(r#"{{"b":"{ID}","a":"{ID}"}}"#));
    let pairs = blobs(&good).unwrap();
    assert_eq!(pairs, [("b".into(), ID.into()), ("a".into(), ID.into())]);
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

pub(super) fn family(document: &str, name: &str) -> Result<(usize, bool), String> {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = top.join("quint");
    let read = |path: &str| fs::read(top.join(path)).map_err(|e| format!("{path}: {e}"));
    let blob = blob_id::<sha1::Sha1>(&read("quint/check.py")?);
    let cases = rows(document, &blob, "cases")?;
    let inputs = rows(document, &blob, "inputs")?;
    let model = format!("{name}.qnt");
    let mut same = None;
    let mut module = false;
    for (path, id) in blobs(document)? {
        let found = blob_id::<sha1::Sha1>(&read(&path)?);
        if path == format!("quint/{model}") {
            same = Some(found == id);
        } else if found != id {
            return Err(format!("{path} is blob {found}, recorded {id}"));
        }
        module |= path == format!("quint/{name}_check.py");
    }
    let same = same.ok_or("recorded.blobs names no model")?;
    if !module {
        return Err("recorded.blobs names no family module".into());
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
        .then(|| read(&format!("quint/{model}")))
        .transpose()?
        .map(|bytes| crate::text::newlines(String::from_utf8(bytes).unwrap()));
    let own = (entry.module.cases)(text_of_model.as_deref()).map_err(|e| e.to_string())?;
    if own != listed {
        return Err("the family's cases differ from the dispatch's listing".into());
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
        println!("{name}: the model's blob differs; passed over the {model} digest{reach}");
    }
    Ok((recorded.len(), same))
}

/// Asserts that [`family`] refuses three changed copies of `document`: one with a changed safety
/// declaration, one with a changed recipe argv and one with a changed `case.qnt` digest.
/// [`family`] checks all three when the model blob differs as well.
pub(super) fn control(document: &str, name: &str) {
    for (old, new) in [
        (r#""invariant": "safety""#, r#""invariant": "safetyX""#),
        (r#""--step", "recipe""#, r#""--step", "recipeX""#),
        (r#"["case.qnt", ""#, r#"["case.qnt", "0"#),
    ] {
        assert!(document.contains(old), "{name}: {old}");
        let changed = document.replacen(old, new, 1);
        assert!(family(&changed, name).is_err(), "{name}: {old}");
    }
}
