use std::fs;

use super::{read_litmus, relation_defects};
use crate::json::{Object, Value};
use crate::rc11::reader::Form;
use crate::rc11::test_support::{checkout, declaration, declaration_of};
use crate::rc11::{AARCH64, RC11};

const G1: &str = "G1-grace-all-fences";
const G4: &str = "G4-grace-retire-fence-dropped";
const G5: &str = "G5-grace-certify-fence-dropped";
const G10: &str = "G10-composite-all-fences";
const G11: &str = "G11-composite-retire-fence-dropped";
const G12: &str = "G12-composite-certify-fence-dropped";
const G13: &str = "G13-composite-reader-fences-alone";
const G14: &str = "G14-composite-claim-fence-dropped";
const G15: &str = "G15-composite-pin-fence-dropped";
const L1: &str = "L1-both-fences";
const S0: &str = "S0-sequence-bracket-committed";
const S1: &str = "S1-sequence-bracket-committed-fence-dropped";
const S2: &str = "S2-sequence-bracket-open";
const S3: &str = "S3-sequence-bracket-open-fence-dropped";
const F0: &str = "F0-fill-terminal-production";
const F2: &str = "F2-fill-terminal-acquire-dropped";
const F3: &str = "F3-fill-terminal-acquire-fence";
const T0: &str = "T0-terminal-removal-own-fence";

fn litmus(name: &str) -> String {
    read_litmus(&checkout(), &RC11, name).expect("the litmus file reads")
}

fn tests_of(expected: &mut Value) -> &mut Object {
    let Value::Object(expected) = expected else {
        panic!("the declaration is an object");
    };
    match expected.get_mut("tests") {
        Some(Value::Object(tests)) => tests,
        _ => panic!("the declaration holds tests"),
    }
}

fn test_of<'t>(tests: &'t mut Object, name: &str) -> &'t mut Object {
    match tests.get_mut(name) {
        Some(Value::Object(test)) => test,
        _ => panic!("{name} is declared"),
    }
}

fn string(text: &str) -> Value {
    Value::String(text.into())
}

fn defects_of(expected: &Value, texts: &[(&str, String)]) -> Vec<String> {
    relation_defects(expected, Form::C, &mut |name| match texts
        .iter()
        .find(|(held, _)| *held == name)
    {
        Some((_, text)) => Ok(text.clone()),
        None => read_litmus(&checkout(), &RC11, name).map_err(|error| error.to_string()),
    })
}

fn defects(change: &dyn Fn(&mut Object), texts: &[(&str, String)]) -> Vec<String> {
    let mut expected = declaration();
    change(tests_of(&mut expected));
    defects_of(&expected, texts)
}

fn set(name: &'static str, key: &'static str, value: Value) -> impl Fn(&mut Object) {
    move |tests| test_of(tests, name).insert(key, value.clone())
}

fn without(names: &'static [&'static str]) -> impl Fn(&mut Object) {
    move |tests| {
        for name in names {
            tests.remove(name);
        }
    }
}

fn drop_key(name: &'static str, key: &'static str) -> impl Fn(&mut Object) {
    move |tests| {
        test_of(tests, name).remove(key);
    }
}

#[test]
fn the_committed_declaration_has_no_relation_defect() {
    assert_eq!(defects(&|_| {}, &[]), Vec::<String>::new());
    assert_eq!(
        fs::read_dir(checkout().join(crate::rc11::LITMUS))
            .expect("lists")
            .count(),
        crate::rc11::test_support::tests(&declaration()).len()
    );
}

#[test]
fn a_test_set_or_a_field_outside_the_declared_shape_is_refused() {
    let shape = "the declaration's tests are no object of test objects";
    let mut empty = declaration();
    tests_of(&mut empty)
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<Vec<_>>()
        .iter()
        .for_each(|name| {
            tests_of(&mut empty).remove(name.to_str().expect("ASCII"));
        });
    assert_eq!(
        defects_of(&empty, &[]),
        ["the declaration declares no tests"]
    );
    let mut listed = declaration();
    if let Value::Object(expected) = &mut listed {
        expected.insert("tests", Value::Array(Vec::new()));
    }
    assert_eq!(defects_of(&listed, &[]), [shape]);
    let mut keyless = declaration();
    if let Value::Object(expected) = &mut keyless {
        expected.remove("tests");
    }
    assert_eq!(defects_of(&keyless, &[]), [shape]);
    assert_eq!(defects_of(&Value::Array(Vec::new()), &[]), [shape]);
    assert_eq!(
        defects(
            &|tests| tests.insert(G14, Value::Array(vec![string("x")])),
            &[]
        ),
        [shape]
    );
    for name in [
        "G1\u{0}",
        "../G1-grace-all-fences",
        "nested/G1-grace-all-fences",
        ".a",
        "é",
        "",
    ] {
        let copy = |tests: &mut Object| {
            let entry = tests.get(G1).cloned().expect("G1 is declared");
            tests.insert(name, entry);
        };
        let quoted = crate::text::Text::from(name).repr();
        assert_eq!(
            defects(&copy, &[]),
            [format!(
                "{quoted} is no test name: an ASCII word character, then word characters, `.`, `+` and `-`"
            )]
        );
    }
    let malformed = |key: &str| format!("{G14} declares a {key} that is no nonempty string");
    let true_base = format!("{G14} declares a base that is not true");
    let rows: Vec<(&'static str, Option<Value>, String)> = vec![
        ("redundant", Some(string(" ")), malformed("redundant")),
        (
            "redundant",
            Some(Value::Integer(0u64.into())),
            malformed("redundant"),
        ),
        (
            "drops_from",
            Some(Value::Array(vec![string(G10)])),
            malformed("drops_from"),
        ),
        ("drops_from", Some(Value::Null), malformed("drops_from")),
        (
            "joint",
            Some(Value::Array(vec![string(G15)])),
            malformed("joint"),
        ),
        (
            "outcome",
            Some(Value::Integer(1u64.into())),
            malformed("outcome"),
        ),
        ("header", Some(string("")), malformed("header")),
        ("condition", None, format!("{G14} declares no condition")),
        ("outcome", None, format!("{G14} declares no outcome")),
        ("header", None, format!("{G14} declares no header")),
        ("base", Some(Value::Bool(false)), true_base.clone()),
        ("base", Some(string("true")), true_base.clone()),
        ("base", Some(Value::Integer(1u64.into())), true_base),
    ];
    for (key, value, defect) in rows {
        let change = |tests: &mut Object| match &value {
            Some(value) => test_of(tests, G14).insert(key, value.clone()),
            None => {
                test_of(tests, G14).remove(key);
            }
        };
        assert_eq!(defects(&change, &[]), [defect]);
    }
    let both = |tests: &mut Object| {
        test_of(tests, G14).insert("outcome", string("Always"));
        test_of(tests, G14).remove("condition");
    };
    assert_eq!(
        defects(&both, &[]),
        [
            format!("{G14} declares no condition"),
            format!("{G14} declares outcome 'Always', not Sometimes or Never")
        ]
    );
}

#[test]
fn an_unreadable_litmus_program_is_refused() {
    let read = |error: &str| {
        relation_defects(&declaration(), Form::C, &mut |name| {
            if name == G15 {
                Err(error.to_owned())
            } else {
                Ok(litmus(name))
            }
        })
    };
    assert!(read("absent").contains(&format!("{G15} has no readable litmus program: absent")));
    let load = "  int r2 = atomic_load_explicit(bucket, memory_order_acquire);\n";
    let wrapped = litmus(G15).replacen(load, &load.replace("(bucket, ", "(bucket,\n    "), 1);
    let reason = format!(
        "{G15} has no readable litmus program: thread P0 holds 'int r2=atomic_load_explicit(bucket,', \
         which is no single straight-line statement"
    );
    assert!(defects(&|_| {}, &[(G15, wrapped.clone())]).contains(&reason));
    assert!(defects(&drop_key(G15, "drops_from"), &[(G15, wrapped)]).contains(&reason));
}

#[test]
fn a_variant_that_is_not_its_base_with_fence_lines_removed_is_refused() {
    let text = litmus(G15);
    let tail = "  int r2 = atomic_load_explicit(pin, memory_order_acquire);\n}";
    let header = "P0 (atomic_int* claimed, atomic_int* era, atomic_int* pin, atomic_int* bucket) {";
    let pin = "atomic_store_explicit(pin, 1, memory_order_release);";
    let (head, rest) = text.split_once("P2 (").expect("P2 stands");
    let condition = rest.split_once("exists").expect("a condition stands").1;
    let plants = [
        text.replace(pin, &pin.replace("release", "relaxed")),
        text.replace("{ claimed = 0;", "{ claimed = 1;"),
        text.replace(
            tail,
            &tail.replace(
                "\n}",
                "\n  int r3 = atomic_load_explicit(era, memory_order_acquire);\n}",
            ),
        ),
        format!("{head}exists{condition}"),
        text.replace("P2 (", "P3 ("),
        text.replace(
            header,
            &header.replace(
                ", atomic_int* bucket",
                ", atomic_int* bucket, atomic_int* spare",
            ),
        ),
        text.replace("exists (0:r1=1", "exists (0:r1=0"),
        text.replace(
            "  int r2 = atomic_load_explicit(bucket, memory_order_acquire);\n",
            "",
        ),
        litmus(G10),
    ];
    for planted in plants {
        assert_ne!(planted, text);
        assert!(
            defects(&|_| {}, &[(G15, planted)])
                .contains(&format!("{G15} is not {G10} with fence lines removed"))
        );
    }
    assert_eq!(
        defects(&set(G15, "condition", string("exists (0:r1=1)")), &[]),
        [
            format!("{G15} declares another condition than its litmus file states"),
            format!("{G15} declares another condition than its base {G10}"),
            format!("no variant of {G10} drops its P0 fence at statement 5 alone")
        ]
    );
    assert!(
        defects(
            &set(G14, "drops_from", string("G16-composite-undeclared")),
            &[]
        )
        .contains(&format!(
            "{G14} drops_from 'G16-composite-undeclared', which is no declared test"
        ))
    );
    assert_eq!(
        defects(&drop_key(S0, "base"), &[]),
        [format!("{S1} drops_from {S0}, which declares no base")]
    );
}

#[test]
fn a_base_whose_fences_and_reachability_its_variants_leave_unshown_is_refused() {
    for (name, base, thread) in [
        (G14, G10, "P0"),
        (G11, G10, "P1"),
        (G12, G10, "P2"),
        ("L2a-park-fence-dropped", L1, "P0"),
    ] {
        let names: &'static [&'static str] = Box::leak(Box::new([name]));
        assert_eq!(
            defects(&without(names), &[]),
            [format!(
                "no variant of {base} drops its {thread} fence at statement 2 alone"
            )]
        );
    }
    let composite: &'static [&'static str] = &[G11, G12, G13, G14, G15];
    type Row = (
        &'static str,
        &'static [&'static str],
        &'static [(&'static str, usize)],
    );
    let rows: [Row; 4] = [
        (S0, &[S1], &[("P0", 2)]),
        (S2, &[S3], &[("P0", 2)]),
        (F3, &[F2], &[("P1", 2)]),
        (
            G10,
            composite,
            &[("P0", 2), ("P0", 5), ("P1", 2), ("P2", 2)],
        ),
    ];
    for (base, gone, fences) in rows {
        let mut wanted: Vec<String> = fences
            .iter()
            .map(|(thread, at)| {
                format!("no variant of {base} drops its {thread} fence at statement {at} alone")
            })
            .collect();
        wanted.push(format!("{base} has no Sometimes variant"));
        assert_eq!(defects(&without(gone), &[]), wanted);
    }
    assert_eq!(
        defects(&set(F0, "base", Value::Bool(true)), &[]),
        [format!("{F0} has no Sometimes variant")]
    );
    for name in [G14, G4] {
        let names: &'static str = name;
        assert_eq!(
            defects(&drop_key(names, "redundant"), &[]),
            [format!(
                "{name} is a Never variant with no redundant reason"
            )]
        );
    }
    for (name, joint, base) in [
        (G4, G5, G1),
        (G11, G11, G10),
        (G4, G13, G1),
        (G4, "G2-grace-pin-fence-dropped", G1),
    ] {
        assert_eq!(
            defects(&set(name, "joint", string(joint)), &[]),
            [format!(
                "{name} names joint '{joint}', which is no Sometimes variant of {base} dropping its fences"
            )]
        );
    }
    let never = |tests: &mut Object| {
        test_of(tests, S1).insert("outcome", string("Never"));
        test_of(tests, S1).insert("redundant", string("planted"));
    };
    assert_eq!(
        defects(&never, &[]),
        [format!("{S0} has no Sometimes variant")]
    );
    for base in [L1, G1, G10, T0, S0, S2, F3] {
        assert_eq!(
            defects(&set(base, "outcome", string("Sometimes")), &[]),
            [format!("{base} is a base declared Sometimes, not Never")]
        );
    }
}

#[test]
fn a_stray_joint_or_reason_and_an_unnamed_copy_of_a_base_are_refused() {
    let rows = [
        (G15, "joint", G13),
        (G15, "joint", G14),
        (G15, "redundant", "planted"),
        (G10, "redundant", "planted"),
        ("L3-intermediary-fence-unordered", "joint", "nothing"),
    ];
    for (name, key, value) in rows {
        assert_eq!(
            defects(&set(name, key, string(value)), &[]),
            [format!(
                "{name} declares {key}, which only a Never variant carries"
            )]
        );
    }
    let respaced = litmus(G15)
        .replace("exists (0:r1=1 /\\ 0:r2=1", "exists(0:r1=1/\\0:r2=1")
        .replace("int r0 = ", "int  r0  =  ");
    assert_ne!(respaced, litmus(G15));
    assert!(
        defects(&drop_key(G15, "drops_from"), &[(G15, respaced)]).contains(&format!(
            "{G15} is {G10} with fence lines removed and names no drops_from"
        ))
    );
    let unnamed = format!("{S1} is {S0} with fence lines removed and names no drops_from");
    assert_eq!(
        defects(&drop_key(S1, "drops_from"), &[]),
        [
            format!("no variant of {S0} drops its P0 fence at statement 2 alone"),
            format!("{S0} has no Sometimes variant"),
            unnamed.clone()
        ]
    );
    let unlisted = |tests: &mut Object| {
        test_of(tests, S1).remove("drops_from");
        test_of(tests, S0).remove("base");
    };
    assert_eq!(defects(&unlisted, &[]), [unnamed]);
    assert_eq!(
        defects(&drop_key(G15, "drops_from"), &[]),
        [
            format!("no variant of {G10} drops its P0 fence at statement 5 alone"),
            format!("{G15} is {G10} with fence lines removed and names no drops_from")
        ]
    );
}

#[test]
fn a_litmus_file_whose_condition_line_is_not_the_declared_condition_is_refused() {
    let condition = "exists (1:r0=0 /\\ 1:r1=2 /\\ 1:r2=0)";
    let trailed = litmus(S1).replace(condition, &format!("{condition} trailer"));
    assert_ne!(trailed, litmus(S1));
    let unlisted = |tests: &mut Object| {
        test_of(tests, S1).remove("drops_from");
        test_of(tests, S0).remove("base");
    };
    assert_eq!(
        defects(&unlisted, &[(S1, trailed)]),
        [format!(
            "{S1} declares another condition than its litmus file states"
        )]
    );
}

const K0: &str = "K0-clock-writer-fenced";
const K1: &str = "K1-clock-writer-fence-dropped";
const K2: &str = "K2-clock-opening-barrier-dropped";
const K4: &str = "K4-clock-even-store-plain";
const K5: &str = "K5-clock-writer-load-fence";

fn table_defects(change: &dyn Fn(&mut Object)) -> Vec<String> {
    let mut expected = declaration_of(&AARCH64);
    change(tests_of(&mut expected));
    relation_defects(&expected, Form::AArch64, &mut |name| {
        read_litmus(&checkout(), &AARCH64, name).map_err(|error| error.to_string())
    })
}

#[test]
fn the_committed_aarch64_declaration_has_no_relation_defect() {
    assert_eq!(table_defects(&|_| {}), Vec::<String>::new());
    assert_eq!(
        fs::read_dir(checkout().join(AARCH64.litmus))
            .expect("lists")
            .count(),
        8
    );
    assert_eq!(
        crate::rc11::test_support::tests(&declaration_of(&AARCH64)).len(),
        8
    );
}

/// The base's writer fence and its reader's two barriers each need the variant that drops it alone,
/// and a test that replaces an instruction is no variant of the base.
#[test]
fn the_relation_rules_hold_the_aarch64_base_to_a_variant_for_each_of_its_barriers() {
    assert_eq!(
        table_defects(&drop_key(K1, "drops_from")),
        [
            format!("no variant of {K0} drops its P0 fence at statement 2 alone"),
            format!("{K1} is {K0} with fence lines removed and names no drops_from")
        ]
    );
    assert_eq!(
        table_defects(&without(&[K2])),
        [format!(
            "no variant of {K0} drops its P1 fence at statement 2 alone"
        )]
    );
    for replaced in [K4, K5] {
        assert_eq!(
            table_defects(&set(replaced, "drops_from", string(K0))),
            [format!("{replaced} is not {K0} with fence lines removed")]
        );
    }
    let read_as_c = relation_defects(&declaration_of(&AARCH64), Form::C, &mut |name| {
        read_litmus(&checkout(), &AARCH64, name).map_err(|error| error.to_string())
    });
    assert_eq!(read_as_c.len(), 8, "{read_as_c:?}");
    assert_eq!(
        read_as_c[0],
        format!("{K0} has no readable litmus program: its first line is no `C NAME` line")
    );
}
