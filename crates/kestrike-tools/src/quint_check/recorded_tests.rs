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
        let id = field(key)?.as_bytes();
        if id.len() != 40
            || !id
                .iter()
                .all(|&b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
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
    assert!(rows(&good, ID, "absent").unwrap_err().contains("absent"));
    assert!(
        rows(&good, "42", "names")
            .unwrap_err()
            .contains("expected 42")
    );
    for key in ["commit", "blob", "python", "command"] {
        let missing = make(&head.replace(key, "else"));
        assert!(rows(&missing, ID, "names").unwrap_err().contains(key));
    }
    assert!(
        rows(&make("null"), ID, "names")
            .unwrap_err()
            .contains("head")
    );
    assert!(
        rows(&make(&head.replace(ID, "x")), ID, "names")
            .unwrap_err()
            .contains("object id")
    );
    assert!(
        rows(&good.replace("[true]", "true"), ID, "names")
            .unwrap_err()
            .contains("row array")
    );
    assert!(rows(&good.replace("[true]", "[],\"names\":[true]"), ID, "names").is_err());
}
