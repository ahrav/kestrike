//! The oracle's rule "funded recovery exceeded its action bound": once an invalidation
//! is acknowledged, funded maintenance ends the invalidated object's grace and a fresh publication is
//! served within the fixture's bound of funded actions. The bound is the owner's eight actions
//! (`FUNDED` of `storage/strength_tests.rs`) for an eight-slot storage, one object of 3,000 bytes and
//! one invalidation.
//!
//! Each test runs one history through the production storage, volume and simulated disk:
//!
//! 1. An object of 3,000 bytes is published.
//! 2. The object is invalidated, which retires its slot into grace. The control skips this step.
//! 3. The journal is persisted.
//! 4. While the pool's ledger holds a retired slot and fewer than eight actions are spent, each
//!    `Storage::maintain` call counts one funded action.
//! 5. Each attempt to publish a fresh object under another key counts one funded action, until one
//!    succeeds or the count passes eight.
//! 6. The history records the checkpoint `Qualified { funded, limit: 8 }`, then looks the fresh object
//!    up and reads it back.
//!
//! The history records every judged step as rows of the oracle's recorder, as the strength episode
//! `funded-reclaim` does, and returns the rows with the counts it saw; the storage, the device and the
//! arena are gone before a test asserts. `strength_tests::judged` judges the rows under the record
//! geometry of the strength episodes.
//!
//! The history retires one slot and retires nothing else before its bound ends.

use std::collections::BTreeSet;

use super::device::sim::Event;
use super::device::{CommandToken, Operation};
use super::oracle_custody_tests::{
    META, Watch, allocation, buffer, command, generated, held, identity, in_use, lengths,
};
use super::owner_fixture::{arena, invalidate, publish, storage};
use super::publish_tests::{TRIES, budget, key};
use super::strength_tests::{FUNDED, device_result, grace_empty, judged, outcome};
use super::test_platform::TestPlatform;
use super::volume::{ReadEvent, ReadStatus};
use super::volume_fixture::Device;
use super::writable_tests::reserve;
use super::{BufferArena, ExtentLease};
use crate::oracle::{
    Checkpoint, Custodian, KeyId, Label, Obligation, OpId, Outcome, Row, Verdict, Violation,
    VisibilityCause,
};

/// The invalidated object's key and label, and the fresh object's.
const K: KeyId = KeyId(0);
const NEXT: KeyId = KeyId(2);
const A: Label = Label(1);
const B: Label = Label(2);
/// Payload of each object: metadata and body in one chunk.
const SMALL: usize = 3000;
/// Ticks a read may take to its `Done`.
const TICKS: usize = 64;
/// The episode number the rows carry.
const EPISODE: u16 = 105;
/// The oracle's rule for the funded bound.
const RULE: &str = "funded recovery exceeded its action bound";

/// What one history did.
#[derive(Debug)]
struct Run {
    rows: Vec<Row>,
    /// Funded actions spent when the checkpoint was recorded.
    funded: u32,
    /// Funded actions spent when the ledger first held no retired slot after the invalidation.
    reclaimed_after: Option<u32>,
    /// Whether the fresh object was published.
    publication: bool,
    /// The read of the fresh object: its ending and whether its bytes equal the published payload.
    read: Option<(ReadStatus, bool)>,
}

/// Reads `lease`'s object for the lookup `op`, records the delivery with the commands and buffers the
/// read held, and returns its ending and whether its bytes equal `payload`. Returns `None` when the
/// volume refuses the read or no `Done` arrives within [`TICKS`].
fn delivered<'s>(
    w: &mut Watch,
    (device, arena): (&mut Device<'s, '_>, &BufferArena<TestPlatform>),
    lease: &ExtentLease<'s, TestPlatform>,
    (op, owner, payload): (OpId, (KeyId, Label), &[u8]),
) -> Option<(ReadStatus, bool)> {
    let at = held(lease);
    let (before, mark) = (in_use(arena), device.control.events().len());
    let Ok(read) = device.volume.read(lease.duplicate(), u64::MAX) else {
        return None;
    };
    w.duplicate_taken(at);
    let (mut out, mut bytes, mut seen) = (Vec::with_capacity(8), Vec::new(), None);
    let mut buffers = BTreeSet::new();
    let mut done = None;
    for _ in 0..TICKS {
        buffers.extend(in_use(arena).difference(&before).copied());
        device.control.tick(64);
        let _ = device.volume.poll_storage(0, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk {
                    op: of,
                    info,
                    chunk,
                    ..
                } if of == read => {
                    seen = Some(info);
                    let _ = device.volume.grant_read(read);
                    bytes.extend_from_slice(chunk.bytes());
                }
                ReadEvent::Done {
                    op: of,
                    info,
                    status,
                } if of == read => {
                    done = Some((status, info.or(seen)));
                }
                _ => {}
            }
        }
        if done.is_some() {
            break;
        }
    }
    let (status, info) = done?;
    let commands: Vec<_> = device.control.events()[mark..]
        .iter()
        .filter_map(|event| match event {
            Event::Submitted(token, Operation::Read) => Some(command(*token)),
            _ => None,
        })
        .collect();
    for &token in &commands {
        w.rec.take(token, Custodian::Storage, None);
    }
    for &taken in &buffers {
        w.rec.take(buffer(taken), Custodian::Storage, None);
    }
    let (lengths, identity) = info.map_or(
        (
            lengths(payload.len()),
            (device.volume.session(), allocation(at)),
        ),
        |info| {
            (
                (info.metadata_len(), u64::from(info.body_len())),
                (info.identity().session, info.identity().allocation),
            )
        },
    );
    let exact = bytes == payload;
    w.rec
        .delivered(op, owner, lengths, identity, outcome(status), bytes);
    let pending: Vec<_> = device
        .volume
        .table_tokens()
        .into_iter()
        .filter_map(|(token, pending): (CommandToken, bool)| pending.then_some(command(token)))
        .collect();
    let last = commands.last().copied();
    for &token in commands.iter().filter(|token| !pending.contains(token)) {
        let result = if Some(token) == last {
            device_result(status)
        } else {
            Outcome::Complete
        };
        w.rec.terminal(token, result);
    }
    let still_held = in_use(arena);
    for &taken in buffers.iter().filter(|b| !still_held.contains(b)) {
        w.rec.release(buffer(taken), Custodian::Storage);
    }
    w.duplicate_returned(at);
    Some((status, exact))
}

/// Steps 1 to 6. `invalidated` is false for the control, which skips step 2.
fn history(invalidated: bool) -> Result<Run, String> {
    let (storage, arena) = (storage(8), arena(4));
    let mut device = Device::new(&storage, &arena);
    let mut w = Watch::in_episode(&storage, EPISODE);
    let object = key(1);
    let payload = generated(K, A, SMALL);
    publish(&storage, &mut device, &object, META, &payload);
    w.published((&storage, &device), &object, (K, A), &payload);

    let mut retired = None;
    if invalidated {
        let Ok(invalidation) = invalidate(&storage, &object) else {
            return Err("premise: production acknowledges the invalidation".to_string());
        };
        w.rec.invalidate(K, Outcome::Acknowledged);
        let Some((id, _)) = invalidation.removed else {
            return Err("premise: the invalidation removes the published slot".to_string());
        };
        let slot = identity(id);
        w.retired(slot);
        if grace_empty(&storage) {
            return Err(
                "premise: the invalidation leaves a retired slot in the ledger".to_string(),
            );
        }
        retired = Some(slot);
    }
    device.persist_journal();

    let mut funded = 0;
    let mut reclaimed_after = None;
    if let Some(retired) = retired {
        // Grace is read after the last funded call too.
        loop {
            if grace_empty(&storage) {
                w.reclaimed(retired, (K, A));
                reclaimed_after = Some(funded);
                break;
            }
            if funded == FUNDED {
                break;
            }
            funded += 1;
            let _ = storage.maintain(&mut budget());
        }
    }
    let (next, fresh) = (key(2), generated(NEXT, B, SMALL));
    let mut publication = false;
    while !publication && funded <= FUNDED {
        funded += 1;
        if let Ok(mut fill) = reserve(&storage, &next, META, SMALL - META) {
            device.fill(&mut fill, &fresh);
            publication = fill
                .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
                .is_ok();
        }
    }
    w.rec.checkpoint(Checkpoint::Qualified {
        funded,
        limit: FUNDED,
    });
    let mut read = None;
    if publication {
        w.published((&storage, &device), &next, (NEXT, B), &fresh);
        let Ok(mut reader) = storage.register() else {
            return Err("premise: the storage registers a reader".to_string());
        };
        if let Some((lease, op)) = w.lookup(&storage, &mut reader, &next, (NEXT, B)) {
            read = delivered(
                &mut w,
                (&mut device, &arena),
                &lease,
                (op, (NEXT, B), &fresh),
            );
            w.returned(lease);
        }
    }
    Ok(Run {
        rows: w.rec.rows().to_vec(),
        funded,
        reclaimed_after,
        publication,
        read,
    })
}

#[unit_fixture]
/// The episode's premise: before the checkpoint, the rows hold the acknowledged invalidation and, after
/// it, the grace end of the retired slot.
fn grace_ended_inside(rows: &[Row]) -> bool {
    let Some(qualified) = rows
        .iter()
        .position(|row| matches!(row.checkpoint, Some(Checkpoint::Qualified { .. })))
    else {
        return false;
    };
    rows[..qualified]
        .iter()
        .position(|row| row.outcome == Some(Outcome::Acknowledged))
        .is_some_and(|at| {
            rows[at..qualified]
                .iter()
                .any(|row| row.cause == Some(VisibilityCause::GraceEnd))
        })
}

/// What a test compares: the oracle's verdict as pass-with-Progress or the violation, the premise, the
/// counts and the read.
#[derive(Debug, PartialEq)]
struct Judged {
    /// `Ok(true)` for a pass that activates Progress, `Ok(false)` for one that does not, `Err` with the
    /// oracle's violation, or with `None` for an inconclusive verdict.
    verdict: Result<bool, Option<Violation>>,
    premise: bool,
    within: bool,
    reclaimed_within: bool,
    publication: bool,
    read: Option<(ReadStatus, bool)>,
}

#[unit_fixture]
fn judge(run: &Run) -> Judged {
    Judged {
        verdict: match judged(&run.rows) {
            Verdict::Pass(activations) => Ok(activations.count(Obligation::Progress) > 0),
            Verdict::Violation(violation) => Err(Some(violation)),
            Verdict::Inconclusive(_) => Err(None),
        },
        premise: grace_ended_inside(&run.rows),
        within: run.funded <= FUNDED,
        reclaimed_within: run.reclaimed_after.is_some_and(|funded| funded <= FUNDED),
        publication: run.publication,
        read: run.read,
    }
}

/// after one invalidation, funded maintenance ends the object's grace and a fresh publication is
/// read back exactly, all within eight funded actions. The oracle passes the rows and activates
/// Progress, and the retired slot left the ledger before the checkpoint.
#[test]
fn funded_maintenance_ends_grace_and_serves_a_fresh_publication_within_eight_actions() {
    let run = history(true);
    let seen = run.as_ref().map(judge);
    assert_eq!(
        seen,
        Ok(Judged {
            verdict: Ok(true),
            premise: true,
            within: true,
            reclaimed_within: true,
            publication: true,
            read: Some((ReadStatus::Complete, true)),
        }),
        "{RULE}; the history spent {:?} funded actions and the grace ended after {:?}",
        run.as_ref().map(|run| run.funded),
        run.as_ref().map(|run| run.reclaimed_after),
    );
}

/// The check at work: the same rows with the funded interval recorded one action past its bound break
/// the rule at the checkpoint's operation.
#[test]
fn the_same_history_recorded_one_action_past_the_bound_breaks_the_rule() {
    let planted = history(true).map(|run| {
        let mut rows = run.rows;
        let mut at = None;
        for row in &mut rows {
            if matches!(row.checkpoint, Some(Checkpoint::Qualified { .. })) {
                row.checkpoint = Some(Checkpoint::Qualified {
                    funded: FUNDED + 1,
                    limit: FUNDED,
                });
                at = Some(row.op);
            }
        }
        (judged(&rows), at)
    });
    let expected = planted.as_ref().ok().and_then(|(_, at)| *at).map(|op| {
        Verdict::Violation(Violation {
            obligation: Obligation::Progress,
            op,
            rule: RULE,
        })
    });
    assert_eq!(planted.map(|(verdict, _)| Some(verdict)), Ok(expected));
}

/// The control: the same steps without the invalidation. No slot retires, the fresh object publishes on
/// the first funded action and reads back exactly. The oracle passes the rows, whose checkpoint lies
/// within the bound, and the premise is absent because no grace ended.
#[test]
fn without_an_invalidation_the_fresh_publication_takes_one_funded_action() {
    let run = history(false);
    let seen = run.as_ref().map(|run| (judge(run), run.funded));
    assert_eq!(
        seen,
        Ok((
            Judged {
                verdict: Ok(true),
                premise: false,
                within: true,
                reclaimed_within: false,
                publication: true,
                read: Some((ReadStatus::Complete, true)),
            },
            1
        )),
    );
}
