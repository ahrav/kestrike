//! The path cases write a scratch checkout, and the property cases read the models of this
//! checkout, whose root is two directories above `CARGO_MANIFEST_DIR`.

use std::fs;
use std::path::PathBuf;

use super::models::model_gap;
use crate::json::{Text, Value};
use crate::paths::tests::Scratch;

const NO_FILE: &str = " is no file under tla/ or quint/ that its runner reads: a .tla file of tla/ or a .qnt file of quint/";

fn checkout() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn gap(top: &std::path::Path, model: &str, name: &str) -> Option<String> {
    model_gap(top, &Value::String(model.into()), &Text::from(name))
        .unwrap()
        .map(|gap| gap.to_string())
}

#[test]
fn a_model_is_a_tla_or_qnt_file_directly_in_its_directory() {
    let scratch = Scratch::new("models");
    for file in ["tla/sub/Deep.tla", "tla/Notes.md", "docs/Model.tla"] {
        let path = scratch.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "---- MODULE M ----\n====\n").unwrap();
    }
    fs::write(scratch.0.join("tla/Bytes.tla"), b"\xff").unwrap();
    for model in [
        "tla/Absent.tla",
        "tla/sub/Deep.tla",
        "tla/Notes.md",
        "docs/Model.tla",
        "tla/.tla",
        "/tla/Absent.tla",
        "tla",
    ] {
        assert_eq!(
            gap(&scratch.0, model, "TypeOK"),
            Some(format!("model '{model}'{NO_FILE}")),
            "{model}"
        );
    }
    let unnamed = model_gap(&scratch.0, &Value::Null, &Text::from("TypeOK")).unwrap();
    assert_eq!(
        unnamed.map(|gap| gap.to_string()),
        Some(format!("model None{NO_FILE}"))
    );
    let unread = gap(&scratch.0, "tla/Bytes.tla", "TypeOK").unwrap();
    let head = "model 'tla/Bytes.tla' cannot be read: ";
    assert!(unread.starts_with(head), "{unread}");
    assert!(unread.ends_with("cannot be read: invalid utf-8 sequence of 1 bytes from index 0"));
}

#[test]
fn a_property_is_one_a_passing_case_checks_on_the_committed_model() {
    let top = checkout();
    assert_eq!(gap(&top, "tla/Lifecycle.tla", "ChunksVerified"), None);
    assert_eq!(gap(&top, "tla/./Lifecycle.tla", "ClosedIsFinal"), None);
    assert_eq!(
        gap(&top, "tla/Lifecycle.tla", "CAbandon"),
        Some("'CAbandon' is no invariant of the model 'tla/Lifecycle.tla'".to_owned())
    );
    for name in ["ClosedIsFinal", "NoCompleteRead"] {
        assert_eq!(
            gap(&top, "tla/LifecycleMC.tla", name),
            Some(format!(
                "'{name}' is no invariant of the model 'tla/LifecycleMC.tla'"
            )),
        );
    }
    assert_eq!(gap(&top, "quint/burst.qnt", "HeldUntilProvenStop"), None);
    assert_eq!(gap(&top, "quint/burst.qnt", "safety"), None);
    assert_eq!(
        gap(&top, "quint/burst.qnt", "witnessDown"),
        Some("'witnessDown' is no invariant of the model 'quint/burst.qnt'".to_owned())
    );
}

#[test]
fn a_join_model_ends_the_judgment() {
    let scratch = Scratch::new("models-join");
    fs::create_dir(scratch.0.join("quint")).unwrap();
    fs::write(scratch.0.join("quint/joins.qnt"), "module joins {\n}\n").unwrap();
    let fault = model_gap(
        &scratch.0,
        &Value::String("quint/joins.qnt".into()),
        &Text::from("safety"),
    );
    assert_eq!(
        fault.unwrap_err().to_string(),
        "Crash: quint/check.py cannot list the properties of joins.qnt: the projection modules of the join family are not read"
    );
}
