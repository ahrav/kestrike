use crate::failover::acts::{Act, retire};
use crate::failover::flip::next_generation;
use crate::failover::loss::{HoldId, Receipt};
use crate::failover::reconcile::{Flip, OperatorRelease, ReconcileError, Reconciler, marks};
use crate::failover::records::{Host, Reach, ShardRecord, VolumeId};
use crate::failover::retire::Retirement;
use crate::net::ownership::Shard;
use crate::storage::store::{Key, Read, Store, WatermarkLog};

pub(crate) fn release_hold<S: Store, L: WatermarkLog>(
    reconciler: &mut Reconciler<S, L>,
    release: &OperatorRelease,
    hold: HoldId,
) -> Result<Read<Receipt>, ReconcileError> {
    let shard = hold.request.shard;
    let read = reconciler.read::<Receipt>(Key::Replacement(shard))?;
    let receipt = read.value();
    if HoldId::from(receipt) != hold {
        return Err(ReconcileError::Stale);
    }
    let record = reconciler.read::<ShardRecord>(Key::Shard(shard))?;
    let record = record.value();
    match record.reach {
        Reach::Shared if next_generation(record) != Some(hold.request.generation) => {
            return Err(ReconcileError::Stale);
        }
        Reach::Shared => {}
        Reach::Instance | Reach::Attached => marks(receipt, record)?,
    }
    reconciler.release_hold(release, hold)
}

pub(crate) fn declare_loss<S: Store, L: WatermarkLog>(
    reconciler: &mut Reconciler<S, L>,
    release: &OperatorRelease,
    (shard, request): (Shard, &Retirement),
    approved: (VolumeId, Host),
) -> Result<(Flip, Option<Act>), ReconcileError> {
    let flip = reconciler.flip_approved(release, shard, request, approved)?;
    let displaced = matches!(flip, Flip::Flipped(_));
    let act = displaced.then(|| retire(reconciler, shard, request.volume));
    Ok((flip, act))
}
