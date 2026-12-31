//! The source guard over the shipped calls that a test build must compile.
//! Each row of [`CALLS`] names a function and a call it makes. A statement
//! under a `cfg` that is false in every test build is compiled by no test,
//! so a change of that statement alone fails none. The guard therefore
//! refuses such a range in a named function, and asks that a shipped build
//! compile the call there. A call that a shipped build compiles stands in
//! the function's own block, in a statement that bears no attribute: a
//! `cfg_attr`, or several conditions together, can leave a call out of every
//! test build where no single `cfg` does. What a test plants stands beside
//! the call, in a block that a shipped build leaves out, and may make it.
//!
//! The guard judges the named functions alone. It reads the files that
//! `chaos_guard_tests::compiled` gives, and prints for each that holds one
//! the count of ranges that every test build leaves out. Of an attribute
//! ahead of the function or of a block around it, it reads an outer `cfg`
//! alone, each by itself; a `cfg` on a declaration that loads the file from
//! another is not read. The guard matches tokens: it resolves no name, and a
//! call's text in a macro's input, `stringify!` for one, counts as the call.

use std::path::Path;

use super::chaos_guard_tests::{
    Compiled, Function, compiled, crate_sources, enclosing, excludes_test, functions, left_out,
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

/// Whether token `at` stands in the own block of the function whose `fn` stands at `start`, in a statement that
/// bears no attribute. A statement begins behind the block's brace, behind a `;`, and behind a closed block that a
/// name or an attribute follows; a brace of a pattern or of an expression has another token behind it.
fn stands_bare(tokens: &[&str], start: usize, at: usize) -> bool {
    let opens = |next: &str| {
        next.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '#'))
            && !matches!(next, "else" | "as" | "in")
    };
    let (mut block, mut group, mut statement) = (0_i32, 0_i32, start);
    for i in start..at {
        match tokens[i] {
            "{" => block += 1,
            "}" => block -= 1,
            "(" | "[" => group += 1,
            ")" | "]" => group -= 1,
            _ => {}
        }
        let ends = match tokens[i] {
            "{" | ";" => true,
            "}" => opens(tokens[i + 1]),
            _ => false,
        };
        if ends && (block, group) == (1, 0) {
            statement = i + 1;
        }
    }
    block == 1 && !tokens[statement..at].contains(&"#")
}

/// The findings over `calls` in `units`: each range of a named function
/// that every test build leaves out, each call of a shipped build that
/// [`stands_bare`] refuses, and each row whose function or call no shipped
/// build compiles.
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
                // A receiver or a path ahead of the text makes another call of it.
                let longer = at > 0 && matches!(unit.tokens[at - 1], "." | "::");
                if window != tokens_of || longer || skipped(&at) {
                    continue;
                }
                let Some(held) = holder(at) else {
                    continue;
                };
                shipped = true;
                if !stands_bare(&unit.tokens, held.start, at) {
                    found.push(format!(
                        "{file} {function}: a statement or a block around `{call}` can leave it out"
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
        let bare = format!(
            "{} {}: a statement or a block around `{}` can leave it out",
            row.file, row.function, row.call
        );
        assert_eq!(judged(row, &gated), [finding, &bare]);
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
    const AROUND: &str =
        "held.rs Held::submitted: a statement or a block around `self.sent(job)` can leave it out";
    let held = |body: &str| judged(ROW, &format!("impl Held {{ {body} }}"));
    let under = |predicate: &str| {
        held(&format!(
            "fn submitted(&self) {{ #[cfg({predicate})] self.sent(job); }}"
        ))
    };
    for predicate in ["all(unix, not(test))", "not(any(test, loom))"] {
        let found = under(predicate);
        assert_eq!(found.len(), 2, "{predicate}: {found:?}");
        assert!(
            found[0].contains("every test build leaves out"),
            "{found:?}"
        );
        assert_eq!(found[1], AROUND, "{predicate}");
    }
    for predicate in ["unix", "any(unix, not(test))", "not(all(test, loom))"] {
        assert_eq!(under(predicate), [AROUND], "{predicate}");
    }
    assert_eq!(under("test"), [ABSENT], "a call of test builds alone");
    let around = [
        "#[cfg_attr(test, cfg(any()))] let sent = self.sent(job);",
        "#[cfg_attr(test, cfg(any()))] { self.sent(job); }",
        "#[cfg_attr(test, cfg(any()))] if let Ready { job } = state { self.sent(job); }",
        "#[cfg_attr(test, cfg(any()))] if { ready() } { self.sent(job); }",
        "#[cfg_attr(test, cfg(any()))] let Held { job } = self.sent(job);",
        "#[cfg_attr(test, cfg(any()))] let sent: [u8; 2] = self.sent(job);",
        "#[cfg(test)] let Held { job } = self.sent(job);",
        "{ self.sent(job); }",
    ];
    for statement in around {
        let found = held(&format!("fn submitted(&self) {{ ready(); {statement} }}"));
        assert_eq!(found, [AROUND], "{statement}");
    }
    for ahead in [
        "",
        "ready();",
        "#[cfg(test)] if ready() { self.sent(job); }",
        "#[cfg(unix)] ready();",
    ] {
        let found = held(&format!(
            "fn submitted(&self) {{ {ahead} let sent = self.sent(job); }}"
        ));
        assert_eq!(found, [""; 0], "behind {ahead:?}");
    }
    for other in ["other.self.sent(job)", "other::self.sent(job)"] {
        let found = held(&format!("fn submitted(&self) {{ {other}; }}"));
        assert_eq!(found, [ABSENT], "{other}");
    }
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
