//! The path cases write a scratch checkout, and the property cases read the models of this
//! checkout, whose root is two directories above `CARGO_MANIFEST_DIR`, or of a scratch checkout.
//! Each case reads the Quint runner's cases from a listing its stand-in supervisor prints.

use std::fs;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::models::Models;
use super::quint_cases_tests::{case, listing, start, starts};
use crate::json::{self, Object, Text, Value};
use crate::paths::tests::Scratch;
use crate::quint_check::{DISPATCH, Expected};

const NO_FILE: &str = " is no file under tla/ or quint/ that its runner reads: a .tla file of tla/ or a .qnt file of quint/";

fn checkout() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `model_gap` judges `name` against `model` of the checkout `top` with a runner that lists
/// `cases`.
fn model_gap(top: &Path, cases: &str, model: &Value, name: &str) -> Result<Option<Text>, Fault> {
    let scratch = Scratch::new("models-runner");
    let runner = listing(&scratch, cases);
    Models::new(top, &runner).gap(model, &Text::from(name))
}

fn gap_of(top: &Path, cases: &str, model: &str, name: &str) -> Option<String> {
    model_gap(top, cases, &Value::String(model.into()), name)
        .unwrap()
        .map(|gap| gap.to_string())
}

fn gap(top: &Path, model: &str, name: &str) -> Option<String> {
    gap_of(top, "[]", model, name)
}

/// `dispatched` lists the cases the Quint dispatch declares for `family` on the models of
/// `top`, each with its inputs, in the form of `quint-check cases`.
fn dispatched(top: &Path, family: &str) -> String {
    let source = top.join("quint");
    let text = |text: &str| Value::String(Text::from(text));
    let optional = |held: &Option<String>| held.as_deref().map_or(Value::Null, text);
    let mut listed = Vec::new();
    for case in DISPATCH.cases(&source).unwrap() {
        let fields = case.fields();
        if fields.family != family {
            continue;
        }
        let mut inputs = Object::new();
        for (name, held) in DISPATCH.inputs(&case, &source).unwrap() {
            inputs.insert(name.as_str(), text(&held));
        }
        let expected = match fields.expected {
            Expected::Ok => "ok",
            Expected::Violation => "violation",
        };
        let pair = |(old, new): &(String, String)| Value::Array(vec![text(old), text(new)]);
        let mut members = Object::new();
        members.insert("name", text(&fields.name));
        members.insert("command", text(fields.command.name()));
        members.insert("expected", text(expected));
        members.insert("family", text(&fields.family));
        members.insert("invariant", optional(&fields.invariant));
        members.insert("temporal", optional(&fields.temporal));
        members.insert("extra", text(&fields.extra));
        members.insert(
            "mutations",
            Value::Array(fields.mutations.iter().map(pair).collect()),
        );
        let steps = fields.recipe.iter().map(|step| text(step));
        members.insert("recipe", Value::Array(steps.collect()));
        members.insert("step", optional(&fields.step));
        members.insert("inputs", Value::Object(inputs));
        members.insert("module", Value::Null);
        listed.push(Value::Object(members));
    }
    json::line(&Value::Array(listed))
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
    let unnamed = model_gap(&scratch.0, "[]", &Value::Null, "TypeOK").unwrap();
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
    let cases = dispatched(&top, "burst");
    let gap = |name: &str| gap_of(&top, &cases, "quint/burst.qnt", name);
    assert_eq!(gap("HeldUntilProvenStop"), None);
    assert_eq!(gap("safety"), None);
    assert_eq!(
        gap("witnessDown"),
        Some("'witnessDown' is no invariant of the model 'quint/burst.qnt'".to_owned())
    );
}

#[test]
fn an_in_tree_model_alias_uses_the_resolved_model_s_properties() {
    let tree = Scratch::new("tla-admission-alias");
    fs::create_dir(tree.0.join("tla")).unwrap();
    for path in ["tla/Lifecycle.tla", "tla/Lifecycle.cfg"] {
        fs::copy(checkout().join(path), tree.0.join(path)).unwrap();
    }
    let alias = "tla/Alias.tla";
    std::os::unix::fs::symlink("Lifecycle.tla", tree.0.join(alias)).unwrap();
    assert_eq!(gap(&tree.0, alias, "ClosedIsFinal"), None);
    for name in ["Missing", "CAbandon"] {
        assert_eq!(
            gap(&tree.0, alias, name),
            Some(format!("'{name}' is no invariant of the model '{alias}'"))
        );
    }
}

#[test]
fn tla_properties_come_from_the_bounded_read_even_if_the_base_is_replaced() {
    use std::io::Write;

    let tree = Scratch::new("tla-base-replaced");
    let base = tree.0.join("Lifecycle.cfg");
    let original = tree.0.join("original.cfg");
    let replacement = tree.0.join("replacement.cfg");
    let source = include_str!("../../../../tla/Lifecycle.cfg");
    fs::File::create_new(&base)
        .unwrap()
        .write_all(source.replace('\n', "\r").as_bytes())
        .unwrap();
    fs::File::create_new(&replacement)
        .unwrap()
        .write_all(
            source
                .replace("ClosedIsFinal", "ReplacementOnly")
                .as_bytes(),
        )
        .unwrap();
    let mut changed = false;
    let properties = super::models::tla_properties(
        &tree.0.join("Lifecycle.tla"),
        "---- MODULE Lifecycle ----\nClosedIsFinal == TRUE\nReplacementOnly == TRUE\n====\n",
        |path, root, bound| {
            assert_eq!(path, base);
            if changed {
                fs::rename(&base, &replacement).unwrap();
                fs::rename(&original, &base).unwrap();
            }
            let read = super::source::bounded_text(path, root, bound)?;
            fs::rename(&base, &original).unwrap();
            fs::rename(&replacement, &base).unwrap();
            changed = true;
            Ok(read)
        },
    )
    .unwrap();
    assert!(changed);
    assert!(!properties.contains("ReplacementOnly"), "{properties:?}");
    assert!(properties.contains("ClosedIsFinal"), "{properties:?}");
}

#[test]
fn a_module_the_tla_runner_refuses_ends_the_judgment_as_a_crash_that_names_the_runner() {
    let fault = super::models::tla_properties(
        Path::new("/made/tla/Lifecycle.tla"),
        " stray\n---- MODULE Lifecycle ----\n====\n",
        |path, _, _| {
            panic!(
                "{}: no base is read behind a refused module",
                path.display()
            )
        },
    )
    .unwrap_err();
    assert_eq!(
        fault.to_string(),
        "Crash: tla-check cannot list the properties of Lifecycle.tla: module text 'stray' precedes its first line at column 0"
    );
}

const JOINS: &str = "module coverage_join {\n  val ExclusionCovered = and {\n    Covered,\n    Excluded,\n  }\n  val Covered = true\n  val Excluded = true\n}\n\nmodule other_join {\n  val Unreached = true\n}\n";

fn planted(model: &str, text: &str) -> Scratch {
    let scratch = Scratch::new("models-quint");
    fs::create_dir(scratch.0.join("quint")).unwrap();
    fs::write(scratch.0.join("quint").join(model), text).unwrap();
    scratch
}

fn checking(
    name: &str,
    family: &str,
    property: &str,
    file: &str,
    text: &str,
    module: &str,
) -> String {
    let inputs = json::line(&Value::String(Text::from(text)));
    let members = format!(
        r#""invariant": "{property}", "inputs": {{"{file}": {inputs}}}, "module": {module}"#
    );
    case(name, family, &members)
}

/// A passing case of the family `join` checks the module of `joins.qnt` that its projection
/// names: its invariant and the conjuncts the invariant reaches there are properties, and a
/// definition of another module of the file is none.
#[test]
fn a_join_case_checks_its_projection_s_module_of_the_joins_model() {
    let top = planted("joins.qnt", JOINS);
    let module = "\"coverage_join\"";
    let cases = format!(
        "[{}, {}]",
        checking(
            "join-coverage-safety",
            "join",
            "ExclusionCovered",
            "joins.qnt",
            JOINS,
            module
        ),
        checking(
            "coverage-other",
            "coverage",
            "Unreached",
            "joins.qnt",
            JOINS,
            "null"
        ),
    );
    let gap = |name: &str| gap_of(&top.0, &cases, "quint/joins.qnt", name);
    for name in ["ExclusionCovered", "Covered", "Excluded"] {
        assert_eq!(gap(name), None, "{name}");
    }
    assert_eq!(
        gap("Unreached"),
        Some("'Unreached' is no invariant of the model 'quint/joins.qnt'".to_owned())
    );
}

/// A join case whose projection names a module that `joins.qnt` does not declare ends the
/// judgment as a crash that names the file and the module.
#[test]
fn a_join_case_whose_module_the_joins_model_lacks_is_a_crash() {
    let top = planted("joins.qnt", JOINS);
    let cases = format!(
        "[{}]",
        checking(
            "join-absent-safety",
            "join",
            "Covered",
            "joins.qnt",
            JOINS,
            "\"absent_join\""
        )
    );
    let model = Value::String("quint/joins.qnt".into());
    let fault = model_gap(&top.0, &cases, &model, "Covered").unwrap_err();
    assert_eq!(
        fault.to_string(),
        "Crash: quint-check cannot list the properties of joins.qnt: joins.qnt declares no module absent_join"
    );
}

/// A projection's module name is searched as plain text, whatever its length and characters: a
/// name of one mebibyte ends the judgment as the crash of an undeclared module, and a name that
/// holds a line feed and a brace names the module declared with it.
#[test]
fn a_join_case_s_module_name_of_any_length_and_text_is_read_as_plain_text() {
    let top = planted("joins.qnt", JOINS);
    let long = "a".repeat(1 << 20);
    let cases = format!(
        "[{}]",
        checking(
            "join-long-safety",
            "join",
            "Covered",
            "joins.qnt",
            JOINS,
            &format!("\"{long}\"")
        )
    );
    let model = Value::String("quint/joins.qnt".into());
    let fault = model_gap(&top.0, &cases, &model, "Covered").unwrap_err();
    let head = "Crash: quint-check cannot list the properties of joins.qnt: joins.qnt declares no module aaa";
    assert!(fault.to_string().starts_with(head));
    let cases = format!(
        "[{}]",
        checking(
            "join-odd-safety",
            "join",
            "Unreached",
            "joins.qnt",
            JOINS,
            "\"coverage_join {\\n  val ExclusionCovered = and {\\n    Covered,\\n    Excluded,\\n  }\\n  val Covered = true\\n  val Excluded = true\\n}\\n\\nmodule other_join\""
        )
    );
    assert_eq!(gap_of(&top.0, &cases, "quint/joins.qnt", "Unreached"), None);
}

/// A header that starts inside a line names no module, and the header of the next line, which
/// overlaps it, does: the name `a {`, a line feed and `module a` is found in a model whose
/// first line is `xmodule a {`.
#[test]
fn a_header_inside_a_line_hides_no_header_that_overlaps_it() {
    let model = "xmodule a {\nmodule a {\nmodule a {\n  val Held = true\n}\n";
    let top = planted("joins.qnt", model);
    let cases = format!(
        "[{}]",
        checking(
            "join-overlap-safety",
            "join",
            "Held",
            "joins.qnt",
            model,
            r#""a {\nmodule a""#
        )
    );
    assert_eq!(gap_of(&top.0, &cases, "quint/joins.qnt", "Held"), None);
}

/// A case of a family the runner lists checks the model of its family's name, whatever the
/// family. A case whose input differs from the committed model, and a case of another family,
/// make no definition of the model a property.
#[test]
fn a_case_checks_its_family_s_model_where_its_input_is_the_committed_text() {
    let suffix = "module suffix {\n  val Safety = NoConflict and Ordered\n  val NoConflict = true\n  val Ordered = true\n  val Reduced = true\n  val Foreign = true\n}\n";
    let top = planted("suffix.qnt", suffix);
    let reduced = suffix.replace("Ordered = true", "Ordered = false");
    let cases = format!(
        "[{}, {}, {}]",
        checking(
            "suffix-safety",
            "suffix",
            "Safety",
            "suffix.qnt",
            suffix,
            "null"
        ),
        checking(
            "suffix-reduced",
            "suffix",
            "Reduced",
            "suffix.qnt",
            &reduced,
            "null"
        ),
        checking(
            "tenure-foreign",
            "tenure",
            "Foreign",
            "suffix.qnt",
            suffix,
            "null"
        ),
    );
    let gap = |name: &str| gap_of(&top.0, &cases, "quint/suffix.qnt", name);
    for name in ["Safety", "NoConflict", "Ordered"] {
        assert_eq!(gap(name), None, "{name}");
    }
    for name in ["Reduced", "Foreign"] {
        assert_eq!(
            gap(name),
            Some(format!(
                "'{name}' is no invariant of the model 'quint/suffix.qnt'"
            )),
            "{name}"
        );
    }
}

/// A model's judgment names the passing cases of the model's family alone, and for `joins.qnt`
/// those of the family `join` with them: a case of another family, a case that expects a
/// violation and a case that applies a mutation are in no start. A model whose family holds no
/// passing case starts the list of every case alone, and a second property of a model starts
/// nothing.
#[test]
fn a_model_s_judgment_names_the_passing_cases_of_its_family_alone() {
    let model = "module m {\n  val Held = true\n}\n";
    let top = planted("suffix.qnt", model);
    for file in ["joins.qnt", "tenure.qnt", "idle.qnt"] {
        fs::write(top.0.join("quint").join(file), model).unwrap();
    }
    let passing = |name: &str, family: &str, module: &str| {
        let file = format!("{family}.qnt");
        checking(name, family, "Held", &file, model, module)
    };
    let violated = passing("suffix-violated", "suffix", "null")
        .replace(r#""expected": "ok""#, r#""expected": "violation""#);
    let mutated = passing("suffix-mutated", "suffix", "null")
        .replace(r#""mutations": []"#, r#""mutations": [["a", "b"]]"#);
    let cases = format!(
        "[{}]",
        [
            passing("suffix-safety", "suffix", "null"),
            violated,
            passing("tenure-safety", "tenure", "null"),
            mutated,
            passing("suffix-order", "suffix", "null"),
            passing("join-m-safety", "join", "\"m\""),
            passing("joins-safety", "joins", "null"),
        ]
        .join(", ")
    );
    let scratch = Scratch::new("models-runner");
    let runner = listing(&scratch, &cases);
    let mut models = Models::new(&top.0, &runner);
    let mut gap = |file: &str, name: &str| {
        let model = Value::String(Text::from(format!("quint/{file}")));
        models
            .gap(&model, &Text::from(name))
            .unwrap()
            .map(|gap| gap.to_string())
    };
    assert_eq!(
        gap("idle.qnt", "Held"),
        Some("'Held' is no invariant of the model 'quint/idle.qnt'".to_owned())
    );
    assert_eq!(starts(&scratch), [start("--fields")]);
    assert_eq!(gap("suffix.qnt", "Held"), None);
    assert_eq!(
        gap("suffix.qnt", "Other"),
        Some("'Other' is no invariant of the model 'quint/suffix.qnt'".to_owned())
    );
    assert_eq!(gap("joins.qnt", "Held"), None);
    assert_eq!(
        starts(&scratch),
        [
            start("--fields"),
            start("--case suffix-safety --case suffix-order"),
            start("--case join-m-safety --case joins-safety"),
        ]
    );
}
