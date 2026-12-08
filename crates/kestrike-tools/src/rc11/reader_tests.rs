use std::collections::BTreeSet;
use std::fs;

use super::{Program, compact, dropped, fence_lines, program};
use crate::rc11::LITMUS;
use crate::rc11::test_support::checkout;

const G10: &str = "G10-composite-all-fences";
const CLAIM: &str = "  atomic_thread_fence(memory_order_seq_cst);\n  int r1 = atomic_load_explicit(era, memory_order_acquire);\n";
const LOAD: &str = "  int r2 = atomic_load_explicit(bucket, memory_order_acquire);\n";
const CONDITION: &str = "exists (0:r1=1 /\\ 0:r2=1 /\\ 2:r0=2 /\\ (2:r1=0 \\/ 2:r2=0))";
const P2: &str = "P2 (atomic_int* era, atomic_int* claimed, atomic_int* pin) {\n";
const COMMENT_END: &str = "reader's record) or 2:r2=0 (the pass saw no pin). *)";
const STATE: &str = "its initial state is no single `{ NAME = INTEGER; ... }` line";
const KEYED: &str =
    "a comment before its initial state holds a brace or a line that opens with `KEY=`";
const NESTED: &str = "a comment before its initial state is unclosed or nested";
const NEITHER: &str =
    "is neither a thread header nor its one final `exists`, `~exists` or `forall` line";

fn litmus(name: &str) -> String {
    fs::read_to_string(checkout().join(LITMUS).join(format!("{name}.litmus")))
        .expect("the litmus file reads")
}

fn read(text: &str) -> Program {
    program(text).unwrap_or_else(|error| panic!("the program reads: {error}"))
}

fn once(base: &str, needle: &str, with: &str) -> String {
    assert_eq!(base.matches(needle).count(), 1, "{needle}");
    base.replacen(needle, with, 1)
}

fn refuses(base: &str, plants: Vec<(String, String)>) {
    for (planted, reason) in plants {
        assert_ne!(planted, base);
        let refused = program(&planted).expect_err(&reason);
        assert_eq!(refused.to_string(), reason);
    }
}

#[test]
fn litmus_text_outside_the_read_shape_ahead_of_the_threads_is_refused() {
    let base = litmus(G10);
    let open = &COMMENT_END[..COMMENT_END.len() - 2];
    let inner = base.split(COMMENT_END).nth(1).expect("the comment ends");
    refuses(
        &base,
        vec![
            (
                base.replacen('\n', " { x = 0; }\n", 1),
                "its first line is no `C NAME` line".into(),
            ),
            (String::new(), "its first line is no `C NAME` line".into()),
            ("C G10-composite-all-fences\n".into(), STATE.into()),
            (
                once(&base, COMMENT_END, &format!("{open}\n{inner} << *)")),
                KEYED.into(),
            ),
            (
                once(&base, COMMENT_END, &format!("{open}\nVariant=SC *)")),
                KEYED.into(),
            ),
            (once(&base, COMMENT_END, open), NESTED.into()),
            (
                once(&base, COMMENT_END, &format!("(* inner *) {COMMENT_END}")),
                NESTED.into(),
            ),
            (
                once(&base, CLAIM, &format!("  int r8 = (*claimed);\n{CLAIM}")),
                "a `(*` or `*)` stands outside the comments before its initial state".into(),
            ),
            (
                once(&base, LOAD, &format!("{} // observe\n", LOAD.trim_end())),
                "it holds a C comment".into(),
            ),
            (
                once(&base, LOAD, &format!("  int r9 = 0 /* x;\n{LOAD}")),
                "it holds a C comment".into(),
            ),
            (once(&base, "}\n\nP0 (", "} P0 ("), STATE.into()),
            (
                once(&base, "{ claimed = 0;", "{ int .g = 1; claimed = 0;"),
                STATE.into(),
            ),
        ],
    );
}

#[test]
fn litmus_text_outside_the_read_shape_in_the_threads_and_the_condition_is_refused() {
    let base = litmus(G10);
    let close = "  int r2 = atomic_load_explicit(pin, memory_order_acquire);\n}\n";
    let statement = "which is no single straight-line statement";
    let doubled = "thread P0 holds the same fence twice among adjacent fence lines";
    refuses(
        &base,
        vec![
            (
                once(
                    &base,
                    P2,
                    &format!("P3 (atomic_int* era) {{ int r0 = 0; }}\n\n{P2}"),
                ),
                format!("'P3(atomic_int*era){{int r0=0;}}' {NEITHER}"),
            ),
            (
                once(&base, LOAD, &format!("  if (r1 == 7) {{ }}\n{LOAD}")),
                format!("thread P0 holds 'if(r1==7){{}}', {statement}"),
            ),
            (
                once(&base, CLAIM, &format!("  if (r0 == 0)\n{CLAIM}")),
                format!("thread P0 holds 'if(r0==0)', {statement}"),
            ),
            (
                once(&base, LOAD, &format!("  while (r1 == 0) r1 = 1;\n{LOAD}")),
                format!("thread P0 holds 'while(r1==0)r1=1;', {statement}"),
            ),
            (
                once(&base, LOAD, &LOAD.replace("(bucket, ", "(bucket,\n    ")),
                format!("thread P0 holds 'int r2=atomic_load_explicit(bucket,', {statement}"),
            ),
            (
                once(&base, CLAIM, &CLAIM.replace(";\n  int r1", "; int r1")),
                "thread P0 holds a fence that shares its line".into(),
            ),
            (
                once(
                    &base,
                    CLAIM,
                    &format!("  atomic_thread_fence(memory_order_seq_cst);\n{CLAIM}"),
                ),
                doubled.into(),
            ),
            (
                once(
                    &base,
                    CLAIM,
                    &format!(
                        "  atomic_thread_fence(memory_order_seq_cst);\n  \
                         atomic_thread_fence(memory_order_release);\n{CLAIM}"
                    ),
                ),
                doubled.into(),
            ),
            (
                once(
                    &base,
                    close,
                    "  int r2 = atomic_load_explicit(pin, memory_order_acquire);\n",
                ),
                "thread P2 has no closing `}` line".into(),
            ),
            (
                once(&base, CONDITION, ""),
                "it has no condition line".into(),
            ),
            (
                once(&base, CONDITION, &format!("filter (0:r2=0)\n{CONDITION}")),
                format!("'filter(0:r2=0)' {NEITHER}"),
            ),
            (
                once(&base, CONDITION, &format!("int r9 = 0;\n{CONDITION}")),
                format!("'int r9=0;' {NEITHER}"),
            ),
            (
                once(&base, CONDITION, &format!("{CONDITION} << note")),
                "its condition line holds a `<<` trailer".into(),
            ),
            (
                once(
                    &base,
                    CONDITION,
                    &CONDITION.replace(" /\\ 2:r0", "\n/\\ 2:r0"),
                ),
                format!("'exists(0:r1=1/\\\\0:r2=1' {NEITHER}"),
            ),
        ],
    );
}

#[test]
fn compaction_keeps_one_space_between_two_word_or_two_operator_characters() {
    assert_eq!(
        compact("  int   r3 = r1 / *bucket ;  "),
        "int r3=r1/ *bucket;"
    );
    assert_eq!(compact("a - -b"), "a- -b");
    assert_eq!(compact("x  é"), "x é");
    assert_eq!(compact("f ( x )"), "f(x)");
    let base = litmus(G10);
    let divided = once(&base, LOAD, &format!("  int r3 = r1 / *bucket;\n{LOAD}"));
    assert_eq!(
        read(&divided).threads[0]
            .body
            .iter()
            .rev()
            .nth(1)
            .map(String::as_str),
        Some("int r3=r1/ *bucket;")
    );
    let comments = once(
        &base,
        COMMENT_END,
        &format!("{COMMENT_END} (* a *) (* b *)\n(* c *)"),
    );
    assert_eq!(read(&comments), read(&base));
    for (entry, state) in [
        ("claimed = -1;", "{claimed= -1;era=1;pin=0;bucket=1;}"),
        ("claimed =-1;", "{claimed=-1;era=1;pin=0;bucket=1;}"),
    ] {
        assert_eq!(read(&once(&base, "claimed = 0;", entry)).state, state);
    }
    let distinct = once(
        &base,
        CLAIM,
        &format!("  atomic_thread_fence(memory_order_release);\n{CLAIM}"),
    );
    assert_eq!(
        read(&distinct).threads[0].body[1..3],
        [
            "atomic_thread_fence(memory_order_release);",
            "atomic_thread_fence(memory_order_seq_cst);"
        ]
    );
    for condition in ["~exists (0:r0=1)", "forall (0:r0=1)"] {
        let text =
            format!("C x\n{{ x = 0; }}\nP0 (atomic_int* x) {{\n  int r0 = 1;\n}}\n{condition}\n");
        assert_eq!(read(&text).condition, compact(condition));
    }
    let existing = "C x\n{ x = 0; }\nP0 (atomic_int* x) {\n  int r0 = 1;\n}\nexistsé (0:r0=1)\n";
    assert!(program(existing).is_err());
}

fn fences(pairs: &[(&str, usize)]) -> BTreeSet<(String, usize)> {
    pairs
        .iter()
        .map(|(name, at)| ((*name).to_owned(), *at))
        .collect()
}

#[test]
fn a_variant_drops_the_named_fences_of_its_base_and_nothing_else() {
    let (base, variant) = (
        read(&litmus("L1-both-fences")),
        read(&litmus("L0-no-fences")),
    );
    assert_eq!(fence_lines(&base), fences(&[("P0", 2), ("P1", 2)]));
    assert_eq!(
        dropped(&base, &variant),
        Some(fences(&[("P0", 2), ("P1", 2)]))
    );
    assert_eq!(dropped(&base, &base), None);
    assert_eq!(dropped(&variant, &base), None);
    let with = |edit: &dyn Fn(&mut Program)| {
        let mut changed = variant.clone();
        edit(&mut changed);
        dropped(&base, &changed)
    };
    assert_eq!(with(&|program| program.state = "{x=1;y=1;}".into()), None);
    assert_eq!(
        with(&|program| program.condition = "exists(0:r0=1)".into()),
        None
    );
    assert_eq!(
        with(&|program| {
            program.threads.pop();
        }),
        None
    );
    assert_eq!(
        with(&|program| program.threads[0].header = "P0(atomic_int*x){".into()),
        None
    );
    assert_eq!(
        with(&|program| {
            program.threads[0].body.remove(0);
        }),
        None
    );
    assert_eq!(
        with(&|program| program.threads[0].body.push("int r1=0;".into())),
        None
    );
    assert_eq!(
        with(&|program| program.threads[1]
            .body
            .insert(1, "atomic_thread_fence(memory_order_seq_cst);".into())),
        Some(fences(&[("P0", 2)]))
    );
    let ordered = fences(&[("P10", 1), ("P2", 1)]);
    assert_eq!(
        ordered.iter().next().map(|(name, _)| name.as_str()),
        Some("P10")
    );
}
