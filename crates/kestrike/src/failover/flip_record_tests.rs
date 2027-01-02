//! A flip maps a shard record to exactly the record of the next generation under the spare.
//!
//! A shard record at generation g with `E = 1`, a spare on another host, a standby, a named checkpoint with a
//! nonzero cut and a nonempty ancestry is flipped. `flipped` returns exactly the record of g + 1 whose active
//! volume and owner are the spare's, with `E = 0`, no spare, no standby, no checkpoint, cut 0 and the empty
//! ancestry, and the input's shard, `B`, `C_page` and namespace. The refusals follow: `NoSpare` without a
//! spare and for a spare that is the active volume, `GenerationExhausted` at g = 2^32 - 2 and 2^32 - 1, a
//! flip from 2^32 - 3 to 2^32 - 2, and `NoSpare` when both refusals apply. The record `at` builds at each of
//! those generations is one the shard record's decode returns: the populated record with its checkpoint and its
//! ancestry suffix in a session of its own generation, and at 2^32 - 1, where no session activates, the
//! fixture's plain record. A record whose spare is the active volume, at any generation here, is not one decode
//! returns: decode refuses such a spare, and `flipped` refuses it by its own comparison of the two volumes. The
//! store half writes the populated record, flips it through `Client::flip` and reads that value back from the
//! store; a flip of the flipped record, which names no spare, refuses with the stored record and its version
//! unchanged and without a store request. A transfer of the populated record writes the digest it is given, a
//! designation keeps it, and a bump, a takeover, a transfer with none, a dropped checkpoint and a flip each store a
//! record without one (HANDED-ONCE). The last test flips the fixture's plain record, which has nothing to
//! clear, and shows that the populated input differs from it in every field the flip clears.

use super::flip::{FlipRefusal, bumped, designated, dropped, flipped, taken_over, transferred};
use super::records::{
    Ancestry, Handed, Host, NamedCheckpoint, Reach, Record, ShardRecord, Suffix, VolumeId,
};
use super::retire::Target;
use crate::net::ownership::ShardGeneration;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Key, Store, StoreError, Unavailable};
use crate::storage::store_tests::{OWNER, SPARE, client, record, shard, stored};

/// A host that is neither the fixture's owner nor its spare's host.
const STANDBY: u64 = 13;

fn generation(value: u64) -> ShardGeneration {
    ShardGeneration::new(value).unwrap()
}

/// The fixture record at generation `g` with a value in every field a flip clears: `E = 1`, a standby, a named
/// checkpoint, a nonzero cut and one ancestry suffix. The checkpoint and the suffix carry the session of `g`'s
/// first attempt, as the record's decode requires of a suffix.
fn populated_at(g: u64) -> ShardRecord {
    let named = NamedCheckpoint {
        slot: 1,
        session: (g << 32) | 2,
        capture: 1,
        units: 4,
    };
    ShardRecord {
        generation: generation(g),
        attempts: 1,
        checkpoint: Some(named),
        cut: 9,
        ancestry: Ancestry::new(&[Suffix {
            session: named.session,
            start: 9,
            certified: 12,
            end: 12,
        }])
        .unwrap(),
        standby: Some(Host::new(STANDBY).unwrap()),
        ..record()
    }
}

/// The populated record at the fixture's generation.
fn populated() -> ShardRecord {
    populated_at(record().generation.get())
}

/// The record expected of a flip of `read` to the spare `(volume, host)`, every field written out.
fn expected(read: &ShardRecord, (volume, host): (VolumeId, Host)) -> ShardRecord {
    ShardRecord {
        shard: read.shard,
        generation: generation(read.generation.get() + 1),
        active: volume,
        owner: host,
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: read.pages,
        page_cap: read.page_cap,
        namespace: read.namespace,
        ancestry: Ancestry::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
        handed: None,
    }
}

#[test]
fn a_flip_of_a_populated_record_writes_the_next_generation_with_every_tenure_field_cleared() {
    let read = populated();
    let spare = read.spare.expect("premise: the fixture names a spare");
    // Premises: the input holds a value in every field the flip clears, and its spare is another volume on
    // another host, so a result equal to `expected` shows each clearing and each move.
    assert!(read.attempts > 0, "premise: E > 0");
    assert!(read.standby.is_some(), "premise: a standby");
    assert!(read.checkpoint.is_some(), "premise: a named checkpoint");
    assert!(read.cut > 0, "premise: a nonzero cut");
    assert_ne!(read.ancestry, Ancestry::default(), "premise: an ancestry");
    assert_ne!(spare.0, read.active, "premise: the spare is another volume");
    assert_ne!(spare.1, read.owner, "premise: the spare is on another host");
    assert_eq!(
        (spare.1.get(), read.owner.get(), read.generation.get()),
        (SPARE, OWNER, 3),
        "premise: the fixture's owner, spare host and generation"
    );

    let wanted = expected(&read, spare);
    assert_eq!(
        flipped(&read),
        Ok(wanted),
        "(g, V_g, owner, E) flips to (g + 1, V_s, spare host, 0) with no spare, standby, checkpoint, \
         cut or ancestry, and the shard, B, C_page and namespace carried over"
    );
    assert_eq!(
        (wanted.generation.get(), wanted.active, wanted.owner.get()),
        (4, VolumeId::new("vol-0b").unwrap(), SPARE),
        "the expected record names generation g + 1 and the spare"
    );
}

#[test]
fn a_flip_refuses_no_spare_before_an_exhausted_generation() {
    let last = u64::from(u32::MAX);
    // No session activates at generation 2^32 - 1, so the record there is the fixture's plain one, with `E = 0`
    // and no checkpoint or ancestry.
    let at = |g: u64| {
        if g == last {
            ShardRecord {
                generation: generation(last),
                ..record()
            }
        } else {
            populated_at(g)
        }
    };
    let spare = populated().spare.unwrap();
    for g in [last - 2, last - 1, last] {
        assert_eq!(
            ShardRecord::decode(&at(g).encode()),
            Ok(at(g)),
            "premise: the record at g = {g} is one the shard record's decode returns"
        );
    }

    let none = ShardRecord {
        spare: None,
        ..populated()
    };
    assert_eq!(
        flipped(&none),
        Err(FlipRefusal::NoSpare),
        "a record without a spare refuses NoSpare"
    );
    let own = ShardRecord {
        spare: Some((populated().active, spare.1)),
        ..populated()
    };
    assert_eq!(
        flipped(&own),
        Err(FlipRefusal::NoSpare),
        "a spare that is the active volume is no spare"
    );

    assert_eq!(
        flipped(&at(last - 2)),
        Ok(expected(&at(last - 2), spare)),
        "g = 2^32 - 3 flips to 2^32 - 2, the last generation a session activates"
    );
    assert_eq!(
        flipped(&at(last - 2)).map(|next| next.generation.get()),
        Ok(last - 1)
    );
    assert_eq!(
        flipped(&at(last - 1)),
        Err(FlipRefusal::GenerationExhausted),
        "g + 1 = 2^32 - 1 refuses GenerationExhausted"
    );
    assert_eq!(
        flipped(&at(last)),
        Err(FlipRefusal::GenerationExhausted),
        "g = 2^32 - 1 refuses GenerationExhausted"
    );

    for g in [last - 1, last] {
        let both = ShardRecord {
            spare: None,
            ..at(g)
        };
        assert_eq!(
            flipped(&both),
            Err(FlipRefusal::NoSpare),
            "NoSpare comes before GenerationExhausted at g = {g}"
        );
        let both = ShardRecord {
            spare: Some((at(g).active, spare.1)),
            ..at(g)
        };
        assert_eq!(
            flipped(&both),
            Err(FlipRefusal::NoSpare),
            "NoSpare comes before GenerationExhausted at g = {g} for a spare that is the active volume"
        );
    }
}

#[test]
fn a_flip_through_the_client_leaves_the_flipped_record_in_the_store() {
    let read_value = populated();
    let spare = read_value.spare.unwrap();
    // Everything the store and its clients hold is read into values before the first assertion.
    let (before, flip, after, refusal, settled, armed, pending) = {
        let store = Shared::new();
        let mut reconciler = client(&store);
        reconciler.create_shard(read_value).unwrap();
        let before = stored(&store).1;
        let read = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let flip = reconciler
            .flip(&read)
            .map(|flipped| (flipped.shard(), flipped.generation()));
        let after = stored(&store);
        // The flipped record names no spare, so a flip of it refuses before any request. `settled` is the store
        // behind that refusal. The flip then runs again under a scheduled unavailable arm, which the next store
        // request takes, so the read behind it returns `Unavailable` only when the flip issued none.
        let again = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let refusal = reconciler.flip(&again).err();
        let settled = stored(&store);
        store.schedule(Arm::Unavailable);
        let armed = reconciler.flip(&again).err();
        let pending = store.clone().read(&Key::Shard(shard()));
        (before, flip, after, refusal, settled, armed, pending)
    };
    assert_eq!(
        before, read_value,
        "premise: the store holds the populated record"
    );
    assert_eq!(
        after.1,
        expected(&read_value, spare),
        "Client::flip leaves flipped's record in the store"
    );
    assert_eq!(
        flip,
        Ok((shard(), generation(read_value.generation.get() + 1))),
        "the flip reports the shard and generation g + 1"
    );
    assert_eq!(
        refusal,
        Some(StoreError::Flip(FlipRefusal::NoSpare)),
        "the flipped record names no spare"
    );
    assert_eq!(
        settled, after,
        "the refused flip leaves the stored record and its version as they were"
    );
    assert_eq!(
        armed,
        Some(StoreError::Flip(FlipRefusal::NoSpare)),
        "the flipped record names no spare under a scheduled arm"
    );
    assert_eq!(
        pending,
        Err(Unavailable),
        "the refused flip issued no request: the scheduled arm is still pending"
    );
}

#[test]
fn a_transfer_alone_writes_a_digest_and_every_start_flip_and_drop_clears_it() {
    let read = ShardRecord {
        attempts: 2,
        ..populated()
    };
    let (owner, standby) = (read.owner, read.standby.expect("premise: a standby"));
    let digest = Some(Handed::new([7; 16]));
    let transfer = (read.shard, Target::of(&read));
    let handed = transferred(&read, transfer, standby, digest).expect("the transfer");
    assert_eq!(handed.handed, digest, "a transfer");
    let handed = designated(&handed, Target::of(&handed), owner).expect("the designation");
    assert_eq!(handed.handed, digest, "a designation");
    let own = Target::of(&handed);
    let named = handed.checkpoint.expect("premise: a named checkpoint");
    for (what, next) in [
        ("a bump", bumped(&handed)),
        ("a takeover", taken_over(&handed, own, owner)),
        (
            "a transfer with none",
            transferred(&handed, (read.shard, own), owner, None),
        ),
        ("a dropped checkpoint", dropped(&handed, own, named)),
    ] {
        assert_eq!(next.map(|next| next.handed), Ok(None), "{what}");
    }
    assert_eq!(flipped(&handed).map(|next| next.handed), Ok(None), "a flip");
}

#[test]
fn a_flip_of_the_plain_fixture_has_nothing_to_clear() {
    // The fixture's own record, with E = 0 and no standby, checkpoint, cut or ancestry, flips to
    // the same value as the populated one, so the populated input is what shows the clearing.
    let plain = record();
    let spare = plain.spare.unwrap();
    assert_eq!(
        (
            plain.attempts,
            plain.standby,
            plain.checkpoint,
            plain.cut,
            plain.ancestry
        ),
        (0, None, None, 0, Ancestry::default()),
        "premise: the plain fixture holds the cleared value in every field a flip clears"
    );
    assert_eq!(flipped(&plain), Ok(expected(&plain, spare)));
    assert_eq!(flipped(&plain), flipped(&populated()));
}
