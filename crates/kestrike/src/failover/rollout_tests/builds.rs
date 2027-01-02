//! Cases of a build's entry and of a table's origin: each item's `pk` and `val` as bytes written out here,
//! the entry of this build held to the text `format-set` prints, and each refusal of the two decoders by its
//! exact error.

use crate::failover::rollout::builds::{Entry, Key, ORIGIN, Origin, RECONCILER, Refusal};
use crate::failover::rollout::print::{RowRefusal, entries};
use crate::failover::rollout::{Family, FormatSet};
use crate::failover::standbys::Zone;
use crate::version::set_text;

/// The `pk` of the reconciler in zone 7 whose executable's digest is the bytes 0 to 31 in order.
const PK: &str =
    "build#7#reconciler#000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

/// The head of the value under [`PK`] for a build that recorded [`REVISION`], and the form line and digest
/// line of its set.
const HEAD: &str = "\
build-entry=1
kind=reconciler
zone=7
revision=0123456789abcdef0123456789abcdef01234567
format-set=1
executable-sha256=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f
";

fn digest() -> [u8; 32] {
    std::array::from_fn(|at| u8::try_from(at).unwrap())
}

fn key() -> Key {
    Key::new(Zone(7), RECONCILER, digest()).unwrap()
}

/// A value under [`PK`]: [`HEAD`] and `rows` behind it.
fn value(rows: &str) -> Vec<u8> {
    format!("{HEAD}{rows}").into_bytes()
}

/// [`HEAD`] with `line` at the 1-based line `number`, and one row behind it.
fn with_line(number: usize, line: &str) -> Vec<u8> {
    let mut lines: Vec<&str> = HEAD.lines().collect();
    lines[number - 1] = line;
    lines.push("family=Census reads=1-1 writes=1-1");
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    text.into_bytes()
}

/// The entry of this build is the key and the value written out here: the four lines of the head, then the
/// text that `format-set` prints for the digest, whole and with nothing behind it. The value decodes to the
/// same entry, and its set reads as one entry of a file of sets with a row for each family this build
/// declares. A codec that left the set's form line or digest line out, wrote the revision elsewhere or
/// changed a row would differ from the text here.
#[test]
fn this_build_s_entry_is_the_head_written_here_and_the_set_that_format_set_prints_and_reads_back() {
    let entry = Entry::declared(key(), Some(REVISION));
    assert_eq!(entry.key().to_string(), PK);
    let printed = set_text(&digest());
    let (head, _) = HEAD.split_at(HEAD.find("format-set=1").unwrap());
    assert!(printed.starts_with(&HEAD[head.len()..]), "{printed}");
    let value = entry.encode();
    assert_eq!(
        String::from_utf8(value.clone()).unwrap(),
        format!("{head}{printed}")
    );
    assert_eq!(Entry::decode(PK, &value), Ok(entry.clone()));
    assert_eq!(entry.revision(), Some(REVISION));
    let sets = entries(entry.set()).unwrap();
    let set = FormatSet::current();
    let rows: Vec<_> = (Family::ALL.iter())
        .map(|family| (format!("{family:?}"), set.versions(*family)))
        .collect();
    assert_eq!(sets.len(), 1);
    assert_eq!((sets[0].digest, &sets[0].rows), (digest(), &rows));
    let unrecorded = Entry::declared(key(), None);
    let text = String::from_utf8(unrecorded.encode()).unwrap();
    assert!(
        text.starts_with(
            "build-entry=1\nkind=reconciler\nzone=7\nrevision=unrecorded\nformat-set=1\n"
        ),
        "{text}"
    );
    assert_eq!(
        Entry::decode(PK, text.as_bytes()).map(|entry| entry.revision().map(str::to_owned)),
        Ok(None)
    );
}

/// An entry of another build decodes whatever families its set holds: one row, a family beyond this build's
/// 26, or no row at all. The decoder returns the set's bytes as the value holds them, and encoding the
/// decoded entry gives the value back. A decoder that held a set to this build's families would refuse the
/// entry of each build that declares another one.
#[test]
fn an_entry_of_a_build_with_other_families_decodes_and_encodes_to_the_bytes_it_was_read_from() {
    for rows in [
        "family=Census reads=1-1 writes=1-1\n",
        "family=Census reads=1-1 writes=1-1\nfamily=Later9 reads=3-4 writes=4-4\n",
        "",
    ] {
        let value = value(rows);
        let entry = Entry::decode(PK, &value).unwrap();
        assert_eq!(entry.key(), &key(), "{rows:?}");
        let set = &HEAD[HEAD.find("format-set=1").unwrap()..];
        assert_eq!(entry.set(), format!("{set}{rows}"), "{rows:?}");
        assert_eq!(entry.encode(), value, "{rows:?}");
    }
}

/// Two builds whose executables differ have two keys, and so have one executable as two kinds of program or
/// in two zones: the key holds all three. Each text of another form is no key of an entry: the origin's,
/// a zone with a leading zero or beyond 65535, a kind that is empty, holds an uppercase letter or is 33
/// characters long, a digest of 63 digits or with an uppercase digit, and a fourth part.
#[test]
fn a_key_holds_the_zone_the_kind_and_the_digest_and_a_text_of_another_form_is_no_key() {
    let mut other = digest();
    other[31] ^= 1;
    let keys = [
        key(),
        Key::new(Zone(7), RECONCILER, other).unwrap(),
        Key::new(Zone(7), "owner", digest()).unwrap(),
        Key::new(Zone(8), RECONCILER, digest()).unwrap(),
    ];
    let texts = keys.each_ref().map(Key::to_string);
    let digits = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    assert_eq!(
        texts,
        [
            PK.to_owned(),
            format!("build#7#reconciler#{}e", &digits[..63]),
            format!("build#7#owner#{digits}"),
            format!("build#8#reconciler#{digits}"),
        ]
    );
    for (key, text) in keys.iter().zip(&texts) {
        assert_eq!(Key::read(text).as_ref(), Some(key), "{text}");
    }
    assert_eq!(
        (keys[0].zone(), keys[0].kind(), keys[0].digest()),
        (Zone(7), "reconciler", &digest())
    );
    let long = "k".repeat(33);
    for text in [
        ORIGIN.to_owned(),
        format!("build#07#reconciler#{digits}"),
        format!("build#65536#reconciler#{digits}"),
        format!("build#7##{digits}"),
        format!("build#7#Reconciler#{digits}"),
        format!("build#7#{long}#{digits}"),
        format!("build#7#reconciler#{}", &digits[..63]),
        format!("build#7#reconciler#{}", digits.to_uppercase()),
        format!("build#7#reconciler#{digits}#"),
        format!("shard#7#reconciler#{digits}"),
    ] {
        assert_eq!(Key::read(&text), None, "{text}");
        assert_eq!(
            Entry::decode(&text, &value("")),
            Err(Refusal::Key),
            "{text}"
        );
    }
    assert_eq!(Key::new(Zone(7), "", digest()), None);
    assert_eq!(Key::new(Zone(7), &long, digest()), None);
    assert!(Key::new(Zone(7), &long[..32], digest()).is_some());
}

/// The decoder names the first check a value fails: a first line that is not this form's, in a value of
/// another form number and in one that is no text, reads as a form this build does not know; each line of
/// the head by its number; a set that ends without its line feed by the line that lacks it; a line of the
/// set that `entries` refuses by its line of the value; two sets by their count; and a value that names
/// another kind, zone or digest than its key.
#[test]
fn the_decoder_refuses_a_value_by_its_form_its_line_its_set_and_the_names_of_its_key() {
    let row = "family=Census reads=1-1 writes=1-1";
    let other =
        "executable-sha256=ff0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let table: [(Vec<u8>, Refusal); 18] = [
        (with_line(1, "build-entry=2"), Refusal::Form),
        (with_line(1, "build-origin=1"), Refusal::Form),
        (b"build-entry=1".to_vec(), Refusal::Form),
        (vec![0xff, b'\n'], Refusal::Form),
        (Vec::new(), Refusal::Form),
        (with_line(2, "kind=Reconciler"), Refusal::Line(2)),
        (with_line(2, "zone=7"), Refusal::Line(2)),
        (with_line(3, "zone=07"), Refusal::Line(3)),
        (with_line(3, "zone=65536"), Refusal::Line(3)),
        (with_line(4, "revision="), Refusal::Line(4)),
        (
            with_line(4, "revision=0123456789ABCDEF0123456789abcdef01234567"),
            Refusal::Line(4),
        ),
        (
            b"build-entry=1\nkind=reconciler\nzone=7\n".to_vec(),
            Refusal::Line(4),
        ),
        (value(row), Refusal::Line(7)),
        (
            value(&format!("{row}\nfamily=Census reads=2-1 writes=1-1\n")),
            Refusal::Set(RowRefusal::Range(8)),
        ),
        (
            value(&format!("{row}\nbehind the last row\n")),
            Refusal::Set(RowRefusal::Line(8)),
        ),
        (
            value(&format!("{row}\nformat-set=1\n{other}\n")),
            Refusal::Sets(2),
        ),
        (with_line(6, other), Refusal::Names),
        (with_line(3, "zone=8"), Refusal::Names),
    ];
    for (value, refusal) in table {
        let shown = String::from_utf8_lossy(&value).into_owned();
        assert_eq!(Entry::decode(PK, &value), Err(refusal), "{shown}");
    }
    assert_eq!(
        Entry::decode(PK, &with_line(2, "kind=owner")),
        Err(Refusal::Names)
    );
    let head = "build-entry=1\nkind=reconciler\nzone=7\nrevision=unrecorded\n";
    assert_eq!(Entry::decode(PK, head.as_bytes()), Err(Refusal::Line(5)));
    assert_eq!(
        Entry::decode(PK, &with_line(5, "format-set=2")),
        Err(Refusal::Set(RowRefusal::Line(5)))
    );
}

/// The origin is the item `build#origin` with the two lines written out here, and it reads back as the
/// TableId it states. A value of another first line is of a form this build does not know; a second line
/// that states no TableId, in uppercase, without its hyphens or without its line feed, is refused as line 2,
/// and a byte behind it as line 3.
#[test]
fn the_origin_is_the_two_lines_written_here_and_each_other_value_is_refused_by_its_form_or_its_line()
 {
    const TABLE: &str = "01234567-89ab-cdef-1032-547698badcfe";
    assert_eq!(ORIGIN, "build#origin");
    let origin = Origin::new(TABLE).unwrap();
    assert_eq!(
        origin.encode(),
        b"build-origin=1\ntable-id=01234567-89ab-cdef-1032-547698badcfe\n"
    );
    assert_eq!(Origin::decode(&origin.encode()), Ok(origin.clone()));
    assert_eq!(origin.table_id(), TABLE);
    for id in [
        "01234567-89AB-cdef-1032-547698badcfe",
        "0123456789abcdef1032547698badcfe",
        "01234567-89ab-cdef-1032-547698badcf",
        "01234567-89ab-cdef-1032-547698badcfe0",
        "01234567089ab-cdef-1032-547698badcfe",
        "",
    ] {
        assert_eq!(Origin::new(id), None, "{id}");
        let value = format!("build-origin=1\ntable-id={id}\n");
        assert_eq!(
            Origin::decode(value.as_bytes()),
            Err(Refusal::Line(2)),
            "{id}"
        );
    }
    let table: [(&[u8], Refusal); 7] = [
        (
            b"build-origin=2\ntable-id=01234567-89ab-cdef-1032-547698badcfe\n",
            Refusal::Form,
        ),
        (b"build-entry=1\n", Refusal::Form),
        (b"build-origin=1", Refusal::Form),
        (b"", Refusal::Form),
        (b"\xff", Refusal::Form),
        (
            b"build-origin=1\ntable-id=01234567-89ab-cdef-1032-547698badcfe",
            Refusal::Line(2),
        ),
        (
            b"build-origin=1\ntable-id=01234567-89ab-cdef-1032-547698badcfe\n\n",
            Refusal::Line(3),
        ),
    ];
    for (value, refusal) in table {
        let shown = String::from_utf8_lossy(value).into_owned();
        assert_eq!(Origin::decode(value), Err(refusal), "{shown}");
    }
}
