//! `duties` runs an owner's turn with its serving duties, and `reconcile` a reconciler's tick; `owners` holds a host's
//! recovery. Fleet scenarios use these functions as actor entry points. A turn of a tenure that runs its serving
//! duties is one `host::incarnation::turn`, the turn the hardware's serving loop runs, with the device's round as a
//! step of the fleet's own ahead of it.

use crate::failover::records::ShardRecord;
use crate::net::ownership::Shard;
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::client as store_client;

use super::super::Serving;

/// `duties` steps `serving`'s owner one round. When the tenure runs its serving duties and no exit ended them yet,
/// the round's owner turn is one serving turn (`Serving::serve_turn`, a call of `host::incarnation::turn`) at that
/// round's time, behind the link, the client's poll and the device's round: the owner's poll, one
/// [`Duties::turn`](crate::host::Duties::turn), the read of the tenure's recovery line (`serve::recovery_line`)
/// until it is held, and the exit the owner's state names ([`serve::ended`](crate::host::serve::ended)) ahead of
/// the duties' own. A tenure with no serving duties, and one whose duties an exit ended, takes the round's owner
/// turn alone. A turn whose duties withdrew the authority emits the tenure's `Commands` and `Withdrawn` steps at
/// once, so the ownership monitor judges every later round of its device, the teardown's drain included. Returns
/// the exit of this turn, which `serving` keeps with the shard's records as that turn left them
/// (`Serving::exit_seen`).
pub(super) fn duties(serving: &mut Serving<'_>) -> Option<crate::host::Exit> {
    if serving.duty_exit.is_some() || serving.duties.is_none() {
        serving.step();
        return None;
    }
    let now = serving.begin_round();
    serving.poll_client();
    let deposed = serving.round_device();
    let exit = serving.serve_turn(now, Some(deposed));
    serving.turn += 1;
    let exit = exit?;
    serving.duty_exit = Some(exit.clone());
    serving.exit_seen = Some(serving.records_seen());
    Some(exit)
}

pub(super) fn duties_alone(
    _: &mut super::World,
    serving: &mut Serving<'_>,
) -> Option<crate::host::Exit> {
    duties(serving)
}

/// `duties_between_reports` runs one turn of the serving loop at the time of `serving`'s owner's last round, with no
/// device round: one serving turn (`Serving::serve_turn`, a call of `host::incarnation::turn`), the owner's poll at
/// that time and then one [`Duties::turn`](crate::host::Duties::turn) at that time, the loop's order. A tenure with
/// no serving duties takes no turn, so its owner takes no poll here: its owner
/// turns are those of its rounds (`Serving::turn_owner`), which run a rising tenure's bring-up in place of the poll
/// and emit each turn's steps. The owner's Report period is one round, so a poll at the time its last Report was
/// submitted finds the next Report not due: the turn is one the loop runs between two Reports. As in [`duties`], a
/// turn whose duties withdrew the authority emits the tenure's `Commands` and `Withdrawn` steps at once, and the turn
/// takes its exit the same way. Returns the exit of this turn, which `serving` keeps with the shard's records as
/// that turn left them (`Serving::exit_seen`).
pub(super) fn duties_between_reports(serving: &mut Serving<'_>) -> Option<crate::host::Exit> {
    if serving.duty_exit.is_some() || serving.duties.is_none() {
        return None;
    }
    let now = serving.now.get();
    let exit = serving.serve_turn(now, None)?;
    serving.duty_exit = Some(exit.clone());
    serving.exit_seen = Some(serving.records_seen());
    Some(exit)
}

/// `duties_after_report` runs `serving`'s device round and then one turn of the serving loop at the time of its
/// owner's last round ([`duties_between_reports`]): the device answers the Report that round's poll submitted, and
/// this turn's poll takes the answer, so the owner has no Report in flight and none due before the next round. A
/// tenure with no serving duties takes the device round alone, and the answer waits for its next round. Returns
/// the exit of this turn, which `serving` keeps.
pub(super) fn duties_after_report(serving: &mut Serving<'_>) -> Option<crate::host::Exit> {
    let deposed = serving.deposed();
    serving.device_round(deposed);
    duties_between_reports(serving)
}

/// `reconcile` performs a read-only survey and counts the shard records whose `standby` is `None`. The fleet's
/// store carries no fault arm, so a read that fails is a harness defect and panics.
pub(super) fn reconcile(store: &Shared, shards: &[Shard]) -> u32 {
    let mut client = store_client(store);
    let unnamed = |shard: &&Shard| {
        let read = client.read::<ShardRecord>(Key::Shard(**shard));
        let read = read.unwrap_or_else(|error| panic!("shard {}: {error:?}", shard.get()));
        read.value().standby.is_none()
    };
    shards.iter().filter(unnamed).count() as u32
}
