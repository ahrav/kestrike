//! Model blob lists and row arrays require a complete recording header. Rows also require the caller's script blob.

use crate::json::{self, Value};

fn checked_head(doc: &json::Object) -> Result<(&json::Object, &str), String> {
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
    let object_id = |key| {
        let id = field(key)?;
        if id.len() == 40 && crate::git::is_object_id(id) {
            Ok(id)
        } else {
            Err(format!("recorded.{key} must be a Git object id"))
        }
    };
    object_id("commit")?;
    let blob = object_id("blob")?;
    field("python")?;
    field("command")?;
    Ok((head, blob))
}

pub(super) fn rows(document: &str, blob: &str, member: &str) -> Result<Vec<Value>, String> {
    let Value::Object(mut doc) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("the recording must be an object".into());
    };
    let (_, found) = checked_head(&doc)?;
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
    let (head, _) = checked_head(&doc)?;
    let Some(Value::Object(blobs)) = head.get("blobs") else {
        return Err("recorded.blobs must be an object".into());
    };
    blobs
        .iter()
        .map(|(name, id)| {
            let path = name
                .to_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("expected a nonempty blob path")?;
            if let Value::String(id) = id
                && let Some(id) = id.to_str()
                && id.len() == 40
                && crate::git::is_object_id(id)
            {
                Ok((path.to_owned(), id.to_owned()))
            } else {
                Err(format!(
                    "recorded.blobs[{path}] must be a SHA-1 Git object id"
                ))
            }
        })
        .collect()
}

#[test]
fn recorded_blobs_pair_distinct_paths_with_full_lowercase_object_ids() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let doc = |map: &str| {
        format!(
            r#"{{"recorded":{{"commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record","blobs":{map}}}}}"#
        )
    };
    let map = format!(r#"{{"b":"{ID}","a":"{ID}"}}"#);
    assert_eq!(
        blobs(&doc(&map)).unwrap(),
        [("b".into(), ID.into()), ("a".into(), ID.into())]
    );
    assert_eq!(
        blobs(&doc(&map).replace("blobs", "other")).unwrap_err(),
        "recorded.blobs must be an object"
    );
    assert!(blobs(&doc("[]")).is_err());
    assert!(blobs(&doc(&map.replace(r#""b""#, r#""a""#))).is_err());
    assert!(blobs(&doc(&map.replace(r#""b""#, r#""""#))).is_err());
    assert!(blobs(&doc(&map.replace(r#""b""#, r#"" ""#))).is_err());
    assert!(blobs(&doc(r#"{"a":true}"#)).is_err());
    for invalid in [
        "a".repeat(39),
        "0".repeat(64),
        "A".repeat(40),
        "g".repeat(40),
    ] {
        assert!(blobs(&doc(&map.replace(ID, &invalid))).is_err());
    }
}

#[test]
fn model_blob_lists_require_all_four_header_fields() {
    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    let doc = format!(
        r#"{{"recorded":{{"commit":"{ID}","blob":"{ID}","python":"3.9.25","command":"record","blobs":{{"model.qnt":"{ID}"}}}}}}"#
    );
    assert_eq!(blobs(&doc).unwrap(), [("model.qnt".into(), ID.into())]);
    for key in ["commit", "blob", "python", "command"] {
        let missing = doc.replace(&format!(r#""{key}":"#), r#""other":"#);
        assert_eq!(
            blobs(&missing).unwrap_err(),
            format!("recorded.{key} must be nonempty text")
        );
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
