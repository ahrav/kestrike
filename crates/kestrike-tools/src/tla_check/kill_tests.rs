//! Each case reads a private copy of the inputs that the recording authenticates.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use super::{definitions, kill_basis, module_lines};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;
use crate::tla_check::recorded_support::{
    self, Row, member, named, object_of, replay, text_of, top, value,
};
use crate::tla_check::{Error, cases, configuration};

const NAME: &str = "kill_recorded.json";
const DOCUMENT: &str = include_str!("kill_recorded.json");
const INPUTS: [&str; 12] = [
    "Device.cfg",
    "Device.tla",
    "DeviceMC.tla",
    "Identity.cfg",
    "Identity.tla",
    "IdentityMC.tla",
    "Lifecycle.cfg",
    "Lifecycle.tla",
    "LifecycleMC.tla",
    "Recovery.cfg",
    "Recovery.tla",
    "RecoveryMC.tla",
];

fn snapshot(root: &Path) -> (Scratch, Vec<Row>) {
    let dir = Scratch::new("kill-recording");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(dir.0.join("tla"))
        .unwrap();
    let document = json::parse_unique(DOCUMENT).unwrap();
    let inputs = object_of(member(
        object_of(member(object_of(&document), "recorded")),
        "inputs",
    ));
    assert_eq!(inputs.len(), INPUTS.len(), "{NAME}: input count");
    for file in INPUTS.into_iter().chain(["check.py"]) {
        let path = format!("tla/{file}");
        if file != "check.py" {
            assert!(inputs.get(&path).is_some(), "{NAME}: missing {path}");
        }
        let bytes = fs::read(root.join(&path)).unwrap_or_else(|e| panic!("{NAME}: {path}: {e}"));
        fs::write(dir.0.join(&path), bytes).unwrap();
    }
    let rows = recorded_support::read(NAME, DOCUMENT, &dir.0).unwrap_or_else(|err| panic!("{err}"));
    (dir, rows)
}

fn edited(source: &Path, edits: &Object) -> Scratch {
    let dir = Scratch::new("kill-edit");
    for (key, _) in edits.iter() {
        assert!(INPUTS.contains(&key.to_str().unwrap()));
    }
    for file in INPUTS {
        let src = source.join(file);
        let dst = dir.0.join(file);
        match edits.get(file) {
            None => {
                fs::copy(src, dst).unwrap();
            }
            Some(Value::Null) => (),
            Some(Value::Integer(n)) => {
                fs::write(dst, [n.to_string().parse::<u8>().unwrap()]).unwrap()
            }
            Some(Value::Array(pair)) => {
                let [before, after] = pair.as_slice() else {
                    panic!("{file}: expected a replacement pair")
                };
                let text = fs::read_to_string(src).unwrap();
                assert!(
                    text.contains(text_of(before)),
                    "{file}: missing edit anchor"
                );
                fs::write(dst, text.replace(text_of(before), text_of(after))).unwrap();
            }
            other => panic!("{file}: unknown edit {other:?}"),
        }
    }
    dir
}

#[test]
fn registered_mutations_match_the_recorded_bases() {
    let (dir, rows) = snapshot(&top());
    let source = dir.0.join("tla");
    let registry: Vec<_> = cases()
        .into_iter()
        .filter(|c| c.mutation.is_some())
        .map(|c| c.name)
        .collect();
    let registered: Vec<_> = rows
        .into_iter()
        .filter(|r| r.arguments.len() == 1)
        .collect();
    let names: Vec<_> = registered
        .iter()
        .map(|r| text_of(&r.arguments[0]))
        .collect();
    assert_eq!(names, registry);
    assert_eq!(
        replay(
            &registered,
            "kill_basis",
            |r| r.result.clone(),
            |args| kill_basis(&named(args), &source).map(Value::Object)
        ),
        62
    );
}

#[test]
fn edited_cases_match_the_recorded_bases_and_refusals() {
    let (dir, rows) = snapshot(&top());
    let mut count = 0;
    for row in rows
        .iter()
        .filter(|row| row.arguments.len() != 1 && row.function != "module_lines")
    {
        let [name, fields, edits] = row.arguments.as_slice() else {
            panic!("unexpected arguments {:?}", row.arguments)
        };
        let case = named(&[name.clone(), fields.clone()]);
        let edits = object_of(edits);
        let source = edited(&dir.0.join("tla"), edits);
        let expected = row.result.clone().map_err(|mut raised| {
            if raised.class == "ValueError" && raised.sentence.is_none() {
                let root = format!("{}.tla", case.module);
                let sentence = [&case.target, &root]
                    .into_iter()
                    .find_map(|file| {
                        let path = Text::from_os(source.0.join(file).as_os_str());
                        if file.contains('\0') {
                            Some(format!("the path {} holds a NUL byte", path.repr()))
                        } else if let Some(Value::Integer(byte)) = edits.get(file) {
                            let bytes = vec![byte.to_string().parse().unwrap()];
                            let error = String::from_utf8(bytes).unwrap_err().utf8_error();
                            Some(format!("{path} is not UTF-8: {error}"))
                        } else {
                            None
                        }
                    })
                    .expect("only read diagnostics omit the interpreter's sentence");
                raised.sentence = Some(sentence);
            }
            raised
        });
        count += replay(
            std::slice::from_ref(row),
            "kill_basis",
            |_| expected.clone(),
            |_| {
                let answer = kill_basis(&case, &source.0);
                match &answer {
                    Err(Error::Os { path, error }) => {
                        let missing = edits
                            .iter()
                            .find(|(_, edit)| edit == &Value::Null)
                            .unwrap()
                            .0
                            .to_str()
                            .unwrap();
                        assert_eq!(path, &source.0.join(missing));
                        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
                    }
                    Err(Error::Pattern(sentence)) => {
                        let Err(Error::Pattern(expected)) = configuration(&case, &source.0) else {
                            panic!("expected a configuration pattern refusal")
                        };
                        assert_eq!(sentence, &expected);
                    }
                    _ => (),
                }
                answer.map(Value::Object)
            },
        );
    }
    assert_eq!(count, 94);
}

#[test]
fn module_lines_match_the_recorded_spans() {
    let (_dir, rows) = snapshot(&top());
    assert_eq!(
        replay(
            &rows,
            "module_lines",
            |r| r.result.clone(),
            |args| {
                let [module, origin] = args else {
                    panic!("unexpected arguments {args:?}")
                };
                Ok(value(&module_lines(
                    text_of(module),
                    &definitions(text_of(origin))?,
                )))
            }
        ),
        3
    );
}

#[test]
fn each_changed_input_refuses_the_document_by_name() {
    let (readonly, _) = snapshot(&top());
    for file in INPUTS.into_iter().chain(["check.py"]) {
        fs::set_permissions(
            readonly.0.join("tla").join(file),
            fs::Permissions::from_mode(0o444),
        )
        .unwrap();
    }
    let (dir, _) = snapshot(&readonly.0);
    for file in INPUTS.into_iter().chain(["check.py"]) {
        let relative = format!("tla/{file}");
        let path = dir.0.join(&relative);
        let original = fs::read(&path).unwrap();
        let mut changed = original.clone();
        changed[0] ^= 1;
        fs::write(&path, &changed).unwrap();
        let error = recorded_support::read(NAME, DOCUMENT, &dir.0).unwrap_err();
        let recorded = blob_id::<sha1::Sha1>(&original);
        let found = blob_id::<sha1::Sha1>(&changed);
        assert_eq!(
            error,
            format!(
                "the recorded document {NAME}: {relative} was recorded as {recorded}, and the tree holds {found}"
            )
        );
        fs::write(&path, original).unwrap();
    }
}

#[test]
fn a_refused_instance_skips_the_replacement_allocation() {
    let large = "z".repeat(8192);
    for (module, refuses) in [("A == INSTANCE B", true), ("A == \"INSTANCE\" B", false)] {
        let replace = |value| super::replacement_without_instances(module, "B", value);
        assert_eq!(replace("x").is_none(), refuses);
        let (small, short) = crate::heap::asked(|| replace("x"));
        let (big, long) = crate::heap::asked(|| replace(&large));
        assert_eq!(small.is_none(), refuses);
        assert_eq!(big.is_none(), refuses);
        if refuses {
            // The test threads share the string pattern's cache pool, and a thread that finds its
            // stack taken creates a cache of its own, which its count of requested bytes includes;
            // that cache is smaller than the long replacement, so a copy of the replacement passes
            // the bound and a new cache stays under it.
            assert!(short.abs_diff(long) < large.len());
        } else {
            assert!(long > short);
        }
    }
}
