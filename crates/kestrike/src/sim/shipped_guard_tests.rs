//! The source guard over the shipped calls that a test build must compile.
//! Each row of [`CALLS`] names a function and a call it makes. A statement
//! under a `cfg` that is false in every test build is compiled by no test,
//! so a change of that statement alone fails none. The guard therefore
//! refuses such a range in a named function, and asks that the call stand
//! in the function outside the ranges that a shipped build leaves out. What
//! a test plants stands in a block of test builds beside the call. A block
//! that holds the call inside its function bears no attribute, since
//! conditions of several blocks, or one that `cfg_attr` adds, can leave the
//! call out of every test build where no single `cfg` does.
//!
//! The guard judges the named functions alone. It reads the files that
//! `chaos_guard_tests::compiled` gives, and prints for each the count of
//! ranges that every test build leaves out. A `cfg` on the declaration of a
//! function's module is not read. The guard matches tokens, so a call that
//! stands as text in a macro's input, `stringify!` for one, is outside it.

use std::path::Path;

use super::chaos_guard_tests::{
    Compiled, Function, closing, compiled, crate_sources, enclosing, excludes_test, functions,
    item_end, left_out,
};
use crate::oracle::guard_tests::tokens;

/// A shipped call that every build compiles.
#[derive(Clone, Copy)]
struct Call {
    /// The path of the function's file relative to the crate's `src`.
    file: &'static str,
    /// The function as [`Function::qualified`] names it.
    function: &'static str,
    /// The call's source text.
    call: &'static str,
}

const CALLS: [Call; 4] = [
    Call {
        file: "failover/restart.rs",
        function: "Restart::run",
        call: "device.start()",
    },
    Call {
        file: "host/duties_roll.rs",
        function: "Duties::withdraw_for_transfer",
        call: "self.lane.submit(job)",
    },
    Call {
        file: "bind/tool.rs",
        function: "wait",
        call: "exited(child, descriptor, block)",
    },
    Call {
        file: "soak/mod.rs",
        function: "Soak::invalidate",
        call: "budget()",
    },
];

/// Whether a block that bears an attribute holds token `at` inside the function whose `fn` stands at `start`.
fn in_an_attributed_block(unit: &Compiled<'_>, start: usize, at: usize) -> bool {
    let tokens = &unit.tokens;
    (start..at)
        .filter(|&i| tokens[i..].starts_with(&["#", "["]))
        .any(|i| {
            let from = closing(tokens, i + 1) + 1;
            let depth =
                (tokens[from.min(at)..at].iter()).fold(0_i32, |depth, token| match *token {
                    "{" => depth + 1,
                    "}" => depth - 1,
                    _ => depth,
                });
            from <= at && at < item_end(unit.source, tokens, from).0 && depth > 0
        })
}

/// The findings over `calls` in `units`: each range of a named function
/// that every test build leaves out, each call of a shipped build inside a
/// block that bears an attribute, and each row whose function or call no
/// shipped build compiles.
fn violations(units: &[Compiled<'_>], calls: &[Call]) -> Vec<String> {
    let mut found = Vec::new();
    for row in calls {
        let Call {
            file,
            function,
            call,
        } = row;
        let mut shipped = false;
        for unit in units.iter().filter(|unit| unit.file == *file) {
            let functions = functions(unit.source, &unit.tokens);
            let holder = |at: usize| {
                enclosing(&functions, at)
                    .filter(|held: &&Function<'_>| held.qualified() == *function)
            };
            let named = |at: usize| holder(at).is_some();
            let (untested, _) = left_out(unit.source, &unit.tokens, excludes_test);
            for range in untested {
                if range.clone().any(named) {
                    let text = unit.tokens[range].join(" ");
                    found.push(format!(
                        "{file} {function}: every test build leaves out `{text}`"
                    ));
                }
            }
            let tokens_of = tokens(call);
            let skipped = |at: &usize| unit.skipped.iter().any(|range| range.contains(at));
            for (at, window) in unit.tokens.windows(tokens_of.len()).enumerate() {
                let Some(held) = holder(at).filter(|_| window == tokens_of && !skipped(&at)) else {
                    continue;
                };
                shipped = true;
                if in_an_attributed_block(unit, held.start, at) {
                    found.push(format!(
                        "{file} {function}: a block that holds `{call}` bears an attribute"
                    ));
                }
            }
        }
        if !shipped {
            found.push(format!(
                "{file} {function}: no shipped build compiles `{call}` there"
            ));
        }
    }
    found
}

/// [`violations`] over `row` in a crate whose root declares `row`'s file,
/// with `source` as that file's text.
fn judged(row: Call, source: &str) -> Vec<String> {
    let root = format!("#[path = \"{}\"]\nmod held;\n", row.file);
    let files = [
        ("lib.rs".to_owned(), root),
        (row.file.to_owned(), source.to_owned()),
    ];
    violations(&compiled(&files, "").0, &[row])
}

#[test]
fn every_build_compiles_each_named_shipped_call() {
    let manifest =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let files = crate_sources();
    let (units, _) = compiled(&files, &manifest);
    for unit in &units {
        let (untested, _) = left_out(unit.source, &unit.tokens, excludes_test);
        if !untested.is_empty() {
            println!("{}: {}", unit.file, untested.len());
        }
    }
    let found = violations(&units, &CALLS);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn a_named_call_back_under_the_attribute_fails_its_row() {
    let statements: [(&str, &str); CALLS.len()] = [
        (
            "let started = device.start();",
            "failover/restart.rs Restart::run: every test build leaves out \
             `# [ cfg ( not ( test ) ) ] let started = device . start ( ) ;`",
        ),
        (
            "let submitted = self.lane.submit(job);",
            "host/duties_roll.rs Duties::withdraw_for_transfer: every test build leaves out \
             `# [ cfg ( not ( test ) ) ] let submitted = self . lane . submit ( job ) ;`",
        ),
        (
            "let waited = exited(child, descriptor, block);",
            "bind/tool.rs wait: every test build leaves out \
             `# [ cfg ( not ( test ) ) ] let waited = exited ( child , descriptor , block ) ;`",
        ),
        (
            "let mut budget = budget();",
            "soak/mod.rs Soak::invalidate: every test build leaves out \
             `# [ cfg ( not ( test ) ) ] let mut budget = budget ( ) ;`",
        ),
    ];
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for (row, (statement, finding)) in CALLS.into_iter().zip(statements) {
        let source = std::fs::read_to_string(src.join(row.file)).unwrap();
        assert_eq!(source.matches(statement).count(), 1, "{statement}");
        assert_eq!(judged(row, &source), [""; 0]);
        let gated = source.replace(statement, &format!("#[cfg(not(test))]\n{statement}"));
        assert_eq!(judged(row, &gated), [finding]);
    }
}

#[test]
fn a_named_call_that_one_kind_of_build_leaves_out_is_a_finding() {
    const ROW: Call = Call {
        file: "held.rs",
        function: "Held::submitted",
        call: "self.sent(job)",
    };
    const ABSENT: &str =
        "held.rs Held::submitted: no shipped build compiles `self.sent(job)` there";
    let held = |body: &str| judged(ROW, &format!("impl Held {{ {body} }}"));
    let under = |predicate: &str| {
        held(&format!(
            "fn submitted(&self) {{ #[cfg({predicate})] self.sent(job); }}"
        ))
    };
    for predicate in ["all(unix, not(test))", "not(any(test, loom))"] {
        let found = under(predicate);
        assert!(
            matches!(&found[..], [one] if one.contains("every test build leaves out")),
            "{predicate}: {found:?}"
        );
    }
    for predicate in ["unix", "any(unix, not(test))", "not(all(test, loom))"] {
        assert_eq!(under(predicate), [""; 0], "{predicate}");
    }
    assert_eq!(under("test"), [ABSENT], "a call of test builds alone");
    assert_eq!(
        held("fn submitted(&self) { #[cfg_attr(test, cfg(any()))] { self.sent(job); } }"),
        ["held.rs Held::submitted: a block that holds `self.sent(job)` bears an attribute"],
        "a block that every test build leaves out by an attribute that is no `cfg`"
    );
    assert_eq!(held("fn submitted(&self) {}"), [ABSENT], "no call");
    assert_eq!(
        held("fn sends(&self) { self.sent(job); }"),
        [ABSENT],
        "the call in another function"
    );
    let twins = held(
        "#[cfg(test)] fn submitted(&self) {} #[cfg(not(test))] fn submitted(&self) { self.sent(job); }",
    );
    assert!(
        matches!(&twins[..], [one] if one.contains("every test build leaves out")),
        "a function of shipped builds alone: {twins:?}"
    );
}
