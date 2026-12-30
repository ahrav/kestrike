//! `rule!` checks at compile time that the catalog lists a raised text. The
//! tests in this file check that each listed text is raised, that its scope
//! names the file that writes it, and that the macro and [`cataloged`] are
//! the only makers of a rule text in a source that holds checks.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use sha2::{Digest, Sha256};

use super::{
    CLUSTER, CLUSTER_SHARED, HISTORY_SHARED, ORACLE, WORLD, cataloged, listing, resolve, scoped,
    texts,
};
use crate::oracle::guard_tests::{decoded, literal_tokens, sources};

type Texts = BTreeSet<String>;

/// `raised`, `constants` and `literals` hold what the source writes ahead of
/// its first test, and `unchecked` holds what the whole source writes.
#[derive(Default)]
struct Source {
    path: String,
    /// For `rule!` calls in function bodies before the `tests` cutoff, `Ok` holds the decoded literal and `Err`
    /// holds the concatenated path tokens.
    raised: Vec<Result<String, String>>,
    /// `None` marks a definition that `credited` refuses, even when another selected definition supplies a
    /// string literal.
    constants: BTreeMap<String, BTreeSet<Option<String>>>,
    literals: Texts,
    /// `RuleText::listed` and `RuleText::unlisted` add the maker's name, and
    /// a literal handed to `cataloged` adds its token.
    unchecked: Vec<String>,
}

fn read(path: String, text: &str) -> Source {
    let tokens = literal_tokens(text);
    let tests = (0..tokens.len()).find(|&at| {
        matches!(
            &tokens[at..],
            ["#", "[", "test", "]", ..] | ["mod", "tests", "{", ..]
        )
    });
    let tests = tests.unwrap_or(tokens.len());
    let mut source = Source {
        path,
        ..Source::default()
    };
    let mut depth = 0_usize;
    let (mut declared, mut body) = (None, None);
    for (at, token) in tokens.iter().enumerate() {
        match *token {
            "{" if body.is_none() && declared == Some(depth) => {
                body = declared.take();
                depth += 1;
            }
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth = depth.saturating_sub(1);
                if body == Some(depth) && *token == "}" {
                    body = None;
                }
            }
            ";" if declared == Some(depth) => declared = None,
            "fn" if body.is_none() && tokens.get(at + 1).is_some_and(|name| *name != "(") => {
                declared = Some(depth);
            }
            _ => {}
        }
        match (*token, &tokens[at + 1..]) {
            ("RuleText", ["::", "listed", ..]) => source.unchecked.push("listed".to_owned()),
            ("::", ["unlisted", ..]) => source.unchecked.push("unlisted".to_owned()),
            ("cataloged", ["(", text, after, ..])
                if decoded(text).is_some()
                    || text.starts_with(char::is_uppercase)
                    || *after == "::" =>
            {
                source.unchecked.push((*text).to_owned());
            }
            _ if at >= tests => continue,
            ("rule", ["!", "(", argument @ ..]) if body.is_some() => {
                let end = argument.iter().position(|token| *token == ")").unwrap();
                let path = &argument[..end];
                let path = path.strip_suffix(&[","]).unwrap_or(path);
                let last = *path.last().expect("`rule!` takes an argument");
                source.raised.push(decoded(last).ok_or(path.concat()));
            }
            ("const", [name, ":", "&", rest @ ..]) => {
                let value = rest.iter().take(4).position(|token| *token == "=");
                let value = value.and_then(|is| decoded(rest.get(is + 1)?));
                let values = source.constants.entry((*name).to_owned()).or_default();
                values.insert(value);
            }
            _ => {}
        }
        if at < tests {
            source.literals.extend(decoded(token));
        }
    }
    source
}

fn holds_checks(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    let roots = ["world_tests.rs", "takeover_history_tests.rs"];
    let cases = name == "tests.rs" || name.ends_with("_tests.rs") && !roots.contains(&name);
    !cases && parts.all(|dir| dir != "tests")
}

static SOURCES: LazyLock<Vec<Source>> = LazyLock::new(|| {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    sources(&src, &src, &mut found);
    found
        .into_iter()
        .filter(|(path, _)| holds_checks(path))
        .map(|(path, text)| read(path, &text))
        .collect()
});

fn writes(prefix: &str, text: &str) -> bool {
    SOURCES
        .iter()
        .any(|source| source.path.starts_with(prefix) && source.literals.contains(text))
}

fn in_a_history(text: &str) -> bool {
    let histories = "net/world_tests/histories";
    let mut sources = SOURCES.iter();
    writes(histories, text)
        || sources.any(|source| {
            let raises = |argument| credited(&SOURCES, source, argument) == text;
            source.path.starts_with(histories) && source.raised.iter().any(raises)
        })
}

/// Returns the one text that a `rule!` argument of `source` names. The final path segment names the constant.
/// If the immediately preceding segment is a module name other than `self`, `super`, or `crate`, `credited`
/// searches files ending in `<module>.rs` or `<module>/mod.rs`.
///
/// # Panics
///
/// `credited` panics when the selected constants resolve to zero or multiple distinct texts. Each selected
/// definition must use a string literal as its value; violating this requirement also causes `credited` to
/// panic.
fn credited(sources: &[Source], source: &Source, argument: &Result<String, String>) -> String {
    let path = match argument {
        Ok(text) => return text.clone(),
        Err(path) => path,
    };
    let mut names = path.rsplit("::");
    let name = names.next().unwrap_or_default();
    let qualifier = names.next();
    let module = qualifier.filter(|name| !["self", "super", "crate"].contains(name));
    let file = |other: &&Source| {
        let stem = other.path.strip_suffix(".rs").unwrap_or(&other.path);
        stem.strip_suffix("/mod").unwrap_or(stem).rsplit('/').next() == module
    };
    let own = source
        .constants
        .get(name)
        .filter(|_| qualifier.is_none_or(|qualifier| qualifier == "self"));
    let found: BTreeSet<&Option<String>> = match own {
        Some(own) => own.iter().collect(),
        None => {
            let others = sources
                .iter()
                .filter(|other| module.is_none() || file(other));
            let named = others.filter_map(|other| other.constants.get(name));
            named.flatten().collect()
        }
    };
    assert!(
        !found.contains(&None),
        "{}: `rule!` reads {path}, which a source defines with no literal",
        source.path
    );
    let mut found = found.into_iter().flatten();
    match (found.next(), found.count()) {
        (Some(text), 0) => text.clone(),
        (first, more) => panic!(
            "{}: `rule!` reads {path}, which names {} literals",
            source.path,
            usize::from(first.is_some()) + more
        ),
    }
}

/// `raised` credits each `rule!` occurrence in a function body regardless of how the function uses the rule or
/// whether the function runs.
fn raised(sources: &[Source]) -> Texts {
    let mut raised = Texts::new();
    for source in sources {
        for argument in &source.raised {
            raised.insert(credited(sources, source, argument));
        }
    }
    raised
}

#[test]
fn every_cataloged_rule_is_raised() {
    let raised = raised(&SOURCES);
    let unraised = |text: &&str| !raised.contains(*text);
    let found: Vec<&str> = texts().filter(unraised).collect();
    assert!(found.is_empty(), "{found:#?}");
    assert!(unraised(&"a rule no check raises"));
    let distinct: BTreeSet<&str> = texts().collect();
    assert_eq!(distinct.len(), texts().count(), "a text is cataloged twice");
}

#[test]
fn a_rule_in_a_table_row_alone_is_not_raised() {
    let row = "const ROWS: [RuleText; 1] = [rule!(\"a row\")];";
    let held = "impl Held { const ROW: RuleText = rule!(\"a row\"); fn row(&self); }";
    let check =
        "const fn check() -> Failure { Failure::Violation(Obligation::History, rule!(\"a row\")) }";
    let named = "fn check(rows: &'static [fn() -> bool; 1]) -> RuleText { const ROW: RuleText = rule!(\"a row\"); ROW }";
    for path in [
        "net/world_tests/replay/check.rs",
        "net/world_tests/replay.rs",
    ] {
        for table in [row, held] {
            let read = read(path.to_owned(), table);
            assert_eq!(raised(&[read]), Texts::new(), "{path}: {table}");
        }
        for check in [check, named] {
            let read = read(path.to_owned(), &format!("{row} {check} {row}"));
            assert_eq!(
                raised(&[read]),
                Texts::from(["a row".to_owned()]),
                "{path}: {check}"
            );
        }
    }
}

#[test]
fn a_name_that_two_sources_define_credits_the_one_its_path_selects() {
    let defined = |path: &str, text: &str, mixed: &str| {
        let constants = format!(
            "pub(crate) const RULE: &str = \"{text}\"; pub(crate) const MIXED: &str = {mixed};"
        );
        read(path.to_owned(), &constants)
    };
    let credit = |user: &str| {
        let user = read("net/check.rs".to_owned(), user);
        let sources = [
            defined("net/one.rs", "one", "\"mixed\""),
            defined("net/two/mod.rs", "two", "concat!(\"mi\", \"xed\")"),
            user,
        ];
        std::panic::catch_unwind(|| raised(&sources)).map_err(|refusal| {
            let said: &String = refusal.downcast_ref().expect("a formatted refusal");
            said.clone()
        })
    };
    let text = |text: &str| Ok(Texts::from([text.to_owned()]));
    let refused = |path: &str, count: usize| {
        Err(format!(
            "net/check.rs: `rule!` reads {path}, which names {count} literals"
        ))
    };
    let local = "const RULE: &str = \"local\";";
    for (user, credited) in [
        ("fn check() { rule!(RULE); }".to_owned(), refused("RULE", 2)),
        (
            "fn check() { rule!(super::RULE); }".to_owned(),
            refused("super::RULE", 2),
        ),
        ("fn check() { rule!(one::RULE); }".to_owned(), text("one")),
        (
            "fn check() { rule!(crate::net::two::RULE,); }".to_owned(),
            text("two"),
        ),
        (
            "fn check() { rule!(three::RULE); }".to_owned(),
            refused("three::RULE", 0),
        ),
        (
            "fn check() { rule!(ABSENT); }".to_owned(),
            refused("ABSENT", 0),
        ),
        (
            format!("{local} fn check() {{ rule!(RULE); }}"),
            text("local"),
        ),
        (
            format!("{local} fn check() {{ rule!(self::RULE); }}"),
            text("local"),
        ),
        (
            format!("{local} fn check() {{ rule!(two::RULE); }}"),
            text("two"),
        ),
        (
            format!("{local} const RULE: &str = \"other\"; fn check() {{ rule!(RULE); }}"),
            refused("RULE", 2),
        ),
        (
            format!("{local} fn check() {{ rule!(super::RULE); }}"),
            refused("super::RULE", 3),
        ),
        (
            "fn check() { rule!(MIXED); }".to_owned(),
            Err(
                "net/check.rs: `rule!` reads MIXED, which a source defines with no literal"
                    .to_owned(),
            ),
        ),
    ] {
        assert_eq!(credit(&user), credited, "{user}");
    }
}

#[test]
fn a_harness_root_holds_checks_and_a_case_file_holds_none() {
    for root in ["net/world_tests.rs", "net/takeover_history_tests.rs"] {
        assert!(holds_checks(root), "{root}");
        assert!(SOURCES.iter().any(|source| source.path == root), "{root}");
    }
    for cases in [
        "net/owner_tests.rs",
        "net/world_tests/narrate/rules/tests.rs",
        "net/world_tests/cluster/tests/moves.rs",
    ] {
        assert!(!holds_checks(cases), "{cases}");
    }
}

/// Across the sources that hold checks, their tests included, the makers of
/// a rule text are the two calls of `RuleText::listed`: the macro's in
/// `mod.rs` and [`cataloged`]'s.
#[test]
fn a_check_outside_the_tests_takes_its_rule_from_the_macro() {
    let held = texts().next().expect("a cataloged text");
    let (cut, last) = held.split_at(held.len() - 1);
    let other = if last == "x" { "y" } else { "x" };
    let swapped: &'static str = format!("{cut}{other}").leak();
    let longer: &'static str = format!("{held} ").leak();
    let near = ["a rule no catalog holds", cut, swapped, longer];
    assert!(
        !texts().any(|text| near.contains(&text)),
        "premise: the catalog holds none of {near:?}"
    );
    for text in near {
        assert!(
            std::panic::catch_unwind(|| cataloged(text)).is_err(),
            "{text:?} passed as {held:?}"
        );
    }
    assert_eq!(cataloged(held).text(), held);
    let mut makers: Vec<(&str, &str)> = SOURCES
        .iter()
        .flat_map(|source| {
            let path = source.path.as_str();
            source.unchecked.iter().map(move |maker| (path, &maker[..]))
        })
        .collect();
    makers.sort_unstable();
    assert_eq!(
        makers,
        [
            ("mod.rs", "listed"),
            ("net/world_tests/narrate/rules.rs", "listed")
        ]
    );
}

/// `read` reports each maker of the whole source, and takes `rule!`
/// arguments, constants and literals from ahead of the source's first test
/// alone.
#[test]
fn a_maker_behind_a_source_s_tests_is_read_and_a_rule_there_is_not_raised() {
    let ahead =
        "const LATE: &str = \"late\"; fn check(rule: &str) { rule!(\"early\"); cataloged(rule); }";
    let behind = "fn cataloged(text: &str) { RuleText::unlisted(LATE); cataloged(\"late\"); \
                  cataloged(LATE); cataloged(super::LATE); rule!(LATE); }";
    for tests in ["mod tests {}", "#[test] fn case() {}"] {
        let source = read("check.rs".to_owned(), &format!("{ahead} {tests} {behind}"));
        let makers = ["unlisted", "\"late\"", "LATE", "super"];
        assert_eq!(source.unchecked, makers, "{tests}");
        assert_eq!(source.raised, [Ok("early".to_owned())], "{tests}");
        let literals: Vec<&str> = source.literals.iter().map(String::as_str).collect();
        assert_eq!(literals, ["early", "late"], "{tests}");
    }
    let renamed = "use crate::oracle::RuleText as Text; type Alias = RuleText; \
                   fn check() { Text::unlisted(\"a\"); <Alias>::unlisted(\"b\"); }";
    let source = read("check.rs".to_owned(), renamed);
    assert_eq!(source.unchecked, ["unlisted", "unlisted"]);
}

#[test]
fn rules_resolve_by_their_full_hash_alone() {
    let hash = |rule: &str| Sha256::digest(rule.as_bytes()).to_vec();
    let long = "unrelated work stalled or read bytes outside the visible versions";
    for rule in ["an unexpected binding", long] {
        assert_eq!(resolve(&hash(rule)), Some(rule));
    }
    assert_eq!(resolve(&hash(&format!("{long} and more"))), None);
    assert_eq!(resolve(&hash(&long[..41])), None);
}

/// The world scope holds exactly the cataloged texts the single-owner
/// world's source writes outside its tests. `HISTORY_SHARED` contains
/// exactly the oracle texts that originate in a history source's own
/// check, and every `HISTORY_SHARED` text is scoped `history` then
/// `oracle`.
/// The cluster texts a history shares are exactly the cluster's texts a
/// history source writes, each scoped `cluster` then `history`.
/// The cluster scope's texts are exactly the cataloged texts the cluster
/// checker's sources write.
/// Every cataloged text has a scope, a text has two scopes only as the
/// world's or a history's and then the oracle's, or as the cluster's and
/// then a history's, and the catalog form prints its version and one line
/// for each scoped text.
#[test]
fn every_rule_has_a_scope_and_the_world_scope_holds_what_its_source_writes() {
    let written: BTreeSet<&str> = texts()
        .filter(|text| writes("net/world_tests.rs", text))
        .collect();
    assert_eq!(written, WORLD.iter().copied().collect());
    // `HISTORY_SHARED` lists the oracle texts raised by history steps' own
    // checks. Each history in `forwarded` and `misread` declares the
    // verdict its step records from another producer: `restarts.rs` the
    // oracle's restart verdicts, `warm_loads.rs` its restart and restore
    // verdicts, `silent_owners.rs` its publication verdict,
    // `incidents/unknowns.rs` its abandonment verdict, and `histories.rs`
    // the verdict from the world's read check.
    let forwarded = [
        "a recovered candidate was found without admission",
        "a retained entry outside every damage set was lost on host loss",
        "a recorded restore from a checkpoint the store did not name",
        "a recorded restore of a covered version",
        "an attempt that did not publish published",
        "an abandonment of an attempt that was not Unknown",
    ];
    let misread = "a refused read exposed bytes";
    let histories: BTreeSet<&str> = ORACLE
        .iter()
        .copied()
        .filter(|text| in_a_history(text))
        .collect();
    assert!(forwarded.iter().all(|text| histories.contains(text)));
    assert!(histories.contains(misread));
    let shared: BTreeSet<&str> = HISTORY_SHARED.iter().copied().collect();
    assert_eq!(shared.len(), HISTORY_SHARED.len());
    assert_eq!(
        shared,
        histories
            .into_iter()
            .filter(|text| !forwarded.contains(text) && *text != misread)
            .collect()
    );
    let scopes: Vec<(&str, &str)> = scoped().collect();
    let scopes_of = |text: &str| -> Vec<&str> {
        scopes
            .iter()
            .filter(|(_, scoped)| *scoped == text)
            .map(|(scope, _)| *scope)
            .collect()
    };
    for text in HISTORY_SHARED {
        assert_eq!(scopes_of(text), ["history", "oracle"], "{text}");
    }
    // A cluster text a history source writes has two producers, the cluster
    // checker and that history's step, and is scoped `cluster` then
    // `history`.
    let clustered: Vec<_> = CLUSTER
        .iter()
        .copied()
        .filter(|text| in_a_history(text))
        .collect();
    assert_eq!(clustered, CLUSTER_SHARED);
    for text in clustered {
        assert_eq!(scopes_of(text), ["cluster", "history"], "{text}");
    }
    // The cataloged texts the cluster checker's sources write are exactly
    // the cluster scope's.
    let cluster_written: BTreeSet<&str> = texts()
        .filter(|text| writes("net/world_tests/cluster", text))
        .collect();
    assert_eq!(cluster_written, CLUSTER.iter().copied().collect());
    for text in forwarded {
        assert_eq!(scopes_of(text), ["oracle"], "{text}");
    }
    assert_eq!(scopes_of(misread), ["world", "oracle"]);
    for text in texts() {
        let found: Vec<&str> = scopes
            .iter()
            .filter(|(_, scoped)| *scoped == text)
            .map(|(scope, _)| *scope)
            .collect();
        assert!(
            matches!(
                found[..],
                [_] | ["world", "oracle"] | ["history", "oracle"] | ["cluster", "history"]
            ),
            "{text}: {found:?}"
        );
    }
    assert!(
        scopes
            .iter()
            .all(|(_, text)| texts().any(|known| known == *text))
    );
    let distinct: BTreeSet<&(&str, &str)> = scopes.iter().collect();
    assert_eq!(distinct.len(), scopes.len());
    for scope in ["boundary", "world", "cluster", "history", "oracle"] {
        assert!(scopes.iter().any(|(found, _)| *found == scope), "{scope}");
    }
    let printed = listing();
    let mut lines = printed.lines();
    assert_eq!(lines.next(), Some("rules: 1"));
    let rules: Vec<String> = scopes
        .iter()
        .map(|(scope, text)| format!("rule: {scope} {text}"))
        .collect();
    assert_eq!(lines.collect::<Vec<_>>(), rules);
    assert!(printed.ends_with('\n'));
}
