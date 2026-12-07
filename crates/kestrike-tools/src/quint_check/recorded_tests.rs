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

/// `blobs` returns each pair of `recorded.blobs`, a repository path and its Git object id, in document
/// order, or `None` where the head holds no `blobs` member.
pub(super) fn blobs(document: &str) -> Result<Option<Vec<(String, String)>>, String> {
    let Value::Object(doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("the recording must be an object".into());
    };
    let Some(Value::Object(head)) = doc.get("recorded") else {
        return Err("missing recorded head".into());
    };
    let Some(member) = head.get("blobs") else {
        return Ok(None);
    };
    let Value::Object(member) = member else {
        return Err("recorded.blobs must be an object".into());
    };
    let mut pairs = Vec::new();
    for (path, id) in member.iter() {
        let path = path
            .to_str()
            .filter(|path| !path.is_empty())
            .ok_or("recorded.blobs holds a path that is no nonempty text")?;
        match id {
            Value::String(id)
                if let Some(id) = id.to_str()
                    && id.len() == 40
                    && crate::git::is_object_id(id) =>
            {
                pairs.push((path.to_owned(), id.to_owned()));
            }
            _ => return Err(format!("recorded.blobs of {path} must be a Git object id")),
        }
    }
    Ok(Some(pairs))
}

#[test]
fn blobs_give_each_recorded_pair_and_none_without_the_member() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let make = |blobs: &str| format!(r#"{{"recorded":{{"blob":"{ID}"{blobs}}},"rows":[]}}"#);
    assert_eq!(blobs(&make("")).unwrap(), None);
    assert_eq!(
        blobs(&make(&format!(r#","blobs":{{"b":"{ID}","a":"{ID}"}}"#))).unwrap(),
        Some(vec![("b".into(), ID.into()), ("a".into(), ID.into())])
    );
    assert_eq!(blobs(&make(r#","blobs":{}"#)).unwrap(), Some(Vec::new()));
    assert_eq!(
        blobs(&make(r#","blobs":[]"#)).unwrap_err(),
        "recorded.blobs must be an object"
    );
    assert_eq!(
        blobs(&make(&format!(r#","blobs":{{"":"{ID}"}}"#))).unwrap_err(),
        "recorded.blobs holds a path that is no nonempty text"
    );
    for id in ["1".repeat(39), "A".repeat(40), "g".repeat(40)] {
        assert_eq!(
            blobs(&make(&format!(r#","blobs":{{"a":"{id}"}}"#))).unwrap_err(),
            "recorded.blobs of a must be a Git object id"
        );
    }
    assert_eq!(
        blobs(&make(r#","blobs":{"a":null}"#)).unwrap_err(),
        "recorded.blobs of a must be a Git object id"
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
