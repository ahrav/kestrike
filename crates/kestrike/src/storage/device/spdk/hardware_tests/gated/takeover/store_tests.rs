//! Cases of the store's listings: where the disk's worker takes them, and how the three of a takeover are compared.

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::{Value, json};

use super::super::super::cell::exercise::record_name;
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::owner_tests::shape;
use super::desk::Armed;
use super::disk::{Kept, Recorder};
use super::disk_tests::{CONFLICT, Handle, LANDED, arms, asks, passed, served, turn, turned};
use super::form::Form;
use super::records::{Act, Pending};
use super::store::unchanged;
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::gate_fixture::own;
use crate::storage::owner_fixture::TestPlatform;

fn files(rows: &[(&str, char)]) -> Value {
    let row = |(name, digit): &(&str, char)| json!({"name": name, "sha256": digit.to_string().repeat(64)});
    json!(rows.iter().map(row).collect::<Vec<_>>())
}

/// The three listings agree only name by name and digest by digest. A changed digest, a file more and a file less are
/// each told, with the first name in the order of the names and the span in which it changed. A listing that was not read
/// whole, one that is absent and one of another form are none.
#[test]
fn three_listings_are_one_store_only_where_each_name_and_digest_agrees() {
    let whole = files(&[("page-1-0", 'a'), ("shard-1", 'b'), ("watermark", 'c')]);
    assert_eq!(unchanged(&whole, &whole, &whole), Ok(()));
    let none = files(&[]);
    assert_eq!(unchanged(&none, &none, &none), Ok(()));
    let spans = [
        "the pending record and the copy",
        "the copy and the stream's end",
    ];
    for (other, name) in [
        (
            files(&[("page-1-0", 'a'), ("shard-1", 'd'), ("watermark", 'c')]),
            "shard-1",
        ),
        (files(&[("page-1-0", 'a'), ("shard-1", 'b')]), "watermark"),
        (
            files(&[
                ("page-1-0", 'a'),
                ("shard-1", 'b'),
                ("spare", 'e'),
                ("watermark", 'c'),
            ]),
            "spare",
        ),
        (
            files(&[("page-1-0", 'e'), ("shard-1", 'e'), ("watermark", 'e')]),
            "page-1-0",
        ),
    ] {
        let told =
            spans.map(|span| Err(format!("the former's store changed between {span}: {name}")));
        assert_eq!(unchanged(&other, &whole, &whole), told[0]);
        assert_eq!(unchanged(&whole, &other, &other), told[0]);
        assert_eq!(unchanged(&whole, &whole, &other), told[1]);
    }
    let unread = [
        Value::Null,
        json!("whole"),
        json!([{"name": "shard-1"}]),
        json!([{"name": "shard-1", "sha256": "b", "bytes": 1}]),
    ];
    for unread in &unread {
        let why = |at: &str| Err(format!("{at} holds no whole listing of the store"));
        assert_eq!(unchanged(unread, &whole, &whole), why("the pending record"));
        assert_eq!(
            unchanged(&whole, unread, &whole),
            why("the successor's record")
        );
        let closing = "the record of the stream's end";
        assert_eq!(unchanged(&whole, &whole, unread), why(closing));
    }
}

/// The listing of the store of `setup` worked from its files, which hold the bytes `texts`.
fn laid(setup: &Setup, texts: &[(&str, &str)]) -> Value {
    let dir = setup.state.join(crate::soak::STORE_DIR);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let row = |(name, text): &(&str, &str)| {
        std::fs::write(dir.join(name), text).unwrap();
        json!({"name": name, "sha256": sha256_of(text.as_bytes())})
    };
    json!(texts.iter().map(row).collect::<Vec<_>>())
}

fn stream(setup: &Setup) -> (String, Value) {
    let text = state::read(&setup.state, &record_name("pending", 1)).unwrap();
    let text = text.expect("the stream's record");
    let value = serde_json::from_str(&text).unwrap();
    (text, value)
}

/// `ABC` and `LONG_SHA256` are reference digests for the standard's `abc` and 56-byte test messages, respectively.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const LONG: &str = "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
const LONG_SHA256: &str = "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1";

/// On a made mark the stream's record states the store as it stands ahead of each publication: at the answer to an ask,
/// at a further ask's, and at the first record of the stream's end, whose listing the later records of that end repeat,
/// the one behind a pick that unwound and the one of the hand-back. A store that does not read whole is null there and
/// holds up no record. In the form `self` no record has the member.
#[test]
fn the_stream_s_records_list_the_store_at_each_answer_and_once_at_the_stream_s_end() {
    for form in [Form::Foreign, Form::Refused, Form::Own] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let inner = Handle::default();
        let desk = served(Armed {
            form,
            ..arms(&setup, 200_000)
        });
        let mut disk = Recorder::new(inner.clone(), own(), desk, &arena, Kept::default());
        let ledger = setup.state.join("ledger");
        let states = |listing: &Value, read: &Value, ended: bool, what: &str| {
            let (text, record) = stream(&setup);
            assert_eq!(record["ended"].is_null(), !ended, "{form:?} {what}: {text}");
            let expected = form.made().then_some(listing);
            assert_eq!(record.get("store_files"), expected, "{form:?} {what}");
            let expected = form.made().then_some(read);
            assert_eq!(record.get("ledger"), expected, "{form:?} {what}");
            let record: Pending = serde_json::from_str(&text).unwrap();
            let whole = !form.made() || !(listing.is_null() || read.is_null());
            assert_eq!(
                record.clone().listed(form).is_ok(),
                whole,
                "{form:?} {what}"
            );
            let other = if form.made() {
                Form::Own
            } else {
                Form::Foreign
            };
            assert!(record.listed(other).is_err(), "{form:?} {what}");
        };
        let (short, long) = (
            json!({"bytes": 3, "sha256": ABC}),
            json!({"bytes": 56, "sha256": LONG_SHA256}),
        );
        let first = laid(&setup, &[("page-1-0", "a"), ("shard-1", "b")]);
        std::fs::write(&ledger, "abc").unwrap();
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        turned(&mut disk, 8);
        states(&first, &short, false, "the answer");
        std::fs::remove_dir_all(setup.state.join(crate::soak::STORE_DIR)).unwrap();
        std::fs::write(&ledger, LONG).unwrap();
        asks(&setup.state, 2, Act::Pending);
        turned(&mut disk, 8);
        states(&Value::Null, &long, false, "no store directory");
        let second = laid(&setup, &[("page-1-0", "a"), ("shard-1", "c")]);
        std::fs::remove_file(&ledger).unwrap();
        asks(&setup.state, 3, Act::Pending);
        turned(&mut disk, 8);
        states(&second, &Value::Null, false, "no ledger");
        std::fs::write(&ledger, "abc").unwrap();
        asks(&setup.state, 4, Act::Pending);
        turned(&mut disk, 8);
        states(&second, &short, false, "a further answer");
        let third = laid(&setup, &[("shard-1", "d")]);
        std::fs::write(&ledger, LONG).unwrap();
        let tokens = inner.own(0);
        inner.ends(tokens[0], CONFLICT);
        turned(&mut disk, 8);
        states(&third, &short, true, "the stream's end");
        laid(&setup, &[("shard-1", "e")]);
        std::fs::remove_file(&ledger).unwrap();
        inner.ends(tokens[1], LANDED);
        inner.0.borrow_mut().pick_unwinds = true;
        let pick = AssertUnwindSafe(|| turned(&mut disk, 8));
        assert!(catch_unwind(pick).is_err());
        turn(&disk.desk);
        states(&third, &short, true, "behind a pick that unwound");
        assert_eq!(stream(&setup).1["ended"]["outstanding"], 2);
        laid(&setup, &[("shard-1", "f")]);
        for token in &tokens[2..] {
            inner.ends(*token, LANDED);
        }
        drop(disk.returned());
        states(&third, &short, true, "behind the last terminal");
        assert_eq!(stream(&setup).1["ended"]["outstanding"], 0);
    }
}
