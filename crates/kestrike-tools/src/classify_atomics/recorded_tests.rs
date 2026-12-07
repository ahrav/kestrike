//! Each tree shares one store across its recorded calls, so later calls observe the paths earlier calls read.

use super::test_support::{RECORD, list, member, string, top, val, write_tree};
use super::{End, Span, Store, enclosing_fns, flat, innermost};
use crate::{json::Value, paths::tests::Scratch, python, text::Text};
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;

fn int(i: usize) -> Value {
    Value::Integer(i.into())
}
fn names(files: Vec<Text>) -> Value {
    Value::Array(files.into_iter().map(Value::String).collect())
}
fn span(s: &Span) -> Value {
    Value::Array(vec![int(s.start), int(s.body), int(s.end), val(&s.name)])
}
fn path_arg(arg: &Value, top: &Path) -> Value {
    if let Value::String(s) = arg
        && let Some(tail) = s.to_str().and_then(|s| s.strip_prefix("<TOP>/"))
    {
        Value::String(Text::from_os(top.join(tail).as_os_str()))
    } else {
        arg.clone()
    }
}

fn run(store: &mut Store, op: &str, a: &[Value], refs: &mut Vec<Value>) -> Result<Value, End> {
    let path = a
        .first()
        .map(|v| path_arg(v, &store.top))
        .unwrap_or(Value::Null);
    Ok(match op {
        "load" => store.load(&path)?.map_or(Value::Null, |s| {
            Value::Array(vec![
                val(&s.original),
                val(s.analysis.production()),
                val(s.analysis.scanned()),
                Value::Array(s.analysis.cut().iter().copied().map(int).collect()),
            ])
        }),
        "text" | "code" => (if op == "text" {
            store.text(&path)?
        } else {
            store.code(&path)?
        })
        .map_or(Value::Null, val),
        "scanned" => val(store.scanned(&path)?),
        "holds" => Value::Bool(store.holds(&path, &a[1], a[2] == Value::Bool(true))?),
        "spans" => Value::Array(store.spans(&path)?.iter().map(span).collect()),
        "enclosing_fns" => Value::Array(enclosing_fns(string(&a[0])).iter().map(span).collect()),
        "innermost" => innermost(
            &enclosing_fns(string(&a[0])),
            python::repr(&a[1]).parse().unwrap(),
        )
        .map_or(Value::Null, span),
        "flat" => val(&flat(string(&a[0]))),
        "seen" => {
            let mut seen: Vec<_> = store
                .seen()
                .map(|v| match v {
                    Value::String(s) => Value::String(
                        s.replace(&Text::from_os(store.top.as_os_str()), &Text::from("<TOP>")),
                    ),
                    v => v,
                })
                .collect();
            seen.sort_by_cached_key(python::repr);
            Value::Array(seen)
        }
        "globbed" => names(store.globbed(list(&a[0]))?),
        "visible" => names(store.visible(&Text::from(string(&a[0])), string(&a[1]))?),
        "atomics" => Value::Array(
            store
                .atomics(list(&a[0]), |code, reason| {
                    refs.push(Value::Array(vec![val(code), Value::String(reason)]))
                })?
                .into_iter()
                .map(|(key, files)| Value::Array(vec![Value::String(key), names(files)]))
                .collect(),
        ),
        "production" | "masked" => {
            let mut expected = store.load(&path)?.unwrap().original.clone();
            for piece in list(&a[1]) {
                let piece = string(piece);
                assert_eq!(expected.matches(piece).count(), 1);
                expected = expected.replace(
                    piece,
                    &piece
                        .chars()
                        .map(|c| if c == '\n' { c } else { ' ' })
                        .collect::<String>(),
                );
            }
            assert!(expected.contains(string(&a[2])));
            let actual = if op == "production" {
                store.text(&path)?
            } else {
                store.code(&path)?
            };
            assert_eq!(actual, Some(expected.as_str()));
            val(actual.unwrap())
        }
        _ => panic!("unknown call {op}"),
    })
}

fn replay(accept: impl Fn(&str) -> bool) {
    let mut count = 0;
    for row in list(member(&RECORD, "trees")) {
        let label = string(member(row, "name"));
        if !accept(label) {
            continue;
        }
        count += 1;
        let tmp = Scratch::new("census-tree");
        let top = tmp.0.join("tree");
        DirBuilder::new().mode(0o700).create(&top).unwrap();
        if let Value::Object(tree) = row
            && let Some(files) = tree.get("parent_files")
        {
            write_tree(&tmp.0, files);
        }
        write_tree(&top, member(row, "files"));
        let mut store = Store::new(&top);
        for call in list(member(row, "calls")) {
            let [op, args, Value::Object(want)] = list(call) else {
                panic!("invalid call: {call:?}")
            };
            let mut refs = Vec::new();
            let actual = run(&mut store, string(op), list(args), &mut refs);
            assert_eq!(
                Some(&Value::Array(refs)),
                want.get("refusals"),
                "{label}: {call:?}"
            );
            if let Some(end) = want.get("end") {
                assert_eq!(
                    format!("{:?}", actual.unwrap_err()),
                    string(end),
                    "{label}: {call:?}"
                );
            } else {
                assert_eq!(
                    Some(&actual.unwrap()),
                    want.get("readable")
                        .filter(|_| std::fs::File::open(top.join("denied")).is_ok())
                        .or_else(|| want.get("rust"))
                        .or_else(|| want.get("return")),
                    "{label}: {call:?}"
                );
            }
        }
    }
    assert!(count > 0);
}

#[test]
fn source_paths_spans_visibility_and_words_match_their_rows() {
    replay(|s| !s.starts_with("production: ") && !s.starts_with("masked: "));
}
#[test]
fn a_test_only_last_element_without_a_trailing_comma_blanks_only_itself() {
    replay(|s| s.starts_with("production: "));
}
#[test]
fn the_scanned_text_blanks_each_literal_and_comment_whole_and_keeps_the_code_around_it() {
    replay(|s| s.starts_with("masked: "));
}
#[test]
fn recorded_rules_name_the_blobs_in_the_checkout() {
    for (key, path) in [
        ("blob", "scripts/classify-atomics.py"),
        ("helper_blob", "scripts/judge-rc11.py"),
    ] {
        let id = crate::red_green::tree::blob_id::<sha1::Sha1>(
            &std::fs::read(top().join(path)).unwrap(),
        );
        assert_eq!(
            id,
            string(member(member(&RECORD, "recorded"), key)),
            "{path}"
        );
    }
}
