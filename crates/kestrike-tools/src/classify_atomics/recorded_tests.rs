//! Each tree shares one store across its recorded calls, so later calls observe the paths earlier calls read.

use super::test_support::{list, member, record, string, top, val, write_tree};
use super::{End, Span, Store, enclosing_fns, flat, innermost};
use crate::{json::Value, paths::tests::Scratch, python, text::Text};
use std::fs::DirBuilder;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

fn int(i: usize) -> Value {
    Value::Integer(i.into())
}
fn names(files: impl AsRef<[Text]>) -> Value {
    Value::Array(files.as_ref().iter().cloned().map(Value::String).collect())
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
        | ("ascii_views", [Array(_), Str(_)])
        | ("visible", [Str(_), Str(_)])
        | ("glob_from", [Str(_), Array(_)])
        | ("permission_listing", [Array(_), Bool(_)])
        | ("close_read", [Str(_), Bool(_)])
        | ("flat" | "long_atomics" | "enclosing_fns", [Str(_)]) => true,
        ("long_listing", [Integer(n), Str(pat)]) => {
            matches!(n.to_string().as_str(), "16" | "0")
                && matches!(pat.to_str(), Some("*" | "*/*" | "**"))
        }
        ("innermost", [Str(_), Integer(n)]) => n.to_string().parse::<usize>().is_ok(),
        ("masked" | "production", [Str(_), Array(pieces), Str(_)]) => {
            pieces.iter().all(|v| matches!(v, Str(_)))
        }
        _ => false,
    };
    assert!(valid, "{label}: invalid arguments to {op}: {a:?}");
    assert!(
        matches!(want.get("refusals"), Some(Array(_)))
            && matches!(
                (want.get("return"), want.get("raised"), want.get("end")),
                (Some(_), None, None) | (None, Some(Str(_)), Some(Str(_)))
            ),
        "{label}: invalid result of {op}: {want:?}"
    );
    for (key, value) in want.iter() {
        let valid = match key.to_str().unwrap() {
            "return" | "end" | "raised" | "refusals" => true,
            "joined_errno" => {
                op == "long_listing"
                    && a[0] == int(0)
                    && a[1] != val("*")
                    && value == &val("ENAMETOOLONG")
            }
            "privileged" => {
                op == "glob_from"
                    && want.get("end") == Some(&val("GlobIo"))
                    && label == "inaccessible root"
                    && string(&a[0]) == "blocked/inner"
                    && matches!(value, Array(paths) if paths.iter().all(|v| matches!(v,Str(_))))
            }
            "io" => {
                matches!(op, "glob_from" | "globbed")
                    && want.get("end") == Some(&val("GlobIo"))
                    && matches!(list(value), [Str(_), Integer(_)])
            }
            "readable" => {
                op == "load"
                    && a == [val("denied")]
                    && want.get("return") == Some(&Value::Null)
                    && matches!(list(value), [Str(_),Str(_),Str(_),Array(cut)] if cut.iter().all(|v| matches!(v,Integer(_))))
            }
            "traversable" => {
                op == "permission_listing"
                    && a[1] == Bool(true)
                    && matches!(value, Array(_))
                    && want.get("return").is_some()
            }
            "rust" => {
                matches!(
                    (label, op),
                    ("byte masks", "load")
                        | ("span offsets", "enclosing_fns")
                        | ("filesystem codec", "ascii_views")
                ) && (op != "enclosing_fns" || string(&a[0]).contains('\u{11f02}'))
                    && matches!(value, Array(_))
                    && want.get("return").is_some()
            }
            "rust_end" => {
                op == "globbed"
                    && (label.starts_with("selector depth ")
                        || label.starts_with("walk depth ")
                        || label == "ascent at depth zero")
                    && member(value, "code") == &val("GlobDepth")
                    && list(&a[0]) == [member(value, "entry").clone()]
            }
            _ => false,
        };
        assert!(valid, "{label}: unexpected {key} result for {op}");
    }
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
        "globbed" => names(store.globbed(list(&a[0]))?),
        "ascii_views" => Value::Array(vec![
            names(store.globbed(list(&a[0]))?),
            store.text(&a[1])?.map_or(Value::Null, val),
        ]),
        "glob_from" => names(Store::new(&store.top.join(string(&a[0]))).globbed(list(&a[1]))?),
        "long_listing" => {
            let extra = python::repr(&a[0]).parse::<usize>().unwrap();
            let mut left = libc::PATH_MAX as usize - 1 - extra - store.top.as_os_str().len();
            let mut dest = store.top.clone();
            while left > 0 {
                let mut n = 240.min(left - 1);
                if left - n - 1 == 1 {
                    n -= 1;
                }
                dest.push("d".repeat(n));
                left -= n + 1;
                if left > 0 {
                    std::fs::create_dir_all(&dest).unwrap();
                }
            }
            let seed = store.top.join("seed");
            std::fs::rename(&seed, &dest).unwrap();
            let result = Store::new(&dest).globbed(&a[1..]);
            std::fs::rename(&dest, seed).unwrap();
            if let Err(End::GlobIo { path, .. }) = &result {
                assert_eq!(path, &dest.join("entry"));
            }
            names(result?)
        }
        "close_read" => {
            let Value::Bool(fail) = a[1] else {
                panic!("{label}: expected close flag")
            };
            super::store::FAIL_CLOSE.set(fail);
            let result = Store::new(&store.top)
                .text(&path)
                .map(|s| s.map_or(Value::Null, val));
            assert!(
                !super::store::FAIL_CLOSE.replace(false),
                "{label}: source never closed"
            );
            result?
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
    (listing.map(names), traversable)
}

fn replay(expected: usize, accept: impl Fn(&str) -> bool) {
    let mut labels = std::collections::HashSet::new();
    let mut failed = Vec::new();
    let record = record();
    for row in list(member(&record, "trees")) {
        let label = string(member(row, "name"));
        if !accept(label) {
            continue;
        }
        assert!(labels.insert(label), "duplicate tree {label}");
        let calls: Vec<_> = list(member(row, "calls"))
            .iter()
            .map(|call| checked_call(label, call))
            .collect();
        assert!(!calls.is_empty(), "{label}: empty tree");
        for (prefix, operation) in [("production: ", "production"), ("masked: ", "masked")] {
            if label.starts_with(prefix) {
                assert_eq!(calls.len(), 1, "{label}");
                assert_eq!(calls[0].0, operation, "{label}");
            }
        }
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
                if want.get("joined_errno").is_some() {
                    assert!(
                        matches!(
                            actual,
                            Err(End::GlobIo {
                                errno: Some(libc::ENAMETOOLONG),
                                ..
                            })
                        ),
                        "{label}: {actual:?}"
                    );
                } else if let Some(end) = want.get("rust_end") {
                    assert_eq!(member(end, "code"), &val("GlobDepth"));
                    let End::GlobDepth { entry, limit } = actual.unwrap_err() else {
                        panic!("{label}: expected a glob depth end")
                    };
                    assert_eq!(&Value::String(entry), member(end, "entry"), "{label}");
                    assert_eq!(&int(limit), member(end, "limit"), "{label}");
                } else if let Some(privileged) = want.get("privileged")
                    && top
                        .join(string(&args[0]))
                        .metadata()
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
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
        for file in list(member(row, "files")) {
            let triple = list(file);
            if triple[1] == val("closed-dir") {
                std::fs::remove_dir(top.join(string(&triple[0]))).unwrap();
            }
        }
    }
    assert!(failed.is_empty(), "failed trees: {failed:?}");
    assert_eq!(labels.len(), expected);
}

#[test]
fn source_paths_spans_visibility_and_words_match_their_rows() {
    replay(36, |s| {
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
    let record = record();
    let meta = member(&record, "recorded");
    let bytes = std::fs::read(top().join("scripts/judge-rc11.py")).unwrap();
    assert_eq!(
        crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes),
        string(member(meta, "helper_blob"))
    );
    let blob = string(member(meta, "blob"));
    assert!(
        blob.len() == 40 && blob.bytes().all(|b| b.is_ascii_hexdigit()),
        "{blob}"
    );
}
