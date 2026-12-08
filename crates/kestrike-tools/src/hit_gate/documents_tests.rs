//! Each expected value is the script's at the base under Python 3.9.25 (`python3 -I`) for a file the case
//! writes with the same text: the manifest's digest, the catalog's ids, or the refusal's sentence with
//! `{p}` for the file's path. Where the script raises an error of another class on a catalog, the row
//! holds a fault and the library's sentence; where the manifest check words a sentence for such an
//! error, the row holds a refusal with that sentence. For a parse error and a failed open, the two
//! sentences share a prefix: after
//! `is not JSON: ` the library gives the reader's reason and byte offset, where the script writes the
//! interpreter's text of the decoding error; after `is unreadable: ` the library gives the system's text
//! of the error, where the script writes the interpreter's, `[Errno N] <text>: '<path>'`. Such a row
//! holds the library's sentence. Where a row holds the library's own sentence for another refusal, its
//! comment gives
//! the script's. The committed manifest and catalog are compared with the files read in place.

use std::fs;
use std::path::{Path, PathBuf};

use std::cell::Cell;

use super::{obligation_ids, parse, read_document, read_document_with};
use crate::hit_gate::Form;
use crate::hit_gate::test_support::{self, plain_scratch, top};
use crate::hit_gate::{Kind, MANIFEST, OBLIGATIONS, Refusal};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python::{hexdigest, repr};
use crate::text::Text;

fn written(scratch: &Scratch, name: &str, text: &str) -> PathBuf {
    let path = scratch.0.join(name);
    fs::write(&path, text).expect("the file is written");
    path
}

fn shown(path: &Path, sentence: &str) -> String {
    sentence.replace("{p}", &path.display().to_string())
}

fn value(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

/// The committed manifest reads as the document its bytes parse to, named by the SHA-256 of those bytes.
#[test]
fn the_committed_manifest_is_named_by_the_digest_of_its_bytes() {
    let path = top().join(MANIFEST);
    let data = fs::read(&path).expect("the manifest reads");
    let (document, digest) =
        read_document(&path, Form::Text).expect("the committed manifest passes");
    assert_eq!(digest, hexdigest(&data));
    assert_eq!(
        document,
        value(std::str::from_utf8(&data).expect("the manifest is UTF-8"))
    );
}

/// Each refusal of the read, of the parse and of the check fires alone, and the check's sentence passes
/// through unchanged. A manifest behind a byte order mark is named by the digest of all its bytes. The second
/// row is a manifest on which the hardware lane raises a `TypeError`, where the check refuses with its own
/// sentence.
#[test]
fn a_manifest_is_refused_by_its_read_its_parse_or_its_check() {
    let scratch = plain_scratch("hit-gate-documents");
    #[rustfmt::skip]
    let rows: [(&str, Result<&str, &str>); 7] = [
        (r#"{"version": 1, "platforms": {}, "profiles": {}}"#,
            Ok("62d13ed1ebb94082ae591051a91b24d439174d9084f23fe1979cf23a778aa1a4")),
        (r#"{"version": 1, "platforms": {"a": 1}, "profiles": {}}"#,
            Err("malformed hardware manifest: platform a: an integer stands where items are read")),
        (r#"{"version": 1}"#, Err("malformed hardware manifest: top-level keys")),
        ("[]", Err("malformed hardware manifest: top-level keys")),
        (r#"{"version": 1, "platforms": [], "profiles": {}}"#,
            Err("malformed hardware manifest: platforms and profiles must be objects")),
        (r#"{"version": 1, "platforms": {}, "profiles": {"p": []}}"#, Err("malformed hardware manifest: profile p")),
        ("{", Err("manifest {p} is not JSON: expected a key at byte 1")),
    ];
    for (text, expected) in rows {
        let path = written(&scratch, "manifest.json", text);
        let found = read_document(&path, Form::Text).map(|(_, digest)| digest);
        let expected = expected
            .map(str::to_owned)
            .map_err(|sentence| Refusal::refused(shown(&path, sentence).into()));
        assert_eq!(found, expected, "read_document of {text}");
    }
    let marked = scratch.0.join("marked.json");
    fs::write(
        &marked,
        [b"\xef\xbb\xbf".as_slice(), rows[0].0.as_bytes()].concat(),
    )
    .expect("the file is written");
    assert_eq!(
        read_document(&marked, Form::Text).map(|(_, digest)| digest),
        Ok("b3fa9021b451ee09db45ed32390dad5f767ae15f0ba7ee78aba402ae7af53752".to_owned()),
        "the digest names the bytes read, the byte order mark the parse drops included"
    );
    let unassigned = written(
        &scratch,
        "unassigned.json",
        r#"{"version": 1, "platforms": {"h\u0378st": {"machine": "x86_64", "supported": false, "owner": "platform owner"}}, "profiles": {}}"#,
    );
    assert_eq!(
        read_document(&unassigned, Form::Text).map(|(_, digest)| digest),
        Err(Refusal::refused(Text::from(
            "malformed hardware manifest: platform name 'h\u{378}st' is not an episode name of letters, \
             digits, '.', '_' and '-' starting with a letter or digit, which a CI episode needs"
        ))),
        "the check's sentence holds U+0378 as itself, where the script writes the six characters `\\u0378`"
    );
    let absent = scratch.0.join("absent.json");
    assert_eq!(
        read_document(&absent, Form::Text).map(|(_, digest)| digest),
        Err(Refusal::refused(
            shown(
                &absent,
                "manifest '{p}' is unreadable: No such file or directory"
            )
            .into()
        )),
        "the script writes `[Errno 2] No such file or directory: '{{p}}'` after `is unreadable: `"
    );
}

/// The ids a catalog's text gives, each as its repr in the catalog's order, or the refusal: a refusal of
/// the parse, and a fault with the library's sentence where the script raises.
type CatalogRow<'a> = (&'a str, Result<&'a [&'a str], (Kind, &'a str)>);

/// `records` is iterated whatever its kind, so an empty array, object or string gives the empty set, and
/// an object or a string with members reaches a record that is no object. The two lines of the script's
/// errors that each row stands for: a `TypeError` for a document, a `records` or a record of a kind its
/// line cannot read and for an id that is no set member, and a `KeyError` for an absent key.
#[test]
fn a_catalog_gives_the_set_of_its_record_ids_or_a_fault() {
    let scratch = plain_scratch("hit-gate-documents");
    let fault = |sentence| Err((Kind::Fault, sentence));
    #[rustfmt::skip]
    let rows: [CatalogRow<'_>; 24] = [
        (r#"{"records": [{"id": "a", "x": 1}, {"id": "b"}]}"#, Ok(&["'a'", "'b'"])),
        (r#"{"records": [{"id": 1}, {"id": 1.0}, {"id": true}, {"id": "1"}, {"id": null}]}"#, Ok(&["1", "'1'", "None"])),
        (r#"{"records": [{"id": NaN}, {"id": NaN}]}"#, Ok(&["nan"])),
        (r#"{"records": []}"#, Ok(&[])),
        (r#"{"records": {}}"#, Ok(&[])),
        (r#"{"records": ""}"#, Ok(&[])),
        (r#"{"records": {"a": 1}}"#, fault("catalog {p} holds record 0 of type str, where an object with an id is read")),
        (r#"{"records": "ab"}"#, fault("catalog {p} holds record 0 of type str, where an object with an id is read")),
        (r#"{"records": 1}"#, fault("catalog {p} holds records of type int, which holds no items")),
        (r#"{"records": true}"#, fault("catalog {p} holds records of type bool, which holds no items")),
        (r#"{"records": null}"#, fault("catalog {p} holds records of type NoneType, which holds no items")),
        ("[]", fault("catalog {p} is of type list, where an object with records is read")),
        (r#""x""#, fault("catalog {p} is of type str, where an object with records is read")),
        ("1", fault("catalog {p} is of type int, where an object with records is read")),
        ("{}", fault("catalog {p} holds no records")),
        (r#"{"records": [1]}"#, fault("catalog {p} holds record 0 of type int, where an object with an id is read")),
        (r#"{"records": [[]]}"#, fault("catalog {p} holds record 0 of type list, where an object with an id is read")),
        (r#"{"records": [{}]}"#, fault("catalog {p} holds record 0 without an id")),
        (r#"{"records": [{"id": "a"}, {}]}"#, fault("catalog {p} holds record 1 without an id")),
        (r#"{"records": [{"id": []}]}"#, fault("catalog {p} holds record 0 whose id is of type list, which is no set member")),
        (r#"{"records": [{"id": {}}]}"#, fault("catalog {p} holds record 0 whose id is of type dict, which is no set member")),
        (r#"{"records": [{"id": "a"}, 1]}"#, fault("catalog {p} holds record 1 of type int, where an object with an id is read")),
        (r#"{"records": [{"id": "a"}, {"id": []}]}"#, fault("catalog {p} holds record 1 whose id is of type list, which is no set member")),
        ("nope", Err((Kind::Refused, "catalog {p} is not JSON: expected a value at byte 0"))),
    ];
    for (text, expected) in rows {
        let path = written(&scratch, "catalog.json", text);
        let found = obligation_ids(&path, Form::Text)
            .map(|ids| ids.iter().map(repr).collect::<Vec<_>>())
            .map_err(|refusal| (refusal.kind(), refusal.to_string()));
        let expected = expected
            .map(|ids| ids.iter().map(|id| (*id).to_owned()).collect())
            .map_err(|(kind, sentence)| (kind, shown(&path, sentence)));
        assert_eq!(found, expected, "obligation_ids of {text}");
    }
    let absent = scratch.0.join("absent.json");
    assert_eq!(
        obligation_ids(&absent, Form::Text)
            .map(|ids| ids.len())
            .map_err(|refusal| (refusal.kind(), refusal.to_string())),
        Err((
            Kind::Refused,
            shown(
                &absent,
                "catalog '{p}' is unreadable: No such file or directory"
            )
        )),
    );
}

/// Membership is a set's: `1`, `1.0` and `true` are one member and `"1"` another, a NaN read from another
/// document is a member of a set that holds a NaN, and an array is no set member.
#[test]
fn the_ids_answer_membership_as_a_set_of_decoded_values() {
    let scratch = Scratch::new("hit-gate-documents");
    let mixed = written(
        &scratch,
        "mixed.json",
        r#"{"records": [{"id": 1}, {"id": "1"}, {"id": null}]}"#,
    );
    let ids = obligation_ids(&mixed, Form::Text).expect("the catalog gives its ids");
    for (text, member) in [
        ("true", true),
        ("1.0", true),
        ("\"1\"", true),
        ("null", true),
        ("2", false),
        ("false", false),
        ("\"a\"", false),
        ("NaN", false),
    ] {
        assert_eq!(ids.contains(&value(text)), Ok(member), "{text} in ids");
    }
    for (text, kind) in [("[]", "list"), ("{}", "dict")] {
        let refused = ids
            .contains(&value(text))
            .expect_err("a container is no member");
        assert_eq!(refused.kind(), Kind::Fault);
        assert_eq!(
            refused.to_string(),
            format!("a value of type {kind} is looked up among the obligation ids")
        );
    }
    let nan = written(
        &scratch,
        "nan.json",
        r#"{"records": [{"id": NaN}, {"id": NaN}]}"#,
    );
    let ids = obligation_ids(&nan, Form::Text).expect("the catalog gives its ids");
    assert_eq!(ids.len(), 1);
    assert_eq!(ids.contains(&value("NaN")), Ok(true));
    assert_eq!(ids.contains(&value("1.5")), Ok(false));
    let float = written(&scratch, "float.json", r#"{"records": [{"id": 1.5}]}"#);
    let ids = obligation_ids(&float, Form::Text).expect("the catalog gives its ids");
    assert_eq!(ids.contains(&value("NaN")), Ok(false));
    assert_eq!(ids.contains(&value("1.5")), Ok(true));
}

/// The committed catalog's ids are the ids a plain walk of the file read in place finds.
#[test]
fn the_committed_catalog_gives_each_id_its_records_hold() {
    let path = top().join(OBLIGATIONS);
    let data = fs::read(&path).expect("the catalog reads");
    let document = value(std::str::from_utf8(&data).expect("the catalog is UTF-8"));
    let Value::Object(top) = &document else {
        panic!("the catalog is an object");
    };
    let Some(Value::Array(records)) = top.get("records") else {
        panic!("the catalog holds an array of records");
    };
    let mut walked: Vec<&Value> = Vec::new();
    for record in records {
        let Value::Object(record) = record else {
            panic!("a record is an object");
        };
        let id = record.get("id").expect("a record holds an id");
        assert!(matches!(id, Value::String(_)), "an id is a string");
        if !walked.contains(&id) {
            walked.push(id);
        }
    }
    let ids = test_support::ids();
    assert_eq!(ids.len(), walked.len());
    assert_eq!(ids.iter().collect::<Vec<_>>(), walked);
}

#[test]
fn the_documents_read_their_path_in_the_callers_form() {
    let scratch = plain_scratch("hit-gate-documents");
    written(&scratch, "c.json", r#"{"records": [{"id": "a"}]}"#);
    written(&scratch, "bad.json", "nope");
    written(
        &scratch,
        "m.json",
        r#"{"version": 1, "platforms": {}, "profiles": {}}"#,
    );
    let top = scratch.0.display().to_string();
    let slashed = PathBuf::from(format!("{top}/c.json/"));
    assert_eq!(
        obligation_ids(&slashed, Form::Text)
            .map_err(|refusal| (refusal.kind(), refusal.to_string()))
            .map(|ids| ids.len()),
        Err((
            Kind::Refused,
            format!("catalog '{top}/c.json/' is unreadable: Not a directory")
        ))
    );
    let manifest = PathBuf::from(format!("{top}/m.json/"));
    assert_eq!(
        read_document(&manifest, Form::Path).map(|(_, digest)| digest),
        Ok("62d13ed1ebb94082ae591051a91b24d439174d9084f23fe1979cf23a778aa1a4".to_owned())
    );
    assert_eq!(
        read_document(&manifest, Form::Text).map(|(_, digest)| digest),
        Err(Refusal::refused(Text::from(format!(
            "manifest '{top}/m.json/' is unreadable: Not a directory"
        )))),
        "the script writes `[Errno 20] Not a directory: '{{top}}/m.json/'` after `is unreadable: `"
    );
    let ids = obligation_ids(&slashed, Form::Path).expect("the path object names the file");
    assert_eq!(ids.iter().map(repr).collect::<Vec<_>>(), ["'a'"]);
    let doubled = PathBuf::from(format!("{top}//bad.json"));
    assert_eq!(
        obligation_ids(&doubled, Form::Path)
            .map_err(|refusal| (refusal.kind(), refusal.to_string()))
            .map(|ids| ids.len()),
        Err((
            Kind::Refused,
            format!("catalog {top}/bad.json is not JSON: expected a value at byte 0")
        ))
    );
    assert_eq!(
        read_document(&doubled, Form::Path)
            .map(|(_, digest)| digest)
            .map_err(|refusal| (refusal.kind(), refusal.to_string())),
        Err((
            Kind::Refused,
            format!("manifest {top}/bad.json is not JSON: expected a value at byte 0")
        ))
    );
}

/// The manifest is loaded once, and its document, its digest and its check are of the bytes of that
/// load: a load that puts another manifest at the path once it has taken the first one's bytes gives
/// the first one's document and digest, whether the other passes the check or fails it. The control arm
/// reads the manifest then at the path and gets that one's own document and digest, or the check's
/// refusal of it.
#[test]
fn the_manifest_is_parsed_and_named_from_one_load() {
    let first = r#"{"version": 1, "platforms": {}, "profiles": {}}"#;
    let passing = r#"{"version": 1, "profiles": {}, "platforms": {}}"#;
    let failing = r#"{"version": 1}"#;
    for (second, refusal) in [
        (passing, None),
        (failing, Some("malformed hardware manifest: top-level keys")),
    ] {
        let scratch = Scratch::new("hit-gate-documents");
        let path = written(&scratch, "m.json", first);
        let loads = Cell::new(0);
        let load = |at: &Path, form: Form| {
            loads.set(loads.get() + 1);
            let data = fs::read(at).expect("the manifest reads");
            fs::write(at, second).expect("another manifest stands at the path");
            assert_eq!(form, Form::Text);
            Ok(data)
        };
        let (document, digest) =
            read_document_with(&path, Form::Text, parse, &load).expect("the first manifest passes");
        assert_eq!(loads.get(), 1);
        assert_eq!(
            digest,
            "62d13ed1ebb94082ae591051a91b24d439174d9084f23fe1979cf23a778aa1a4"
        );
        assert_eq!(document, value(first));
        let fresh = read_document(&path, Form::Text);
        match refusal {
            None => {
                let (document, digest) = fresh.expect("the second manifest passes");
                assert_eq!(digest, hexdigest(second.as_bytes()));
                assert_ne!(digest, hexdigest(first.as_bytes()));
                assert_eq!(document, value(second));
            }
            Some(sentence) => assert_eq!(
                fresh.map(|(_, digest)| digest),
                Err(Refusal::refused(Text::from(sentence)))
            ),
        }
    }
}
