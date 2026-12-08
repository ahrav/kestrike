//! A recorded member is usable only with the script blob the caller expects.

use crate::json::{self, Value};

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

/// `blobs` returns `(path, Git object id)` pairs in the order they appear in `recorded.blobs`. If
/// `recorded` omits `blobs`, the function returns an empty vector.
pub(super) fn blobs(document: &str) -> Result<Vec<(String, String)>, String> {
    let Value::Object(doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("the recording must be an object".into());
    };
    let Some(Value::Object(head)) = doc.get("recorded") else {
        return Err("missing recorded head".into());
    };
    let Some(member) = head.get("blobs") else {
        return Ok(Vec::new());
    };
    let Value::Object(member) = member else {
        return Err("recorded.blobs must be an object".into());
    };
    member
        .iter()
        .map(|(path, blob)| {
            let Some(path) = path.to_str().filter(|p| !p.trim().is_empty()) else {
                return Err("recorded.blobs names a path that is not nonempty text".into());
            };
            if let Value::String(id) = blob
                && let Some(id) = id.to_str()
                && id.len() == 40
                && crate::git::is_object_id(id)
            {
                return Ok((path.into(), id.into()));
            }
            Err(format!("recorded.blobs.{path} must be a Git object id"))
        })
        .collect()
}

#[test]
fn blobs_name_each_recorded_path_with_its_object_id() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let make = |blobs: &str| format!(r#"{{"recorded":{{"blob":"{ID}"{blobs}}},"rows":[]}}"#);
    assert_eq!(blobs(&make("")).unwrap(), []);
    let two = make(&format!(r#","blobs":{{"b.py":"{ID}","a.py":"{ID}"}}"#));
    assert_eq!(
        blobs(&two).unwrap(),
        [("b.py".into(), ID.into()), ("a.py".into(), ID.into())]
    );
    const B: &str = "1111111111111111111111111111111111111111";
    const A: &str = "2222222222222222222222222222222222222222";
    let distinct = make(&format!(r#","blobs":{{"b.py":"{B}","a.py":"{A}"}}"#));
    assert_eq!(
        blobs(&distinct).unwrap(),
        [("b.py".into(), B.into()), ("a.py".into(), A.into())]
    );
    assert_eq!(
        blobs(&make(r#","blobs":[]"#)).unwrap_err(),
        "recorded.blobs must be an object"
    );
    for id in [
        "1".repeat(39),
        "a".repeat(64),
        "A".repeat(40),
        "g".repeat(40),
    ] {
        let bad = make(&format!(r#","blobs":{{"a.py":"{id}"}}"#));
        assert_eq!(
            blobs(&bad).unwrap_err(),
            "recorded.blobs.a.py must be a Git object id"
        );
    }
    assert_eq!(
        blobs(&make(r#","blobs":{"a.py":"\ud800"}"#)).unwrap_err(),
        "recorded.blobs.a.py must be a Git object id"
    );
    assert_eq!(
        blobs(&make(r#","blobs":{"a.py":7}"#)).unwrap_err(),
        "recorded.blobs.a.py must be a Git object id"
    );
    assert_eq!(
        blobs(&make(&format!(r#","blobs":{{" ":"{ID}"}}"#))).unwrap_err(),
        "recorded.blobs names a path that is not nonempty text"
    );
    assert_eq!(
        blobs(&make(&format!(r#","blobs":{{"\ud800":"{ID}"}}"#))).unwrap_err(),
        "recorded.blobs names a path that is not nonempty text"
    );
    assert_eq!(blobs("[]").unwrap_err(), "the recording must be an object");
    for document in [r#"{"rows":[]}"#, r#"{"recorded":1}"#] {
        assert_eq!(blobs(document).unwrap_err(), "missing recorded head");
    }
    let repeated = make(&format!(r#","blobs":{{"a.py":"{ID}","a.py":"{ID}"}}"#));
    assert_eq!(blobs(&repeated).unwrap_err(), "repeated member a.py");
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
