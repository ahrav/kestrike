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
fn blobs_give_each_named_path_with_its_object_id_or_none_without_the_member() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    const OTHER: &str = "76543210fedcba9876543210fedcba9876543210";
    let make = |blobs: &str| {
        format!(
            r#"{{"recorded":{{"commit":"{ID}","blob":"{ID}",{blobs}"python":"3.9.25","command":"record"}},"rows":[]}}"#
        )
    };
    assert_eq!(blobs(&make("")).unwrap(), []);
    let two = make(&format!(r#""blobs":{{"b.py":"{ID}","a.py":"{OTHER}"}},"#));
    assert_eq!(
        blobs(&two).unwrap(),
        [("b.py".into(), ID.into()), ("a.py".into(), OTHER.into())]
    );
    let same = make(&format!(r#""blobs":{{"b.py":"{ID}","a.py":"{ID}"}},"#));
    assert_eq!(
        blobs(&same).unwrap(),
        [("b.py".into(), ID.into()), ("a.py".into(), ID.into())]
    );
    assert_eq!(rows(&two, ID, "rows").unwrap(), []);
    let refusal = |member: &str| blobs(&make(member)).unwrap_err();
    assert_eq!(
        refusal(r#""blobs":[],"#),
        "recorded.blobs must be an object"
    );
    assert_eq!(
        refusal(&format!(r#""blobs":{{" ":"{ID}"}},"#)),
        "recorded.blobs names a path that is not nonempty text"
    );
    for invalid in [
        format!("\"{}\"", "1".repeat(39)),
        format!("\"{}\"", "1".repeat(64)),
        format!("\"{}\"", "A".repeat(40)),
        "null".into(),
    ] {
        assert_eq!(
            refusal(&format!(r#""blobs":{{"a.py":{invalid}}},"#)),
            "recorded.blobs.a.py must be a Git object id"
        );
    }
    assert_eq!(
        refusal(&format!(r#""blobs":{{"a.py":"{ID}","a.py":"{ID}"}},"#)),
        "repeated member a.py"
    );
    assert_eq!(blobs("[]").unwrap_err(), "the recording must be an object");
    assert_eq!(
        blobs(r#"{"recorded":null}"#).unwrap_err(),
        "missing recorded head"
    );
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
