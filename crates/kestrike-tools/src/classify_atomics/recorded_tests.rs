//! Each tree shares one store across its recorded calls, so later calls observe the paths earlier calls read.

use super::test_support::{RECORD, list, member, string, val, write_tree};
use super::{End, Span, Store, enclosing_fns, flat, innermost};
use crate::{json::Value, paths::tests::Scratch, python, text::Text};
use std::fs::DirBuilder;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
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

fn checked_call<'a>(
    label: &str,
    call: &'a Value,
) -> (&'a str, &'a [Value], &'a crate::json::Object) {
    let [op, Value::Array(args), Value::Object(want)] = list(call) else {
        panic!("{label}: invalid call {call:?}")
    };
    let op = string(op);
    let a = args.as_slice();
    use Value::{Array, Bool, Integer, String as Str};
    let valid = match (op, a) {
        ("seen", [])
        | ("load" | "text" | "code" | "scanned" | "spans", [_])
        | ("holds", [_, _, Bool(_)])
        | ("globbed" | "atomics", [Array(_)])
        | ("visible", [Str(_), Str(_)])
        | ("glob_from", [Str(_), Array(_)])
        | ("permission_listing", [Array(_), Bool(_)])
        | ("close_read", [Str(_), Bool(_)])
        | ("flat" | "long_atomics" | "enclosing_fns", [Str(_)]) => true,
        ("innermost", [Str(_), Integer(n)]) => n.to_string().parse::<usize>().is_ok(),
        ("masked" | "production", [Str(_), Array(pieces), Str(_)]) => {
            pieces.iter().all(|v| matches!(v, Str(_)))
        }
        _ => false,
    };
    assert!(valid, "{label}: invalid arguments to {op}: {a:?}");
    assert!(
        matches!(want.get("refusals"), Some(Array(_)))
            && (want.get("return").is_some()
                ^ matches!(
                    (want.get("raised"), want.get("end")),
                    (Some(Str(_)), Some(Str(_)))
                )),
        "{label}: invalid result of {op}: {want:?}"
    );
    (op, a, want)
}

fn run(
    store: &mut Store,
    label: &str,
    op: &str,
    a: &[Value],
    refs: &mut Vec<Value>,
) -> Result<Value, End> {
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
        "holds" => {
            let Value::Bool(scanned) = a[2] else {
                panic!("{label}: expected scanned flag")
            };
            let view = if scanned {
                super::View::Scanned
            } else {
                super::View::Production
            };
            Value::Bool(store.holds(&path, &a[1], view)?)
        }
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
        "globbed" => names(store.globbed(list(&a[0]))?.to_vec()),
        "glob_from" => names(
            Store::new(&store.top.join(string(&a[0])))
                .globbed(list(&a[1]))?
                .to_vec(),
        ),
        "close_read" => {
            let file = std::fs::File::open(store.top.join(string(&a[0]))).unwrap();
            let Value::Bool(fail) = a[1] else {
                panic!("{label}: expected close flag")
            };
            super::store::read_source(file, |file| {
                crate::fixtures::close(file)?;
                if fail {
                    Err(std::io::Error::other("close"))
                } else {
                    Ok(())
                }
            })?
            .map_or(Value::Null, |s| val(s.analysis.production()))
        }
        "long_atomics" => {
            let mut entry = crate::json::Object::new();
            entry.insert("path", path);
            entry.insert("struct", val(&super::test_support::long_name()));
            run(
                store,
                label,
                "atomics",
                &[Value::Array(vec![Value::Object(entry)])],
                refs,
            )?
        }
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
                assert_eq!(expected.matches(piece).count(), 1, "{label}: {piece:?}");
                expected = expected.replace(
                    piece,
                    &piece
                        .chars()
                        .map(|c| if c == '\n' { c } else { ' ' })
                        .collect::<String>(),
                );
            }
            assert!(expected.contains(string(&a[2])), "{label}: {:?}", a[2]);
            let actual = if op == "production" {
                store.text(&path)?
            } else {
                store.code(&path)?
            };
            assert_eq!(actual, Some(expected.as_str()), "{label}");
            val(actual.unwrap())
        }
        _ => panic!("unknown call {op}"),
    })
}

fn permission_listing(top: &Path, args: &[Value]) -> (Result<Value, End>, bool) {
    let dir = top.join("walk");
    let first = std::fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
    let target = dir.join(std::fs::read_link(first.path()).unwrap());
    let parent = target.parent().unwrap();
    if args[1] == Value::Bool(true) {
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    let traversable = target.is_dir();
    let listing = Store::new(top).globbed(list(&args[0]));
    std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700)).unwrap();
    (listing.map(|paths| names(paths.to_vec())), traversable)
}

fn replay(expected: usize, accept: impl Fn(&str) -> bool) {
    let mut labels = std::collections::HashSet::new();
    let mut failed = Vec::new();
    for row in list(member(&RECORD, "trees")) {
        let label = string(member(row, "name"));
        if !accept(label) {
            continue;
        }
        assert!(labels.insert(label), "duplicate tree {label}");
        let calls: Vec<_> = list(member(row, "calls"))
            .iter()
            .map(|call| checked_call(label, call))
            .collect();
        let tmp = Scratch::new("census-tree");
        let top = tmp.0.join("tree");
        DirBuilder::new().mode(0o700).create(&top).unwrap();
        if let Value::Object(tree) = row
            && let Some(files) = tree.get("parent_files")
        {
            write_tree(&tmp.0, files);
        }
        let denied_readable = write_tree(&top, member(row, "files"));
        let mut store = Store::new(&top);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for (op, args, want) in calls {
                let call = (op, args);
                let mut refs = Vec::new();
                let (actual, traversable) = if op == "permission_listing" {
                    permission_listing(&top, args)
                } else {
                    (run(&mut store, label, op, args, &mut refs), false)
                };
                assert_eq!(
                    Some(&Value::Array(refs)),
                    want.get("refusals"),
                    "{label}: {call:?}"
                );
                if let Some(end) = want.get("rust_end") {
                    assert_eq!(member(end, "code"), &val("GlobDepth"));
                    let End::GlobDepth(reason) = actual.unwrap_err() else {
                        panic!("{label}: expected a glob depth end")
                    };
                    assert_eq!(&Value::String(reason), member(end, "reason"), "{label}");
                } else if let Some(privileged) = want.get("privileged")
                    && std::fs::read_dir(top.join("blocked")).is_ok()
                {
                    assert_eq!(&actual.unwrap(), privileged, "{label}: {call:?}");
                } else if let Some(io) = want.get("io") {
                    assert_eq!(want.get("end"), Some(&val("GlobIo")));
                    let End::GlobIo {
                        path,
                        errno: Some(errno),
                        kind,
                    } = actual.unwrap_err()
                    else {
                        panic!("{label}: expected a filesystem error")
                    };
                    assert_eq!(kind, std::io::Error::from_raw_os_error(errno).kind());
                    assert_eq!(
                        list(io),
                        [
                            Value::String(Text::from_os(
                                path.strip_prefix(&top).unwrap().as_os_str()
                            )),
                            int(errno.try_into().unwrap())
                        ],
                        "{label}: {call:?}"
                    );
                } else if let Some(end) = want.get("end") {
                    assert_eq!(
                        format!("{:?}", actual.unwrap_err()),
                        string(end),
                        "{label}: {call:?}"
                    );
                } else {
                    assert_eq!(
                        Some(&actual.unwrap()),
                        want.get("readable")
                            .filter(|_| denied_readable && op == "load" && args == [val("denied")])
                            .or_else(|| want.get("traversable").filter(|_| traversable))
                            .or_else(|| want.get("rust"))
                            .or_else(|| want.get("return")),
                        "{label}: {call:?}"
                    );
                }
            }
        }));
        if result.is_err() {
            failed.push(label);
        }
        if label.starts_with("walk depth ") {
            let leaf = top.join(string(&list(&list(member(row, "files"))[0])[0]));
            std::fs::remove_file(&leaf).unwrap();
            for dir in leaf.ancestors().skip(1).take_while(|dir| *dir != top) {
                std::fs::remove_dir(dir).unwrap();
            }
        }
        if top.join("blocked").is_dir() {
            std::fs::remove_dir(top.join("blocked")).unwrap();
        }
    }
    assert!(failed.is_empty(), "failed trees: {failed:?}");
    assert_eq!(labels.len(), expected);
}

#[test]
fn source_paths_spans_visibility_and_words_match_their_rows() {
    replay(29, |s| {
        !s.starts_with("production: ") && !s.starts_with("masked: ")
    });
}
#[test]
fn a_test_only_last_element_without_a_trailing_comma_blanks_only_itself() {
    replay(44, |s| s.starts_with("production: "));
}
#[test]
fn the_scanned_text_blanks_each_literal_and_comment_whole_and_keeps_the_code_around_it() {
    replay(5, |s| s.starts_with("masked: "));
}
#[test]
fn recorded_rules_name_the_blobs_in_the_checkout() {
    std::sync::LazyLock::force(&RECORD);
}
