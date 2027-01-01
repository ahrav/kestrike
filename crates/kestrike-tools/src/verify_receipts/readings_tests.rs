//! The rules of [`super`]: over a repository whose base holds a registry and whose working tree changes one digest, and
//! over a tree whose one theorem is another than the one whose digest the inventory records.

use std::fs;

use super::{judgment, theorems};
use crate::measurement_frame::tracked_tree::{commit, environ, repository};

const WAS: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const NOW: &str = "2222222222222222222222222222222222222222222222222222222222222222";

/// Each registry, with its text over the members of its one entry and that entry's name in a refusal.
const REGISTRIES: [(&str, [&str; 2], &str); 2] = [
    (
        "verification/models/definitions.json",
        [r#"{"tla/A.tla": {"Step": {"#, "}}}"],
        "tla/A.tla Step",
    ),
    (
        "verification/verus/inventory.json",
        [
            r#"{"sources": {}, "rows": [], "theorems": {"owners::claim": {"#,
            "}}}",
        ],
        "theorems owners::claim",
    ),
];

/// A digest that changed asks for a reading whose `was` is the digest at the base: one with no reading and one that
/// names another digest are refused, in either registry. The same digest, a first one and the whole reading pass.
#[test]
fn a_digest_that_differs_from_the_base_s_names_the_reading_of_that_change() {
    let digest = |digest: &str| format!(r#""digest": "{digest}""#);
    let read = |was: &str| {
        let digest = digest(NOW);
        format!(
            r#"{digest}, "reader": "r", "read": "2027-01-01", "says": "The same.", "was": "{was}""#
        )
    };
    for (path, [ahead, behind], name) in REGISTRIES {
        let written = |members: &str| [ahead, members, behind].concat();
        let scratch = repository("readings", &[(path, written(&digest(WAS)).as_bytes())]);
        let lay = |members: &str| {
            fs::write(scratch.0.join(path), written(members)).expect("the registry is written");
        };
        let said = |members: &str, base: &str| {
            lay(members);
            let refusals = judgment(&scratch.0, &environ(), base).expect("both sides are read");
            let said = refusals
                .iter()
                .map(|refusal| format!("{}: {}", refusal.code, refusal.reason));
            said.collect::<Vec<_>>()
        };
        let base = commit(&scratch.0, "base");
        let unread = [format!(
            "reading-missing: {path}: {name}: the digest is another than the base's, and the entry names no reading \
             of that change: a reader, the day, what he says and the base's digest as the one that was"
        )];
        assert_eq!(said(&digest(WAS), &base), [""; 0], "{path}");
        assert_eq!(said(&digest(NOW), &base), unread, "{path}");
        assert_eq!(said(&read(NOW), &base), unread, "{path}");
        assert_eq!(said(&read(WAS), &base), [""; 0], "{path}");
        let words =
            |words: &str, rest: &str| format!(r#"{}, "words": "{words}"{rest}"#, digest(WAS));
        let reading = r#", "reader": "r", "read": "2027-01-01", "says": "It holds.""#;
        lay(&words(WAS, reading));
        let read = commit(&scratch.0, "a first reading");
        let kept = [format!(
            "reading-missing: {path}: {name}: the words that cite the text are others than the base's, and the \
             entry keeps the reading of the base's words"
        )];
        assert_eq!(said(&words(NOW, reading), &read), kept, "{path}");
        assert_eq!(said(&words(NOW, ""), &read), [""; 0], "{path}");
        let again = reading.replace("2027-01-01", "2027-01-02");
        assert_eq!(said(&words(NOW, &again), &read), [""; 0], "{path}");
        lay("");
        let first = commit(&scratch.0, "no digest");
        assert_eq!(said(&digest(NOW), &first), [""; 0], "{path}: a first one");
    }
}

/// A catalog that holds a record of the verifier's lane takes the theorems' digests into its admission.
#[test]
fn an_admission_refuses_a_theorem_whose_statement_moved() {
    let declaration = r#"{"verus": {"install": "i", "version": "v", "commit": "c", "toolchain": "t", "platform": "p", "z3": "z"}, "command": ["verus", "--no-cheating", "src/lib.rs"], "verified": 1, "sources": [], "tests": {"owners::claim": "s"}}"#;
    let (inventory, [ahead, behind], _) = REGISTRIES[1];
    // The SHA-256 of `"s"`, the JSON text of the sentence above.
    let words = "0f4657778ae14ff7aeeb2c2190ede79099aa9c4e8a9e54829462f0e92af659e5";
    let recorded = format!(r#"{ahead}"digest": "{WAS}", "words": "{words}"{behind}"#);
    let files: [(&str, &[u8]); 4] = [
        ("verification/verus/expected.json", declaration.as_bytes()),
        (inventory, recorded.as_bytes()),
        ("verification/verus/src/lib.rs", b"pub mod owners;\n"),
        ("verification/verus/src/owners.rs", b"fn claim() {}\n"),
    ];
    let scratch = repository("theorems", &files);
    let said = |job: &str| {
        let catalog = format!(r#"{{"records": [{{"id": "r", "job": "{job}"}}]}}"#);
        let catalog = crate::json::parse(&catalog).expect("the catalog parses");
        let refusals = theorems(&scratch.0, &catalog).expect("the sources are read");
        let said = refusals
            .iter()
            .map(|refusal| format!("{}: {}", refusal.code, refusal.reason));
        said.collect::<Vec<_>>()
    };
    assert_eq!(said("loom"), [""; 0]);
    let [refusal] = &said("verus")[..] else {
        panic!("one theorem moved");
    };
    let named = format!("theorem-digest: {inventory}: theorem owners::claim: its text, or one ");
    assert!(refusal.starts_with(&named), "{refusal}");
}
