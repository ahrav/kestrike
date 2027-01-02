//! An operator command retires or abandons one volume.
//!
//! - JUDGED-AHEAD: [`abandon`] requires `Reconciler::judge_abandon` to accept the observed receipt before starting
//!   retirement.

use crate::failover::loss::Receipt;
use crate::failover::reconcile::{
    Active, Noted, ReconcileError, Reconciler, StandbyGate, Touched, Written,
};
use crate::failover::records::VolumeId;
use crate::net::ownership::Shard;
use crate::storage::store::{Key, Read, Store, WatermarkLog};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Act {
    pub noted: Noted,
    pub found: Option<Receipt>,
    pub left: Option<Receipt>,
    pub end: Result<(), ReconcileError>,
}

impl Act {
    fn new() -> Self {
        Self {
            noted: Noted::default(),
            found: None,
            left: None,
            end: Ok(()),
        }
    }

    fn moves<S: Store, L: WatermarkLog>(
        &mut self,
        reconciler: &mut Reconciler<S, L>,
        gate: &StandbyGate,
        (shard, volume): (Shard, VolumeId),
        others: usize,
    ) -> Result<Read<Receipt>, ReconcileError> {
        let noted = &mut self.noted;
        let read = reconciler.read::<Receipt>(Key::Replacement(shard))?;
        noted.receipt = Some(Touched::read(read.version()));
        let receipt = &*self.found.insert(read.value().clone());
        if receipt.held {
            return Err(ReconcileError::Held);
        }
        let counted = (others, Active::of(others > 0));
        reconciler.judge_abandon(shard, (receipt, volume), counted, false, noted)?;
        let retired = reconciler.retire_noted(shard, volume, noted)?;
        reconciler.abandon_noted(gate, shard, (receipt, &retired), counted, noted)
    }

    fn written(&self) -> impl Iterator<Item = Written> {
        let Noted {
            volume,
            shard,
            page,
            receipt,
        } = self.noted;
        let touched = [volume, shard, page, receipt].into_iter().flatten();
        touched.map(|touched| touched.written)
    }

    pub fn unknown(&self) -> bool {
        self.written().any(|written| written == Written::Unknown)
    }

    pub fn wrote(&self) -> bool {
        self.written().any(|written| written != Written::No)
    }
}

pub fn retire<S: Store, L: WatermarkLog>(
    reconciler: &mut Reconciler<S, L>,
    shard: Shard,
    volume: VolumeId,
) -> Act {
    let mut act = Act::new();
    act.end = (reconciler.retire_noted(shard, volume, &mut act.noted)).map(drop);
    act
}

pub fn abandon<S: Store, L: WatermarkLog>(
    reconciler: &mut Reconciler<S, L>,
    gate: &StandbyGate,
    shard: Shard,
    volume: VolumeId,
    others: usize,
) -> Act {
    let mut act = Act::new();
    match act.moves(reconciler, gate, (shard, volume), others) {
        Ok(moved) => act.left = Some(moved.value().clone()),
        Err(error) => act.end = Err(error),
    }
    act
}
