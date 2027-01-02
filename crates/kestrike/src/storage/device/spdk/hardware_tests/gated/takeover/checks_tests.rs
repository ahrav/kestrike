//! Cases of the disk's two checks, `overwrite` and `readback`, and of the commands that ask for them.

use std::cell::Cell;
use std::ffi::{CString, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{Exercise, record_name};
use super::super::super::cell::measure::{Stopped, clock_us};
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::sim::{CYCLE, RUN};
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::commands_tests::rebooted;
use super::super::crash::Timing;
use super::super::crash_tests::{Cycle, Device, fill, tagged, tenure_over, untouched};
use super::super::instants::{line, recorded};
use super::super::owner_tests::{Doubled, shape};
use super::block::{Block, Differs, Start, Tag};
use super::commands::{WALKED, overwrite, pending, readback, waited};
use super::disk::{Kept, Recorder};
use super::disk_tests::{
    CONFLICT, FIRST, Handle, LANDED, OWN, SESSION, STEPPED_US, armed, asks, digest, free, lacking,
    own, passed, picked, roomy, start_in, started_as, turn, turned, unit,
};
use super::form::Form;
use super::form::{EXTENTS, UNIT};
use super::records::{ASK, Act, Ask, Of, Overwrite, Pending, Raw, Readback, Reread, Written};
use super::worker::{AHEAD, Piece};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::storage::device::sim::sim;
use crate::storage::device::table::Operation;
use crate::storage::gate_fixture;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::volume_fixture::{attached, config_for};
use crate::storage::{BufferArena, CommandToken, DeviceStatus, Disk, QuiesceStatus};

fn blocks(tag: Tag, (session, start): (u64, Start), first: u64) -> [Vec<u8>; EXTENTS] {
    std::array::from_fn(|extent| {
        let extent = extent as u64;
        let sequence = first + extent;
        Block {
            tag,
            session,
            extent,
            sequence,
            start,
        }
        .bytes()
    })
}

fn ranges() -> [Value; EXTENTS] {
    [0, 1, 2, 3].map(|at| json!([FIRST + at * 4096, FIRST + (at + 1) * 4096]))
}

/// The first bytes of the four named extents, by hand.
const STARTS: [u64; EXTENTS] = [FIRST, FIRST + 4096, FIRST + 8192, FIRST + 12_288];

/// A readback with a wait that no reading of the cases' clock gives, behind the overwrite of the ask `overwrite_ask`.
const fn reread(overwrite_ask: u64) -> Act {
    Act::Readback {
        asked_wait_us: 7_331,
        overwrite_ask,
    }
}

/// The readback that the cases ask of a disk whose one overwrite answered the ask 1.
const REREAD: Act = reread(1);

/// The kind of the record of the check `act`.
fn record_of(act: Act) -> &'static str {
    if matches!(act, Act::Readback { .. }) {
        "readback"
    } else {
        "overwrite"
    }
}

/// The disk of the start 1 over `driver`, behind its gate pass.
fn serving<'a, D: Disk>(
    driver: D,
    setup: &Setup,
    (arena, kept): (&'a BufferArena<TestPlatform>, &Kept<'a>),
) -> Recorder<'a, D> {
    let pair = gate_fixture::own();
    let mut disk = Recorder::new(driver, pair, armed(setup, 0), arena, kept.clone());
    passed(&mut disk);
    disk
}

fn stated(setup: &Setup, kind: &str) -> Option<Value> {
    let text = state::read(&setup.state, &record_name(kind, 1)).unwrap();
    text.map(|text| serde_json::from_str(&text).unwrap())
}

/// The kind and the extent of each command that the driver took since `from`.
fn kinds(inner: &Handle, from: usize) -> Vec<(&'static str, u64)> {
    let bare = inner.0.borrow();
    let taken = bare.taken[from..].iter();
    taken.map(|(_, kind, start, ..)| (*kind, *start)).collect()
}

pub(super) fn taken(inner: &Handle) -> usize {
    inner.0.borrow().taken.len()
}

/// `lands` ends each of the disk's commands since `from` with success and has the disk go on. It returns the count of
/// the commands that were taken by then.
pub(super) fn lands(disk: &mut Recorder<'_, Handle>, inner: &Handle, from: usize) -> usize {
    let until = taken(inner);
    for token in inner.own(from) {
        inner.ends(token, LANDED);
    }
    turned(disk, 8);
    until
}

/// `overwritten` has the disk answer the ask `number` for an overwrite, each extent exact.
fn overwritten(disk: &mut Recorder<'_, Handle>, inner: &Handle, state: &Path, number: u64) {
    let writes = taken(inner);
    asks(state, number, Act::Overwrite);
    turned(disk, 8);
    let reads = lands(disk, inner, writes);
    lands(disk, inner, reads);
    assert_eq!(taken(inner), writes + 2 * EXTENTS);
}

/// Whether each extent of a record reads equal.
fn equal(record: &Value) -> Vec<bool> {
    let extents = record["extents"].as_array().unwrap().iter();
    extents.map(|row| row["equal"].as_bool().unwrap()).collect()
}

/// The verified writes begin only once the stream has no write with the driver, each extent is read only behind its
/// own write, and each way an extent can miss its block reads unequal: a failed write, a failed read and another byte.
/// The record's time is the reading behind the last read. No further check is taken behind it, so it stays.
#[test]
fn a_check_waits_for_the_stream_s_end_and_holds_each_extent_to_its_verified_block() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (inner, dir) = (Handle::default(), setup.state.as_path());
    let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
    let record = |kind: &str| stated(&setup, kind);
    let kinds = |from: usize| kinds(&inner, from);
    asks(dir, 1, REREAD);
    turned(&mut disk, 8);
    assert_eq!(
        (kinds(0), record("readback")),
        (vec![], None),
        "no overwrite yet"
    );
    asks(dir, 2, Act::Pending);
    turned(&mut disk, 8);
    let tokens = inner.own(0);
    asks(dir, 3, Act::Overwrite);
    for token in &tokens[1..] {
        inner.ends(*token, LANDED);
    }
    turned(&mut disk, 8);
    turned(&mut disk, 8);
    let begun = EXTENTS;
    assert_eq!(kinds(begun), [], "a write of the stream is still out");
    let ended = record("pending").unwrap()["ended"].clone();
    assert_eq!(
        (&ended["submitted"], &ended["outstanding"]),
        (&json!(begun), &json!(1)),
        "the ask for the check ended the stream"
    );
    inner.ends(tokens[0], LANDED);
    turned(&mut disk, 8);
    let starts = STARTS;
    assert_eq!(kinds(begun), starts.map(|start| ("write", start)));
    let first = begun as u64 + 1;
    let verified = blocks(Tag::Verified, (SESSION, start_in(dir)), first);
    let stands = |at: usize| inner.0.borrow().medium[&starts[at]].clone();
    assert_eq!([0, 1, 2, 3].map(stands), verified);
    let ended = record("pending").unwrap()["ended"].clone();
    assert_eq!(
        (&ended["submitted"], &ended["outstanding"]),
        (&json!(begun), &json!(0))
    );
    // Extent 0 loses one byte, extent 1's write fails, extent 2's read fails and extent 3 stands whole.
    inner.0.borrow_mut().medium.get_mut(&starts[0]).unwrap()[UNIT - 33] ^= 1;
    let written = begun + EXTENTS;
    inner.ends(tokens[1], DeviceStatus::Nvme(0x280 << 1));
    for at in [0, 2, 3] {
        inner.ends(tokens[at], DeviceStatus::Kernel(4096));
    }
    turned(&mut disk, 8);
    let read = [starts[0], starts[2], starts[3]].map(|start| ("read", start));
    assert_eq!(kinds(written), read);
    assert_eq!(record("overwrite"), None);
    for (at, status) in [(0, LANDED), (2, DeviceStatus::Kernel(-5)), (3, LANDED)] {
        inner.ends(tokens[at], status);
    }
    picked(&mut disk, 8);
    let judged_us = STEPPED_US.get();
    assert_eq!(record("overwrite"), None, "a pick publishes no record");
    turn(&disk.desk);
    let sequence = |at: usize| first + at as u64;
    let digest = digest(dir);
    let of = |ask: u64| json!({"form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": digest, "session": SESSION, "ask": ask});
    let differs = |offset: u64, tag: Option<&str>, sequence: Option<u64>| json!({"offset": offset, "tag": tag, "session": tag.map(|_| SESSION), "sequence": sequence});
    let landed = json!({"nvme": 0});
    let whole = json!({"kernel": 4096});
    let row = |at: usize, (write, read): (&Value, Value), equal: bool, differs: Value| {
        json!({
            "range": ranges()[at], "sequence": sequence(at), "sha256": sha256_of(&verified[at]),
            "write": write, "read": read, "equal": equal, "differs": differs,
        })
    };
    let mut overwrote = record("overwrite").unwrap();
    let stays = overwrote.clone();
    let at_us = overwrote.as_object_mut().unwrap().remove("at_us").unwrap();
    assert_eq!(at_us, json!(judged_us), "the reading behind the last read");
    let mut expected = of(3);
    // The changed byte is the high one of the sequence number in the block's last word, 33 bytes ahead of its end.
    let torn = sequence(0) | 1 << 56;
    expected["extents"] = json!([
        row(
            0,
            (&whole, landed.clone()),
            false,
            differs(4063, Some("verified"), Some(torn))
        ),
        row(
            1,
            (&json!({"nvme": 0x280 << 1}), Value::Null),
            false,
            Value::Null
        ),
        row(2, (&whole, json!({"kernel": -5})), false, Value::Null),
        row(3, (&whole, landed.clone()), true, Value::Null),
    ]);
    assert_eq!(overwrote, expected);
    for (ask, act) in [(4, reread(3)), (5, Act::Overwrite)] {
        asks(dir, ask, act);
        turned(&mut disk, 8);
    }
    assert_eq!(kinds(written + 3), [], "no check behind an unequal extent");
    assert_eq!(
        [record("overwrite"), record("readback")],
        [Some(stays), None]
    );
    drop(disk.returned());
}

/// A readback holds the medium to the overwrite's blocks and not to what the overwrite read: another byte, a failed
/// read and a stream's block over an extent read unequal. Its wait runs from the overwrite's time to its first read, and
/// its record repeats the wait that the ask stated beside it.
#[test]
fn a_readback_holds_each_extent_to_the_overwrite_s_block() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let inner = Handle::default();
    let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
    overwritten(&mut disk, &inner, &setup.state, 1);
    let at_us = stated(&setup, "overwrite").unwrap()["at_us"].as_u64();
    let late = blocks(Tag::Pending, (SESSION, start_in(&setup.state)), 1)[3].clone();
    let from = taken(&inner);
    {
        let mut bare = inner.0.borrow_mut();
        bare.medium.get_mut(&STARTS[0]).unwrap()[UNIT - 33] ^= 1;
        bare.medium.insert(STARTS[3], late);
    }
    asks(&setup.state, 2, REREAD);
    turned(&mut disk, 8);
    // The clock moved once more behind the pick, at the owner's turn.
    let submitted_us = STEPPED_US.get() - 10_000;
    assert_eq!(kinds(&inner, from), STARTS.map(|start| ("read", start)));
    let failed = DeviceStatus::Kernel(-5);
    for (token, status) in inner
        .own(from)
        .into_iter()
        .zip([LANDED, failed, LANDED, LANDED])
    {
        inner.ends(token, status);
    }
    turned(&mut disk, 8);
    let row = |at: usize, read: Value, differs: Value| json!({"range": ranges()[at], "read": read, "equal": at == 2, "differs": differs});
    let differs = |offset: u64, tag: &str, sequence: u64| json!({"offset": offset, "tag": tag, "session": SESSION, "sequence": sequence});
    let landed = json!({"nvme": 0});
    // The changed byte is the high one of the sequence number, 1, in the block's last word, 33 bytes ahead of its end.
    let extents = [
        row(0, landed.clone(), differs(4063, "verified", 1 | 1 << 56)),
        row(1, json!({"kernel": -5}), Value::Null),
        row(2, landed.clone(), Value::Null),
        row(3, landed, differs(0, "pending", 4)),
    ];
    let expected = json!({
        "form": 1, "run": RUN, "cycle": CYCLE, "ordinal": 1, "started": digest(&setup.state),
        "session": SESSION, "ask": 2,
        "asked_wait_us": 7_331, "waited_us": submitted_us - at_us.unwrap(), "extents": extents,
        "overwrite_ask": 1,
    });
    assert_eq!(stated(&setup, "readback"), Some(expected));
    drop(disk.returned());
}

/// The disk holds the blocks of its last overwrite alone, so it reads for that one alone. An ask that names the first
/// overwrite and stands while the writes of a second one are out gets no read and no record behind that one's end, and
/// neither does one that comes behind it or one that names no overwrite of the tenure. The ask that names the second is
/// read, and its record states that number. A disk that took any ask would answer for the first overwrite out of the
/// second one's blocks.
#[test]
fn a_readback_is_read_only_for_the_overwrite_whose_blocks_the_disk_holds() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (inner, dir) = (Handle::default(), setup.state.as_path());
    let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
    overwritten(&mut disk, &inner, dir, 1);
    let writes = taken(&inner);
    asks(dir, 2, Act::Overwrite);
    turned(&mut disk, 8);
    asks(dir, 3, reread(1));
    turned(&mut disk, 8);
    assert_eq!(taken(&inner), writes + EXTENTS, "the second one's writes");
    let reads = lands(&mut disk, &inner, writes);
    lands(&mut disk, &inner, reads);
    let from = writes + 2 * EXTENTS;
    let none = |disk: &mut Recorder<'_, Handle>, named: u64| {
        for _ in 0..2 {
            turned(disk, 8);
        }
        assert_eq!(kinds(&inner, from), [], "an ask that names {named}");
        assert_eq!(stated(&setup, "readback"), None, "it names {named}");
        assert_eq!(stated(&setup, "overwrite").unwrap()["ask"], 2);
    };
    none(&mut disk, 1);
    for (ask, named) in [(4, 1), (5, 5), (6, 0)] {
        asks(dir, ask, reread(named));
        none(&mut disk, named);
    }
    asks(dir, 7, reread(2));
    turned(&mut disk, 8);
    assert_eq!(kinds(&inner, from), STARTS.map(|start| ("read", start)));
    lands(&mut disk, &inner, from);
    let record = stated(&setup, "readback").unwrap();
    let read = (&record["ask"], &record["overwrite_ask"], equal(&record));
    assert_eq!(read, (&json!(7), &json!(2), vec![true; EXTENTS]));
    drop(disk.returned());
}

/// A stream begun behind an overwrite writes over its blocks, so an ask for a readback beside it begins nothing, also
/// where it names that overwrite: the stream goes on, and no read follows its writes. A disk that kept the blocks and
/// their number would read once those writes ended. The
/// overwrite took the numbers 1 to 4, so the stream's blocks are numbered from 5, and its record states that first
/// number: a record that stated 1 would name the overwrite's blocks as the stream's.
#[test]
fn an_ask_for_a_readback_beside_a_stream_leaves_the_stream_running_and_reads_nothing() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (inner, dir) = (Handle::default(), setup.state.as_path());
    let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
    overwritten(&mut disk, &inner, dir, 1);
    let mut from = taken(&inner);
    asks(dir, 2, Act::Pending);
    turned(&mut disk, 8);
    let first = EXTENTS as u64 + 1;
    let stands = |at: usize| inner.0.borrow().medium[&STARTS[at]].clone();
    assert_eq!(
        [0, 1, 2, 3].map(stands),
        blocks(Tag::Pending, (SESSION, start_in(dir)), first)
    );
    asks(dir, 3, REREAD);
    turned(&mut disk, 8);
    let stream = stated(&setup, "pending").unwrap();
    assert_eq!(
        (&stream["first"], &stream["ended"]),
        (&json!(first), &Value::Null)
    );
    for _ in 0..3 {
        assert_eq!(kinds(&inner, from), STARTS.map(|start| ("write", start)));
        from = lands(&mut disk, &inner, from);
    }
    assert_eq!(stated(&setup, "readback"), None);
    drop(disk.returned());
}

/// A read that ends with success and moved no byte reads unequal in both checks, at the first byte and with no block
/// named. A read over the bytes that the disk laid for its write would find that write's own block.
#[test]
fn a_read_that_moved_no_byte_is_not_equal() {
    for act in [Act::Overwrite, REREAD] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (inner, dir) = (Handle::default(), setup.state.as_path());
        let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
        if act == REREAD {
            overwritten(&mut disk, &inner, dir, 1);
            inner.0.borrow_mut().medium.clear();
        }
        let mut from = taken(&inner);
        asks(dir, 2, act);
        turned(&mut disk, 8);
        if act == Act::Overwrite {
            inner.0.borrow_mut().medium.clear();
            from = lands(&mut disk, &inner, from);
        }
        assert_eq!(kinds(&inner, from), STARTS.map(|start| ("read", start)));
        lands(&mut disk, &inner, from);
        let record = stated(&setup, record_of(act)).unwrap();
        let none = json!({"offset": 0, "tag": null, "session": null, "sequence": null});
        for row in record["extents"].as_array().unwrap() {
            assert_eq!((&row["equal"], &row["differs"]), (&json!(false), &none));
        }
        drop(disk.returned());
    }
}

/// An ask that states this start's run, cycle, ordinal and session and a number that is due, and another start record, is
/// one that an earlier launch left behind a partial wipe. The disk takes none, for any act: no block is written and none is
/// read. It holds an ask to the start record of its tenure's entry, so one that names a record which took that name since
/// is none either, and one with no digest is no ask. The tenure's own ask is taken behind them.
#[test]
fn an_ask_of_another_start_record_than_the_tenure_s_own_has_no_block_written() {
    for act in [Act::Pending, Act::Overwrite, REREAD] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (inner, dir) = (Handle::default(), setup.state.as_path());
        let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
        overwritten(&mut disk, &inner, dir, 1);
        let from = taken(&inner);
        let (name, start) = (record_name(ASK, 1), record_name("start", 1));
        let read = |name: &str| state::read(dir, name).unwrap().unwrap();
        asks(dir, 2, act);
        let (own, entered) = (read(&name), read(&start));
        state::publish(dir, &start, b"another launch's record\n").unwrap();
        asks(dir, 2, act);
        let since = read(&name);
        for text in [&since, &lacking(&own, "started"), &since] {
            state::publish(dir, &name, text.as_bytes()).unwrap();
            for _ in 0..2 {
                turned(&mut disk, 8);
            }
            assert_eq!(kinds(&inner, from), [], "{act:?}: {text}");
            state::publish(dir, &start, entered.as_bytes()).unwrap();
        }
        state::publish(dir, &name, own.as_bytes()).unwrap();
        turned(&mut disk, 8);
        assert_eq!(kinds(&inner, from).len(), EXTENTS, "{act:?}");
        drop(disk.returned());
    }
}

/// An ask for a readback that states no wait or names no overwrite, and one for an overwrite that states the two, are
/// taken by no look: no read and no write goes out. The same ask with both is taken. A disk that read a missing wait as
/// none would state a readback that was asked to wait for nothing, and one that filled a missing number in would answer
/// for an overwrite that no command named.
#[test]
fn an_ask_that_lacks_its_wait_or_its_overwrite_or_states_them_for_another_act_is_taken_by_no_look()
{
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (inner, dir) = (Handle::default(), setup.state.as_path());
    let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
    overwritten(&mut disk, &inner, dir, 1);
    let from = taken(&inner);
    let name = record_name(ASK, 1);
    asks(dir, 2, REREAD);
    let whole = state::read(dir, &name).unwrap().unwrap();
    let another = whole.replacen("\"readback\"", "\"overwrite\"", 1);
    for text in [
        lacking(&whole, "asked_wait_us"),
        lacking(&whole, "overwrite_ask"),
        another,
    ] {
        state::publish(dir, &name, text.as_bytes()).unwrap();
        for _ in 0..2 {
            turned(&mut disk, 8);
        }
        assert_eq!(kinds(&inner, from), [], "{text}");
    }
    asks(dir, 2, REREAD);
    turned(&mut disk, 8);
    assert_eq!(kinds(&inner, from), STARTS.map(|start| ("read", start)));
    drop(disk.returned());
}

/// An ask for a further check can stand before the running one has a record: its command's limit passed, or it read
/// the directory first. The disk takes it only behind that check and only where each extent was equal. Behind an unequal
/// one it submits nothing more, so the record keeps its own ask. The rows run each check behind each.
#[test]
fn an_ask_that_stands_beside_a_check_is_taken_behind_an_exact_one_and_not_behind_an_unequal_one() {
    let acts = [Act::Overwrite, REREAD];
    let rows =
        acts.map(|first| acts.map(|second| [true, false].map(|exact| (first, second, exact))));
    for (first, second, exact) in rows.into_iter().flatten().flatten() {
        let row = format!("{second:?} behind {first:?}, exact {exact}");
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (inner, dir) = (Handle::default(), setup.state.as_path());
        let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
        let damages = || {
            if !exact {
                inner.0.borrow_mut().medium.get_mut(&STARTS[3]).unwrap()[0] ^= 1;
            }
        };
        if first == REREAD {
            overwritten(&mut disk, &inner, dir, 1);
            damages();
        }
        let mut from = taken(&inner);
        asks(dir, 2, first);
        turned(&mut disk, 8);
        // A readback behind the overwrite of the ask 2 names that one.
        let second = match (first, second) {
            (Act::Overwrite, Act::Readback { .. }) => reread(2),
            _ => second,
        };
        asks(dir, 3, second);
        for _ in 0..2 {
            turned(&mut disk, 8);
        }
        if first == Act::Overwrite {
            damages();
            from = lands(&mut disk, &inner, from);
        }
        assert_eq!(kinds(&inner, from), STARTS.map(|start| ("read", start)));
        lands(&mut disk, &inner, from);
        let record = stated(&setup, record_of(first)).unwrap();
        let read = (record["ask"].clone(), equal(&record));
        assert_eq!(read, (json!(2), vec![true, true, true, exact]), "{row}");
        for _ in 0..3 {
            turned(&mut disk, 8);
        }
        let further = if exact { EXTENTS } else { 0 };
        assert_eq!(taken(&inner) - from, EXTENTS + further, "{row}");
        assert_eq!(stated(&setup, record_of(first)), Some(record), "{row}");
        drop(disk.returned());
    }
}

/// A request for the driver's stop and a pick of the driver that unwinds end a check as they end a stream: no read
/// follows a write that lands, no record is stated, and no further ask is taken. A disk that went on would submit
/// behind the request, or under the token of a command whose buffer it gave up. The buffer of each command that is out
/// then stays out of its pool, that of a read among them, since the device can still write it.
#[test]
fn a_check_goes_no_further_behind_a_request_for_the_driver_s_stop_or_an_unwound_pick() {
    for (unwinds, reads) in [(false, false), (false, true), (true, false), (true, true)] {
        let row = format!("an unwound pick {unwinds}, reads out {reads}");
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (whole, kept) = (free(&arena), Kept::default());
        let (inner, dir) = (Handle::default(), setup.state.as_path());
        let mut disk = serving(inner.clone(), &setup, (&arena, &kept));
        asks(dir, 1, Act::Overwrite);
        turned(&mut disk, 8);
        let out = if reads {
            lands(&mut disk, &inner, 0)
        } else {
            0
        };
        assert_eq!(taken(&inner) - out, EXTENTS, "{row}");
        if unwinds {
            inner.0.borrow_mut().pick_unwinds = true;
            let pick = AssertUnwindSafe(|| picked(&mut disk, 8));
            assert!(catch_unwind(pick).is_err());
            assert_eq!(kept.offsets().len(), EXTENTS, "{row}");
        } else {
            assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        }
        for token in &inner.own(out)[1..] {
            inner.ends(*token, LANDED);
        }
        asks(dir, 2, Act::Overwrite);
        for _ in 0..2 {
            turned(&mut disk, 8);
        }
        drop(disk.returned());
        assert_eq!(taken(&inner) - out, EXTENTS, "{row}");
        assert_eq!(stated(&setup, "overwrite"), None, "{row}");
        let held = if unwinds { EXTENTS } else { 1 };
        assert_eq!(kept.offsets().len(), held, "{row}");
        assert_eq!(free(&arena), whole - held as u32, "{row}");
    }
}

/// A status that deposes the owner ends a check as it ends the stream: an ask that is ready in the pick that brings it
/// begins nothing, an overwrite that waits for its stream writes nothing, and no read follows the writes of a running
/// one, whether the status comes on a command of the cache or on a verified write of the check itself. The check ends
/// behind its last command, and states what it saw: no extent equal, each read as not made. A disk that went on would
/// write the extents that a successor judges, and one that noted the status of its own command for a stream alone
/// would read behind the three writes that landed beside the refused one.
#[test]
fn no_command_of_a_check_follows_a_status_that_deposes() {
    let cache = CommandToken::from_raw(1 << 16);
    let begun = |arena, act: Act| {
        let (setup, inner) = (owner_setup(), Handle::default());
        let mut disk = serving(inner.clone(), &setup, (arena, &Kept::default()));
        overwritten(&mut disk, &inner, &setup.state, 1);
        asks(&setup.state, 2, act);
        (setup, inner, disk)
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    for act in [Act::Overwrite, REREAD] {
        let (setup, inner, mut disk) = begun(&arena, act);
        let before = ["overwrite", "readback"].map(|kind| stated(&setup, kind));
        turn(&disk.desk);
        inner.ends(cache, CONFLICT);
        assert_eq!(picked(&mut disk, 8).len(), 1, "the cache's conflict");
        turned(&mut disk, 8);
        assert_eq!(taken(&inner), 2 * EXTENTS, "{act:?} in the pick");
        let after = ["overwrite", "readback"].map(|kind| stated(&setup, kind));
        assert_eq!(
            after, before,
            "{act:?}: no record of an ask that is not taken"
        );
        drop(disk.returned());
    }
    let unread = |setup: &Setup, written: [Value; EXTENTS]| {
        let record = stated(setup, "overwrite").unwrap();
        for (row, write) in record["extents"].as_array().unwrap().iter().zip(written) {
            let read = (&row["write"], &row["read"], &row["equal"]);
            assert_eq!(read, (&write, &Value::Null, &json!(false)));
        }
    };
    let (setup, inner, mut disk) = begun(&arena, Act::Pending);
    turned(&mut disk, 8);
    asks(&setup.state, 3, Act::Overwrite);
    turned(&mut disk, 8);
    let writes = inner.own(2 * EXTENTS);
    for (at, token) in writes.iter().enumerate() {
        inner.ends(*token, if at == 3 { CONFLICT } else { LANDED });
    }
    turned(&mut disk, 8);
    assert_eq!(taken(&inner), 3 * EXTENTS, "behind the stream's conflict");
    unread(&setup, [0; EXTENTS].map(|_| Value::Null));
    drop(disk.returned());
    let (setup, inner, mut disk) = begun(&arena, Act::Overwrite);
    turned(&mut disk, 8);
    let before = stated(&setup, "overwrite");
    let writes = inner.own(2 * EXTENTS);
    for token in &writes[1..] {
        inner.ends(*token, LANDED);
    }
    inner.ends(cache, CONFLICT);
    turned(&mut disk, 8);
    assert_eq!(stated(&setup, "overwrite"), before, "a write is still out");
    inner.ends(writes[0], LANDED);
    turned(&mut disk, 8);
    assert_eq!(taken(&inner), 3 * EXTENTS, "behind the check's writes");
    unread(&setup, [0; EXTENTS].map(|_| json!({"nvme": 0})));
    drop(disk.returned());
    let (setup, inner, mut disk) = begun(&arena, Act::Overwrite);
    turned(&mut disk, 8);
    for (at, token) in inner.own(2 * EXTENTS).into_iter().enumerate() {
        inner.ends(token, if at == 0 { CONFLICT } else { LANDED });
    }
    turned(&mut disk, 8);
    assert_eq!(
        taken(&inner),
        3 * EXTENTS,
        "behind the check's own conflict"
    );
    let written = |at: usize| match at {
        0 => json!({"nvme": 0x83 << 1}),
        _ => json!({"nvme": 0}),
    };
    unread(&setup, std::array::from_fn(written));
    drop(disk.returned());
}

/// A record that the worker could not confirm ends a check as it ends the stream: no read follows the writes of a
/// running overwrite. The check's commands take the disk's one word of a tenure that ceased, so a check that read the
/// deposition and the driver's loss alone would read behind the four writes.
#[test]
fn no_command_of_a_check_follows_a_record_that_was_not_confirmed() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (setup, inner) = (owner_setup(), Handle::default());
    let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
    overwritten(&mut disk, &inner, &setup.state, 1);
    asks(&setup.state, 2, Act::Overwrite);
    turned(&mut disk, 8);
    let writes = inner.own(2 * EXTENTS);
    assert_eq!(writes.len(), EXTENTS, "the second overwrite's writes");
    disk.desk.borrow_mut().unconfirmed = true;
    for token in writes {
        inner.ends(token, LANDED);
    }
    turned(&mut disk, 8);
    assert_eq!(taken(&inner), 3 * EXTENTS, "no read behind the writes");
    drop(disk.returned());
}

/// A lost driver takes no command, so a check over it would hold its four buffers and keep the disk busy to the tenure's
/// end. An ask behind the loss borrows none, for either check. One that is under way at the loss reads no extent: where
/// the driver gives the terminals of its writes back, its record states each extent as unequal, and where it gives none
/// the check stays under way, with no record.
#[test]
fn an_ask_for_a_check_over_a_lost_driver_borrows_no_buffer_and_a_running_check_goes_no_further() {
    let (behind, landing, silent) = (0, 1, 2);
    for (act, when) in [
        (Act::Overwrite, behind),
        (REREAD, behind),
        (Act::Overwrite, landing),
        (Act::Overwrite, silent),
    ] {
        let row = format!("{act:?}, {when}");
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let whole = free(&arena);
        let (device, control) = attached(config_for(7));
        let mut disk = serving(device, &setup, (&arena, &Kept::default()));
        asks(&setup.state, 1, Act::Overwrite);
        while when == behind && stated(&setup, "overwrite").is_none() {
            turned(&mut disk, 8);
            control.tick(64);
        }
        turned(&mut disk, 8);
        let counts = || [Operation::Write, Operation::Read].map(|kind| control.accepted(kind));
        let accepted = counts();
        assert_eq!(accepted, [4, if when == behind { 4 } else { 0 }], "{row}");
        let records = || ["overwrite", "readback"].map(|kind| stated(&setup, kind));
        let before = records();
        if when == behind {
            asks(&setup.state, 2, act);
            turn(&disk.desk);
        }
        control.set_gone();
        for _ in 0..3 {
            turned(&mut disk, 8);
            if when != silent {
                control.tick(64);
            }
        }
        assert_eq!(counts(), accepted, "{row}");
        if when == landing {
            let record = stated(&setup, "overwrite").unwrap();
            assert_eq!(equal(&record), vec![false; EXTENTS], "{row}");
        } else {
            assert_eq!(records(), before, "{row}");
        }
        let lent = if when == silent { EXTENTS as u32 } else { 0 };
        assert_eq!(free(&arena), whole - lent, "{row}");
        drop(disk.returned());
    }
}

/// A submit of a check that unwinds behind the driver's take leaves the check in its place: the terminal of that command
/// lands on it, and a further ask of any kind waits until it has its record. A disk that dropped the check would take
/// that ask and give the old terminal to its step or its stream. The readback's wait runs to the read whose submit
/// unwound, the first of its four.
#[test]
fn a_check_whose_submit_unwound_takes_the_terminal_of_that_command_ahead_of_a_further_ask() {
    let furthers = [Act::Overwrite, REREAD, Act::Pending];
    let rows = [Act::Overwrite, REREAD].map(|act| furthers.map(|further| (act, further)));
    for (act, further) in rows.into_iter().flatten() {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (inner, dir) = (Handle::default(), setup.state.as_path());
        let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
        overwritten(&mut disk, &inner, dir, 1);
        let at_us = stated(&setup, "overwrite").unwrap()["at_us"].as_u64();
        let from = taken(&inner);
        asks(dir, 2, act);
        turn(&disk.desk);
        inner.0.borrow_mut().unwinds = true;
        let pick = AssertUnwindSafe(|| picked(&mut disk, 8));
        assert!(catch_unwind(pick).is_err());
        let unwound_us = STEPPED_US.get();
        assert_eq!(taken(&inner), from + 1);
        if act == Act::Overwrite {
            // The double unwinds ahead of its copy, so the case lays the block that the driver took.
            let block = blocks(Tag::Verified, (SESSION, start_in(dir)), 5)[0].clone();
            inner.0.borrow_mut().medium.insert(STARTS[0], block);
        }
        asks(dir, 3, further);
        for _ in 0..2 {
            turned(&mut disk, 8);
        }
        assert_eq!(taken(&inner), from + EXTENTS, "{act:?}: the other three");
        let reads = lands(&mut disk, &inner, from);
        if act == Act::Overwrite {
            lands(&mut disk, &inner, reads);
        }
        let record = stated(&setup, record_of(act)).unwrap();
        // The unwound read moved nothing into the buffer of zeros.
        let first = act == Act::Overwrite;
        let read = (record["ask"].clone(), equal(&record));
        assert_eq!(read, (json!(2), vec![first, true, true, true]), "{act:?}");
        assert_eq!(stated(&setup, "pending"), None, "{act:?}, then {further:?}");
        match act {
            REREAD => assert_eq!(record["waited_us"], unwound_us - at_us.unwrap()),
            _ => assert_eq!(record["extents"][0]["sequence"], 5),
        }
        drop(disk.returned());
    }
}

/// A command of a check that the driver refuses stays due: the disk submits it again at a later pick, each command
/// once, and the record reads exact. A disk that gave a refused command up would leave its extent unwritten or unread,
/// state it as unequal and take no further check of the tenure.
#[test]
fn a_check_submits_a_command_that_the_driver_refused_again_and_its_record_reads_exact() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (inner, dir) = (Handle::default(), setup.state.as_path());
    let mut disk = serving(inner.clone(), &setup, (&arena, &Kept::default()));
    // The driver takes three commands and refuses the fourth, as behind a full queue.
    let full = |takes: Option<usize>| inner.0.borrow_mut().takes = takes;
    let three = |kind: &'static str| [0, 1, 2].map(|at| (kind, STARTS[at]));
    asks(dir, 1, Act::Overwrite);
    full(Some(3));
    turned(&mut disk, 8);
    assert_eq!(kinds(&inner, 0), three("write"));
    full(None);
    turned(&mut disk, 8);
    assert_eq!(
        kinds(&inner, 3),
        [("write", STARTS[3])],
        "the refused write"
    );
    full(Some(3));
    let reads = lands(&mut disk, &inner, 0);
    assert_eq!(kinds(&inner, reads), three("read"));
    full(None);
    turned(&mut disk, 8);
    assert_eq!(
        kinds(&inner, reads + 3),
        [("read", STARTS[3])],
        "the refused read"
    );
    lands(&mut disk, &inner, reads);
    assert_eq!(taken(&inner), 2 * EXTENTS, "each command once");
    let record = stated(&setup, "overwrite").unwrap();
    let read = (&record["ask"], equal(&record));
    assert_eq!(read, (&json!(1), vec![true; EXTENTS]));
    drop(disk.returned());
}

/// The disk hands a driver commands of one unit of 4,096 bytes, so a driver of larger blocks gets none of them and no
/// buffer leaves the pool. The simulated driver ends a case that submits a part of a block.
#[test]
fn a_driver_whose_blocks_do_not_divide_a_unit_takes_no_command_of_the_disk() {
    for act in [Act::Pending, Act::Overwrite] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let whole = free(&arena);
        let (device, control) = sim(config_for(42));
        control.set_block_size(8192);
        let mut disk = serving(device, &setup, (&arena, &Kept::default()));
        asks(&setup.state, 1, act);
        for _ in 0..2 {
            turned(&mut disk, 8);
        }
        assert_eq!(control.accepted(Operation::Write), 0, "{act:?}");
        assert_eq!(free(&arena), whole, "{act:?}");
        drop(disk.returned());
    }
}

type Run = (i32, String);

fn ran(command: impl FnOnce(Timing<'_>, &mut Vec<u8>) -> i32) -> Run {
    let mut out = Vec::new();
    let timing: Timing<'_> = (&mut clock_us, &mut |pause| std::thread::sleep(pause));
    let exit = command(timing, &mut out);
    (exit, String::from_utf8(out).unwrap())
}

fn overwrote(exercise: &Exercise) -> Run {
    ran(|timing, out| {
        overwrite(
            exercise,
            (own_euid(), Form::Own),
            shape().bytes,
            timing,
            out,
        )
    })
}

fn read_back(exercise: &Exercise, wait_us: u64) -> Run {
    ran(|timing, out| {
        readback(
            exercise,
            (own_euid(), Form::Own),
            (shape().bytes, wait_us),
            timing,
            out,
        )
    })
}

/// A tenure's own stream ends ahead of the verified writes, both lines are the records that stand, and the medium
/// holds the blocks that the overwrite's record names.
#[test]
fn overwrite_and_readback_print_the_records_of_a_tenure_that_ended_its_own_stream() {
    let cycle = Cycle::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
    let exercise = &cycle.exercise;
    let commands = |_: &AtomicBool| {
        assert_eq!(fill(exercise, &OWN), (0, String::new()));
        let streamed = ran(|timing, out| {
            pending(
                exercise,
                (own_euid(), Form::Own),
                shape().bytes,
                timing,
                out,
            )
        });
        [streamed, overwrote(exercise), read_back(exercise, 50_000)]
    };
    let rigs = (&mut rig, &mut doubled);
    let (tenured, lines, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
    assert_eq!(
        (tenured.open, &tenured.stopped, tenured.ended.as_deref()),
        (Opened::Cold, &Stopped::Clean, None),
        "{tenured:?}"
    );
    assert_eq!([0, 1, 2].map(|at: usize| lines[at].0), [0; 3], "{lines:?}");
    let printed = |at: usize, tag: &str, kind: &str| {
        let text = state::read(cycle.dir(), &record_name(kind, 1)).unwrap();
        let record: Value = serde_json::from_str(&text.unwrap()).unwrap();
        assert_eq!(tagged(&lines[at].1, tag), Some(record.clone()));
        record
    };
    let written = printed(1, "OVERWRITE", "overwrite");
    let reread = printed(2, "READBACK", "readback");
    let session = cycle.ledger().lines[0].session;
    let first = written["extents"][0]["sequence"].as_u64().unwrap();
    let verified = blocks(Tag::Verified, (session, start_in(cycle.dir())), first);
    assert_eq!([0, 1, 2, 3].map(|extent| unit(&rig, extent)), verified);
    for (record, ask) in [(&written, 2), (&reread, 3)] {
        assert_eq!(
            (&record["session"], &record["ask"]),
            (&json!(session), &json!(ask))
        );
        let extents = record["extents"].as_array().unwrap();
        let exact = extents
            .iter()
            .map(|extent| (&extent["range"], &extent["equal"]));
        let exact: Vec<_> = exact.collect();
        assert_eq!(
            exact,
            ranges().each_ref().map(|range| (range, &json!(true)))
        );
    }
    assert!(reread["waited_us"].as_u64() >= Some(50_000), "{reread}");
}

/// The former's four writes have no terminal at the end of its tenure, and the successor's overwrite reads exact.
/// The simulated device drops a held command at the driver's stop, so this case lands the block of one of those
/// writes itself. The readback then fails, and its line names the write by its tag, its session and its sequence.
/// Where none lands the readback passes.
#[test]
fn a_former_s_held_write_that_lands_behind_the_overwrite_fails_the_readback_and_none_passes() {
    for lands in [Some(2), None] {
        let cycle = Cycle::new();
        let exercise = &cycle.exercise;
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let holding: Device = Box::new(|control| {
            for held in control.held().iter().filter(|held| own(held.token)) {
                control.hold(held.token);
            }
        });
        let commands = |_: &AtomicBool| {
            assert_eq!(fill(exercise, &OWN), (0, String::new()));
            ran(|timing, out| {
                pending(
                    exercise,
                    (own_euid(), Form::Own),
                    shape().bytes,
                    timing,
                    out,
                )
            })
            .0
        };
        let rigs = (&mut rig, &mut doubled);
        let (former, streamed, _) = tenure_over(&cycle, rigs, (1, &OWN), holding, commands);
        assert_eq!(
            (streamed, &former.stopped),
            (0, &Stopped::Clean),
            "{former:?}"
        );
        cycle.ended(1);
        let record = recorded::<Pending>(cycle.dir(), "pending", 1, cycle.base()).unwrap();
        let ended = record.and_then(|record| record.ended).unwrap();
        assert_eq!((ended.submitted, ended.outstanding), (4, 4), "{ended:?}");
        for extent in 0..EXTENTS {
            assert_eq!(
                unit(&rig, extent),
                vec![0; UNIT],
                "no write of the former landed"
            );
        }
        // What each held write of the former carries: the stream's first four sequence numbers.
        let former_session = cycle.ledger().lines[0].session;
        let held = blocks(Tag::Pending, (former_session, start_in(cycle.dir())), 1);
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        rig.grant = Some(12);
        let release: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let landing: Device = Box::new(move |control| {
            if let Some(extent) = lands.filter(|_| release.swap(false, Ordering::AcqRel)) {
                let start = FIRST as usize + extent * UNIT;
                let media = control.shared_media();
                media.borrow_mut()[start..start + UNIT].copy_from_slice(&held[extent]);
            }
        });
        let commands = |_: &AtomicBool| {
            let overwrote = overwrote(exercise);
            release.store(true, Ordering::Release);
            let read = read_back(exercise, 50_000);
            (overwrote, read, !release.load(Ordering::Acquire))
        };
        let rigs = (&mut rig, &mut doubled);
        let (second, lines, _) = tenure_over(&cycle, rigs, (2, &OWN), landing, commands);
        let ((overwrote, _), (exit, line), released) = lines;
        assert_eq!((second.open, overwrote), (Opened::Warm, 0), "{second:?}");
        assert_eq!(released, lands.is_some());
        assert_eq!(exit, i32::from(lands.is_some()), "{line}");
        let record = tagged(&line, "READBACK").expect("the line");
        for extent in 0..EXTENTS {
            let late = json!({"offset": 0, "tag": "pending", "session": former_session, "sequence": extent + 1});
            let expected = match lands == Some(extent) {
                true => (json!(false), late),
                false => (json!(true), Value::Null),
            };
            let read = &record["extents"][extent];
            let read = (read["equal"].clone(), read["differs"].clone());
            assert_eq!(read, expected, "extent {extent} of {record}");
        }
    }
}

/// The time that each laid overwrite of [`Played`] states, and the reading at which each of its commands starts.
const AT_US: u64 = 7_000_000;

/// What a command of [`Played`] gave: its exit and its output, the clock's reading when its ask was seen, and the last
/// reading.
type Answered = (Run, Option<u64>, u64);

/// A cycle whose start 1 filled and stopped, with this case in the place of that start's disk. A command ends inside
/// one second of a clock that runs by the pauses alone.
struct Played {
    cycle: Cycle,
    exercise: Exercise,
}

impl Played {
    fn new() -> Self {
        let cycle = Cycle::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, mut doubled) = (roomy(&arena), Doubled::new());
        let commands = |_: &AtomicBool| fill(&cycle.exercise, &OWN);
        let rigs = (&mut rig, &mut doubled);
        let (tenured, filled, _) = tenure_over(&cycle, rigs, (1, &OWN), untouched(), commands);
        assert_eq!(filled, (0, String::new()), "{tenured:?}");
        let mut exercise = cycle.exercise.clone();
        exercise.base.limit_s = 1;
        Self { cycle, exercise }
    }

    /// `answering` runs a command and answers its ask by `answer` at the pause that finds it.
    fn answering(
        &self,
        answer: impl Fn(Of),
        command: impl FnOnce(Timing<'_>, &mut Vec<u8>) -> i32,
    ) -> Answered {
        let (now, seen) = (Cell::new(AT_US), Cell::new(None));
        let last = Cell::new(self.asked().unwrap_or(0));
        let mut pause = |pause: Duration| {
            let ask = recorded::<Ask>(self.cycle.dir(), ASK, 1, self.cycle.base()).unwrap();
            if let Some(ask) = ask.filter(|ask| ask.of.ask > last.get()) {
                last.set(ask.of.ask);
                seen.set(Some(now.get()));
                answer(ask.of);
            }
            now.set(now.get() + pause.as_micros() as u64);
        };
        let mut out = Vec::new();
        let exit = command((&mut || Some(now.get()), &mut pause), &mut out);
        (
            (exit, String::from_utf8(out).unwrap()),
            seen.get(),
            now.get(),
        )
    }

    fn over(&self, answer: impl Fn(Of)) -> Answered {
        let by = (own_euid(), Form::Own);
        self.answering(answer, |timing, out| {
            overwrite(&self.exercise, by, shape().bytes, timing, out)
        })
    }

    fn back(&self, wait_us: u64, answer: impl Fn(Of)) -> Answered {
        let by = (own_euid(), Form::Own);
        self.answering(answer, |timing, out| {
            readback(&self.exercise, by, (shape().bytes, wait_us), timing, out)
        })
    }

    /// `pending` with no answer to an ask of its own.
    fn streams(&self) -> Answered {
        let by = (own_euid(), Form::Own);
        let command = |timing: Timing<'_>, out: &mut _| {
            pending(&self.exercise, by, shape().bytes, timing, out)
        };
        self.answering(|_| (), command)
    }

    /// The number of the ask that stands and reads.
    fn asked(&self) -> Option<u64> {
        let ask = recorded::<Ask>(self.cycle.dir(), ASK, 1, self.cycle.base()).ok()?;
        ask.map(|ask| ask.of.ask)
    }

    /// The number of the ask that the standing overwrite answers.
    fn held(&self) -> u64 {
        let record = recorded::<Overwrite>(self.cycle.dir(), "overwrite", 1, self.cycle.base());
        record.unwrap().expect("an overwrite stands").of.ask
    }

    fn of(&self, ask: u64) -> Of {
        Of {
            form: FORM,
            run: RUN.to_owned(),
            cycle: CYCLE,
            ordinal: 1,
            started: digest(self.cycle.dir()),
            session: self.cycle.ledger().lines[0].session,
            ask,
        }
    }

    fn lays(&self, kind: &str, text: &str) {
        state::publish(self.cycle.dir(), &record_name(kind, 1), text.as_bytes()).unwrap();
    }

    fn gone(&self, kind: &str) {
        std::fs::remove_file(self.cycle.dir().join(record_name(kind, 1))).unwrap();
    }

    fn text(&self, kind: &str) -> Option<String> {
        state::read(self.cycle.dir(), &record_name(kind, 1)).unwrap()
    }
}

/// What a read states whose first byte is another than the block's, in a word with no tag.
pub(super) const OTHER: Differs = Differs {
    offset: 0,
    tag: None,
    session: None,
    sequence: None,
};

/// The rows of a check over the four named extents, each read whole and all equal but `unequal`.
fn rows(unequal: Option<usize>) -> [Reread; EXTENTS] {
    [0, 1, 2, 3].map(|at: usize| Reread {
        range: [STARTS[at], STARTS[at] + 4096],
        read: Some(Raw::Nvme(0)),
        equal: unequal != Some(at),
        differs: (unequal == Some(at)).then_some(OTHER),
    })
}

/// The row of the extent `at` whose verified block, of the session `session` and an overwrite whose first block has the
/// sequence number 5, `read` read back.
fn written(of: &Of, (at, read): (usize, Reread)) -> Written {
    let sequence = 5 + at as u64;
    Written {
        sequence,
        sha256: named(of, at, sequence),
        write: Some(Raw::Kernel(4096)),
        read,
    }
}

/// The digest of the verified block of the extent `at`.
fn named(of: &Of, at: usize, sequence: u64) -> String {
    let block = Block {
        tag: Tag::Verified,
        session: of.session,
        extent: at as u64,
        sequence,
        start: started_as(&of.started),
    };
    sha256_of(&block.bytes())
}

/// `record` with the digests of the session that it states.
pub(super) fn restated(mut record: Overwrite) -> Overwrite {
    for (at, row) in record.extents.iter_mut().enumerate() {
        row.sha256 = named(&record.of, at, row.sequence);
    }
    record
}

fn overwrite_of(of: Of, unequal: Option<usize>) -> String {
    line(&verified_of(of, unequal))
}

/// The record `text` of an overwrite or of a readback with the read of its second extent never tried.
pub(super) fn untried(text: &str) -> Option<String> {
    let row = |row: &mut Reread| (row.read, row.equal, row.differs) = (None, false, None);
    if let Ok(mut record) = serde_json::from_str::<Overwrite>(text) {
        row(&mut record.extents[1].read);
        return Some(line(&record));
    }
    let mut record: Readback = serde_json::from_str(text).unwrap();
    row(&mut record.extents[1]);
    Some(line(&record))
}

fn verified_of(of: Of, unequal: Option<usize>) -> Overwrite {
    let mut at = 0..;
    let extents = rows(unequal).map(|read| written(&of, (at.next().unwrap(), read)));
    let at_us = AT_US;
    Overwrite { of, at_us, extents }
}

/// The record of a readback behind the overwrite of the ask `overwrite_ask`.
fn readback_of(
    of: Of,
    (asked_wait_us, waited_us): (u64, u64),
    (overwrite_ask, unequal): (u64, Option<usize>),
) -> String {
    let extents = rows(unequal);
    line(&Readback {
        of,
        asked_wait_us,
        waited_us,
        extents,
        overwrite_ask,
    })
}

/// The record of a running stream over the four named extents.
fn stream_of(of: Of) -> String {
    line(&Pending {
        of,
        extents: rows(None).map(|row| row.range).to_vec(),
        first: 1,
        together: true,
        ended: None,
        store_files: None,
        ledger: None,
        launch: None,
    })
}

/// What a command gives that ends with 1, prints no line and asks for nothing at a reading that did not move.
fn refused() -> Answered {
    ((1, String::new()), None, AT_US)
}

/// Each command exits 1 with its line where one extent reads unequal and 0 where none does. A record whose read of an
/// extent was never tried, with each command that was tried whole, is no result: exit 1 with no line, and the record
/// stands. The readback asks only
/// once its wait has passed behind the overwrite of the tenure that serves, and with no such overwrite it asks
/// for nothing and prints no line. Behind a record of an unequal extent both commands ask for nothing and print no
/// line, so no later answer takes that record's place. An ask is numbered above each record that stands, also where the
/// ask itself is lost, so no old record answers it.
#[test]
fn each_check_s_exit_follows_its_reads_and_the_readback_waits_behind_the_tenure_s_overwrite() {
    let played = Played::new();
    let over = |unequal| played.over(|of| played.lays("overwrite", &overwrite_of(of, unequal)));
    let back = |wait_us, unequal| {
        played.back(wait_us, |of| {
            let text = readback_of(of, (wait_us, wait_us), (played.held(), unequal));
            played.lays("readback", &text);
        })
    };
    assert_eq!(back(0, None), refused(), "no overwrite stands");
    let ((exit, out), asks, _) = played.over(|of| {
        let text = untried(&overwrite_of(of, None)).unwrap();
        played.lays("overwrite", &text);
    });
    let given = (exit, out.as_str(), asks.is_some());
    assert_eq!(given, (1, "", true), "a read that was never tried");
    assert_eq!([over(None), back(0, None)], [refused(), refused()]);
    played.gone("overwrite");
    for unequal in [Some(3), None] {
        let ((exit, out), ..) = over(unequal);
        assert_eq!(exit, i32::from(unequal.is_some()), "{out}");
        assert!(tagged(&out, "OVERWRITE").is_some(), "{out}");
        if unequal.is_some() {
            assert_eq!([over(None), back(0, None)], [refused(), refused()]);
            played.gone("overwrite");
        }
    }
    for (unequal, wait_us) in [(Some(0), 0), (None, 250_000)] {
        let ((exit, out), seen, _) = back(wait_us, unequal);
        assert_eq!(exit, i32::from(unequal.is_some()), "{out}");
        assert!(tagged(&out, "READBACK").is_some(), "{out}");
        assert_eq!(seen, Some(AT_US + wait_us), "the ask behind the wait");
        if unequal.is_some() {
            assert_eq!([over(None), back(0, None)], [refused(), refused()]);
            played.gone("readback");
        }
    }
    for kind in ["readback", "overwrite"] {
        let number = played.asked();
        played.gone("takeover-ask");
        let ((exit, _), ..) = over(None);
        assert_eq!(
            (exit, played.asked()),
            (0, number.map(|ask| ask + 1)),
            "{kind}"
        );
        if kind == "readback" {
            played.gone(kind);
        }
    }
}

/// A record is evidence only where it states each of the four named extents once, in their order, and no row reads
/// equal beside a transfer that failed or a byte that differs, or states another byte beside no whole read or outside the
/// extent. An overwrite's row names its verified block by the digest
/// that its session, extent and sequence number give, the four numbers stand one behind the other, and no block has the
/// number 0: a row that an earlier overwrite of the same extent left is none of this one's. Another record is no answer
/// and no base for a further check: the command exits 1 with no line, and a standing one stays. Each row changes one valid
/// record's text and leaves it in its canonical form, so no row is refused for its form.
#[test]
fn a_record_that_does_not_state_four_whole_reads_of_the_named_extents_is_no_answer_and_no_base() {
    let played = Played::new();
    fn texts<T: serde::Serialize>(rows: impl IntoIterator<Item = T>) -> Vec<String> {
        let text = |row: T| serde_json::to_string(&row).unwrap();
        rows.into_iter().map(text).collect()
    }
    let with = |text: &str, rows: &[String]| {
        let from = text.find("\"extents\":[").unwrap();
        let (ahead, behind) = (&text[..from], &text[text.rfind(']').unwrap()..]);
        format!("{ahead}\"extents\":[{}{behind}", rows.join(","))
    };
    let changed = |change: &dyn Fn(&mut Reread)| {
        let mut all = rows(None);
        change(&mut all[1]);
        all
    };
    let whole = || rows(None).to_vec();
    let first = rows(None)[0].clone();
    let listed = [
        Vec::new(),
        whole()[..3].to_vec(),
        [whole(), vec![first.clone()]].concat(),
        changed(&|row| *row = first.clone()).to_vec(),
        changed(&|row| row.range = [0, 4096]).to_vec(),
        changed(&|row| row.read = None).to_vec(),
        changed(&|row| row.read = Some(Raw::Nvme(0x80 << 1))).to_vec(),
        changed(&|row| row.read = Some(Raw::Kernel(512))).to_vec(),
        changed(&|row| row.differs = Some(OTHER)).to_vec(),
        changed(&|row| (row.read, row.equal, row.differs) = (None, false, Some(OTHER))).to_vec(),
        changed(&|row| {
            (row.read, row.equal) = (Some(Raw::Kernel(512)), false);
            row.differs = Some(OTHER);
        })
        .to_vec(),
        changed(&|row| {
            (row.equal, row.differs) = (
                false,
                Some(Differs {
                    offset: 4096,
                    ..OTHER
                }),
            );
        })
        .to_vec(),
    ];
    let of = &played.of(1);
    let written_all = |rows: &[Reread]| -> Vec<Written> {
        let rows = rows.iter().cloned().enumerate();
        rows.map(|row| written(of, row)).collect()
    };
    let mut overwrites: Vec<_> = (listed.iter())
        .map(|rows| texts(written_all(rows)))
        .collect();
    type Change<'a> = &'a dyn Fn(&mut Vec<Written>);
    let numbered = |all: &mut Vec<Written>, at: usize, sequence: u64| {
        (all[at].sequence, all[at].sha256) = (sequence, named(of, at, sequence));
    };
    let changes: [Change<'_>; 8] = [
        &|all| all[2].write = None,
        &|all| all[2].write = Some(Raw::Nvme(0x80 << 1)),
        &|all| all[2].write = Some(Raw::Kernel(512)),
        &|all| all[2].write = Some(Raw::Unsent),
        &|all| all[2].sha256 = all[1].sha256.clone(),
        &|all| (0..EXTENTS).for_each(|at| numbered(all, at, at as u64)),
        &|all| numbered(all, 2, 3),
        &|all| numbered(all, 0, 1),
    ];
    for change in changes {
        let mut all = written_all(&rows(None));
        change(&mut all);
        overwrites.push(texts(all));
    }
    let none = |given: Answered| (given.0, given.1.is_some());
    let nothing = |asks: bool| ((1, String::new()), asks);
    for (at, rows) in overwrites.iter().enumerate() {
        let given =
            played.over(|of| played.lays("overwrite", &with(&overwrite_of(of, None), rows)));
        assert_eq!(none(given), nothing(true), "overwrite {at}");
        let stood = played.text("overwrite");
        let further = [played.over(|_| ()), played.back(0, |_| ())];
        assert_eq!(further, [refused(), refused()], "overwrite {at} stands");
        assert_eq!(played.text("overwrite"), stood);
        played.gone("overwrite");
    }
    for (at, rows) in listed.into_iter().map(texts).enumerate() {
        played.lays("overwrite", &overwrite_of(played.of(1), None));
        let laid = |of: Of| {
            let whole = readback_of(of, (0, 0), (1, None));
            played.lays("readback", &with(&whole, &rows));
        };
        assert_eq!(none(played.back(0, laid)), nothing(true), "readback {at}");
        let further = [played.over(|_| ()), played.back(0, |_| ())];
        assert_eq!(further, [refused(), refused()], "readback {at} stands");
        played.gone("readback");
    }
}

/// A record or an ask that lacks a member has no default for it: the command that finds one exits 1 with no line, asks
/// for nothing and leaves it.
#[test]
fn a_record_or_an_ask_that_lacks_a_member_ends_a_command_ahead_of_its_ask() {
    let played = Played::new();
    played.lays("overwrite", &overwrite_of(played.of(1), None));
    let stream = stream_of(played.of(1));
    let exact = overwrite_of(played.of(1), None);
    let reread = readback_of(played.of(2), (0, 0), (1, None));
    let ask = line(&Ask {
        of: played.of(2),
        act: REREAD,
    });
    for (kind, text, member) in [
        ("pending", &stream, "together"),
        ("readback", &reread, "asked_wait_us"),
        (ASK, &ask, "asked_wait_us"),
        ("readback", &reread, "overwrite_ask"),
        (ASK, &ask, "overwrite_ask"),
        ("pending", &stream, "started"),
        ("readback", &reread, "started"),
        (ASK, &ask, "started"),
        ("overwrite", &exact, "started"),
    ] {
        let lacks = lacking(text, member);
        played.lays(kind, &lacks);
        let own = match kind {
            "pending" => played.streams(),
            _ => played.over(|_| ()),
        };
        let given = [own, played.back(0, |_| ())];
        assert_eq!(given, [refused(), refused()], "{kind} with no {member}");
        assert_eq!(played.text(kind), Some(lacks));
        played.gone(kind);
    }
}

/// The readback waits no longer than its own wait: a record that states a time ahead of the command's clock, as one from
/// before a reboot can, is refused ahead of any wait. An exact answer passes only where the disk itself waited as long
/// as the command was asked to, and an unequal one is told whenever it was read. The ask states that wait and names the
/// overwrite that the command waited on, no other act's ask states either, and a record that repeats another wait or
/// names another overwrite is no answer.
#[test]
fn a_readback_passes_only_behind_its_whole_wait_and_waits_for_no_time_ahead_of_its_clock() {
    let played = Played::new();
    let stands = overwrite_of(played.of(1), None);
    for ahead in [AT_US + 1, u64::MAX] {
        let text = stands.replacen(&format!("{AT_US}"), &format!("{ahead}"), 1);
        assert_ne!(text, stands);
        played.lays("overwrite", &text);
        assert_eq!(played.back(500_000, |_| ()), refused(), "{ahead}");
    }
    let asked = || {
        let ask: Value = serde_json::from_str(&played.text(ASK).unwrap()).unwrap();
        let stated = ["asked_wait_us", "overwrite_ask"].map(|member| ask.get(member).cloned());
        (ask["act"].clone(), stated)
    };
    played.gone("overwrite");
    played.over(|of| played.lays("overwrite", &overwrite_of(of, None)));
    assert_eq!(asked(), (json!("overwrite"), [None, None]));
    played.lays("overwrite", &stands);
    let wait_us = 500_000;
    let rows = [
        ((wait_us, wait_us - 1), (1, None), (1, false)),
        ((wait_us - 1, wait_us), (1, None), (1, false)),
        ((wait_us, wait_us), (2, None), (1, false)),
        ((wait_us, wait_us), (2, Some(2)), (1, false)),
        ((wait_us, wait_us), (1, None), (0, true)),
        ((wait_us, 0), (1, Some(2)), (1, true)),
    ];
    for (waits, names, expected) in rows {
        let laid = |of: Of| played.lays("readback", &readback_of(of, waits, names));
        let ((exit, out), seen, _) = played.back(wait_us, laid);
        let given = (exit, tagged(&out, "READBACK").is_some());
        assert_eq!(given, expected, "{waits:?}, {names:?}: {out}");
        assert_eq!(seen, Some(AT_US + wait_us));
        let stated = [json!(wait_us), json!(1)].map(Some);
        assert_eq!(asked(), (json!("readback"), stated));
        played.gone("readback");
    }
}

/// A readback is a result for the overwrite whose record it waited on. The disk's worker publishes a later overwrite
/// ahead of the readback of its blocks, so the command that finds another overwrite behind an exact answer exits 1 with
/// no line, also where the answer states a whole wait. An unequal extent is told all the same.
#[test]
fn an_exact_readback_behind_another_overwrite_than_the_one_it_waited_on_is_no_result() {
    let played = Played::new();
    let stands = overwrite_of(played.of(1), None);
    for (later, unequal, expected) in [
        (true, None, (1, false)),
        (true, Some(1), (1, true)),
        (false, None, (0, true)),
    ] {
        played.lays("overwrite", &stands);
        let answer = |of: Of| {
            if later {
                let ask = of.ask - 1;
                played.lays("overwrite", &overwrite_of(Of { ask, ..of.clone() }, None));
            }
            played.lays("readback", &readback_of(of, (0, 0), (1, unequal)));
        };
        // The ask of the later overwrite stands between the one that was read and the readback's.
        let ask = played.of(played.asked().unwrap_or(1) + 1);
        let act = Act::Overwrite;
        played.lays(ASK, &line(&Ask { of: ask, act }));
        let ((exit, out), ..) = played.back(0, answer);
        let given = (exit, tagged(&out, "READBACK").is_some());
        assert_eq!(given, expected, "{later} {unequal:?}: {out}");
        played.gone("readback");
    }
}

/// Records that wait for the worker together are handed over in the order in which the disk left them, whatever their
/// kinds. So the record of a later overwrite stands ahead of the record of a readback of its blocks, which `readback`
/// relies on where it holds an answer to the overwrite that it waited on. A desk that handed over the newest record
/// first would publish the readback's ahead of the overwrite's.
#[test]
fn records_that_wait_together_are_published_in_the_order_in_which_the_disk_left_them() {
    let handed = Arc::new(Mutex::new(Vec::new()));
    let notes = Arc::clone(&handed);
    AHEAD.set(Some(Box::new(move |piece| {
        if let Piece::Record { kind, .. } = piece {
            notes.lock().unwrap().push(*kind);
        }
    })));
    let setup = owner_setup();
    let desk = armed(&setup, 0);
    let of = |ask: u64| Of {
        form: FORM,
        run: RUN.to_owned(),
        cycle: CYCLE,
        ordinal: 1,
        started: digest(&setup.state),
        session: SESSION,
        ask,
    };
    let overwrite = |ask: u64| verified_of(of(ask), None);
    let readback = |ask: u64| Readback {
        of: of(ask),
        asked_wait_us: 0,
        waited_us: 0,
        extents: rows(None),
        overwrite_ask: 1,
    };
    desk.borrow_mut().put(&overwrite(1));
    desk.borrow_mut().put(&readback(2));
    turn(&desk);
    desk.borrow_mut().put(&readback(3));
    desk.borrow_mut().put(&overwrite(4));
    turn(&desk);
    let order = ["overwrite", "readback", "readback", "overwrite"];
    assert_eq!(*handed.lock().unwrap(), order);
}

/// A record at this start's name of another session than its accepted open contradicts that open, and one of another
/// start record is an earlier launch's. Neither command reads one as none: each exits 1 with no line and asks for
/// nothing, since the next answer would take the record's name. A stream begun behind the overwrite wrote over its blocks,
/// which ends a readback in the same way ahead of its wait.
#[test]
fn a_record_of_another_session_and_a_stream_behind_the_overwrite_end_a_check_ahead_of_its_ask() {
    let played = Played::new();
    let changes: [&dyn Fn(&mut Of); 2] = [&|of| of.session += 1, &|of| of.started = "0".repeat(64)];
    let exact = overwrite_of(played.of(1), None);
    let further = || [played.over(|_| ()), played.back(0, |_| ())];
    for (at, change) in changes.into_iter().enumerate() {
        let another = |ask| {
            let mut of = played.of(ask);
            change(&mut of);
            of
        };
        played.lays("overwrite", &overwrite_of(another(1), None));
        assert_eq!(
            further(),
            [refused(), refused()],
            "another tenure's overwrite, {at}"
        );
        played.lays("overwrite", &exact);
        let foreign = readback_of(another(2), (0, 0), (1, Some(1)));
        played.lays("readback", &foreign);
        assert_eq!(
            further(),
            [refused(), refused()],
            "another tenure's readback, {at}"
        );
        assert_eq!(played.text("readback"), Some(foreign));
        played.gone("readback");
    }
    let stream = |ask| stream_of(played.of(ask));
    played.lays("overwrite", &overwrite_of(played.of(2), None));
    played.lays("pending", &stream(3));
    assert_eq!(
        played.back(500_000, |_| ()),
        refused(),
        "a stream behind it"
    );
    played.lays("pending", &stream(1));
    let laid = |of: Of| played.lays("readback", &readback_of(of, (0, 0), (2, None)));
    assert_eq!(played.back(0, laid).0.0, 0, "a stream ahead of it");
}

/// One takeover's command at a time asks a start. A second one that comes between an ask and its answer exits 2, prints
/// no line and leaves the standing ask, for each of the commands, and the first takes its answer. Two commands that read
/// the same records would take one number and both pass on the one answer to it.
#[test]
fn a_second_command_beside_one_that_waits_for_its_answer_exits_2_and_leaves_its_ask() {
    let played = Played::new();
    let refused = || ((2, String::new()), None, AT_US);
    let beside = |of: Of| {
        let stood = played.text(ASK);
        let further = [
            played.streams(),
            played.over(|_| ()),
            played.back(0, |_| ()),
        ];
        assert_eq!(further, [refused(), refused(), refused()]);
        assert_eq!(played.text(ASK), stood);
        played.lays("overwrite", &overwrite_of(of, None));
    };
    let ((exit, out), ..) = played.over(beside);
    assert_eq!(
        (exit, tagged(&out, "OVERWRITE").is_some()),
        (0, true),
        "{out}"
    );
    let laid = |of: Of| {
        let text = readback_of(of, (0, 0), (played.held(), None));
        played.lays("readback", &text);
    };
    assert_eq!(
        played.back(0, laid).0.0,
        0,
        "behind the first command's end"
    );
}

/// An entry of another kind that takes the name of a directory above the state directory, behind the command's walk of
/// that path, ends the command with 2 at once. An open that waited on a FIFO there would hold it up with no limit: the
/// case then frees it behind 20 seconds and fails.
#[test]
fn a_fifo_that_takes_a_name_above_the_state_directory_ends_a_command_at_once() {
    let played = Played::new();
    let setup = owner_setup();
    let above = setup.state.join("above");
    let mut exercise = played.exercise.clone();
    exercise.base.state = above.join("state");
    let private = |dir: &Path| {
        std::fs::create_dir(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    private(&above);
    private(&exercise.base.state);
    let (ended, waits) = std::sync::mpsc::channel::<()>();
    let fifo = above.clone();
    let watch = std::thread::spawn(move || {
        let held = waits.recv_timeout(Duration::from_secs(20)) == Err(RecvTimeoutError::Timeout);
        if held {
            let mut write = std::fs::OpenOptions::new();
            drop(write.write(true).custom_flags(libc::O_NONBLOCK).open(fifo));
        }
        held
    });
    let taken = above.clone();
    WALKED.set(Some(Box::new(move |_| {
        if taken.is_dir() {
            std::fs::rename(&taken, taken.with_file_name("gone")).unwrap();
            let name = CString::new(taken.as_os_str().as_bytes()).unwrap();
            // SAFETY: `name` is a string that ends with a zero byte and outlives the call.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        }
    })));
    let by = (own_euid(), Form::Own);
    let given = played.answering(
        |_| (),
        |timing, out| overwrite(&exercise, by, shape().bytes, timing, out),
    );
    WALKED.set(None);
    drop(ended);
    assert!(!watch.join().unwrap(), "the command waited on the FIFO");
    assert_eq!(given, ((2, String::new()), None, AT_US));
    assert!(!above.is_dir(), "the FIFO took the name behind the walk");
}

/// The wait is 2,000 ms where the variable is unset or empty, and a whole number of milliseconds below the
/// command's limit elsewhere. One read of the variable gives both, so a value that changes between two reads gives none.
#[test]
fn the_readback_s_wait_is_two_seconds_or_the_named_one_below_the_limit() {
    let read = |word: Option<&'static str>| {
        let var = move |name: &str| {
            let set = word.filter(|_| name == "KESTRIKE_CELL_READBACK_MS");
            set.map(OsString::from)
        };
        waited(&var, 30)
    };
    let words = [None, Some(""), Some("0"), Some("500"), Some("29999")];
    let waits = [2_000_000, 2_000_000, 0, 500_000, 29_999_000];
    assert_eq!(words.map(read), waits.map(Ok));
    let reads = Cell::new(0);
    let once = |_: &str| {
        reads.set(reads.get() + 1);
        Some(OsString::from("500"))
    };
    assert_eq!((waited(&once, 30), reads.get()), (Ok(500_000), 1));
    for word in ["30000", "18446744073709551615", "-1", "2s"] {
        let refused = read(Some(word)).unwrap_err();
        assert!(
            refused.starts_with("KESTRIKE_CELL_READBACK_MS"),
            "{refused}"
        );
    }
}
