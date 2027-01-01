//! Cases of the store's listings: where the disk's worker takes them, and how the three of a takeover are compared.

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use serde_json::{Value, json};

use super::super::super::cell::commands::pinned;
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
/// whole, one that is absent and one of another form are none, and so is one whose names do not rise or whose digest is
/// cut short. A pending record's listing past its writer's bounds is none either: one byte more than half a record in its
/// rows, or 4,097 files. The successor's record has no such bound, so its listing is read and told as another store.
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
        json!([{"name": "shard-1", "sha256": "b"}]),
        files(&[("shard-1", 'b'), ("shard-1", 'b')]),
        files(&[("watermark", 'c'), ("shard-1", 'b')]),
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

    // A row of a name of 168 bytes takes 256 with its digest and its comma, and 2,048 of them are half a record.
    let wide = |count: usize, first: &str| {
        let mut names: Vec<_> = (1..count).map(|at| format!("{at:0>168}")).collect();
        names.insert(0, first.to_owned());
        let named: Vec<_> = names.iter().map(|name| (name.as_str(), 'a')).collect();
        files(&named)
    };
    let (half, past) = (wide(2048, &"0".repeat(168)), wide(2048, &"0".repeat(169)));
    let short = |count: usize| {
        let names: Vec<_> = (0..count).map(|at| format!("{at:0>4}")).collect();
        files(
            &names
                .iter()
                .map(|name| (name.as_str(), 'a'))
                .collect::<Vec<_>>(),
        )
    };
    for (inside, past) in [(half, past), (short(4096), short(4097))] {
        assert_eq!(unchanged(&inside, &inside, &inside), Ok(()));
        for (all, at) in [
            ([&past, &inside, &inside], "the pending record"),
            ([&inside, &inside, &past], "the record of the stream's end"),
        ] {
            let why = format!("{at} holds no whole listing of the store");
            assert_eq!(unchanged(all[0], all[1], all[2]), Err(why));
        }
        let told = unchanged(&inside, &past, &inside).unwrap_err();
        assert!(told.starts_with("the former's store changed"), "{told}");
    }
}

/// The listing of the store of `setup` worked from its files, which hold the bytes `texts`.
fn laid(setup: &Setup, texts: &[(&str, &str)]) -> Value {
    let dir = setup.state.join(crate::soak::STORE_DIR);
    emptied(&dir);
    std::fs::create_dir(&dir).unwrap();
    let row = |(name, text): &(&str, &str)| {
        std::fs::write(dir.join(name), text).unwrap();
        json!({"name": name, "sha256": sha256_of(text.as_bytes())})
    };
    json!(texts.iter().map(row).collect::<Vec<_>>())
}

/// Removes the store directory `dir` with its files, where it stands. It opens the directory with no link followed and
/// removes each file through that open directory.
///
/// # Panics
///
/// Where another entry than a directory stands at `dir`, a link to one among them, and where one of its entries is no
/// file.
fn emptied(dir: &Path) {
    let held = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir);
    let held = match held {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        held => held.expect("a directory of its own"),
    };
    for entry in std::fs::read_dir(pinned(&held)).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}

/// [`emptied`] leaves a directory that a link at the store's name leads to as it was, with its files.
#[test]
fn a_store_s_removal_follows_no_link_at_the_store_s_name() {
    let setup = owner_setup();
    let (beside, store) = (
        setup.state.join("beside"),
        setup.state.join(crate::soak::STORE_DIR),
    );
    std::fs::create_dir(&beside).unwrap();
    std::fs::write(beside.join("shard-1"), "b").unwrap();
    std::os::unix::fs::symlink(&beside, &store).unwrap();
    assert!(catch_unwind(|| emptied(&store)).is_err());
    assert_eq!(std::fs::read(beside.join("shard-1")).unwrap(), b"b");
    std::fs::remove_file(&store).unwrap();
    emptied(&store);
    std::fs::rename(&beside, &store).unwrap();
    emptied(&store);
    assert!(!store.exists());
}

fn stream(setup: &Setup) -> (String, Value) {
    let text = state::read(&setup.state, &record_name("pending", 1)).unwrap();
    let text = text.expect("the stream's record");
    let value = serde_json::from_str(&text).unwrap();
    (text, value)
}

/// A listing's rows take half of a record file at the most. 2,048 names of 168 bytes, each a row of 256 bytes with its
/// digest and its comma, are that half: the record states them, and with one file more, with a name one byte longer or
/// with one that takes an escape it states none and still reads. So a further ask gets the listing again once the store
/// is smaller.
#[test]
fn a_listing_past_half_a_record_is_none_and_leaves_a_record_that_a_further_ask_replaces() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let desk = served(Armed {
        form: Form::Foreign,
        ..arms(&setup, 0)
    });
    let mut disk = Recorder::new(Handle::default(), own(), desk, &arena, Kept::default());
    passed(&mut disk);
    let dir = setup.state.join(crate::soak::STORE_DIR);
    std::fs::create_dir(&dir).unwrap();
    let file = |at: usize| dir.join(format!("{at:0>168}"));
    (0..2049).for_each(|at| std::fs::write(file(at), "").unwrap());
    let mut listed = |ask: u64| {
        asks(&setup.state, ask, Act::Pending);
        turned(&mut disk, 8);
        let (text, record) = stream(&setup);
        assert_eq!(record["ask"], json!(ask));
        assert!(text.len() <= state::TEXT_LIMIT, "{} bytes", text.len());
        record["store_files"].as_array().map(Vec::len)
    };
    assert_eq!(listed(1), None);
    std::fs::remove_file(file(2048)).unwrap();
    let whole = file(0);
    let mut ask = 1;
    for name in ["a".repeat(169), format!("\"{}", "a".repeat(167))] {
        std::fs::rename(&whole, dir.join(&name)).unwrap();
        ask += 1;
        assert_eq!(listed(ask), None, "{name}");
        std::fs::rename(dir.join(&name), &whole).unwrap();
    }
    assert_eq!(listed(ask + 1), Some(2048));
    // The reader of the record holds a listing to the same bound. This state directory has no ledger to state.
    let (_, mut record) = stream(&setup);
    let states = |record: &Value| {
        let record: Pending = serde_json::from_value(record.clone()).unwrap();
        record.listed(Form::Foreign)
    };
    let what = |what: &str| Err(format!("cell-pending.1 states {what}"));
    assert_eq!(states(&record), what("no one reading of the ledger"));
    let more = json!({"name": "1".repeat(168), "sha256": "a".repeat(64)});
    record["store_files"].as_array_mut().unwrap().push(more);
    assert_eq!(states(&record), what("no whole listing of the store"));
}

/// On a made mark the stream's record states the store as it stands ahead of each publication: at the answer to an ask,
/// at a further ask's, and at the first record of the stream's end, whose listing the later records of that end repeat,
/// the one behind a pick that unwound and the one of the hand-back. A store that does not read whole is null there and
/// holds up no record. In the form `self` no record has the member.
#[test]
fn the_stream_s_records_list_the_store_at_each_answer_and_once_at_the_stream_s_end() {
    for form in [Form::Foreign, Form::Refused, Form::Own] {
        let setup = owner_setup();
        std::fs::write(setup.state.join("ledger"), "header\n").unwrap();
        let arena = shape().arena(TestPlatform::heap(4096));
        let inner = Handle::default();
        let desk = served(Armed {
            form,
            ..arms(&setup, 200_000)
        });
        let mut disk = Recorder::new(inner.clone(), own(), desk, &arena, Kept::default());
        let states = |listing: &Value, ended: bool, what: &str| {
            let (text, record) = stream(&setup);
            assert_eq!(record["ended"].is_null(), !ended, "{form:?} {what}: {text}");
            let expected = form.made().then_some(listing);
            assert_eq!(record.get("store_files"), expected, "{form:?} {what}");
            let record: Pending = serde_json::from_str(&text).unwrap();
            let whole = !form.made() || !listing.is_null();
            assert_eq!(record.listed(form).is_ok(), whole, "{form:?} {what}");
            let other = if form.made() {
                Form::Own
            } else {
                Form::Foreign
            };
            assert!(record.listed(other).is_err(), "{form:?} {what}");
        };
        let first = laid(&setup, &[("page-1-0", "a"), ("shard-1", "b")]);
        asks(&setup.state, 1, Act::Pending);
        passed(&mut disk);
        turned(&mut disk, 8);
        states(&first, false, "the answer");
        emptied(&setup.state.join(crate::soak::STORE_DIR));
        asks(&setup.state, 2, Act::Pending);
        turned(&mut disk, 8);
        states(&Value::Null, false, "no store directory");
        let second = laid(&setup, &[("page-1-0", "a"), ("shard-1", "c")]);
        asks(&setup.state, 3, Act::Pending);
        turned(&mut disk, 8);
        states(&second, false, "a further answer");
        let third = laid(&setup, &[("shard-1", "d")]);
        let tokens = inner.own(0);
        inner.ends(tokens[0], CONFLICT);
        turned(&mut disk, 8);
        states(&third, true, "the stream's end");
        laid(&setup, &[("shard-1", "e")]);
        inner.ends(tokens[1], LANDED);
        inner.0.borrow_mut().pick_unwinds = true;
        let pick = AssertUnwindSafe(|| turned(&mut disk, 8));
        assert!(catch_unwind(pick).is_err());
        turn(&disk.desk);
        states(&third, true, "behind a pick that unwound");
        assert_eq!(stream(&setup).1["ended"]["outstanding"], 2);
        laid(&setup, &[("shard-1", "f")]);
        for token in &tokens[2..] {
            inner.ends(*token, LANDED);
        }
        drop(disk.returned());
        states(&third, true, "behind the last terminal");
        assert_eq!(stream(&setup).1["ended"]["outstanding"], 0);
    }
}
