use std::fs;
use std::path::{Path, PathBuf};

use super::{Judged, check_graph, check_line, judge_case};
use crate::genmc::refusal::{Code, Error, Refusal, read_json};
use crate::json::{Integer, Text, Value, parse};
use crate::paths::tests::Scratch;

pub(crate) const DEPARTURE: &str = "a follower saw the departure without its terminal";
pub(crate) const FREED: &str = "a follower's record was freed or reissued under it";

pub(crate) const POSITIVE: &str = "GenMC v0.19.0 (LLVM 22.1.8)\n*** Compilation complete.\n\
*** Transformation complete.\n*** Verification complete.\nNo errors were detected.\n\
Number of complete executions explored: 3\nTotal wall-clock time: 0.49s\n";

pub(crate) fn violation(line: usize) -> String {
    format!(
        "GenMC v0.19.0 (LLVM 22.1.8)\n*** Compilation complete.\n*** Transformation complete.\n\
Error: Safety violation!\nEvent (0, 4) in graph:\n<-1, 0>:\n\t(0, 4): ERROR join_kernel.rs:{line}\n\
*** Verification unsuccesful.\nNumber of complete executions explored: 0\nTotal wall-clock time: 0.44s\n"
    )
}

pub(crate) fn violation_graph(line: usize) -> String {
    format!(
        "strict digraph {{\n\t\"(0, 4)\" [label=<ERROR <FONT COLOR=\"gray\"> join_kernel.rs:{line}</FONT>>, \
tooltip=\"(0, 4)\"]\n}}\n"
    )
}

pub(crate) const POSITIVE_GRAPH: &str = "strict digraph {\n\n}\n";

pub(crate) fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout resolves")
}

pub(crate) fn declaration() -> Value {
    let text = fs::read_to_string(root().join("verification/genmc/expected.json"))
        .expect("the declaration reads");
    parse(&text).expect("the declaration is JSON")
}

pub(crate) fn case(declared: &Value, name: &str) -> Value {
    let mut declared = declared.clone();
    Value::Object(case_of(&mut declared, name).clone())
}

/// The declaration of case `name` in `declared`, to change in place.
pub(crate) fn case_of<'v>(declared: &'v mut Value, name: &str) -> &'v mut crate::json::Object {
    let Value::Object(declared) = declared else {
        panic!("the declaration is an object");
    };
    let Some(Value::Object(cases)) = declared.get_mut("cases") else {
        panic!("the declaration holds cases");
    };
    let Some(Value::Object(case)) = cases.get_mut(name) else {
        panic!("the case is declared");
    };
    case
}

pub(crate) fn line_of(message: &str) -> usize {
    let file = parse(r#"{"file": "src/join_kernel.rs"}"#).expect("JSON");
    check_line(&root(), &file, &Value::String(message.into())).expect("the check stands once")
}

fn judged(
    name: &str,
    declared: &Value,
    text: &str,
    code: u64,
    graph: &str,
    intrinsics: &[&str],
) -> Result<Judged, Error> {
    let scratch = Scratch::new("judge-case");
    let path = scratch.0.join("graph.dot");
    fs::write(&path, graph).expect("the graph writes");
    let intrinsics: Vec<String> = intrinsics.iter().map(|&name| name.to_owned()).collect();
    judge_case(
        &root(),
        name,
        declared,
        text,
        &Integer::from(code),
        &path,
        &intrinsics,
    )
}

type Refused = (u8, String, &'static str);

fn refusal(result: Result<Judged, Error>) -> Refused {
    match result {
        Err(Error::Refusal(refusal)) => (
            refusal.code().exit(),
            refusal.reason().to_owned(),
            refusal.completion(),
        ),
        other => panic!("a refusal, not {other:?}"),
    }
}

fn with(declared: &Value, key: &str, value: &str) -> Value {
    let Value::Object(mut object) = declared.clone() else {
        panic!("a case is an object");
    };
    object.insert(key, parse(value).expect("JSON"));
    Value::Object(object)
}

#[test]
fn a_positive_run_is_judged_by_its_lines_and_its_exit() {
    let declared = declaration();
    let positive = case(&declared, "join-production");
    let judge = |text: &str, code, intrinsics: &[&str], declared: &Value| {
        refusal(judged(
            "join-production",
            declared,
            text,
            code,
            POSITIVE_GRAPH,
            intrinsics,
        ))
    };
    let pinned = with(&positive, "intrinsics", r#"["llvm.b", "llvm.a"]"#);
    let blocked = format!("{POSITIVE}Number of blocked executions seen: 2\n");
    let twice = format!("{POSITIVE}*** Compilation complete.\n");
    let aborted = format!("Segmentation fault (core dumped)\n{POSITIVE}");
    let errored = format!("{POSITIVE}Error: something\n");
    let zero = POSITIVE.replace("explored: 3", "explored: 0");
    let missing = POSITIVE.replace("No errors were detected.\n", "");
    let evented = format!("{POSITIVE}(0, 4): ERROR join_kernel.rs:1\n");
    let incomplete = POSITIVE.replace("*** Verification complete.\n", "");
    let completed_twice = format!("{POSITIVE}*** Verification complete.\n");
    let untransformed = POSITIVE.replace("*** Transformation complete.\n", "");
    let uncounted = POSITIVE.replace("Number of complete executions explored: 3\n", "");
    #[rustfmt::skip]
    let rows: Vec<(Refused, (u8, &str, &str))> = vec![
        (judge(POSITIVE, 130, &[], &positive), (3, "join-production was interrupted (exit 130)", "timeout")),
        (judge(POSITIVE, 143, &[], &positive), (3, "join-production was interrupted (exit 143)", "timeout")),
        (judge(POSITIVE, 0, &["llvm.a"], &pinned),
         (2, "join-production's bitcode calls ['llvm.a'], declared ['llvm.a', 'llvm.b']", "tool failure")),
        (judge(POSITIVE, 0, &["llvm.a", "llvm.c"], &pinned),
         (2, "join-production's bitcode calls ['llvm.a', 'llvm.c'], declared ['llvm.a', 'llvm.b']", "tool failure")),
        (judge(POSITIVE, 0, &["llvm.b", "llvm.a"], &pinned),
         (2, "join-production's bitcode calls ['llvm.b', 'llvm.a'], declared ['llvm.a', 'llvm.b']", "tool failure")),
        (judge(&aborted, 0, &[], &positive), (2, "join-production aborted: 'Segmentation fault (core dumped)'", "tool failure")),
        (judge(&twice, 0, &[], &positive), (2, "join-production prints 2 compilation lines", "tool failure")),
        (judge(&missing, 0, &[], &positive), (2, "join-production prints 0 No errors lines", "tool failure")),
        (judge(&blocked, 0, &[], &positive),
         (1, "join-production pruned executions: 'Number of blocked executions seen: 2'", "completed")),
        (judge(&zero, 0, &[], &positive), (1, "join-production explored no complete execution", "completed")),
        (judge(POSITIVE, 42, &[], &positive), (1, "join-production exited 42, declared positive", "completed")),
        (judge(POSITIVE, 1, &[], &positive), (2, "join-production exited 1, declared positive", "tool failure")),
        (judge(&errored, 0, &[], &positive), (2, "join-production reports an error beside exit 0", "tool failure")),
        (judge(&evented, 0, &[], &positive), (2, "join-production reports an error beside exit 0", "tool failure")),
        (judge(&incomplete, 0, &[], &positive), (2, "join-production prints 0 Verification complete lines", "tool failure")),
        (judge(&completed_twice, 0, &[], &positive), (2, "join-production prints 2 Verification complete lines", "tool failure")),
        (judge(&untransformed, 0, &[], &positive), (2, "join-production prints 0 transformation lines", "tool failure")),
        (judge(&uncounted, 0, &[], &positive), (2, "join-production prints 0 execution count lines", "tool failure")),
    ];
    for (found, (code, reason, completion)) in rows {
        assert_eq!(found, (code, reason.to_owned(), completion));
    }
    assert!(
        judged(
            "join-production",
            &pinned,
            POSITIVE,
            0,
            POSITIVE_GRAPH,
            &["llvm.a", "llvm.b"]
        )
        .is_ok(),
        "the called intrinsics are the declared ones in sorted order"
    );
    let accepted = judged(
        "join-production",
        &positive,
        POSITIVE,
        0,
        POSITIVE_GRAPH,
        &[],
    )
    .expect("a positive run passes");
    assert_eq!(
        (accepted.result(), accepted.at(), accepted.executions()),
        ("positive", None, &Integer::from(3_u64))
    );
}

#[test]
fn a_violation_needs_its_one_event_at_a_declared_check_and_its_own_graph() {
    let declared = declaration();
    let violation_case = case(&declared, "join-relaxeddepart");
    let line = line_of(DEPARTURE);
    let text = violation(line);
    let graph = violation_graph(line);
    let judge = |text: &str, code, graph: &str| {
        refusal(judged(
            "join-relaxeddepart",
            &violation_case,
            text,
            code,
            graph,
            &[],
        ))
    };
    let other_line = violation(line_of(FREED));
    let two = text.replace(
        "*** Verification unsuccesful.",
        "\t(0, 5): ERROR join_kernel.rs:1\n*** Verification unsuccesful.",
    );
    let beside = format!("{text}No errors were detected.\n");
    let other_events = graph.replace("}\n", "\t\"(1, 2)\" [label=<W x>]\n}\n");
    let other_error = graph.replace("(0, 4)", "(0, 5)");
    let freed_line = line_of(FREED);
    let unsafe_line = |count: usize| {
        text.replace(
            "Error: Safety violation!\n",
            &"Error: Safety violation!\n".repeat(count),
        )
    };
    #[rustfmt::skip]
    let rows: Vec<(Refused, Refused)> = vec![
        (judge(&text, 0, &graph), (1, "join-relaxeddepart exited 0, declared a violation".into(), "completed")),
        (judge(&text, 1, &graph), (2, "join-relaxeddepart exited 1, declared a violation".into(), "tool failure")),
        (judge(&other_line, 42, &graph),
         (1, format!("join-relaxeddepart failed at join_kernel.rs:{freed_line}, declared join_kernel.rs:{line}"), "completed")),
        (judge(&two, 42, &graph), (2, "join-relaxeddepart reports 2 ERROR events".into(), "tool failure")),
        (judge(&beside, 42, &graph), (2, "join-relaxeddepart prints 1 No errors lines beside a violation".into(), "tool failure")),
        (judge(&text, 42, &other_events),
         (2, "join-relaxeddepart's graph holds other events than the run reported".into(), "tool failure")),
        (judge(&text, 42, &other_error),
         (2, format!("join-relaxeddepart's graph marks errors [('0', '5', 'join_kernel.rs', '{line}')], \
the run reported ('0', '4') at join_kernel.rs:{line}"), "tool failure")),
        (judge(&text, 42, ""), (2, "join-relaxeddepart left no error graph".into(), "tool failure")),
        (judge(&unsafe_line(0), 42, &graph), (2, "join-relaxeddepart prints 0 Safety violation lines".into(), "tool failure")),
        (judge(&unsafe_line(2), 42, &graph), (2, "join-relaxeddepart prints 2 Safety violation lines".into(), "tool failure")),
        (judge(&text.replace("*** Verification unsuccesful.\n", ""), 42, &graph),
         (2, "join-relaxeddepart prints 0 Verification unsuccesful lines".into(), "tool failure")),
        (judge(&format!("{text}*** Verification complete.\n"), 42, &graph),
         (2, "join-relaxeddepart prints 1 Verification complete lines beside a violation".into(), "tool failure")),
        (judge(&format!("{text}No errors were detected.\nNo errors were detected.\n"), 42, &graph),
         (2, "join-relaxeddepart prints 2 No errors lines beside a violation".into(), "tool failure")),
        (judge(&text.replace(&format!("\t(0, 4): ERROR join_kernel.rs:{line}\n"), ""), 42, &graph),
         (2, "join-relaxeddepart reports 0 ERROR events".into(), "tool failure")),
        (judge(&text, 124, &graph), (3, "join-relaxeddepart was interrupted (exit 124)".into(), "timeout")),
    ];
    for (found, (code, reason, completion)) in rows {
        assert_eq!(found, (code, reason, completion));
    }
    let accepted = judged(
        "join-relaxeddepart",
        &violation_case,
        &text,
        42,
        &graph,
        &[],
    )
    .expect("the violation at its check passes");
    let at = format!("join_kernel.rs:{line}");
    assert_eq!(
        (accepted.result(), accepted.at(), accepted.executions()),
        ("violation", Some(at.as_str()), &Integer::from(0_u64))
    );
}

#[test]
fn a_check_line_is_the_line_of_the_check_invocation_around_its_message() {
    let kernel =
        fs::read_to_string(root().join("verification/genmc/packages/kernels/src/join_kernel.rs"))
            .expect("the kernel reads");
    let source: Vec<&str> = kernel.lines().collect();
    for message in [DEPARTURE, FREED] {
        let at = line_of(message);
        let carried = format!("c\"{message}\"");
        let end = (at - 1..source.len())
            .find(|&index| source[index].contains(&carried))
            .expect("the message follows its check");
        assert!(source[at - 1].contains("check!("), "{message}");
        assert!(
            source
                .get(at..end)
                .unwrap_or_default()
                .iter()
                .all(|line| !line.contains("check!(")),
            "{message}"
        );
    }
    let file = parse(r#"{"file": "src/join_kernel.rs"}"#).expect("JSON");
    let absent = Value::String("no kernel check carries this".into());
    match check_line(&root(), &file, &absent) {
        Err(Error::Refusal(refusal)) => assert_eq!(
            (refusal.code(), refusal.reason()),
            (
                Code::ToolFailure,
                "the check 'no kernel check carries this' appears 0 times in src/join_kernel.rs"
            )
        ),
        other => panic!("a refusal, not {other:?}"),
    }
}

#[test]
fn a_graph_is_read_from_the_events_after_the_violation() {
    let line = line_of(DEPARTURE);
    let scratch = Scratch::new("check-graph");
    let path = scratch.0.join("graph.dot");
    let text = format!("(1, 1): W x\n{}", violation(line));
    fs::write(&path, violation_graph(line)).expect("the graph writes");
    let at = Integer::from(line);
    assert!(check_graph("c", &text, &path, ("0", "4"), ("join_kernel.rs", &at)).is_ok());
    let ended = violation_graph(line).replace(
        "}\n",
        "\t\"(1, 3)\" [label=<THREAD_END>]\n\t\"(2, 1)\" [label=<BLOCK>]\n}\n",
    );
    fs::write(&path, ended).expect("the graph writes");
    assert!(check_graph("c", &text, &path, ("0", "4"), ("join_kernel.rs", &at)).is_ok());
}

#[test]
fn a_refusal_takes_the_completion_of_its_code() {
    let completion = |code| Refusal::new(code, String::new()).completion();
    assert_eq!(
        [
            completion(Code::Mismatch),
            completion(Code::ToolFailure),
            completion(Code::Incomplete)
        ],
        ["completed", "tool failure", "exhausted"]
    );
    assert_eq!(
        [Code::Mismatch, Code::ToolFailure, Code::Incomplete].map(Code::exit),
        [1, 2, 3]
    );
    let drift = Refusal::drift(&["a".to_owned(), "b".to_owned()]);
    assert_eq!(
        (drift.reason(), drift.completion(), drift.is_drift()),
        ("correspondence drift: a; b", "correspondence drift", true)
    );
    assert!(!Refusal::new(Code::ToolFailure, String::new()).is_drift());
}

#[test]
fn an_unreadable_json_file_is_a_tool_failure_naming_it() {
    let scratch = Scratch::new("read-json");
    let path = scratch.0.join("x.json");
    for text in [None, Some("{")] {
        if let Some(text) = text {
            fs::write(&path, text).expect("the file writes");
        }
        match read_json(&path) {
            Err(Error::Refusal(refusal)) => {
                assert_eq!(refusal.code(), Code::ToolFailure);
                let prefix = format!("unreadable {}: ", path.display());
                assert!(
                    refusal.reason().starts_with(&prefix),
                    "{}",
                    refusal.reason()
                );
            }
            other => panic!("a refusal, not {other:?}"),
        }
    }
}

#[test]
fn a_message_outside_every_check_invocation_sits_in_none() {
    let scratch = Scratch::new("check-line");
    let package = scratch.0.join("verification/genmc/packages/kernels/src");
    fs::create_dir_all(&package).expect("the package is made");
    fs::write(
        scratch.0.join("verification/genmc/expected.json"),
        r#"{"package": "verification/genmc/packages/kernels"}"#,
    )
    .expect("the declaration writes");
    fs::write(
        package.join("k.rs"),
        "fn f() {\n    let m = c\"lost\";\n}\n",
    )
    .expect("the kernel writes");
    let file = parse(r#"{"file": "src/k.rs"}"#).expect("JSON");
    match check_line(&scratch.0, &file, &Value::String("lost".into())) {
        Err(Error::Refusal(refusal)) => assert_eq!(
            refusal.reason(),
            "the message 'lost' sits in no check! invocation"
        ),
        other => panic!("a refusal, not {other:?}"),
    }
}

/// A FIFO with no writer at the graph path is no graph, and the check returns within the time limit.
#[test]
fn a_graph_that_is_a_fifo_is_no_graph_and_is_read_without_waiting() {
    let scratch = Scratch::new("check-graph-fifo");
    let path = scratch.0.join("graph.dot");
    crate::red_green::evidence::tests::mkfifo(&path);
    let line = Integer::from(line_of(DEPARTURE));
    let checked =
        in_time(move || check_graph("c", "", &path, ("0", "4"), ("join_kernel.rs", &line)));
    match checked {
        Err(Error::Refusal(refusal)) => assert_eq!(refusal.reason(), "c left no error graph"),
        other => panic!("a refusal, not {other:?}"),
    }
}

/// A scratch checkout whose kernel `src/k.rs` holds the lines `check_line` reads: a message in a
/// comment beside its check, a form feed, a comment that opens a check inside an invocation and a
/// literal outside every invocation.
fn kernel_root() -> Scratch {
    let scratch = Scratch::new("check-line-rules");
    let package = scratch.0.join("verification/genmc/packages/kernels/src");
    fs::create_dir_all(&package).expect("the package is made");
    fs::write(
        scratch.0.join("verification/genmc/expected.json"),
        r#"{"package": "verification/genmc/packages/kernels"}"#,
    )
    .expect("the declaration writes");
    fs::write(
        package.join("k.rs"),
        "fn f() {\n    check!(a, c\"first\");\n    // c\"first\"\n    \x0c\n    check!(b, c\"second\");\n    \
         check!(\n        // check!(\n        x,\n        c\"third\"\n    );\n    check!(d, c\"fourth\");\n    \
         let m = c\"detached\";\n}\n",
    )
    .expect("the kernel writes");
    scratch
}

/// `check_line` numbers lines as `str.splitlines` does, so the form feed above `second` counts as a
/// line end, and it reads raw lines: a comment that repeats a message counts, a commented `check!(`
/// is the nearest opener, and a literal below an unrelated check takes that check's line.
#[test]
fn a_check_line_reads_raw_lines_numbered_as_splitlines_numbers_them() {
    let scratch = kernel_root();
    let line = |file: &str, message: Value| {
        let file = parse(&format!(r#"{{"file": "{file}"}}"#)).expect("JSON");
        check_line(&scratch.0, &file, &message)
    };
    let text = |message: &str| Value::String(message.into());
    for (message, wanted) in [("second", 6), ("third", 8), ("detached", 12)] {
        assert_eq!(
            line("src/k.rs", text(message)).ok(),
            Some(wanted),
            "{message}"
        );
    }
    for file in ["src/k.rs/", "src/k.rs/."] {
        assert_eq!(line(file, text("second")).ok(), Some(6), "{file}");
    }
    let surrogate = Value::String(Text::from_code_points([0xd800]).expect("a code point"));
    for (message, reason) in [
        (
            text("first"),
            "the check 'first' appears 2 times in src/k.rs",
        ),
        (surrogate, "the check '\\ud800' appears 0 times in src/k.rs"),
    ] {
        match line("src/k.rs", message) {
            Err(Error::Refusal(refusal)) => assert_eq!(refusal.reason(), reason),
            other => panic!("a refusal, not {other:?}"),
        }
    }
}

/// The case rules as the case's own lines give them: `expect` other than `positive` is a violation, an
/// unsuccessful line beside a positive run passes, a graph is compared by its event ids alone, events
/// the graph leaves out stand after the violation line, and every abort phrase refuses in any case.
#[test]
fn a_case_is_judged_by_the_lines_its_rules_read() {
    let declared = declaration();
    let positive = case(&declared, "join-production");
    let violation_case = case(&declared, "join-relaxeddepart");
    let line = line_of(DEPARTURE);
    let (text, graph) = (violation(line), violation_graph(line));
    let with_event = text.replace(
        "*** Verification unsuccesful.",
        "\t(1, 2): W x\n*** Verification unsuccesful.",
    );
    let ended = text.replace(
        "*** Verification unsuccesful.",
        "\t(1, 3): THREAD_END\n\t(2, 1): BLOCK[join]\n*** Verification unsuccesful.",
    );
    let relabeled = graph.replace("}\n", "\t\"(1, 2)\" [label=<R y>]\n}\n");
    let accepted = [
        (
            "join-production",
            positive.clone(),
            format!("{POSITIVE}*** Verification unsuccesful.\n"),
            0,
            POSITIVE_GRAPH.to_owned(),
        ),
        (
            "join-relaxeddepart",
            violation_case.clone(),
            text.clone(),
            42,
            graph.replace("}\n", ""),
        ),
        (
            "join-relaxeddepart",
            violation_case.clone(),
            with_event.clone(),
            42,
            relabeled,
        ),
        (
            "join-relaxeddepart",
            violation_case.clone(),
            ended,
            42,
            graph.clone(),
        ),
    ];
    for (name, declared, text, code, graph) in accepted {
        assert!(
            judged(name, &declared, &text, code, &graph, &[]).is_ok(),
            "{text}"
        );
    }
    let other_file = violation(line).replace("join_kernel.rs", "other_kernel.rs");
    let other_graph = graph.replace("join_kernel.rs", "other_kernel.rs");
    let surrogate = with(&positive, "intrinsics", r#"["\ud800"]"#);
    #[rustfmt::skip]
    let refused: Vec<(Refused, Refused)> = vec![
        (refusal(judged("join-production", &with(&positive, "expect", r#""Positive""#), POSITIVE, 0, POSITIVE_GRAPH, &[])),
         (1, "join-production exited 0, declared a violation".into(), "completed")),
        (refusal(judged("join-production", &with(&positive, "expect", "null"), POSITIVE, 0, POSITIVE_GRAPH, &[])),
         (1, "join-production exited 0, declared a violation".into(), "completed")),
        (refusal(judged("join-relaxeddepart", &violation_case, &with_event, 42, &graph, &[])),
         (2, "join-relaxeddepart's graph holds other events than the run reported".into(), "tool failure")),
        (refusal(judged("join-relaxeddepart", &violation_case, &other_file, 42, &other_graph, &[])),
         (1, format!("join-relaxeddepart failed at other_kernel.rs:{line}, declared join_kernel.rs:{line}"), "completed")),
        (refusal(judged("join-production", &surrogate, POSITIVE, 0, POSITIVE_GRAPH, &[])),
         (2, "join-production's bitcode calls [], declared ['\\ud800']".into(), "tool failure")),
        (refusal(judged("join-production", &surrogate, POSITIVE, 0, POSITIVE_GRAPH, &["\\ud800"])),
         (2, "join-production's bitcode calls ['\\\\ud800'], declared ['\\ud800']".into(), "tool failure")),
    ];
    for (found, wanted) in refused {
        assert_eq!(found, wanted);
    }
    for phrase in [
        "does not support intrinsic x",
        "Constant unimplemented",
        "LLVM ERROR: y",
        "Aborted",
        "Segmentation fault",
        "terminate called after",
        "internal error",
        "unsupported thing",
        "SEGMENTATION FAULT",
        "Internal Error",
    ] {
        let aborted = format!("{phrase}\n{POSITIVE}");
        assert_eq!(
            refusal(judged(
                "join-production",
                &positive,
                &aborted,
                0,
                POSITIVE_GRAPH,
                &[]
            )),
            (
                2,
                format!("join-production aborted: '{phrase}'"),
                "tool failure"
            )
        );
    }
    let assertion = format!("Assertion `z' failed\n{POSITIVE}");
    assert_eq!(
        refusal(judged(
            "join-production",
            &positive,
            &assertion,
            0,
            POSITIVE_GRAPH,
            &[]
        )),
        (
            2,
            "join-production aborted: \"Assertion `z' failed\"".to_owned(),
            "tool failure"
        )
    );
}

/// A declared intrinsics list that Python can sort but that holds members other than texts is an
/// intrinsics mismatch, its reason naming the members in Python's sorted order and repr; a list Python
/// cannot sort ends the judgment with a type error. Members that are equal as Python values are passed
/// over inside arrays whatever their JSON kinds and key order, an integer orders against a float by
/// exact value, and a list of fewer than 64 members that holds a `NaN` takes the order CPython's
/// comparisons give it. In the rows of eight members the last member is placed by the binary search,
/// past the `NaN`; in the two rows of four the whole list is the run at the start and stays as it is,
/// where a binary search from the second member on would move the last member, or compare `[1, 2]`
/// with `[1, "a"]`.
///
/// A list of 64 members with a `NaN` is sorted by the same run and search, where CPython merges runs:
/// the rows after the 81 members hold the order and the type error that sequence gives. CPython's own
/// list for the first is `[1, 3, 4, 6, ..., 30, 63, nan, 5, 7, ..., 31, 32, 33, ..., 63]`, and for the
/// second it sorts the list with `[1]` first.
#[test]
fn declared_intrinsics_python_can_sort_are_a_mismatch_and_others_a_type_error() {
    let declared = declaration();
    let positive = case(&declared, "join-production");
    let judge = |intrinsics: &str| {
        judged(
            "join-production",
            &with(&positive, "intrinsics", intrinsics),
            POSITIVE,
            0,
            POSITIVE_GRAPH,
            &[],
        )
    };
    for (intrinsics, shown) in [
        ("[7]", "[7]"),
        ("[2.5, true, 1]", "[True, 1, 2.5]"),
        ("[null]", "[None]"),
        (r#"[{"a": 1}]"#, "[{'a': 1}]"),
        ("[[2], [1, 3]]", "[[1, 3], [2]]"),
        (
            r#"[[{"a":1,"b":2},2],[{"b":2,"a":1},1]]"#,
            "[[{'b': 2, 'a': 1}, 1], [{'a': 1, 'b': 2}, 2]]",
        ),
        (r#"[[1.0,"b"],[1,"a"]]"#, "[[1, 'a'], [1.0, 'b']]"),
        ("[[1,2],[1.0,1]]", "[[1.0, 1], [1, 2]]"),
        (
            "[9007199254740993, 9007199254740992.0]",
            "[9007199254740992.0, 9007199254740993]",
        ),
        (
            "[[9007199254740993, 1], [9007199254740992.0, 0]]",
            "[[9007199254740992.0, 0], [9007199254740993, 1]]",
        ),
        (
            "[[9007199254740992, 1], [9007199254740992.0, 0]]",
            "[[9007199254740992.0, 0], [9007199254740992, 1]]",
        ),
        (
            "[0.5, -1, false, true, -0.0, 0]",
            "[-1, False, -0.0, 0, 0.5, True]",
        ),
        ("[-1.5, -1, -2, -1.0]", "[-2, -1.5, -1, -1.0]"),
        (
            r#"[[1, [2, "x"]], [1.0, [2.0, "a"]]]"#,
            "[[1.0, [2.0, 'a']], [1, [2, 'x']]]",
        ),
        (r#"[["b"], ["a", 1], []]"#, "[[], ['a', 1], ['b']]"),
        ("[3, 2, 1, 5, 4]", "[1, 2, 3, 4, 5]"),
        ("[[NaN, 2], [NaN, 1]]", "[[nan, 1], [nan, 2]]"),
        ("[3, 2, NaN, 1]", "[1, 2, 3, nan]"),
        ("[2, NaN, 3, 1]", "[2, nan, 1, 3]"),
        (
            "[1, 5, NaN, 9, 10, 11, 12, 3]",
            "[1, 3, 5, nan, 9, 10, 11, 12]",
        ),
        ("[NaN, 2, NaN, 1]", "[nan, 2, nan, 1]"),
        (
            r#"[[NaN], [1, "a"], [NaN], [1, 2]]"#,
            "[[nan], [1, 'a'], [nan], [1, 2]]",
        ),
    ] {
        assert_eq!(
            refusal(judge(intrinsics)),
            (
                2,
                format!("join-production's bitcode calls [], declared {shown}"),
                "tool failure"
            ),
            "{intrinsics}"
        );
    }
    // 81 numbers in an order of many short runs, a third of them floats, with eleven values written as
    // an integer and a float side by side: the sorted list is the members by ascending value, equal values
    // in their declared order. With the float of one such pair made `[49.0, "x"]` beside `[49, 10]`,
    // the pair has no order.
    let mut members: Vec<String> = Vec::new();
    for at in 0..70 {
        let value = (at * 37) % 71;
        let (whole, float) = (format!("{value}"), format!("{value}.0"));
        let float_first = value % 3 == 0;
        members.push(if float_first {
            float.clone()
        } else {
            whole.clone()
        });
        if value % 7 == 0 {
            members.push(if float_first { whole } else { float });
        }
    }
    assert_eq!(members.len(), 81);
    let mut ascending: Vec<(usize, &String)> = members
        .iter()
        .map(|member| {
            let whole = member.trim_end_matches(".0");
            (whole.parse().expect("a member is a whole number"), member)
        })
        .collect();
    ascending.sort_by_key(|&(value, _)| value);
    let ascending: Vec<&str> = ascending
        .iter()
        .map(|(_, member)| member.as_str())
        .collect();
    assert_eq!(
        refusal(judge(&format!("[{}]", members.join(", ")))),
        (
            2,
            format!(
                "join-production's bitcode calls [], declared [{}]",
                ascending.join(", ")
            ),
            "tool failure"
        ),
        "the list of 81 members"
    );
    let pairs: Vec<String> = members
        .iter()
        .enumerate()
        .map(|(at, member)| match member.as_str() {
            "49.0" => format!(r#"[{member}, "x"]"#),
            _ => format!("[{member}, {at}]"),
        })
        .collect();
    assert!(
        matches!(
            judge(&format!("[{}]", pairs.join(", "))),
            Err(Error::Type(_))
        ),
        "the list of 81 pairs"
    );
    let mut long: Vec<String> = (0..64).map(|at| at.to_string()).collect();
    long[0] = "63".to_owned();
    long[2] = "NaN".to_owned();
    let evens: Vec<String> = (4..=62).step_by(2).map(|even| even.to_string()).collect();
    let odds: Vec<String> = (5..=63).step_by(2).map(|odd| odd.to_string()).collect();
    assert_eq!(
        refusal(judge(&format!("[{}]", long.join(", ")))),
        (
            2,
            format!(
                "join-production's bitcode calls [], declared [1, 3, {}, 63, nan, {}]",
                evens.join(", "),
                odds.join(", ")
            ),
            "tool failure"
        ),
        "the list of 64 members with a NaN"
    );
    let mut nested = vec![r#"[5, "x"]"#; 32];
    nested.extend(["[1]", "[NaN]", "[5, 0]", "[NaN]"]);
    nested.extend(["[0]"; 28]);
    assert_eq!(nested.len(), 64);
    assert!(
        matches!(
            judge(&format!("[{}]", nested.join(", "))),
            Err(Error::Type(_))
        ),
        "the list of 64 arrays with a NaN"
    );
    for intrinsics in [
        r#"["a", 7]"#,
        "[null, null]",
        r#"[{}, {}]"#,
        r#"[[1], ["a"]]"#,
        r#"[[true,"x"],[1,0]]"#,
        r#"[[1,2],[true,"x"]]"#,
        r#"[NaN, "a"]"#,
        r#"[[1], [5, "a"], [NaN], [9], [10], [11], [12], [5, 1]]"#,
    ] {
        assert!(
            matches!(judge(intrinsics), Err(Error::Type(_))),
            "{intrinsics}"
        );
    }
}

/// Binds a Unix socket at `path`, an entry whose open for reading fails with `ENXIO`. On Linux the
/// socket is bound under the name `s` in `path`'s directory, named through a descriptor of that
/// directory, so the bound address has the same short length wherever the directory stands, and is then
/// renamed to `path`. On another host the address is the directory's path and `s`.
pub(crate) fn socket_at(path: &Path) {
    let directory = path.parent().expect("the socket has a directory");
    let short = directory.join("s");
    #[cfg(target_os = "linux")]
    let bound = {
        let held = fs::File::open(directory).expect("the directory opens");
        let address = format!("/proc/self/fd/{}/s", std::os::fd::AsRawFd::as_raw_fd(&held));
        std::os::unix::net::UnixListener::bind(address)
    };
    #[cfg(not(target_os = "linux"))]
    let bound = std::os::unix::net::UnixListener::bind(&short);
    drop(bound.expect("the socket binds"));
    fs::rename(&short, path).expect("the socket takes its name");
    let kind = fs::symlink_metadata(path).expect("the socket is looked up");
    assert!(std::os::unix::fs::FileTypeExt::is_socket(&kind.file_type()));
}

/// The result of `work`, run on a thread of its own, or a panic once `work` has run for ten seconds:
/// a read that waits on a FIFO fails its test and leaves the rest of the run going.
pub(crate) fn in_time<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(work()));
    receiver
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the work ends within ten seconds")
}

fn closed_file(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, text).expect("the file writes");
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).expect("the mode is set");
}

/// The graph is the nonempty regular file the lookup of its path names: for an absent path, a FIFO, a
/// socket, a directory, a link to nothing and an empty file that no one may read, the lookup refuses
/// the graph and the opener is never called. For a nonempty regular file the opener is called once
/// with the path: its error is the check's error, no file from it is no graph, and an empty file from
/// it is no graph, as where the name leads to another file between the lookup and the open.
#[test]
fn a_graph_is_opened_only_where_the_lookup_finds_a_nonempty_regular_file() {
    let scratch = Scratch::new("graph-text");
    let refused = |result: Result<String, Error>, row: &str| match result {
        Err(Error::Refusal(refusal)) => {
            assert_eq!(refusal.reason(), "c left no error graph", "{row}");
        }
        other => panic!("{row}: a refusal, not {other:?}"),
    };
    type Plant<'a> = (&'a str, &'a dyn Fn(&Path));
    let plants: [Plant<'_>; 6] = [
        ("an absent path", &|_| {}),
        ("a fifo", &crate::red_green::evidence::tests::mkfifo),
        ("a socket", &socket_at),
        ("a directory", &|path| {
            fs::create_dir(path).expect("the directory is made");
        }),
        ("a link to nothing", &|path| {
            std::os::unix::fs::symlink("absent", path).expect("the link is made");
        }),
        ("an empty file closed to all", &|path| closed_file(path, "")),
    ];
    for (entry, plant) in plants {
        let path = scratch.0.join(entry.replace(' ', "-"));
        plant(&path);
        let unopened = |_: &Path| -> std::io::Result<Option<fs::File>> {
            panic!("{entry}: the lookup refused the graph, so nothing opens it")
        };
        refused(super::graph_text("c", &path, unopened), entry);
    }
    let graph = scratch.0.join("graph.dot");
    fs::write(&graph, "x\n").expect("the graph writes");
    let empty = scratch.0.join("empty.dot");
    fs::write(&empty, "").expect("the file writes");
    let mut opened = Vec::new();
    let denied = super::graph_text("c", &graph, |path| {
        opened.push(path.to_owned());
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    });
    assert!(
        matches!(&denied, Err(Error::Os(error)) if error.kind() == std::io::ErrorKind::PermissionDenied),
        "{denied:?}"
    );
    assert_eq!(opened, std::slice::from_ref(&graph));
    refused(super::graph_text("c", &graph, |_| Ok(None)), "no file");
    refused(
        super::graph_text("c", &graph, |_| fs::File::open(&empty).map(Some)),
        "an empty file",
    );
    let read = super::graph_text("c", &graph, |path| fs::File::open(path).map(Some));
    assert_eq!(read.ok().as_deref(), Some("x\n"));
}

/// A graph path names its file with a trailing `/` or `/.` as without one, and a nonempty graph that
/// may not be read is the open's error where this process is refused the open; where it may open
/// every file, the graph is read and holds no event.
#[test]
fn a_graph_path_is_read_with_its_empty_and_dot_components_dropped() {
    let scratch = Scratch::new("check-graph-spelling");
    let line = line_of(DEPARTURE);
    let at = Integer::from(line);
    let text = violation(line);
    let checked = |path: &Path| check_graph("c", &text, path, ("0", "4"), ("join_kernel.rs", &at));
    let graph = scratch.0.join("graph.dot");
    fs::write(&graph, violation_graph(line)).expect("the graph writes");
    for spelling in ["graph.dot", "graph.dot/", "graph.dot/.", "./graph.dot//./"] {
        let path = format!("{}/{spelling}", scratch.0.display());
        let found = checked(Path::new(&path));
        assert!(found.is_ok(), "{spelling}: {found:?}");
    }
    let closed = scratch.0.join("closed.dot");
    closed_file(&closed, "x\n");
    match (fs::File::open(&closed), checked(&closed)) {
        (Err(_), Err(Error::Os(error))) => {
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        }
        (Ok(_), Err(Error::Refusal(refusal))) => {
            eprintln!(
                "this process opens a file of mode 000, so the open's error has no witness here"
            );
            assert_eq!(
                refusal.reason(),
                format!(
                    "c's graph marks errors [], the run reported ('0', '4') at join_kernel.rs:{line}"
                )
            );
        }
        other => panic!("the open's error, or a graph without events, not {other:?}"),
    }
}

/// A scratch checkout whose kernel package holds `kernel` as `src/k.rs`, and the package's `src`.
fn kernel_scratch(label: &str, kernel: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(label);
    let package = scratch.0.join("verification/genmc/packages/kernels/src");
    fs::create_dir_all(&package).expect("the package is made");
    fs::write(
        scratch.0.join("verification/genmc/expected.json"),
        r#"{"package": "verification/genmc/packages/kernels"}"#,
    )
    .expect("the declaration writes");
    fs::write(package.join("k.rs"), kernel).expect("the kernel writes");
    (scratch, package)
}

/// A failure that is a list is searched as the text [`crate::python::str_of`] gives it, which writes
/// the code point U+0378, one that Unicode 13.0 leaves unassigned, as itself in 5 code points:
/// a kernel whose check message holds the code point carries the failure, and a kernel that spells the
/// six characters `\u0378` does not. A failure that is a text is searched as it stands.
#[test]
fn a_list_failure_with_an_unassigned_code_point_is_searched_as_the_library_writes_it() {
    let (scratch, package) = kernel_scratch("check-line-unassigned", "");
    let file = parse(r#"{"file": "src/k.rs"}"#).expect("JSON");
    let failure = parse(r#"["\u0378"]"#).expect("JSON");
    assert_eq!(crate::python::str_of(&failure).len(), 5);
    let line = |kernel: &str, message: &Value| {
        fs::write(package.join("k.rs"), kernel).expect("the kernel writes");
        check_line(&scratch.0, &file, message)
    };
    let holds = "fn f() {\n    check!(a, c\"['\u{378}']\");\n}\n";
    assert_eq!(line(holds, &failure).ok(), Some(2));
    let spells = "fn f() {\n    check!(a, c\"['\\u0378']\");\n}\n";
    let found = line(spells, &failure);
    assert!(matches!(found, Err(Error::Refusal(_))), "{found:?}");
    let text = Value::String("\u{378}".into());
    let plain = "fn f() {\n    check!(a, c\"\u{378}\");\n}\n";
    assert_eq!(line(plain, &text).ok(), Some(2));
}

/// A message that is a lone surrogate stands in no kernel text, the kernel that spells the six ASCII
/// characters `\ud800` included; the message of those six characters stands in that kernel.
#[test]
fn a_surrogate_message_is_not_the_ascii_spelling_of_its_escape() {
    let (scratch, _) = kernel_scratch(
        "check-line-surrogate",
        "fn f() {\n    check!(a, c\"\\ud800\");\n}\n",
    );
    let file = parse(r#"{"file": "src/k.rs"}"#).expect("JSON");
    let surrogate = Value::String(Text::from_code_points([0xd800]).expect("a code point"));
    let found = check_line(&scratch.0, &file, &surrogate);
    assert!(matches!(found, Err(Error::Refusal(_))), "{found:?}");
    let spelled = Value::String("\\ud800".into());
    assert_eq!(check_line(&scratch.0, &file, &spelled).ok(), Some(2));
}
