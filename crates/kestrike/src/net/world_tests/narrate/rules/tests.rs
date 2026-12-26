//! `rule!` checks at compile time that the catalog lists a raised text. The
//! tests in this file check that each listed text is raised, and that its
//! scope names the file that writes it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

use super::{
    CLUSTER, CLUSTER_SHARED, COMPLETE_MISREAD, HISTORY_SHARED, ORACLE, PREFIX_MISREAD, WORLD,
    cataloged, listing, scoped, texts,
};
use crate::oracle::guard_tests::{decoded, literal_tokens, sources};

type Texts = BTreeSet<String>;

#[derive(Default)]
struct Source {
    path: String,
    /// The arguments of `rule!`: `Ok` holds a literal's value, and `Err` the
    /// last name of a constant's path.
    raised: Vec<Result<String, String>>,
    constants: BTreeMap<String, Texts>,
    literals: Texts,
    unchecked: Vec<String>,
}

fn ahead_of_tests(source: &str) -> Vec<&str> {
    let mut tokens = literal_tokens(source);
    let first = (0..tokens.len()).find(|&at| {
        matches!(
            &tokens[at..],
            ["#", "[", "test", "]", ..] | ["mod", "tests", "{", ..]
        )
    });
    tokens.truncate(first.unwrap_or(tokens.len()));
    tokens
}

fn read(path: String, text: &str) -> Source {
    let tokens = ahead_of_tests(text);
    let mut source = Source {
        path,
        ..Source::default()
    };
    for (at, token) in tokens.iter().enumerate() {
        match (*token, &tokens[at + 1..]) {
            ("rule", ["!", "(", argument @ ..]) => {
                let end = argument.iter().position(|token| *token == ")").unwrap();
                let last = argument[..end].iter().rfind(|token| **token != ",");
                let last = *last.expect("`rule!` takes an argument");
                source.raised.push(decoded(last).ok_or(last.to_owned()));
            }
            ("const", [name, ":", "&", rest @ ..]) => {
                let value = rest.iter().take(4).position(|token| *token == "=");
                let value = value.and_then(|is| decoded(rest.get(is + 1)?));
                let values = source.constants.entry((*name).to_owned()).or_default();
                values.extend(value);
            }
            ("RuleText", ["::", maker @ ("listed" | "unlisted"), ..]) => {
                source.unchecked.push((*maker).to_owned());
            }
            ("cataloged", ["(", text, ..]) if decoded(text).is_some() => {
                source.unchecked.push((*text).to_owned());
            }
            _ => {}
        }
        source.literals.extend(decoded(token));
    }
    source
}

fn holds_checks(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    let cases = name == "tests.rs" || name.ends_with("_tests.rs") && name != "world_tests.rs";
    !cases && parts.all(|dir| dir != "tests")
}

static SOURCES: LazyLock<Vec<Source>> = LazyLock::new(|| {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = Vec::new();
    sources(&src, &src.join("oracle"), &mut found);
    sources(&src, &src.join("net"), &mut found);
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
    let raises = |name: &str| {
        let name = Err(name.to_owned());
        let mut sources = SOURCES.iter();
        sources.any(|source| source.path.starts_with(histories) && source.raised.contains(&name))
    };
    writes(histories, text)
        || text == COMPLETE_MISREAD && raises("COMPLETE_MISREAD")
        || text == PREFIX_MISREAD && raises("PREFIX_MISREAD")
}

#[test]
fn every_cataloged_rule_is_raised() {
    let mut raised = Texts::new();
    for source in &*SOURCES {
        for argument in &source.raised {
            let name = match argument {
                Ok(text) => {
                    raised.insert(text.clone());
                    continue;
                }
                Err(name) => name,
            };
            let all = SOURCES.iter().filter_map(|other| other.constants.get(name));
            let found: Texts = match source.constants.get(name) {
                Some(own) => own.clone(),
                None => all.flatten().cloned().collect(),
            };
            assert!(
                !found.is_empty(),
                "{}: `rule!` reads {name}, which holds no literal",
                source.path
            );
            raised.extend(found);
        }
    }
    let unraised: Vec<&str> = texts().filter(|text| !raised.contains(*text)).collect();
    assert!(unraised.is_empty(), "{unraised:#?}");
    let distinct: BTreeSet<&str> = texts().collect();
    assert_eq!(distinct.len(), texts().count(), "a text is cataloged twice");
}

#[test]
fn a_check_outside_the_tests_takes_its_rule_from_the_macro() {
    assert!(std::panic::catch_unwind(|| cataloged("a rule no catalog holds")).is_err());
    let makers = ["oracle/verdict.rs", "net/world_tests/narrate/rules.rs"];
    for source in &*SOURCES {
        let maker = makers.contains(&source.path.as_str());
        assert!(
            maker || source.unchecked.is_empty(),
            "{}: {:?}",
            source.path,
            source.unchecked
        );
    }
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
