//! `Record::succeeds` names the first successor rule a next value breaks.
//!
//! SUCCESSOR-RULES: `Record::succeeds` refuses a next value of a shard record, a volume record or a coverage
//! page that breaks a successor rule and names the first rule it breaks.
//!
//! Each test holds a table of next values over one prior value, every next value built by changing the fields
//! its row names, with the verdict the rules give written beside it. A row changes one clause of the rules, or
//! two when it shows which rule is named first; a row that adds a pair also appends the attach the pair pins,
//! since the codec admits no pair without one. The rows marked "strictly later" keep the named checkpoint's
//! `(session, capture)` and move something else the Checkpoint rule covers.

use core::num::{NonZeroU16, NonZeroU32};

use crate::net::ownership::{Shard, ShardGeneration, session_of};

use super::evidence::Pair;
use super::identity::{Exhid, Key};
use super::records::{
    Ancestry, AttachmentEvent, CoveragePage, CreationSource, ERA, EventKind, Host, Layout, Lineage,
    Modification, NamedCheckpoint, Namespace, Record, RecordedPair, ShardRecord, SuccessorRule,
    Suffix, VolumeId, VolumeRecord, VolumeState,
};

/// The shard record's generation `g`.
const G: u32 = 3;
/// The shard record's attempt counter `E`, so its current session is `(G, 2E) = (3, 10)`.
const E: u32 = 5;

/// The session `g * 2^32 + epoch` of the shard's generation.
fn session(epoch: u32) -> u64 {
    session_of(G, epoch)
}

fn suffix(epoch: u32, start: u64, certified: u64, end: u64) -> Suffix {
    Suffix {
        session: session(epoch),
        start,
        certified,
        end,
    }
}

fn chain(suffixes: &[Suffix]) -> Ancestry {
    Ancestry::new(suffixes).expect("premise: the chain is within MAX_CHAIN")
}

fn host(value: u64) -> Host {
    Host::new(value).expect("premise: a nonzero host")
}

fn volume_id(name: &str) -> VolumeId {
    VolumeId::new(name).expect("premise: a canonical volume name")
}

fn named(epoch: u32, capture: u32) -> NamedCheckpoint {
    NamedCheckpoint {
        slot: 2,
        session: session(epoch),
        capture,
        units: 40,
    }
}

/// A shard record of generation 3 at `E = 5` that names checkpoint `((3, 10), 9)` at cut 100 over two suffixes: one
/// of session `(3, 8)` over `[90, 140)` and one of the current session `(3, 10)` over `[140, 160)` certified to 150.
fn shard() -> ShardRecord {
    ShardRecord {
        shard: Shard::new(7).expect("premise: a nonzero shard"),
        generation: ShardGeneration::new(u64::from(G)).expect("premise: a generation in range"),
        active: volume_id("vol-0a"),
        owner: host(11),
        attempts: E,
        spare: Some((volume_id("vol-0b"), host(12))),
        checkpoint: Some(named(10, 9)),
        cut: 100,
        pages: NonZeroU16::new(4).expect("premise: a nonzero page count"),
        page_cap: NonZeroU32::new(65536).expect("premise: a nonzero page cap"),
        namespace: Namespace::new([0x11; 16]).expect("premise: a nonzero namespace"),
        ancestry: chain(&[suffix(8, 90, 140, 140), suffix(10, 140, 150, 160)]),
        standby: None,
        reach: crate::failover::records::Reach::Shared,
        label: None,
        binding: None,
    }
}

fn recorded(host_id: u64, tag: u8, attach: u32) -> RecordedPair {
    RecordedPair {
        host: host(host_id),
        pair: Pair {
            exhid: Exhid::new([tag; 16]).expect("premise: a nonzero host identifier"),
            key: Key::decode((3 << 32) | 7).expect("premise: a key of epoch 3 and incarnation 7"),
        },
        attach,
        limits: None,
    }
}

fn event(seq: u32, kind: EventKind, host_id: u64) -> AttachmentEvent {
    AttachmentEvent {
        seq,
        kind,
        host: host(host_id),
        era: ERA,
        instance: None,
    }
}

/// An active volume record compacted to its events 2 and 3, a force detach and the attach of host 12, with one
/// recorded pair pinned to that attach, a modification in progress and a fence at session `(3, 10)`.
fn volume() -> VolumeRecord {
    VolumeRecord {
        volume: volume_id("vol-0b"),
        state: VolumeState::Active,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: Some(Modification::InProgress),
        layout: Layout {
            units: 2_455_207,
            slots: 3,
            slot_units: 818_402,
            entries: 1 << 25,
        },
        next: 4,
        forced: true,
        fence: session(10),
        pairs: vec![recorded(12, 0xE1, 3)],
        events: vec![
            event(2, EventKind::Force, 9),
            event(3, EventKind::Attach, 12),
        ],
        shard: None,
    }
}

/// One row of a table: what the next value changes, the value, and the verdict the rules give.
type Row<R> = (&'static str, R, Result<(), SuccessorRule>);

/// Every row of `table` whose verdict from `succeeds` over `prior` differs from the row's.
fn disagreements<R: Record>(prior: &R, table: &[Row<R>]) -> Vec<String> {
    table
        .iter()
        .filter_map(|(what, next, expected)| {
            let got = next.succeeds(prior);
            (got != *expected)
                .then(|| format!("{what}: succeeds gave {got:?}, the rule gives {expected:?}"))
        })
        .collect()
}

/// A shard record keeps its shard, `B`, `C_page`, namespace, `(g, active volume, owner, E)` and standby; each change
/// is refused under its own rule, and a value that changes two names the earlier rule.
#[test]
fn a_shard_record_successor_keeps_its_creation_fields_and_its_tenure() {
    let prior = shard();
    let other_shard = Shard::new(8).expect("premise: a nonzero shard");
    let pages = NonZeroU16::new(5).expect("premise: a nonzero page count");
    let page_cap = NonZeroU32::new(65537).expect("premise: a nonzero page cap");
    let namespace = Namespace::new([0x22; 16]).expect("premise: a nonzero namespace");
    let generation =
        ShardGeneration::new(u64::from(G) + 1).expect("premise: a generation in range");
    let table: [Row<ShardRecord>; 15] = [
        ("unchanged", prior, Ok(())),
        (
            "another shard",
            ShardRecord {
                shard: other_shard,
                ..prior
            },
            Err(SuccessorRule::Identity),
        ),
        (
            "another page count",
            ShardRecord { pages, ..prior },
            Err(SuccessorRule::Pages),
        ),
        (
            "another page cap",
            ShardRecord { page_cap, ..prior },
            Err(SuccessorRule::PageCap),
        ),
        (
            "another namespace",
            ShardRecord { namespace, ..prior },
            Err(SuccessorRule::Namespace),
        ),
        (
            "another generation",
            ShardRecord {
                generation,
                ..prior
            },
            Err(SuccessorRule::Tenure),
        ),
        (
            "another active volume",
            ShardRecord {
                active: volume_id("vol-0c"),
                ..prior
            },
            Err(SuccessorRule::Tenure),
        ),
        (
            "another owner",
            ShardRecord {
                owner: host(13),
                ..prior
            },
            Err(SuccessorRule::Tenure),
        ),
        (
            "a raised E",
            ShardRecord {
                attempts: E + 1,
                ..prior
            },
            Err(SuccessorRule::Tenure),
        ),
        (
            "a named standby",
            ShardRecord {
                standby: Some(host(14)),
                ..prior
            },
            Err(SuccessorRule::Tenure),
        ),
        (
            "another shard and another page count",
            ShardRecord {
                shard: other_shard,
                pages,
                ..prior
            },
            Err(SuccessorRule::Identity),
        ),
        (
            "another page count and another page cap",
            ShardRecord {
                pages,
                page_cap,
                ..prior
            },
            Err(SuccessorRule::Pages),
        ),
        (
            "another page cap and another namespace",
            ShardRecord {
                page_cap,
                namespace,
                ..prior
            },
            Err(SuccessorRule::PageCap),
        ),
        (
            "another namespace and another owner",
            ShardRecord {
                namespace,
                owner: host(13),
                ..prior
            },
            Err(SuccessorRule::Namespace),
        ),
        (
            "another owner and a cleared checkpoint",
            ShardRecord {
                owner: host(13),
                checkpoint: None,
                cut: 0,
                ..prior
            },
            Err(SuccessorRule::Tenure),
        ),
    ];
    let found = disagreements(&prior, &table);
    assert!(
        found.is_empty(),
        "SUCCESSOR-RULES, shard record: {found:#?}"
    );
}

/// The named checkpoint and its cut change only to a checkpoint with a strictly later `(session, capture)` and a
/// cut not lower: an equal `(session, capture)` with a moved cut, another slot or another unit count is refused
/// `Checkpoint`, as are a cleared or earlier checkpoint and a lowered cut.
#[test]
fn a_shard_record_successor_moves_its_checkpoint_only_strictly_later() {
    let prior = shard();
    // A record whose checkpoint was captured under the earlier session (3, 8).
    let earlier = ShardRecord {
        checkpoint: Some(named(8, 9)),
        ..prior
    };
    let table: [Row<ShardRecord>; 12] = [
        (
            "a cleared checkpoint beside the kept cut",
            ShardRecord {
                checkpoint: None,
                ..prior
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "an earlier capture of the same session",
            ShardRecord {
                checkpoint: Some(named(10, 8)),
                ..prior
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "an earlier session with a later capture",
            ShardRecord {
                checkpoint: Some(named(8, 20)),
                ..prior
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "strictly later: the same (session, capture) in another slot",
            ShardRecord {
                checkpoint: Some(NamedCheckpoint {
                    slot: 1,
                    ..named(10, 9)
                }),
                ..prior
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "strictly later: the same (session, capture) with another unit count",
            ShardRecord {
                checkpoint: Some(NamedCheckpoint {
                    units: 41,
                    ..named(10, 9)
                }),
                ..prior
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "strictly later: a raised cut under the unchanged checkpoint",
            ShardRecord { cut: 101, ..prior },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "a lowered cut under the unchanged checkpoint",
            ShardRecord { cut: 99, ..prior },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "a lowered cut under a later capture",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 99,
                ..prior
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "strictly later and first: a raised cut under the unchanged checkpoint with a kept suffix moved",
            ShardRecord {
                cut: 101,
                ancestry: chain(&[suffix(8, 91, 140, 140), suffix(10, 140, 150, 160)]),
                ..prior
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "a later capture in another slot with another unit count and a raised cut",
            ShardRecord {
                checkpoint: Some(NamedCheckpoint {
                    slot: 0,
                    session: session(10),
                    capture: 10,
                    units: 41,
                }),
                cut: 120,
                ..prior
            },
            Ok(()),
        ),
        (
            "a later capture at the same cut",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                ..prior
            },
            Ok(()),
        ),
        (
            "a later capture whose cut drops the leading suffix",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 140,
                ancestry: chain(&[suffix(10, 140, 150, 160)]),
                ..prior
            },
            Ok(()),
        ),
    ];
    let mut found = disagreements(&prior, &table);
    let later_session: [Row<ShardRecord>; 1] = [(
        "a later session with an earlier capture",
        ShardRecord {
            checkpoint: Some(named(10, 1)),
            ..earlier
        },
        Ok(()),
    )];
    found.extend(disagreements(&earlier, &later_session));
    assert!(found.is_empty(), "SUCCESSOR-RULES, checkpoint: {found:#?}");
}

/// While the shard names no checkpoint, a successor holds the account the prior record holds, and the one that names
/// the next checkpoint holds none. Every other change of the account is refused `Ancestry`.
#[test]
fn a_shard_record_successor_keeps_the_account_until_it_names_a_checkpoint() {
    use crate::failover::report::FellBack;
    use crate::storage::{LoadCause, LoadRefusal};
    let account = |refusal, cause| {
        Ancestry::accounting(FellBack { refusal, cause }).expect("premise: a dropping cause")
    };
    let unnamed = ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..shard()
    };
    let prior = ShardRecord {
        ancestry: account(LoadRefusal::StaleWrite, LoadCause::Saved),
        ..unnamed
    };
    let with = |ancestry| ShardRecord { ancestry, ..prior };
    let refused = Err(SuccessorRule::Ancestry);
    let table: [Row<ShardRecord>; 7] = [
        ("the same record", prior, Ok(())),
        (
            "the spare dropped beside the kept account",
            ShardRecord {
                spare: None,
                ..prior
            },
            Ok(()),
        ),
        ("the account dropped", unnamed, refused),
        (
            "another refusal",
            with(account(LoadRefusal::Bounds, LoadCause::Saved)),
            refused,
        ),
        (
            "another cause",
            with(account(LoadRefusal::StaleWrite, LoadCause::Limit)),
            refused,
        ),
        (
            "the next checkpoint with no account",
            ShardRecord {
                checkpoint: Some(named(10, 1)),
                ..unnamed
            },
            Ok(()),
        ),
        (
            "the next checkpoint beside the kept account",
            ShardRecord {
                checkpoint: Some(named(10, 1)),
                ..prior
            },
            refused,
        ),
    ];
    let mut found = disagreements(&prior, &table);
    let added: [Row<ShardRecord>; 1] = [("an account added", prior, refused)];
    found.extend(disagreements(&unnamed, &added));
    assert!(found.is_empty(), "SUCCESSOR-RULES, account: {found:#?}");
}

/// The ancestry drops only the leading suffixes that end at or below the new cut; a kept suffix keeps its session
/// and end and only raises its certified end; only the last kept suffix of the current session extends; an
/// appended suffix is of the current session and lies after every prior suffix, continues a dropped suffix of that
/// session from its end, or starts at or after the prior cut when the prior record holds no suffix.
#[test]
fn a_shard_record_successor_keeps_and_appends_its_ancestry_by_the_rule() {
    let prior = shard();
    let with = |suffixes: &[Suffix]| ShardRecord {
        ancestry: chain(suffixes),
        ..prior
    };
    let (old, own) = (suffix(8, 90, 140, 140), suffix(10, 140, 150, 160));
    let table: [Row<ShardRecord>; 19] = [
        (
            "a kept suffix dropped while it ends above the cut",
            with(&[old]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a kept suffix with another start",
            with(&[old, suffix(10, 141, 150, 160)]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a kept suffix of another session",
            with(&[suffix(6, 90, 140, 140), own]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a kept suffix certified lower",
            with(&[old, suffix(10, 140, 149, 160)]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a kept suffix certified higher",
            with(&[old, suffix(10, 140, 155, 160)]),
            Ok(()),
        ),
        (
            "the last kept suffix, of the current session, extended",
            with(&[old, suffix(10, 140, 150, 170)]),
            Ok(()),
        ),
        (
            "the last kept suffix shortened",
            with(&[old, suffix(10, 140, 150, 155)]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a kept suffix that is not the last extended",
            with(&[suffix(8, 90, 140, 145), own]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a second suffix of the current session appended after a kept one",
            with(&[old, own, suffix(10, 160, 160, 170)]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a later cut that drops both suffixes, continued from the dropped end",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 160,
                ..with(&[suffix(10, 160, 160, 170)])
            },
            Ok(()),
        ),
        (
            "a later cut that drops both suffixes, continued from below the dropped end",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 160,
                ..with(&[suffix(10, 159, 159, 170)])
            },
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a later cut inside the last suffix, of the current session, which starts at that cut",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 145,
                ..with(&[suffix(10, 145, 150, 160)])
            },
            Ok(()),
        ),
        (
            "a later cut at the last suffix's certified end, where the suffix starts",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 150,
                ..with(&[suffix(10, 150, 150, 160)])
            },
            Ok(()),
        ),
        (
            "a later cut inside the last suffix, which starts at that cut and extends its end",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 150,
                ..with(&[suffix(10, 150, 150, 170)])
            },
            Ok(()),
        ),
        (
            "a later cut inside the last suffix, which starts at that cut above its certified end",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 155,
                ..with(&[suffix(10, 155, 150, 160)])
            },
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a later cut inside the last suffix, which starts between its old start and that cut",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 150,
                ..with(&[suffix(10, 145, 150, 160)])
            },
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a later cut inside the last suffix, which starts above that cut",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 150,
                ..with(&[suffix(10, 151, 151, 160)])
            },
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a later cut inside the last suffix, which starts below its old start",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 150,
                ..with(&[suffix(10, 139, 150, 160)])
            },
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a later cut inside a kept suffix that is not the last, which starts at that cut",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 120,
                ..with(&[suffix(8, 120, 140, 140), own])
            },
            Err(SuccessorRule::Ancestry),
        ),
    ];
    let mut found = disagreements(&prior, &table);

    // A record whose current tenure has recorded no suffix yet: the one suffix is the predecessor's.
    let before = with(&[old]);
    let appended: [Row<ShardRecord>; 4] = [
        (
            "a suffix of the current session appended at the prior end",
            with(&[old, suffix(10, 140, 140, 150)]),
            Ok(()),
        ),
        (
            "a suffix of the current session appended below the prior end",
            with(&[old, suffix(10, 139, 139, 150)]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a suffix of the predecessor's session appended",
            with(&[old, suffix(8, 140, 140, 150)]),
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a later cut inside the predecessor's suffix, which starts at that cut",
            ShardRecord {
                checkpoint: Some(named(10, 10)),
                cut: 120,
                ..with(&[suffix(8, 120, 140, 140)])
            },
            Err(SuccessorRule::Ancestry),
        ),
    ];
    found.extend(disagreements(&before, &appended));

    // A record whose cut already lies inside its last suffix, which kept its start: the cut does not move.
    let inside = ShardRecord {
        checkpoint: Some(named(10, 10)),
        cut: 150,
        ..with(&[own])
    };
    let unmoved: [Row<ShardRecord>; 2] = [
        (
            "an unmoved cut inside the last suffix, which starts at that cut",
            ShardRecord {
                ancestry: chain(&[suffix(10, 150, 150, 160)]),
                ..inside
            },
            Err(SuccessorRule::Ancestry),
        ),
        (
            "a later capture at an unmoved cut inside the last suffix, which starts at that cut",
            ShardRecord {
                checkpoint: Some(named(10, 11)),
                ancestry: chain(&[suffix(10, 150, 150, 160)]),
                ..inside
            },
            Err(SuccessorRule::Ancestry),
        ),
    ];
    found.extend(disagreements(&inside, &unmoved));

    // A record that holds no suffix: the first one starts at or after the prior cut, 100.
    let bare = with(&[]);
    let first: [Row<ShardRecord>; 2] = [
        (
            "a first suffix that starts at the prior cut",
            with(&[suffix(10, 100, 100, 110)]),
            Ok(()),
        ),
        (
            "a first suffix that starts below the prior cut",
            with(&[suffix(10, 99, 99, 110)]),
            Err(SuccessorRule::Ancestry),
        ),
    ];
    found.extend(disagreements(&bare, &first));
    assert!(found.is_empty(), "SUCCESSOR-RULES, ancestry: {found:#?}");
}

/// A volume record keeps its volume, the shard it names, creation source, lineage and layout, compacts its events
/// only from the front, never clears its force mark, never moves its state backward, never clears a modification
/// record, never lowers its fence and drops a recorded pair only with a fence raise; a value that breaks two rules
/// names the earlier.
#[test]
fn a_volume_record_successor_obeys_each_rule_and_names_the_first() {
    let prior = volume();
    let layout = |units: u64, slots: u32, slot_units: u32, entries: u32| Layout {
        units: prior.layout.units + units,
        slots: prior.layout.slots + slots,
        slot_units: prior.layout.slot_units + slot_units,
        entries: prior.layout.entries + entries,
    };
    let (force, attach) = (
        event(2, EventKind::Force, 9),
        event(3, EventKind::Attach, 12),
    );
    let later_era = AttachmentEvent {
        era: ERA + 1,
        ..attach
    };
    let table: [Row<VolumeRecord>; 34] = [
        ("unchanged", prior.clone(), Ok(())),
        (
            "another volume",
            VolumeRecord {
                volume: volume_id("vol-0c"),
                ..prior.clone()
            },
            Err(SuccessorRule::Identity),
        ),
        (
            "a shard named where the prior record names none",
            VolumeRecord {
                shard: Shard::new(7),
                ..prior.clone()
            },
            Ok(()),
        ),
        (
            "another creation source",
            VolumeRecord {
                source: CreationSource::Foreign,
                ..prior.clone()
            },
            Err(SuccessorRule::Source),
        ),
        (
            "another lineage",
            VolumeRecord {
                lineage: Lineage::Snapshot,
                ..prior.clone()
            },
            Err(SuccessorRule::Lineage),
        ),
        (
            "another M",
            VolumeRecord {
                layout: layout(1, 0, 0, 0),
                ..prior.clone()
            },
            Err(SuccessorRule::Layout),
        ),
        (
            "another K",
            VolumeRecord {
                layout: layout(0, 1, 0, 0),
                ..prior.clone()
            },
            Err(SuccessorRule::Layout),
        ),
        (
            "another S",
            VolumeRecord {
                layout: layout(0, 0, 1, 0),
                ..prior.clone()
            },
            Err(SuccessorRule::Layout),
        ),
        (
            "another N_max",
            VolumeRecord {
                layout: layout(0, 0, 0, 1),
                ..prior.clone()
            },
            Err(SuccessorRule::Layout),
        ),
        (
            "an event appended",
            VolumeRecord {
                next: 5,
                events: vec![force, attach, event(4, EventKind::Detach, 12)],
                ..prior.clone()
            },
            Ok(()),
        ),
        (
            "the first event compacted",
            VolumeRecord {
                events: vec![attach],
                ..prior.clone()
            },
            Ok(()),
        ),
        (
            "the last event dropped",
            VolumeRecord {
                next: 3,
                events: vec![force],
                ..prior.clone()
            },
            Err(SuccessorRule::Events),
        ),
        (
            "a kept event changed",
            VolumeRecord {
                events: vec![force, later_era],
                ..prior.clone()
            },
            Err(SuccessorRule::Events),
        ),
        (
            "the first event compacted and the kept one changed",
            VolumeRecord {
                events: vec![later_era],
                ..prior.clone()
            },
            Err(SuccessorRule::Events),
        ),
        (
            "the numbering moved back",
            VolumeRecord {
                next: 3,
                events: vec![
                    event(1, EventKind::Force, 9),
                    event(2, EventKind::Attach, 12),
                ],
                ..prior.clone()
            },
            Err(SuccessorRule::Events),
        ),
        (
            "compacted past the retained events",
            VolumeRecord {
                next: 5,
                events: Vec::new(),
                ..prior.clone()
            },
            Err(SuccessorRule::Events),
        ),
        (
            "the force mark cleared",
            VolumeRecord {
                forced: false,
                ..prior.clone()
            },
            Err(SuccessorRule::Events),
        ),
        (
            "the state moved forward",
            VolumeRecord {
                state: VolumeState::Retired,
                ..prior.clone()
            },
            Ok(()),
        ),
        (
            "the state moved backward",
            VolumeRecord {
                state: VolumeState::Fresh,
                ..prior.clone()
            },
            Err(SuccessorRule::State),
        ),
        (
            "the modification completed",
            VolumeRecord {
                modification: Some(Modification::Completed),
                ..prior.clone()
            },
            Ok(()),
        ),
        (
            "the modification record cleared",
            VolumeRecord {
                modification: None,
                ..prior.clone()
            },
            Err(SuccessorRule::Modification),
        ),
        (
            "the fence lowered",
            VolumeRecord {
                fence: session(8),
                ..prior.clone()
            },
            Err(SuccessorRule::Fence),
        ),
        // A pair pins an attach of its own host that no other pair pins, so the added pair comes with the attach
        // it pins.
        (
            "a pair added for an attach appended with it",
            VolumeRecord {
                next: 5,
                events: vec![force, attach, event(4, EventKind::Attach, 9)],
                pairs: vec![
                    recorded(12, 0xE1, 3),
                    RecordedPair {
                        host: host(9),
                        pair: Pair {
                            exhid: Exhid::new([0xE2; 16])
                                .expect("premise: a nonzero host identifier"),
                            key: Key::decode((3 << 32) | 8)
                                .expect("premise: a key of epoch 3 and incarnation 8"),
                        },
                        attach: 4,
                        limits: None,
                    },
                ],
                ..prior.clone()
            },
            Ok(()),
        ),
        // Neither record needs format 3, so the added pair need not pin its host's live attach: host 9's detach
        // follows the attach the pair pins.
        (
            "a pair added for an appended attach that its host's detach follows",
            VolumeRecord {
                next: 6,
                events: vec![
                    force,
                    attach,
                    event(4, EventKind::Attach, 9),
                    event(5, EventKind::Detach, 9),
                ],
                pairs: vec![
                    recorded(12, 0xE1, 3),
                    RecordedPair {
                        host: host(9),
                        pair: Pair {
                            exhid: Exhid::new([0xE2; 16])
                                .expect("premise: a nonzero host identifier"),
                            key: Key::decode((3 << 32) | 8)
                                .expect("premise: a key of epoch 3 and incarnation 8"),
                        },
                        attach: 4,
                        limits: None,
                    },
                ],
                ..prior.clone()
            },
            Ok(()),
        ),
        (
            "the pair dropped under the same fence",
            VolumeRecord {
                pairs: Vec::new(),
                ..prior.clone()
            },
            Err(SuccessorRule::Pairs),
        ),
        (
            "the pair's pinned attach changed under the same fence",
            VolumeRecord {
                pairs: vec![recorded(12, 0xE1, 2)],
                ..prior.clone()
            },
            Err(SuccessorRule::Pairs),
        ),
        (
            "the pair dropped with a fence raise",
            VolumeRecord {
                fence: session(12),
                pairs: Vec::new(),
                ..prior.clone()
            },
            Ok(()),
        ),
        (
            "another volume and another creation source",
            VolumeRecord {
                volume: volume_id("vol-0c"),
                source: CreationSource::Foreign,
                ..prior.clone()
            },
            Err(SuccessorRule::Identity),
        ),
        (
            "another creation source and another lineage",
            VolumeRecord {
                source: CreationSource::Foreign,
                lineage: Lineage::Clone,
                ..prior.clone()
            },
            Err(SuccessorRule::Source),
        ),
        (
            "another lineage and another layout",
            VolumeRecord {
                lineage: Lineage::Clone,
                layout: layout(1, 0, 0, 0),
                ..prior.clone()
            },
            Err(SuccessorRule::Lineage),
        ),
        (
            "another layout and the force mark cleared",
            VolumeRecord {
                layout: layout(1, 0, 0, 0),
                forced: false,
                ..prior.clone()
            },
            Err(SuccessorRule::Layout),
        ),
        (
            "the force mark cleared and the state moved backward",
            VolumeRecord {
                forced: false,
                state: VolumeState::Fresh,
                ..prior.clone()
            },
            Err(SuccessorRule::Events),
        ),
        (
            "the state moved backward and the modification record cleared",
            VolumeRecord {
                state: VolumeState::Fresh,
                modification: None,
                ..prior.clone()
            },
            Err(SuccessorRule::State),
        ),
        (
            "the modification record cleared and the fence lowered with the pair dropped",
            VolumeRecord {
                modification: None,
                fence: session(8),
                pairs: Vec::new(),
                ..prior.clone()
            },
            Err(SuccessorRule::Modification),
        ),
    ];
    let mut found = disagreements(&prior, &table);
    let settled = VolumeRecord {
        modification: None,
        ..prior.clone()
    };
    let lowered: [Row<VolumeRecord>; 1] = [(
        "the fence lowered and the pair dropped",
        VolumeRecord {
            fence: session(8),
            pairs: Vec::new(),
            ..settled.clone()
        },
        Err(SuccessorRule::Fence),
    )];
    found.extend(disagreements(&settled, &lowered));
    let named = VolumeRecord {
        shard: Shard::new(7),
        ..prior.clone()
    };
    let shards: [Row<VolumeRecord>; 5] = [
        ("the named shard kept", named.clone(), Ok(())),
        (
            "another shard",
            VolumeRecord {
                shard: Shard::new(8),
                ..named.clone()
            },
            Err(SuccessorRule::Shard),
        ),
        (
            "the shard dropped",
            VolumeRecord {
                shard: None,
                ..named.clone()
            },
            Err(SuccessorRule::Shard),
        ),
        (
            "another volume and another shard",
            VolumeRecord {
                volume: volume_id("vol-0c"),
                shard: Shard::new(8),
                ..named.clone()
            },
            Err(SuccessorRule::Identity),
        ),
        (
            "another shard and another creation source",
            VolumeRecord {
                shard: Shard::new(8),
                source: CreationSource::Foreign,
                ..named.clone()
            },
            Err(SuccessorRule::Shard),
        ),
    ];
    found.extend(disagreements(&named, &shards));
    assert!(
        found.is_empty(),
        "SUCCESSOR-RULES, volume record: {found:#?}"
    );
}

/// The verdicts of `rule` on four successors of the volume record, each of which also appends a detach: a record
/// that names no shard names shard 7, and a record that names shard 7 keeps it, names shard 8 in its place, and names
/// none.
fn shard_verdicts(rule: impl Fn(&VolumeRecord, &VolumeRecord) -> bool) -> [bool; 4] {
    let unnamed = volume();
    let appended = |shard: u32| {
        let mut next = unnamed.clone();
        next.push(EventKind::Detach, host(12), ERA);
        next.shard = Shard::new(shard);
        next
    };
    let named = VolumeRecord {
        shard: Shard::new(7),
        ..unnamed.clone()
    };
    [
        rule(&appended(7), &unnamed),
        rule(&appended(7), &named),
        rule(&appended(8), &named),
        rule(&appended(0), &named),
    ]
}

fn assert_a_named_shard_stays(rule: impl Fn(&VolumeRecord, &VolumeRecord) -> bool) {
    assert_eq!(
        shard_verdicts(rule),
        [true, true, false, false],
        "a successor changes or drops the shard its prior record names"
    );
}

/// A volume record that names no shard may name one, and a record that names a shard keeps it: a successor that
/// names another shard or none is refused.
#[test]
fn a_volume_record_successor_keeps_the_shard_it_names() {
    assert_a_named_shard_stays(|next, prior| next.succeeds(prior).is_ok());
}

/// Negative control for the shard rule: a rule that admits any shard, the volume record's rules judged with the
/// prior record's shard in place of the successor's, passes the changed and the dropped shard.
#[test]
#[should_panic(expected = "a successor changes or drops the shard its prior record names")]
fn negative_control_a_rule_that_admits_any_shard_passes_a_changed_and_a_dropped_shard() {
    let any_shard = |next: &VolumeRecord, prior: &VolumeRecord| {
        let judged = VolumeRecord {
            shard: prior.shard,
            ..next.clone()
        };
        judged.succeeds(prior).is_ok()
    };
    assert_eq!(shard_verdicts(any_shard), [true; 4]);
    assert_a_named_shard_stays(any_shard);
}

/// A coverage page never lowers its fence and never clears saturation: a lower fence is refused `Fence` and an equal
/// or higher one succeeds; a page may set saturation, a saturated page keeps it, and a successor that clears it is
/// refused `Saturation`. A value that lowers the fence and clears saturation names `Fence`, the earlier rule.
#[test]
fn a_coverage_page_successor_never_lowers_its_fence_or_clears_saturation() {
    let prior = CoveragePage {
        fence: session(10),
        saturated: false,
        entries: vec![1, 2, 3],
        ..CoveragePage::default()
    };
    let saturated = CoveragePage {
        saturated: true,
        ..prior.clone()
    };
    let table: [Row<CoveragePage>; 5] = [
        ("unchanged", prior.clone(), Ok(())),
        (
            "the fence raised",
            CoveragePage {
                fence: session(12),
                ..prior.clone()
            },
            Ok(()),
        ),
        (
            "the fence lowered by one",
            CoveragePage {
                fence: session(10) - 1,
                ..prior.clone()
            },
            Err(SuccessorRule::Fence),
        ),
        (
            "the fence lowered with other entries",
            CoveragePage {
                fence: session(8),
                entries: vec![4],
                ..prior.clone()
            },
            Err(SuccessorRule::Fence),
        ),
        ("saturation set", saturated.clone(), Ok(())),
    ];
    let mut found = disagreements(&prior, &table);

    // A saturated page keeps the flag: a successor that clears it is refused.
    let over_saturated: [Row<CoveragePage>; 3] = [
        ("saturation kept", saturated.clone(), Ok(())),
        (
            "saturation cleared",
            prior.clone(),
            Err(SuccessorRule::Saturation),
        ),
        (
            "the fence lowered and saturation cleared",
            CoveragePage {
                fence: session(8),
                ..prior.clone()
            },
            Err(SuccessorRule::Fence),
        ),
    ];
    found.extend(disagreements(&saturated, &over_saturated));
    assert!(
        found.is_empty(),
        "SUCCESSOR-RULES, coverage page: {found:#?}"
    );
}

#[test]
fn a_changed_name_over_a_named_shard_record_is_of_an_activated_session_of_its_generation_up_to_the_current_one()
 {
    let older = ShardRecord {
        checkpoint: Some(named(8, 9)),
        ..shard()
    };
    let of_session = |session: u64| NamedCheckpoint {
        session,
        ..named(8, 9)
    };
    let table: [Row<ShardRecord>; 8] = [
        ("unchanged", older, Ok(())),
        (
            "a later capture of the named session",
            ShardRecord {
                checkpoint: Some(named(8, 10)),
                ..older
            },
            Ok(()),
        ),
        (
            "a capture of the current session",
            ShardRecord {
                checkpoint: Some(named(10, 0)),
                ..older
            },
            Ok(()),
        ),
        (
            "a session of an odd epoch",
            ShardRecord {
                checkpoint: Some(named(9, 0)),
                ..older
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "a session above the current one",
            ShardRecord {
                checkpoint: Some(named(12, 0)),
                ..older
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "a session of the next generation",
            ShardRecord {
                checkpoint: Some(of_session(session_of(G + 1, 2))),
                ..older
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "a session of the reserved generation",
            ShardRecord {
                checkpoint: Some(of_session(session_of(u32::MAX, 2))),
                ..older
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "a session of an odd epoch and a dropped suffix the cut keeps",
            ShardRecord {
                checkpoint: Some(named(9, 0)),
                ancestry: chain(&[suffix(10, 140, 150, 160)]),
                ..older
            },
            Err(SuccessorRule::Checkpoint),
        ),
    ];
    assert_eq!(disagreements(&older, &table), Vec::<String>::new());

    let foreign = ShardRecord {
        checkpoint: Some(of_session(session_of(G - 1, 2))),
        ..shard()
    };
    let table: [Row<ShardRecord>; 2] = [
        (
            "a name of the generation before carried unchanged",
            foreign,
            Ok(()),
        ),
        (
            "a later activated name within the generation before, below the current session",
            ShardRecord {
                checkpoint: Some(of_session(session_of(G - 1, 4))),
                ..foreign
            },
            Err(SuccessorRule::Checkpoint),
        ),
    ];
    assert_eq!(disagreements(&foreign, &table), Vec::<String>::new());

    let odd = ShardRecord {
        checkpoint: Some(named(9, 3)),
        ..shard()
    };
    let table: [Row<ShardRecord>; 3] = [
        ("an odd-epoch name carried unchanged", odd, Ok(())),
        (
            "a later capture of the odd-epoch session",
            ShardRecord {
                checkpoint: Some(named(9, 4)),
                ..odd
            },
            Err(SuccessorRule::Checkpoint),
        ),
        (
            "a capture of the current session over the odd-epoch name",
            ShardRecord {
                checkpoint: Some(named(10, 0)),
                ..odd
            },
            Ok(()),
        ),
    ];
    assert_eq!(disagreements(&odd, &table), Vec::<String>::new());
}

#[test]
fn a_volume_record_successor_changes_the_limits_of_one_live_pair_alone_and_clears_none() {
    use core::num::NonZeroU64;

    use super::records::StatedLimits;
    use crate::storage::device::BlockWrite;
    let small = StatedLimits {
        slots: NonZeroU64::new(64).expect("premise: a nonzero slot count"),
        payload_units: NonZeroU64::new(4096).expect("premise: nonzero payload units"),
        reserve_units: NonZeroU64::new(1).expect("premise: nonzero reserve units"),
        chunk_len: NonZeroU32::new(65536).expect("premise: a nonzero chunk length"),
        encoding: BlockWrite::Sealed,
        largest_units: NonZeroU32::new(17).expect("premise: nonzero largest units"),
        admitted: true,
    };
    let large = StatedLimits {
        largest_units: NonZeroU32::new(62).expect("premise: nonzero largest units"),
        ..small
    };
    let second = RecordedPair {
        host: host(9),
        pair: Pair {
            exhid: Exhid::new([0xE2; 16]).expect("premise: a nonzero host identifier"),
            key: Key::decode((3 << 32) | 8).expect("premise: a key of epoch 3 and incarnation 8"),
        },
        attach: 4,
        limits: None,
    };
    let two = |limits: [Option<StatedLimits>; 2], fourth: EventKind| VolumeRecord {
        next: 5,
        events: vec![
            event(2, EventKind::Force, 9),
            event(3, EventKind::Attach, 12),
            event(4, fourth, 9),
        ],
        pairs: vec![
            RecordedPair {
                limits: limits[0],
                ..recorded(12, 0xE1, 3)
            },
            RecordedPair {
                limits: limits[1],
                ..second
            },
        ],
        ..volume()
    };
    let (live, ended) = (EventKind::Attach, EventKind::Ended);
    let renamed = {
        let mut next = two([Some(large), None], live);
        next.pairs[0].pair.exhid =
            Exhid::new([0xE3; 16]).expect("premise: a nonzero host identifier");
        next
    };
    let alone = {
        let mut next = two([Some(large), None], ended);
        next.pairs.truncate(1);
        next
    };
    let raised = VolumeRecord {
        fence: session(12),
        ..two([Some(large), None], live)
    };
    for (what, prior, next, expected) in [
        (
            "the limits kept",
            two([Some(small), None], live),
            two([Some(small), None], live),
            Ok(()),
        ),
        (
            "one pair's limits lowered",
            two([Some(large), None], live),
            two([Some(small), None], live),
            Ok(()),
        ),
        (
            "one pair's limits raised",
            two([Some(small), None], live),
            two([Some(large), None], live),
            Ok(()),
        ),
        (
            "one pair's first statement",
            two([None, None], live),
            two([Some(small), None], live),
            Ok(()),
        ),
        (
            "a statement cleared",
            two([Some(small), None], live),
            two([None, None], live),
            Err(SuccessorRule::Pairs),
        ),
        (
            "two pairs' limits changed in one write",
            two([Some(small), Some(small)], live),
            two([Some(large), Some(large)], live),
            Err(SuccessorRule::Pairs),
        ),
        (
            "the limits of a pair that pins an ended entry",
            two([None, Some(small)], ended),
            two([None, Some(large)], ended),
            Err(SuccessorRule::Pairs),
        ),
        (
            "limits changed with the pair's EXHID",
            two([Some(small), None], live),
            renamed,
            Err(SuccessorRule::Pairs),
        ),
        (
            "limits changed beside an ended pair's drop",
            two([Some(small), None], ended),
            alone,
            Err(SuccessorRule::Pairs),
        ),
        (
            "one pair's limits changed under a raised fence",
            two([Some(small), None], live),
            raised,
            Ok(()),
        ),
    ] {
        assert_eq!(next.succeeds(&prior), expected, "{what}");
    }
}
