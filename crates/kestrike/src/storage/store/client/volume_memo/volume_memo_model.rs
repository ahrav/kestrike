//! Loom model of the volume memo's shared record (SHARED-IS-FIXED): one thread holds a record a read returned,
//! looks at it, copies its handle, looks again and drops both handles, as the owner thread does with a View's
//! record, while the thread that holds the memo, as the lane thread holds the client, reads changed bytes through
//! the production [`VolumeMemo::decoded`] and then the same bytes again, over every order of the record's count
//! steps: the holder's copy and its drops against the memo's question of whether it is the one holder, its
//! allocation and its copies.
//!
//! Properties, in every execution: the held record reads the record its read returned at each of the holder's
//! three looks; the read behind the change returns the decode of the changed bytes, and the next read returns
//! that allocation; a changed record stands in the allocation the memo kept only where the holder's last drop
//! began before the read returned; the memo keeps the decode of its kept bytes. Loom's own checks hold with them:
//! no allocation of an execution outlives it. Over all executions the read behind the change finds the record
//! held in some and finds the memo its one holder in some.
//!
//! Bounds: loom 0.7.2 with no preemption bound, two threads, one held record with two handles, one changed read
//! and one read of the kept bytes behind it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc as Witness, Mutex};

use loom::thread;

use super::{Arc, VolumeMemo};
use crate::failover::records::{CodecError, Record, VolumeRecord};
use crate::failover::takeover::tests::with_c_and_b;
use crate::storage::store_tests::shard;

/// The record the first read returns, and the record another writer stores behind it, which names its shard.
fn records() -> (VolumeRecord, VolumeRecord) {
    let stood = with_c_and_b();
    let written = VolumeRecord {
        shard: Some(shard()),
        ..stood.clone()
    };
    (stood, written)
}

/// The memo's read of `bytes`: the production body, or a planted fault.
type Decoded = fn(&mut VolumeMemo, Vec<u8>) -> Result<Arc<VolumeRecord>, CodecError>;

/// A planted fault: a memo that writes a changed record into the kept allocation without asking whether a read
/// still holds it.
fn decoded_over_a_holder(
    memo: &mut VolumeMemo,
    bytes: Vec<u8>,
) -> Result<Arc<VolumeRecord>, CodecError> {
    let Some(kept) = (memo.0.as_deref_mut()).filter(|kept| *kept.bytes != *bytes) else {
        return memo.decoded(bytes);
    };
    let value = VolumeRecord::decode(&bytes)?;
    // SAFETY: loom runs one model thread at a time and switches threads only at a loom operation, so no borrow of
    // the record is live across this write; the allocation is the kept one, which the memo holds.
    unsafe { *Arc::as_ptr(&kept.value).cast_mut() = value };
    kept.bytes = bytes.into_boxed_slice();
    Ok(Arc::clone(&kept.value))
}

/// What the executions reached: a read behind the change that found the record held, and one that found the memo
/// its one holder.
#[derive(Default, Clone, Copy)]
struct Seen {
    held: bool,
    sole: bool,
}

/// One execution: the holder's three looks and its two drops on one thread, the changed read and the read behind it on
/// the thread that holds the memo. Every check runs behind the holder's join: a panic that left a model thread
/// unfinished would drop its record outside the execution.
fn history(decoded: Decoded, seen: &Mutex<Seen>) {
    let (stood, written) = records();
    let mut memo = VolumeMemo::default();
    let held = decoded(&mut memo, stood.encode()).expect("the first record decodes");
    let kept = Arc::as_ptr(&held);
    // Set before the holder's last drop begins. It is no loom object, so it adds no step to the schedules.
    let dropping = Witness::new(AtomicBool::new(false));
    let holder = thread::spawn({
        let dropping = Witness::clone(&dropping);
        move || {
            let first = *held == stood;
            // A second handle of the holder's: its count steps let the memo's read land between the looks.
            let copy = Arc::clone(&held);
            let second = *copy == stood;
            drop(held);
            let third = *copy == stood;
            dropping.store(true, Ordering::SeqCst);
            drop(copy);
            first && second && third
        }
    });
    let changed = decoded(&mut memo, written.encode()).expect("the written record decodes");
    let in_place = Arc::as_ptr(&changed) == kept;
    let dropping = dropping.load(Ordering::SeqCst);
    let again = decoded(&mut memo, written.encode()).expect("the kept bytes are served");
    let unchanged = holder.join().expect("the holder ends");
    assert!(
        unchanged,
        "a held record reads the record its read returned at each look"
    );
    assert_eq!(
        *changed, written,
        "a read behind a change returns the written record"
    );
    assert!(
        !in_place || dropping,
        "a changed record stands in the kept allocation only once its holder lets go"
    );
    assert!(
        Arc::ptr_eq(&changed, &again),
        "a read of the kept bytes returns the kept allocation"
    );
    let (bytes, value) = memo.kept().expect("the memo keeps the written record");
    assert_eq!(VolumeRecord::decode(bytes).as_ref(), Ok(value));
    let mut seen = seen.lock().unwrap();
    seen.held |= !in_place;
    seen.sole |= in_place;
}

/// The production memo under every order of the holder's drop and the changed read. Some execution finds the
/// record held and keeps the written one in a new allocation, and some finds the memo its one holder and
/// replaces the record where it stands.
#[test]
fn a_held_record_keeps_its_value_while_the_memo_reads_a_change_on_another_thread() {
    let seen = Witness::new(Mutex::new(Seen::default()));
    let witnessed = Witness::clone(&seen);
    loom::model(move || history(VolumeMemo::decoded, &witnessed));
    let seen = *seen.lock().unwrap();
    assert!(seen.held, "no changed read found the record held");
    assert!(seen.sole, "no changed read found the memo the one holder");
}

/// Control: a memo that writes the changed record over a record a read still holds changes it under its holder.
#[test]
#[should_panic(expected = "a held record reads the record its read returned at each look")]
fn negative_control_a_memo_that_writes_over_a_held_record_changes_it_under_its_holder() {
    let seen = Witness::new(Mutex::new(Seen::default()));
    loom::model(move || history(decoded_over_a_holder, &seen));
}
