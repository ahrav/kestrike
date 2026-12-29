//! An operator command retires or abandons one volume.
//!
//! - JUDGED-AHEAD: [`abandon`] requires `Reconciler::judge_abandon` to accept the observed receipt before starting
//!   retirement.

use crate::failover::loss::Receipt;
use crate::failover::reconcile::{
    Noted, ReconcileError, Reconciler, StandbyGate, Touched, Written,
};
use crate::failover::records::VolumeId;
use crate::net::ownership::Shard;
use crate::storage::store::{Key, Store, WatermarkLog};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Act {
    pub volume: Option<Touched>,
    pub shard: Option<Touched>,
    pub receipt: Option<Touched>,
    pub end: Result<(), ReconcileError>,
}

impl Act {
    pub fn unknown(&self) -> bool {
        let touched = [self.volume, self.shard, self.receipt];
        (touched.iter().flatten()).any(|touched| touched.written == Written::Unknown)
    }
}

pub fn retire<S: Store, L: WatermarkLog>(
    reconciler: &mut Reconciler<S, L>,
    shard: Shard,
    volume: VolumeId,
) -> Act {
    let mut noted = Noted::default();
    let end = reconciler.retire_noted(shard, volume, &mut noted).map(drop);
    act(noted, None, end)
}

pub fn abandon<S: Store, L: WatermarkLog>(
    reconciler: &mut Reconciler<S, L>,
    gate: &StandbyGate,
    shard: Shard,
    others: usize,
) -> Act {
    let mut noted = Noted::default();
    let observed = match reconciler.read::<Receipt>(Key::Replacement(shard)) {
        Ok(observed) => observed,
        Err(error) => return act(noted, None, Err(error.into())),
    };
    let (read, hold) = (Some(Touched::read(observed.version())), others > 0);
    let receipt = observed.value();
    let judged = match receipt.phase.volume() {
        _ if receipt.held => Err(ReconcileError::Held),
        None => Err(ReconcileError::Stale),
        Some(volume) => reconciler
            .judge_abandon(shard, (receipt, volume), (others, hold), false)
            .and_then(|_| reconciler.retire_noted(shard, volume, &mut noted)),
    };
    let retired = match judged {
        Ok(retired) => retired,
        Err(error) => return act(noted, read, Err(error)),
    };
    let moved = reconciler.abandon(gate, shard, receipt, &retired, others, hold);
    let written = Some(Touched::wrote(&observed, &moved));
    act(noted, written, moved.map(drop))
}

fn act(noted: Noted, receipt: Option<Touched>, end: Result<(), ReconcileError>) -> Act {
    let Noted { volume, shard } = noted;
    Act {
        volume,
        shard,
        receipt,
        end,
    }
}
