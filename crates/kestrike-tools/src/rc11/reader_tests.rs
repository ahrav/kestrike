use std::collections::BTreeSet;
use std::fs;

use super::{Form, Program, compact, dropped, fence_lines, program};
use crate::rc11::test_support::checkout;
use crate::rc11::{AARCH64, LITMUS};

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
    program(text, Form::C).unwrap_or_else(|error| panic!("the program reads: {error}"))
}

fn once(base: &str, needle: &str, with: &str) -> String {
    assert_eq!(base.matches(needle).count(), 1, "{needle}");
    base.replacen(needle, with, 1)
}

fn refuses(base: &str, plants: Vec<(String, String)>) {
    for (planted, reason) in plants {
        assert_ne!(planted, base);
        let refused = program(&planted, Form::C).expect_err(&reason);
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
    assert!(program(existing, Form::C).is_err());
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
}

const K0: &str = "K0-clock-writer-fenced";
const TABLE_STATE: &str = "its initial state is no `{ ... }` block of `NAME=INTEGER;` and \
                           `N:REGISTER=VALUE;` items";
const TABLE_HEAD: &str = "its table opens with no `P0 | P1 | ... ;` row of its threads in order";
const TABLE_NEITHER: &str =
    "is neither a table row nor its one final `exists`, `~exists` or `forall` line";

fn table(name: &str) -> String {
    fs::read_to_string(
        checkout()
            .join(AARCH64.litmus)
            .join(format!("{name}.litmus")),
    )
    .expect("the litmus file reads")
}

fn read_table(text: &str) -> Program {
    program(text, Form::AArch64).unwrap_or_else(|error| panic!("the table reads: {error}"))
}

#[test]
fn an_aarch64_table_reads_as_one_thread_a_column_with_its_empty_cells_left_out() {
    let base = read_table(&table(K0));
    assert_eq!(
        base.state,
        "{uint16_t g=2;x=0;y=0;0:X0=g;0:X1=x;0:X2=y;0:X3=3;0:X4=1;0:X5=4;1:X0=g;1:X1=x;1:X2=y;}"
    );
    let threads: Vec<(&str, &str, Vec<&str>)> = base
        .threads
        .iter()
        .map(|thread| {
            let body = thread.body.iter().map(String::as_str).collect();
            (thread.name.as_str(), thread.header.as_str(), body)
        })
        .collect();
    assert_eq!(
        threads,
        [
            (
                "P0",
                "P0",
                vec![
                    "STLRH W3,[X0]",
                    "DMB ISH",
                    "STR W4,[X1]",
                    "STR W4,[X2]",
                    "STLRH W5,[X0]"
                ]
            ),
            (
                "P1",
                "P1",
                vec![
                    "LDRH W5,[X0]",
                    "DMB ISHLD",
                    "LDR W6,[X1]",
                    "LDR W7,[X2]",
                    "DMB ISHLD",
                    "LDRH W8,[X0]"
                ]
            ),
        ]
    );
    assert_eq!(
        base.condition,
        "exists(1:X5=2/\\1:X8=2/\\not(1:X6=0/\\1:X7=0)\\/1:X5=4/\\1:X8=4/\\not(1:X6=1/\\1:X7=1))"
    );
    assert_eq!(
        fence_lines(&base),
        fences(&[("P0", 2), ("P1", 2), ("P1", 5)])
    );
    let one_line = table(K0).replace(";\n0:", "; 0:").replace(";\n1:", "; 1:");
    let one_line = once(&one_line, "{\nuint16_t", "{ uint16_t");
    let one_line = once(&one_line, "1:X2=y;\n}", "1:X2=y; }");
    assert_eq!(read_table(&one_line), base);
    for (entry, held) in [
        ("x = -1;", "x=-1;"),
        ("x=-1;", "x=-1;"),
        ("0:X4 = -1;", "0:X4=-1;"),
        ("0:X4=-1;", "0:X4=-1;"),
    ] {
        let (from, state) = match entry.strip_prefix("0:") {
            Some(_) => ("0:X4=1;", base.state.replacen("0:X4=1;", held, 1)),
            None => ("x=0;", base.state.replacen("x=0;", held, 1)),
        };
        assert_eq!(read_table(&once(&table(K0), from, entry)).state, state);
    }
}

#[test]
fn a_negative_initializer_in_either_spelling_gives_a_base_and_its_variant_one_state() {
    let variant = table("K1-clock-writer-fence-dropped");
    for (from, spaced, joined, other) in [
        ("x=0;", "x = -1;", "x=-1;", "x=-2;"),
        ("0:X4=1;", "0:X4 = -1;", "0:X4=-1;", "0:X4=-2;"),
    ] {
        let base = read_table(&once(&table(K0), from, spaced));
        assert_eq!(
            dropped(&base, &read_table(&once(&variant, from, joined))),
            Some(fences(&[("P0", 2)])),
            "{from}"
        );
        assert_eq!(
            dropped(&base, &read_table(&once(&variant, from, other))),
            None,
            "{from}: another value is another state"
        );
    }
}

#[test]
fn an_aarch64_variant_drops_the_barriers_of_its_base_and_a_changed_instruction_is_no_drop() {
    let base = read_table(&table(K0));
    for (variant, fence) in [
        ("K1-clock-writer-fence-dropped", ("P0", 2)),
        ("K2-clock-opening-barrier-dropped", ("P1", 2)),
        ("K3-clock-closing-barrier-dropped", ("P1", 5)),
    ] {
        assert_eq!(
            dropped(&base, &read_table(&table(variant))),
            Some(fences(&[fence])),
            "{variant}"
        );
    }
    for other in [
        "K4-clock-even-store-plain",
        "K5-clock-writer-load-fence",
        "K6-clock-writer-fenced-two-updates",
    ] {
        assert_eq!(dropped(&base, &read_table(&table(other))), None, "{other}");
    }
}

#[test]
fn each_replacing_control_is_the_base_with_its_one_writer_instruction_replaced() {
    let two = "K6-clock-writer-fenced-two-updates";
    for (base, control, at, from, to) in [
        (
            K0,
            "K4-clock-even-store-plain",
            4,
            "STLRH W5,[X0]",
            "STRH W5,[X0]",
        ),
        (K0, "K5-clock-writer-load-fence", 1, "DMB ISH", "DMB ISHLD"),
        (
            two,
            "K7-clock-second-update-load-fence",
            5,
            "DMB ISH",
            "DMB ISHLD",
        ),
    ] {
        let mut wanted = read_table(&table(base));
        assert_eq!(wanted.threads[0].body[at], from, "{control}");
        wanted.threads[0].body[at] = to.to_owned();
        assert_eq!(read_table(&table(control)), wanted, "{control}");
    }
}

#[test]
fn the_test_with_two_updates_holds_both_updates_and_a_case_for_each_of_three_generations() {
    let read = read_table(&table("K6-clock-writer-fenced-two-updates"));
    assert_eq!(
        read.state,
        "{uint16_t g=2;x=0;0:X0=g;0:X1=x;0:X3=3;0:X4=1;0:X5=4;0:X6=5;0:X7=2;0:X8=6;1:X0=g;1:X1=x;}"
    );
    let bodies: Vec<Vec<&str>> = read
        .threads
        .iter()
        .map(|thread| thread.body.iter().map(String::as_str).collect())
        .collect();
    assert_eq!(
        bodies,
        [
            vec![
                "STLRH W3,[X0]",
                "DMB ISH",
                "STR W4,[X1]",
                "STLRH W5,[X0]",
                "STLRH W6,[X0]",
                "DMB ISH",
                "STR W7,[X1]",
                "STLRH W8,[X0]"
            ],
            vec![
                "LDRH W5,[X0]",
                "DMB ISHLD",
                "LDR W6,[X1]",
                "DMB ISHLD",
                "LDRH W8,[X0]"
            ],
        ]
    );
    assert_eq!(
        read.condition,
        "exists(1:X5=2/\\1:X8=2/\\not(1:X6=0)\\/1:X5=4/\\1:X8=4/\\not(1:X6=1)\\/1:X5=6/\\1:X8=6/\\not(1:X6=2))"
    );
}

#[test]
fn aarch64_text_outside_the_read_shape_is_refused_with_its_first_broken_rule() {
    let base = table(K0);
    let row = " STR W4,[X1]     | LDR W6,[X1]     ;\n";
    let instruction = |cell: &str| {
        format!(
            "thread P0 holds '{cell}', which is no single straight-line instruction of DMB, LDR, \
             LDRH, STR, STRH or STLRH"
        )
    };
    let mut plants = vec![
        (
            once(&base, "AArch64 K0", "C K0"),
            "its first line is no `AArch64 NAME` line".to_owned(),
        ),
        (once(&base, "x=0;", "x=[0];"), TABLE_STATE.to_owned()),
        (
            once(&base, "1:X2=y;\n}", "1:X2=y;\n"),
            TABLE_STATE.to_owned(),
        ),
        (once(&base, "0:X3=3;", "0:X3=3"), TABLE_STATE.to_owned()),
        (
            once(&base, " P0              | P1              ;\n", ""),
            TABLE_HEAD.to_owned(),
        ),
        (
            once(&base, " P0              | P1 ", " P1              | P0 "),
            TABLE_HEAD.to_owned(),
        ),
        (
            once(&base, row, " STR W4,[X1] | LDR W6,[X1] | NOP ;\n"),
            "a table row holds 3 cells for 2 threads".to_owned(),
        ),
        (
            once(&base, row, " STR W4,[X1] ;\n"),
            "a table row holds 1 cells for 2 threads".to_owned(),
        ),
        (
            once(&base, row, " CBZ W4,L0       | LDR W6,[X1]     ;\n"),
            instruction("CBZ W4,L0"),
        ),
        (
            once(&base, row, " L0: STR W4,[X1] | LDR W6,[X1]     ;\n"),
            instruction("L0:STR W4,[X1]"),
        ),
        (
            once(&base, row, " str w4,[x1]     | LDR W6,[X1]     ;\n"),
            instruction("str w4,[x1]"),
        ),
        (
            once(&base, " DMB ISH         |", " DMB             |"),
            "thread P0 holds 'DMB', which is no `DMB OPTION` fence".to_owned(),
        ),
        (
            once(&base, " DMB ISH         |", " DMB ISH,SY      |"),
            "thread P0 holds 'DMB ISH,SY', which is no `DMB OPTION` fence".to_owned(),
        ),
        (
            once(
                &base,
                " DMB ISH         | DMB ISHLD       ;\n",
                " DMB ISH         | DMB ISHLD       ;\n DMB ISH         |                 ;\n",
            ),
            "thread P0 holds the same fence twice among adjacent fence lines".to_owned(),
        ),
        (
            once(&base, "\nexists", "\nlocations [g;]\nexists"),
            format!("'locations[g;]' {TABLE_NEITHER}"),
        ),
        (
            format!("{base}forall (1:X5=2)\n"),
            format!(
                "{} {TABLE_NEITHER}",
                crate::text::Text::from(read_table(&base).condition.as_str()).repr()
            ),
        ),
    ];
    for cell in [
        "B L0",
        "BL L0",
        "BR X1",
        "BLR X1",
        "RET",
        "CBNZ W4,L0",
        "TBZ W4,0,L0",
        "TBNZ W4,0,L0",
        "ERET",
        "SVC 0",
        "UDF 0",
        "DSB ISH",
        "ISB",
        "NOP",
        "LDAR W4,[X1]",
    ] {
        plants.push((
            once(&base, row, &format!(" {cell} | LDR W6,[X1]     ;\n")),
            instruction(cell),
        ));
    }
    for (planted, reason) in plants {
        assert_ne!(planted, base);
        let refused = program(&planted, Form::AArch64).expect_err(&reason);
        assert_eq!(refused.to_string(), reason);
    }
    assert_eq!(
        program(&base, Form::C)
            .expect_err("a table is no C text")
            .to_string(),
        "its first line is no `C NAME` line"
    );
    assert_eq!(
        program(&litmus("L1-both-fences"), Form::AArch64)
            .expect_err("a C text is no table")
            .to_string(),
        "its first line is no `AArch64 NAME` line"
    );
}
