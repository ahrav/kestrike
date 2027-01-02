use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, Mutex};

use super::command::{cited, declared, witness};
use super::judge::Lane;
use super::test_support::{top, val as text};
use super::{Census, End, Judgment, Store, Witness};
use crate::json::{self, Value};
use crate::production_text::Analysis;
use crate::text::{Text, newlines};

const STORAGE: &str = "crates/kestrike/src/storage/";
const CLOSING: &str = "storage/closing cursor";
const EVICT: &str = "storage/evict serialized writer";
const MAINTAIN: &str = "storage/maintain cursor";
const ATTACH: &str = "storage/volume/attach election";
const ENA: &str = "crates/kestrike/src/native/ena.rs";

type Sources = HashMap<Text, Arc<(String, Analysis)>>;

fn committed(path: &str) -> Value {
    json::parse(&std::fs::read_to_string(top().join(path)).unwrap()).unwrap()
}

static CENSUS: LazyLock<Value> = LazyLock::new(|| committed("verification/atomics/census.json"));
static JUDGE: LazyLock<Census> = LazyLock::new(|| {
    let catalog = committed("verification/obligations.json");
    let inventory = committed("scripts/test-inventory.json");
    Census::new(&catalog, &inventory).unwrap()
});
static READ: LazyLock<Mutex<Sources>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The texts of the committed census's witnesses by their test and lane, which one judgment of
/// that census asks one reader for.
static TEXTS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let catalog = committed("verification/obligations.json");
    let inventory = committed("scripts/test-inventory.json");
    let inventory = declared(&top(), &catalog, &inventory).unwrap();
    let texts = cited(&top(), &catalog, &inventory, |cited| {
        let mut texts = HashMap::new();
        let mut source = |test: &Value, lane: Option<Lane<'_>>| {
            let read = witness(cited, test, lane)?;
            if let Witness::Text(text) = &read {
                texts.insert(format!("{test:?} {lane:?}"), text.clone());
            }
            Ok(read)
        };
        let judged = JUDGE.judge(&mut Store::new(&top()), &CENSUS, &mut source);
        assert!(judged.unwrap().refusals.is_empty());
        texts
    });
    texts.unwrap()
});

/// `witness` for the witnesses of the committed census, over the committed catalog, inventory and
/// registry. Any other test of a job that the check reads is an end.
fn committed_witness(test: &Value, lane: Option<Lane<'_>>) -> Result<Witness, End> {
    if let Some(text) = TEXTS.get(&format!("{test:?} {lane:?}")) {
        return Ok(Witness::Text(text.clone()));
    }
    let mut unread = |test: &Text, _: &Text, _: Option<&Text>| {
        Err(format!("{test} is no witness of the committed census"))
    };
    witness(&mut unread, test, lane)
}

fn raw(path: &str) -> String {
    newlines(std::fs::read_to_string(top().join(path)).unwrap())
}

fn edited(path: &str, edits: &[(&str, &str)]) -> String {
    let mut source = raw(path);
    for (old, new) in edits {
        assert_eq!(
            source.matches(old).count(),
            1,
            "the anchor {old:?} of {path}"
        );
        source = source.replacen(old, new, 1);
    }
    source
}

/// Judges `census` over the checkout, each path of `edits` answered from its edited text. Every other
/// path uses the source cached in `READ` if present and falls back to the checkout on a cache miss.
fn judged(census: &Value, edits: &[(&str, &[(&str, &str)])]) -> Judgment {
    judged_by(&JUDGE, census, edits, &mut committed_witness)
}

type Source<'a> = super::judge::WitnessSource<'a>;

fn judged_by(
    judge: &Census,
    census: &Value,
    edits: &[(&str, &[(&str, &str)])],
    source: &mut Source<'_>,
) -> Judgment {
    let mut store = Store::new(&top());
    store.overlay = READ.lock().unwrap().clone();
    for (path, pairs) in edits {
        let text = edited(path, pairs);
        let analysis = crate::production_text::analyzed(&text);
        store
            .overlay
            .insert(Text::from(*path), Arc::new((text, analysis)));
    }
    let judgment = judge.judge(&mut store, census, source).unwrap();
    let seen: Vec<Value> = store.seen().collect();
    for (path, _) in edits {
        assert!(
            seen.contains(&Value::String(Text::from(*path))),
            "the judgment read {path}"
        );
    }
    if edits.is_empty() {
        let mut read = READ.lock().unwrap();
        let fresh = store.sources(|name| read.contains_key(name));
        read.extend(fresh);
    }
    judgment
}

fn codes(judgment: &Judgment) -> BTreeSet<(String, Option<String>)> {
    judgment
        .refusals
        .iter()
        .map(|r| {
            let Value::Object(r) = r else {
                panic!("a refusal object")
            };
            let text = |key: &str| match r.get(key) {
                Some(Value::String(s)) => Some(s.to_string()),
                _ => None,
            };
            (text("code").unwrap(), text("surface"))
        })
        .collect()
}

fn set(rows: &[(&str, &str)]) -> BTreeSet<(String, Option<String>)> {
    rows.iter()
        .map(|(c, s)| ((*c).to_owned(), Some((*s).to_owned())))
        .collect()
}

fn parsed(s: &str) -> Value {
    json::parse(s).unwrap()
}

fn site_mut<'a>(census: &'a mut Value, name: &str) -> &'a mut crate::json::Object {
    let Value::Object(census) = census else {
        panic!("a census object")
    };
    let Some(Value::Array(surfaces)) = census.get_mut("surfaces") else {
        panic!("a list of surfaces")
    };
    surfaces
        .iter_mut()
        .find_map(|s| match s {
            Value::Object(o) if o.get("surface") == Some(&text(name)) => Some(o),
            _ => None,
        })
        .unwrap()
}

fn planted(name: &str, change: impl FnOnce(&mut crate::json::Object)) -> Value {
    let mut census = CENSUS.clone();
    change(site_mut(&mut census, name));
    census
}

fn first_writer(site: &mut crate::json::Object) -> &mut crate::json::Object {
    let Some(Value::Array(writers)) = site.get_mut("writers") else {
        panic!("writers")
    };
    let Some(Value::Object(writer)) = writers.first_mut() else {
        panic!("a writer")
    };
    writer
}

fn witness_mut(site: &mut crate::json::Object) -> &mut crate::json::Object {
    let Some(Value::Object(w)) = site.get_mut("witness") else {
        panic!("a witness")
    };
    w
}

fn push(site: &mut crate::json::Object, key: &str, value: Value) {
    let Some(Value::Array(list)) = site.get_mut(key) else {
        panic!("a list under {key}")
    };
    list.push(value);
}

#[test]
fn the_committed_census_gives_every_surface_one_disposition() {
    let judgment = judged(&CENSUS, &[]);
    assert_eq!(codes(&judgment), BTreeSet::new());
    let mut names: Vec<String> = judgment
        .dispositions
        .iter()
        .map(|(n, _)| n.to_string())
        .collect();
    names.sort();
    let mut all: Vec<String> = super::SURFACES.iter().map(|s| (*s).to_owned()).collect();
    all.sort();
    assert_eq!(names, all);
    let reported: Vec<Value> = judgment
        .reported
        .iter()
        .map(|r| match r {
            Value::Object(o) => o.get("surface").unwrap().clone(),
            _ => panic!("a reported object"),
        })
        .collect();
    let Value::Object(census) = &*CENSUS else {
        panic!("a census")
    };
    let Some(Value::Array(surfaces)) = census.get("surfaces") else {
        panic!("surfaces")
    };
    let needs: Vec<Value> = surfaces
        .iter()
        .filter_map(|s| match s {
            Value::Object(s) if s.get("disposition") == Some(&text("needs-kernel")) => {
                s.get("surface").cloned()
            }
            _ => None,
        })
        .collect();
    assert_eq!(reported, needs);
}

#[test]
fn each_shape_rule_refuses_with_its_own_code() {
    let counter = "native/registration issuance counter";
    let cutoff = "storage/cache one-shot cutoff";
    type Change = fn(&mut crate::json::Object);
    type Shape<'a> = (&'a str, Change, &'a [(&'a str, &'a str)]);
    let rows: [Shape; 14] = [
        (
            ATTACH,
            |s| s.insert("surface", text("storage/elsewhere")),
            &[
                ("unknown-surface", "storage/elsewhere"),
                ("omitted-surface", ATTACH),
            ],
        ),
        (
            ATTACH,
            |s| s.insert("writers_at_once", text("few")),
            &[("missing-thread-count", ATTACH)],
        ),
        (
            ATTACH,
            |s| s.insert("disposition", text("trusted")),
            &[("unknown-disposition", ATTACH)],
        ),
        (
            ATTACH,
            |s| s.insert("checks", Value::Array(Vec::new())),
            &[("missing-check", ATTACH)],
        ),
        (
            ATTACH,
            |s| s.insert("checks", Value::Null),
            &[("missing-check", ATTACH)],
        ),
        (
            ATTACH,
            |s| s.insert("writers", Value::Array(Vec::new())),
            &[("missing-writer", ATTACH), ("irrelevant-witness", ATTACH)],
        ),
        (
            ATTACH,
            |s| {
                s.insert(
                    "operations",
                    parsed(r#"["storage.attached().fetch_or(true)"]"#),
                )
            },
            &[("missing-operation", ATTACH)],
        ),
        (
            counter,
            |s| s.insert("writers_at_once", text("one")),
            &[(
                "inferred-thread-count",
                "native/registration issuance counter",
            )],
        ),
        (
            cutoff,
            |s| drop(s.remove("witness")),
            &[("missing-witness", "storage/cache one-shot cutoff")],
        ),
        (
            MAINTAIN,
            |s| {
                push(
                    s,
                    "checks",
                    text("storage::maintain_tests::a_test_nobody_wrote"),
                )
            },
            &[("dangling-check", MAINTAIN)],
        ),
        (
            counter,
            |s| {
                let Some(Value::Object(o)) = s.get_mut("obligation") else {
                    panic!("an obligation")
                };
                o.remove("fault");
            },
            &[("missing-obligation", "native/registration issuance counter")],
        ),
        (
            cutoff,
            |s| first_writer(s).insert("evidence", text("fn close(flag: &AtomicBool) {")),
            &[("unsupported-writer", "storage/cache one-shot cutoff")],
        ),
        (
            CLOSING,
            |s| s.insert("writers_at_once", text("many")),
            &[("unserialized", CLOSING)],
        ),
        (
            CLOSING,
            |s| drop(s.remove("argument")),
            &[("missing-argument", CLOSING)],
        ),
    ];
    for (at, (name, change, expected)) in rows.into_iter().enumerate() {
        let census = planted(name, change);
        let found = codes(&judged(&census, &[]));
        let expected = set(expected);
        if at < 12 {
            assert_eq!(found, expected, "{name}");
        } else {
            assert!(
                expected.is_subset(&found),
                "{name}: {found:?} holds {expected:?}"
            );
        }
    }
    let mut twice = CENSUS.clone();
    let copy = Value::Object(site_mut(&mut twice, ATTACH).clone());
    let Value::Object(o) = &mut twice else {
        panic!("a census")
    };
    let Some(Value::Array(list)) = o.get_mut("surfaces") else {
        panic!("surfaces")
    };
    list.push(copy);
    assert_eq!(
        codes(&judged(&twice, &[])),
        set(&[("duplicate-surface", ATTACH)])
    );
    let mut omitted = CENSUS.clone();
    let Value::Object(o) = &mut omitted else {
        panic!("a census")
    };
    let Some(Value::Array(list)) = o.get_mut("surfaces") else {
        panic!("surfaces")
    };
    list.retain(|s| !matches!(s, Value::Object(s) if s.get("surface") == Some(&text(CLOSING))));
    assert_eq!(
        codes(&judged(&omitted, &[])),
        set(&[("omitted-surface", CLOSING)])
    );
    let malformed = codes(&judged(&parsed(r#"{"surfaces": null}"#), &[]));
    assert_eq!(
        malformed,
        BTreeSet::from([("malformed-census".to_owned(), None)])
    );
}

#[test]
fn a_witness_that_its_test_does_not_assert_or_that_names_nothing_of_its_surface_refuses() {
    let expected = set(&[("irrelevant-witness", ATTACH)]);
    for observes in [
        "Some(AttachError::Detached)",
        "let",
        "assert",
        "assert!(",
        "assert_eq!(",
        "assert_eq!(volume",
    ] {
        let census = planted(ATTACH, |s| {
            witness_mut(s).insert("observes", text(observes))
        });
        assert_eq!(codes(&judged(&census, &[])), expected, "{observes}");
    }
    for other in [
        "storage/gate word",
        "storage/expire advisory bound",
        "storage/finalize exclusive owner",
    ] {
        let mut census = CENSUS.clone();
        let borrowed = site_mut(&mut census, other).clone();
        let site = site_mut(&mut census, ATTACH);
        site.insert("checks", borrowed.get("checks").unwrap().clone());
        site.insert("witness", borrowed.get("witness").unwrap().clone());
        assert_eq!(codes(&judged(&census, &[])), expected, "{other}");
    }
    let gate = "storage/gate word";
    let census = planted(gate, |s| {
        witness_mut(s).insert("check", text("mc-certificate-handoff"))
    });
    assert_eq!(
        codes(&judged(&census, &[])),
        set(&[("irrelevant-witness", gate)])
    );
}

#[test]
fn a_commented_out_witness_assertion_refuses() {
    let name = "native/env once-election";
    let witnessed = match site_mut(&mut CENSUS.clone(), name).get("witness") {
        Some(Value::Object(w)) => w.clone(),
        _ => panic!("a witness"),
    };
    let string = |key: &str| match witnessed.get(key) {
        Some(Value::String(s)) => s.to_string(),
        _ => panic!("{key}"),
    };
    let (observes, test) = (string("observes"), string("test"));
    let rows = [
        (format!("// {observes}"), observes.clone()),
        (format!("/* {observes} */"), observes.clone()),
        (format!("// {observes}"), format!("// {observes}")),
    ];
    for (comment, quoted) in rows {
        let mut source = |t: &Value, lane: Option<Lane<'_>>| {
            let found = committed_witness(t, lane)?;
            match found {
                super::Witness::Text(body) if t == &text(&test) => {
                    assert_eq!(body.matches(&observes).count(), 1);
                    Ok(super::Witness::Text(body.replacen(&observes, &comment, 1)))
                }
                other => Ok(other),
            }
        };
        let census = planted(name, |s| witness_mut(s).insert("observes", text(&quoted)));
        let found = codes(&judged_by(&JUDGE, &census, &[], &mut source));
        assert_eq!(found, set(&[("irrelevant-witness", name)]), "{comment}");
    }
}

/// The tool reports `irrelevant-witness` when the witness's check record names `tlc`, `quint`,
/// `tag-compare-x86-64` or `tag-compare-aarch64`. The refusal reason names the test and job.
#[test]
fn a_witness_of_a_job_the_tool_does_not_read_refuses() {
    let mut catalog = committed("verification/obligations.json");
    let Value::Object(o) = &mut catalog else {
        panic!("a catalog")
    };
    let Some(Value::Array(records)) = o.get_mut("records") else {
        panic!("records")
    };
    records.push(parsed(
        r#"{"id": "a-tlc-record", "job": "tlc", "tests": ["SomeCase"], "controls": []}"#,
    ));
    let judge = Census::new(&catalog, &committed("scripts/test-inventory.json")).unwrap();
    let census = planted(ATTACH, |s| {
        s.insert("checks", parsed(r#"["a-tlc-record"]"#));
        let w = witness_mut(s);
        w.insert("check", text("a-tlc-record"));
        w.insert("test", text("SomeCase"));
    });
    let judgment = judged_by(&judge, &census, &[], &mut committed_witness);
    assert_eq!(codes(&judgment), set(&[("irrelevant-witness", ATTACH)]));
    let Value::Object(refusal) = &judgment.refusals[0] else {
        panic!("a refusal")
    };
    assert_eq!(
        refusal.get("reason"),
        Some(&text(
            "SomeCase is a witness of the job tlc, whose text this check does not read"
        ))
    );
}

/// Two records of the job `loom` cite one test in two modules, and the surface's check names one of
/// them. The reader is asked for the test in that record's module, whichever record stands first.
#[test]
fn a_witness_is_read_in_the_module_of_the_record_that_its_check_names() {
    let record = |module: &str| {
        parsed(&format!(
            r#"{{"id": "{module}-record", "job": "loom", "module": "{module}", "tests": ["m::same"], "controls": []}}"#
        ))
    };
    for (first, second) in [("left", "right"), ("right", "left")] {
        let mut catalog = committed("verification/obligations.json");
        let Value::Object(o) = &mut catalog else {
            panic!("a catalog")
        };
        let Some(Value::Array(records)) = o.get_mut("records") else {
            panic!("records")
        };
        records.extend([record(first), record(second)]);
        let judge = Census::new(&catalog, &committed("scripts/test-inventory.json")).unwrap();
        let census = planted(ATTACH, |s| {
            s.insert("checks", parsed(r#"["right-record"]"#));
            let w = witness_mut(s);
            w.insert("check", text("right-record"));
            w.insert("test", text("m::same"));
        });
        let mut asked = Vec::new();
        let mut source = |test: &Value, lane: Option<Lane<'_>>| {
            if test != &text("m::same") {
                return committed_witness(test, lane);
            }
            let mut cited = |test: &Text, job: &Text, module: Option<&Text>| {
                asked.push((test.clone(), job.clone(), module.cloned()));
                Ok(String::new())
            };
            witness(&mut cited, test, lane)
        };
        judged_by(&judge, &census, &[], &mut source);
        let right = ("m::same".into(), "loom".into(), Some("right".into()));
        assert_eq!(asked, [right], "{first} stands first");
    }
}

#[test]
fn a_serialized_census_that_misreads_its_lock_or_its_writers_refuses() {
    let counter = "native/registration issuance counter";
    let borrowed = format!(
        r#"{{"fn": "maintain_open", "path": "{STORAGE}maintain.rs", "text": "let guard = self.maintain.gate.try_lock()"}}"#
    );
    type Census<'a> = (
        &'a str,
        Box<dyn Fn(&mut crate::json::Object) + 'a>,
        Vec<(&'a str, &'a str)>,
        bool,
    );
    let rows: Vec<Census> = vec![
        (
            CLOSING,
            Box::new(|s| {
                s.insert("exclusion", parsed(r#"{"fn": "advance", "text": "self.close.stage.store(next.encode(), Ordering::Relaxed);"}"#))
            }),
            vec![("inferred-thread-count", CLOSING)],
            true,
        ),
        (
            CLOSING,
            Box::new(|s| push(s, "operations", text("self .close .gate .try_lock()"))),
            vec![("inferred-thread-count", CLOSING)],
            true,
        ),
        (
            CLOSING,
            Box::new(|s| {
                let Some(Value::Object(e)) = s.get_mut("exclusion") else {
                    panic!("an exclusion")
                };
                e.insert("fn", text("advance"));
            }),
            vec![("inferred-thread-count", CLOSING)],
            true,
        ),
        (
            CLOSING,
            Box::new(move |s| s.insert("exclusion", parsed(&borrowed))),
            vec![("unguarded-caller", CLOSING)],
            true,
        ),
        (
            CLOSING,
            Box::new(|s| retain_writers(s, "status")),
            vec![("unlisted-writer", CLOSING)],
            true,
        ),
        (
            CLOSING,
            Box::new(|s| retain_writers(s, "sweep_volume")),
            vec![("unguarded-caller", CLOSING)],
            true,
        ),
        (
            CLOSING,
            Box::new(|s| {
                push(
                    s,
                    "writers",
                    parsed(
                        r#"{"fn": "examined", "actor": "any", "evidence": "fn examined(&self) -> usize {"}"#,
                    ),
                )
            }),
            vec![("writer-without-write", CLOSING)],
            true,
        ),
        (
            CLOSING,
            Box::new(|s| {
                let Some(Value::Array(words)) = s.get_mut("words") else {
                    panic!("words")
                };
                words.retain(|w| !matches!(w, Value::Object(w) if w.get("struct") == Some(&text("PassCount"))));
            }),
            vec![
                ("unread-member", CLOSING),
                ("uncovered-operation", CLOSING),
                ("writer-without-write", CLOSING),
            ],
            true,
        ),
        (
            EVICT,
            Box::new(|s| drop(s.remove("words"))),
            vec![("missing-words", EVICT)],
            false,
        ),
        (
            EVICT,
            Box::new(|s| s.insert("words", parsed(r#"["PendingMark"]"#))),
            vec![("missing-words", EVICT)],
            false,
        ),
        (
            EVICT,
            Box::new(|s| {
                s.insert(
                    "words",
                    parsed(&format!(
                        r#"[{{"struct": "PendingMark", "path": "{STORAGE}gone.rs"}}]"#
                    )),
                )
            }),
            vec![("missing-source", EVICT)],
            false,
        ),
        (
            EVICT,
            Box::new(|s| {
                s.insert(
                    "words",
                    parsed(&format!(
                        r#"[{{"struct": "Gone", "path": "{STORAGE}policy.rs"}}]"#
                    )),
                )
            }),
            vec![("missing-source", EVICT)],
            false,
        ),
        (
            EVICT,
            Box::new(|s| {
                push(
                    s,
                    "foreign",
                    parsed(&format!(
                        r#"{{"path": "{STORAGE}evict.rs", "fn": "commit", "word": "slot", "reason": "x"}}"#
                    )),
                )
            }),
            vec![("stale-foreign", EVICT)],
            true,
        ),
    ];
    for (name, change, expected, exact) in rows {
        let census = planted(name, change);
        let found = codes(&judged(&census, &[]));
        let expected = set(&expected);
        if exact {
            assert_eq!(found, expected, "{name}");
        } else {
            assert!(expected.is_subset(&found), "{name}: {found:?}");
        }
    }
    let census = planted(counter, |s| {
        s.insert("writers_at_once", text("one"));
        s.insert("disposition", text("serialized"));
        s.insert("words", parsed(r#"[{"static": "NEXT_REGISTRATION", "path": "crates/kestrike/src/native/registration.rs"}]"#));
        s.insert("exclusion", parsed(&format!(r#"{{"fn": "maintain_open", "path": "{STORAGE}maintain.rs", "text": "let guard = self.maintain.gate.try_lock()"}}"#)));
        first_writer(s).insert("fn", text("next"));
    });
    assert_eq!(
        codes(&judged(&census, &[])),
        set(&[("unguarded-caller", counter)])
    );
}

fn retain_writers(site: &mut crate::json::Object, omitted: &str) {
    let Some(Value::Array(writers)) = site.get_mut("writers") else {
        panic!("writers")
    };
    writers.retain(|w| !matches!(w, Value::Object(w) if w.get("fn") == Some(&text(omitted))));
}

fn of_surface(judgment: &Judgment, name: &str) -> BTreeSet<(String, Option<String>)> {
    codes(judgment)
        .into_iter()
        .filter(|(_, s)| s.as_deref() == Some(name))
        .collect()
}

fn before_prefetch(inserted: &str) -> (String, String) {
    let anchor = "\nfn prefetch_after_choice(";
    (anchor.to_owned(), format!("{inserted}{anchor}"))
}

type Row = (
    &'static str,
    Vec<(String, Vec<(String, String)>)>,
    Vec<(&'static str, &'static str)>,
);

fn judged_rows(rows: Vec<Row>) {
    for (name, edits, expected) in rows {
        let pairs: Vec<Vec<(&str, &str)>> = edits
            .iter()
            .map(|(_, p)| p.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect())
            .collect();
        let edits: Vec<(&str, &[(&str, &str)])> = edits
            .iter()
            .zip(&pairs)
            .map(|((path, _), p)| (path.as_str(), p.as_slice()))
            .collect();
        let found = of_surface(&judged(&CENSUS, &edits), name);
        assert_eq!(found, set(&expected), "{name}: {edits:?}");
    }
}

fn at(path: &str, pairs: &[(&str, &str)]) -> (String, Vec<(String, String)>) {
    (
        format!("{STORAGE}{path}"),
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect(),
    )
}

fn expire(inserted: &str) -> (String, Vec<(String, String)>) {
    let (old, new) = before_prefetch(inserted);
    at("expire.rs", &[(&old, &new)])
}

#[test]
fn planted_writes_and_calls_outside_the_guarded_writers_refuse() {
    let rogue =
        "\nfn rogue(live: &Pool) {\n    live.pending_mark().slot.store(0, Ordering::Relaxed);\n}\n";
    let alias =
        "\nfn rogue(live: &Pool) {\n    let mark = live.pending_mark();\n    mark.set(0, 0);\n}\n";
    let close = "    pub fn close(&self) {";
    let mut rows: Vec<Row> = vec![
        (
            EVICT,
            vec![expire(rogue)],
            vec![("unlisted-writer", EVICT), ("untracked-access", EVICT)],
        ),
        (
            EVICT,
            vec![expire(alias)],
            vec![("untracked-access", EVICT)],
        ),
        (
            EVICT,
            vec![at(
                "reserve.rs",
                &[(
                    close,
                    "    pub fn close(&self) {\n        let _ = Self::removal_step;",
                )],
            )],
            vec![("unguarded-caller", EVICT)],
        ),
        (
            EVICT,
            vec![
                at(
                    "evict.rs",
                    &[(
                        "impl PendingMark {",
                        "impl PendingMark {\n    pub(crate) fn clear(&self) {\n        let _ = self.take();\n    }",
                    )],
                ),
                expire("\nfn rogue(live: &Pool) {\n    live.pending_mark().clear();\n}\n"),
            ],
            vec![("untracked-access", EVICT)],
        ),
        (
            EVICT,
            vec![expire(
                "\nfn rogue(live: &Pool) {\n    let mark: &PendingMark = live.pending_mark().into();\n}\n",
            )],
            vec![("untracked-access", EVICT)],
        ),
        (
            EVICT,
            vec![at(
                "evict.rs",
                &[(
                    "        self.slot.load(Ordering::Relaxed) != MARK_NONE",
                    "        self.slot.store(MARK_NONE, Ordering::Relaxed);\n        false",
                )],
            )],
            vec![("untracked-access", EVICT), ("unlisted-writer", EVICT)],
        ),
        (
            EVICT,
            vec![expire(
                "\n#[cfg(test)]\nfn rogue(mark: &PendingMark) {\n    let _ = \"}\";\n    mark.slot.store(0, Ordering::Relaxed);\n}\n",
            )],
            vec![],
        ),
        (
            EVICT,
            vec![at(
                "reserve.rs",
                &[(
                    close,
                    "    pub fn close(&self) {\n        let _ = self.expire_step(&mut WorkBudget::new(1));",
                )],
            )],
            vec![("unguarded-caller", EVICT)],
        ),
    ];
    for form in [
        "unsafe { mark.slot.as_ptr().write(0) }",
        "let _ = mark.slot.get_mut()",
        "let _ = mark.slot.into_inner()",
        "let PendingMark { incarnation, .. } = mark",
        "let _ = &mut mark.incarnation",
        "let _ = super::policy::PendingMark { slot: AtomicU64::new(0), incarnation: AtomicU32::new(0) }",
    ] {
        let inserted = format!("\nfn rogue(mark: &PendingMark) {{\n    {form};\n}}\n");
        rows.push((
            EVICT,
            vec![expire(&inserted)],
            vec![("unlisted-writer", EVICT)],
        ));
    }
    judged_rows(rows);
    let closing = format!("{STORAGE}closing.rs");
    let pairs = [(
        "self.status(budget, report)?;",
        "status_of(budget, report)?;",
    )];
    let found = codes(&judged(&CENSUS, &[(&closing, &pairs)]));
    assert_eq!(found, set(&[("unreached-writer", CLOSING)]));
}

#[test]
fn a_write_of_an_array_or_a_nested_word_of_a_census_struct_refuses() {
    let close = "    pub fn close(&self) {";
    let mut rows: Vec<Row> = Vec::new();
    for word in ["stage", "victims[0]", "runs.waiters"] {
        let store = format!("{close}\n        self.maintain.{word}.store(0, Ordering::Relaxed);");
        rows.push((
            MAINTAIN,
            vec![at("reserve.rs", &[(close, &store)])],
            vec![("unlisted-writer", MAINTAIN)],
        ));
    }
    let start = "impl MaintainCursor {\n";
    for word in [
        "&self.victims[1]",
        "self.seen.era.swap(0, Ordering::Relaxed)",
    ] {
        let rogue = format!("{start}    fn rogue(&self) {{\n        let _ = {word};\n    }}\n\n");
        rows.push((
            MAINTAIN,
            vec![at("maintain.rs", &[(start, &rogue)])],
            vec![("unlisted-writer", MAINTAIN)],
        ));
    }
    judged_rows(rows);
}

#[test]
fn a_member_of_a_census_struct_that_nothing_reads_refuses() {
    let apart = |change: fn(&mut Vec<Value>)| {
        planted(MAINTAIN, |site| {
            let Some(Value::Array(apart)) = site.get_mut("apart") else {
                panic!("the members apart")
            };
            change(apart);
        })
    };
    for (census, code) in [
        (apart(|apart| drop(apart.remove(0))), "unread-member"),
        (apart(|apart| apart.push(apart[0].clone())), "stale-apart"),
        (
            apart(|apart| {
                let Value::Object(first) = &mut apart[0] else {
                    panic!("an entry")
                };
                first.insert("reason", text(""));
            }),
            "unargued-apart",
        ),
    ] {
        let found = of_surface(&judged(&census, &[]), MAINTAIN);
        assert_eq!(found, set(&[(code, MAINTAIN)]), "{code}");
    }
    let plain = "    window: std::sync::Mutex<Window>,\n";
    let boxed = format!("{plain}    boxed: Box<AtomicU64>,\n");
    judged_rows(vec![(
        MAINTAIN,
        vec![at("maintain.rs", &[(plain, &boxed)])],
        vec![("unread-member", MAINTAIN)],
    )]);
}

#[test]
fn a_write_through_a_parenthesized_receiver_outside_the_guard_refuses() {
    let close = "    pub fn close(&self) {";
    let store = format!("{close}\n        (self.maintain.stage).store(0, Ordering::Relaxed);");
    judged_rows(vec![(
        MAINTAIN,
        vec![at("reserve.rs", &[(close, &store)])],
        vec![("unlisted-writer", MAINTAIN)],
    )]);
}

#[test]
fn a_write_through_a_self_pattern_outside_the_guard_refuses() {
    let start = "impl MaintainCursor {\n";
    let rogue = format!(
        "{start}    pub(super) fn rogue(&self) {{\n        let Self {{ stage, .. }} = self;\n        stage.store(0, Ordering::Relaxed);\n    }}\n\n"
    );
    judged_rows(vec![(
        MAINTAIN,
        vec![at("maintain.rs", &[(start, &rogue)])],
        vec![("unlisted-writer", MAINTAIN)],
    )]);
}

#[test]
fn a_write_outside_the_locked_region_refuses() {
    let lock = "        let guard = self.maintain.gate.try_lock()";
    let bound = "        })?;\n        let cursor = &self.maintain;";
    let mut rows: Vec<Row> = vec![
        (
            MAINTAIN,
            vec![at(
                "closing.rs",
                &[(
                    "            self.close.stage.store(next.encode(), Ordering::Relaxed);",
                    "            self.maintain.stage.store(0, Ordering::Relaxed); self.close.stage.store(next.encode(), Ordering::Relaxed);",
                )],
            )],
            vec![("unlisted-writer", MAINTAIN)],
        ),
        (
            MAINTAIN,
            vec![at(
                "maintain.rs",
                &[(
                    "        let cursor = &self.maintain;\n",
                    "        let held = guard;\n        let cursor = &self.maintain;\n",
                )],
            )],
            vec![("moved-guard", MAINTAIN)],
        ),
        (
            MAINTAIN,
            vec![at(
                "maintain.rs",
                &[
                    (lock, "        { let guard = self.maintain.gate.try_lock()"),
                    (
                        bound,
                        "        })?; }\n        let cursor = &self.maintain;",
                    ),
                ],
            )],
            vec![
                ("unlisted-writer", MAINTAIN),
                ("unguarded-caller", MAINTAIN),
            ],
        ),
        (
            CLOSING,
            vec![at(
                "closing.rs",
                &[(
                    "        guard.release();\n        Ok(report)",
                    "        guard.release();\n        self.close.stage.store(0, Ordering::Relaxed);\n        Ok(report)",
                )],
            )],
            vec![("unlisted-writer", CLOSING)],
        ),
        (
            CLOSING,
            vec![at(
                "closing.rs",
                &[(
                    "        let guard = self\n            .close",
                    "        self.close.stage.store(0, Ordering::Relaxed);\n        let guard = self\n            .close",
                )],
            )],
            vec![("unlisted-writer", CLOSING)],
        ),
        (
            MAINTAIN,
            vec![at(
                "maintain.rs",
                &[(
                    lock,
                    "        // The #[cfg(test)] interpose observes the stage this resets\n        self.maintain.stage.store(0, Ordering::Relaxed);\n        let guard = self.maintain.gate.try_lock()",
                )],
            )],
            vec![("unlisted-writer", MAINTAIN)],
        ),
        (
            MAINTAIN,
            vec![at(
                "maintain.rs",
                &[
                    (bound, "        });\n        let cursor = &self.maintain;"),
                    ("        guard.release();\n", ""),
                ],
            )],
            vec![("inferred-thread-count", MAINTAIN)],
        ),
    ];
    for (name, file, stage, error) in [
        (MAINTAIN, "maintain.rs", "maintain", "MaintainError"),
        (CLOSING, "closing.rs", "close", "CloseError"),
    ] {
        let old = format!("GateError::Contended => {error}::Contended,");
        let new = format!(
            "GateError::Contended => {{\n                self.{stage}.stage.store(0, Ordering::Relaxed);\n                {error}::Contended\n            }}"
        );
        rows.push((
            name,
            vec![at(file, &[(&old, &new)])],
            vec![("unlisted-writer", name)],
        ));
    }
    let anchor = "        saturating_add(&cursor.evicted, report.evicted);\n";
    for closure in [
        "        let delayed = || cursor.stage.store(0, Ordering::Relaxed);\n",
        "        let delayed = move || { cursor.stage.store(0, Ordering::Relaxed); };\n",
        "        let delayed = async { cursor.stage.store(0, Ordering::Relaxed); };\n",
        "        let delayed = &|| cursor.stage.store(0, Ordering::Relaxed);\n",
        "        let delayed = || if report.evicted > 0 { cursor.stage.store(0, Ordering::Relaxed) };\n",
        "        take(|| match report.evicted { 0 => (), _ => cursor.stage.store(0, Ordering::Relaxed) });\n",
    ] {
        let new = format!("{closure}{anchor}");
        rows.push((
            MAINTAIN,
            vec![at("maintain.rs", &[(anchor, &new)])],
            vec![("unlisted-writer", MAINTAIN)],
        ));
    }
    let guarded = format!(
        "        if done || report.more_work {{ cursor.stage.store(0, Ordering::Relaxed); }}\n{anchor}"
    );
    rows.push((
        MAINTAIN,
        vec![at("maintain.rs", &[(anchor, &guarded)])],
        vec![],
    ));
    judged_rows(rows);
    let census = planted(MAINTAIN, |s| {
        let Some(Value::Object(e)) = s.get_mut("exclusion") else {
            panic!("an exclusion")
        };
        e.insert("text", text("let _ = self.maintain.gate.try_lock()"));
    });
    let maintain = format!("{STORAGE}maintain.rs");
    let pairs = [
        (lock, "        let _ = self.maintain.gate.try_lock()"),
        ("        guard.release();\n", ""),
    ];
    let found = of_surface(&judged(&census, &[(&maintain, &pairs)]), MAINTAIN);
    assert_eq!(found, set(&[("inferred-thread-count", MAINTAIN)]));
}

const OPERATION: &str =
    "self.reset.load(Ordering::Acquire) && self.reset.swap(false, Ordering::AcqRel);";
const FLAG: &str = "native/ena callback flag";

#[test]
fn an_operation_only_a_comment_a_literal_or_a_test_only_element_holds_refuses() {
    let comment = format!("// {OPERATION}\n            self.reset.load(Ordering::Acquire);");
    let literal = format!("{{ let _ = \"{OPERATION}\"; self.reset.load(Ordering::Acquire) }};");
    for replacement in [comment, literal] {
        let found = of_surface(
            &judged(&CENSUS, &[(ENA, &[(OPERATION, &replacement)])]),
            FLAG,
        );
        assert_eq!(found, set(&[("missing-operation", FLAG)]), "{replacement}");
    }
    for decoy in [
        format!("#[cfg(test)]\nconst _T: bool = 1 > 0 && {{ {OPERATION} true }};\n"),
        format!(
            "mod decoy {{\n    #![allow(unused)]\n    #[cfg(test)]\n    const _T: Pair<u8, bool> = Pair(0, {{ {OPERATION} true }});\n}}\n"
        ),
        format!(
            "fn decoy(n: u8) -> bool {{\n    match n {{\n        0 => false,\n        #[cfg(test)]\n        1 => 1 > 0 && {{ {OPERATION} true }},\n        _ => false,\n    }}\n}}\n"
        ),
    ] {
        let found = codes(&weakened(&decoy));
        assert_eq!(found, set(&[("missing-operation", FLAG)]), "{decoy}");
    }
    let limit =
        format!("#[cfg(test)]\nconst _T: bool = if F {{ false }} else {{ {OPERATION} true }};\n");
    assert_eq!(codes(&weakened(&limit)), BTreeSet::new());
}

fn weakened(decoy: &str) -> Judgment {
    let anchor = "\npub(crate) fn reset_due";
    let relaxed = OPERATION.replace("AcqRel", "Relaxed");
    let inserted = format!("\n{decoy}{anchor}");
    judged(
        &CENSUS,
        &[(ENA, &[(OPERATION, &relaxed), (anchor, &inserted)])],
    )
}

fn cut_reasons(judgment: &Judgment) -> Vec<String> {
    judgment
        .refusals
        .iter()
        .filter_map(|r| match r {
            Value::Object(r) if r.get("code") == Some(&text("cut-element")) => {
                r.get("reason").map(|v| match v {
                    Value::String(s) => s.to_string(),
                    _ => panic!("a reason"),
                })
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_test_only_element_whose_end_is_read_more_than_one_way_refuses_with_its_line() {
    let anchor = "\npub(crate) fn reset_due";
    let first = raw(ENA).split(anchor).next().unwrap().matches('\n').count() + 2;
    for decoy in [
        format!("struct _S(\n    #[cfg(test)] fn() -> W<u8, {{ {OPERATION} 0 }}>,\n    u8,\n);\n"),
        format!(
            "fn decoy(n: u8) -> bool {{\n    match n {{\n        x if x < 2 => false,\n        #[cfg(test)]\n        2 => n > 0 && {{ {OPERATION} true }},\n        _ => true,\n    }}\n}}\n"
        ),
        format!(
            "fn decoy(n: u8) {{\n    match n {{\n        0 | 1 => (),\n        #[cfg(test)]\n        4 | 5 => {{ {OPERATION} }}\n        _ => {{}}\n    }}\n}}\n"
        ),
    ] {
        let reasons = cut_reasons(&weakened(&decoy));
        let line = first
            + decoy[..decoy.find("#[cfg(test)]").unwrap()]
                .matches('\n')
                .count();
        let head = format!("{ENA}:{line}: a test-only element whose end is read more than one way");
        assert_eq!(reasons.len(), 1, "{reasons:?}");
        assert!(reasons[0].starts_with(&head), "{reasons:?} {head}");
    }
    let tick = format!("{STORAGE}volume/tick.rs");
    let decoy = "    fn decoy(n: u8) -> u8 {\n        match n {\n            0 | 1 => 0,\n            #[cfg(test)]\n            4 | 5 => 1,\n            _ => 2,\n        }\n    }\n\n    fn apply_read(";
    let reasons = cut_reasons(&judged(
        &CENSUS,
        &[(&tick, &[("\n    fn apply_read(", &format!("\n{decoy}"))])],
    ));
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(reasons[0].starts_with(&format!("{tick}:")), "{reasons:?}");
}

#[test]
fn a_struct_field_of_a_static_name_extends_the_glob_listing_the_static_holds() {
    let dir = crate::paths::tests::Scratch::new("census-shared");
    let files = parsed(
        r#"[["crates/k/src/a.rs", "text", "pub static A: AtomicU8 = AtomicU8::new(0);\npub static B: AtomicU8 = AtomicU8::new(0);\n"],
            ["crates/other/src/s.rs", "text", "pub struct S {\n    pub A: AtomicU8,\n}\n"]]"#,
    );
    super::test_support::write_tree(&dir.0, &files);
    let mut store = Store::new(&dir.0);
    let words = parsed(
        r#"[{"static": "A", "path": "crates/k/src/a.rs"}, {"static": "B", "path": "crates/k/src/a.rs"},
            {"struct": "S", "path": "crates/other/src/s.rs"}]"#,
    );
    let Value::Array(words) = words else {
        panic!("words")
    };
    let mut refused = Vec::new();
    let fields = store
        .atomics(
            &words,
            |_, _| false,
            |code, reason| refused.push((code, reason)),
        )
        .unwrap();
    let both = [
        Text::from("crates/k/src/a.rs"),
        Text::from("crates/other/src/s.rs"),
    ];
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(fields.len(), 2);
    for (name, files) in &fields {
        assert_eq!(files.as_ref(), both, "{name}");
    }
    let listing = store.globbed(&[text("crates/k/src/**/*.rs")]).unwrap();
    assert_eq!(listing.as_ref(), both);
}

#[test]
fn sites_parse_function_spans_only_for_body_matches() {
    let source = "fn target() { target(); }";
    let mut store = Store::new(&top());
    let analysis = crate::production_text::analyzed(source);
    store.overlay.insert(
        Text::from("source.rs"),
        Arc::new((source.to_owned(), analysis)),
    );
    let files = [Text::from("source.rs")];
    let none = |_: &str, _: usize| None;
    assert!(store.sites(&none, None, &files, None).unwrap().is_empty());
    let lookahead = |t: &str, at: usize| {
        (t[at..].starts_with("target") && t[at + 6..].starts_with("() {")).then_some(at + 6)
    };
    assert!(
        store
            .sites(&lookahead, None, &files, None)
            .unwrap()
            .is_empty()
    );
    assert!(!store.parsed(&files[0]));
    let named = |t: &str, at: usize| t[at..].starts_with("target").then_some(at + 6);
    let sites = store.sites(&named, None, &files, None).unwrap();
    assert!(store.parsed(&files[0]));
    let span = super::Span {
        start: 0,
        body: source.find('{').unwrap(),
        end: source.len(),
        name: "target".to_owned(),
    };
    let expected = super::Site {
        file: files[0].clone(),
        enclosing: Some(span),
        offset: source.rfind("target").unwrap(),
    };
    assert_eq!(sites, vec![expected]);
    let missing = [Text::from("missing.rs")];
    assert_eq!(
        store.sites(&none, None, &missing, None),
        Err(super::End::SiteSource(missing[0].clone()))
    );
}

#[test]
fn writer_evidence_only_test_code_holds_refuses() {
    for (name, evidence) in [
        (
            "storage/cache one-shot cutoff",
            "fn close(flag: &AtomicBool) {",
        ),
        (
            "native/ena callback flag",
            "pub(crate) fn request_reset(&self) {",
        ),
        ("bind/wc job dispenser", "jobs.pop()"),
        ("storage/gate word", "self.0.store(value, order);"),
    ] {
        let census = planted(name, |s| first_writer(s).insert("evidence", text(evidence)));
        assert_eq!(
            codes(&judged(&census, &[])),
            set(&[("unsupported-writer", name)]),
            "{name}"
        );
    }
}

#[test]
fn a_lone_surrogate_in_a_census_name_reads_as_text_no_source_holds() {
    let surrogate = parsed(r#""\ud800::attempt""#);
    let census = planted(ATTACH, |s| {
        push(s, "operations", parsed(r#""self.\ud800.fetch_or(true)""#));
        first_writer(s).insert("fn", surrogate.clone());
    });
    let found = codes(&judged(&census, &[]));
    let expected = [
        ("missing-operation", ATTACH),
        ("irrelevant-witness", ATTACH),
    ];
    assert_eq!(found, set(&expected));
    let census = planted(ATTACH, |s| {
        witness_mut(s).insert("test", parsed(r#""\ud800""#))
    });
    assert_eq!(
        codes(&judged(&census, &[])),
        set(&[("irrelevant-witness", ATTACH)])
    );
    let census = planted(CLOSING, |s| {
        let Some(Value::Object(e)) = s.get_mut("exclusion") else {
            panic!("an exclusion")
        };
        e.insert("text", parsed(r#""let guard = \ud800.try_lock()""#));
    });
    assert_eq!(
        codes(&judged(&census, &[])),
        set(&[("inferred-thread-count", CLOSING)])
    );
    let census = planted(CLOSING, |s| {
        let Some(Value::Object(e)) = s.get_mut("exclusion") else {
            panic!("an exclusion")
        };
        e.insert("text", parsed(r#""let guard = x\ud800.try_lock()""#));
        push(s, "operations", parsed(r#""x\ud801""#));
        push(s, "operations", parsed(r#""x\udb80\udc00""#));
    });
    let judgment = judged(&census, &[]);
    let expected = [
        ("inferred-thread-count", CLOSING),
        ("missing-operation", CLOSING),
    ];
    assert_eq!(codes(&judgment), set(&expected));
    let lock = judgment.refusals.iter().any(|r| {
        matches!(r, Value::Object(r) if matches!(r.get("reason"), Some(Value::String(t))
            if t.to_string().starts_with("the exclusion must take a lock into a named guard")))
    });
    assert!(lock, "{:?}", judgment.refusals);
}

#[test]
fn a_quoted_census_value_escapes_a_code_point_unassigned_in_unicode_13() {
    let census = planted(ATTACH, |s| s.insert("path", parsed(r#""x\u0378""#)));
    let judgment = judged(&census, &[]);
    let Value::Object(refusal) = &judgment.refusals[0] else {
        panic!("a refusal")
    };
    assert_eq!(judgment.refusals.len(), 1);
    assert_eq!(
        refusal.get("reason"),
        Some(&text("path 'x\\u0378' names no source file"))
    );
}
