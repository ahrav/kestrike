//! [`Sizing`] derives owner capacity figures from the start plan.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;

use super::{Plan, Refused};
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::records::{Layout, delta_blocks};
use crate::host::config::{Client, Config, RESERVATION_COMMANDS};
use crate::host::duties::Periods;
use crate::storage::{CpuSet, ReservationLimits, StorageCharges, ValidatedConfig};

/// The capacity figures of one plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizing {
    pub layout: Layout,
    pub delta_blocks: u64,
    /// Bytes charged to the engine budget.
    pub engine_charge: usize,
    pub engine_budget: usize,
    pub allowance: usize,
    pub headroom: usize,
    pub budgets: u64,
    /// Metadata and body bytes of the largest object the storage places.
    pub placed_bytes: u64,
    /// The most objects of `placed_bytes` at rest.
    pub rest: u64,
}

impl Sizing {
    pub fn of(
        volume_bytes: u64,
        keys_max: u64,
        object_bytes: u64,
        engine_bytes: u64,
    ) -> Result<Self, Refused> {
        let unkeyed = |refusal: String| Refused { keys: &[], refusal };
        let config =
            configured(volume_bytes, keys_max, object_bytes, engine_bytes).map_err(unkeyed)?;
        let plan = Plan::starting(&config, CpuSet::empty(), None)?;
        let charges = StorageCharges::of(&plan.storage, Some(&plan.index));
        let engine_charge = charges.ok().and_then(|charges| charges.total());
        let Some((engine_charge, rest)) = engine_charge.zip(rest(&plan.storage)) else {
            return Err(unkeyed(
                "the plan lacks an engine charge or watermarks".to_owned(),
            ));
        };
        let first = plan.storage.largest_geometry().coverage(0);
        Ok(Self {
            layout: plan.layout,
            delta_blocks: delta_blocks(&plan.layout),
            engine_charge,
            engine_budget: plan.storage.engine_budget().limit(),
            allowance: plan.allowance,
            headroom: plan.headroom,
            budgets: plan.budgets,
            placed_bytes: first.end - first.start,
            rest,
        })
    }

    /// The sizing of the most keys that the plan admits for `volume_bytes`, `object_bytes` and `engine_bytes`,
    /// with that count: a count that [`Sizing::of`] admits while it refuses one key more, found by halving
    /// between one key and 2^32 keys, which every plan refuses. The search rests on the plan refusing each
    /// count above the first one it refuses: its engine charge and its layout's prefix grow with the keys.
    ///
    /// # Errors
    ///
    /// The refusal of one key, where the plan admits no count for the three values.
    pub fn most(
        volume_bytes: u64,
        object_bytes: u64,
        engine_bytes: u64,
    ) -> Result<(u64, Self), Refused> {
        let of = |keys| Self::of(volume_bytes, keys, object_bytes, engine_bytes);
        let (mut most, mut past) = ((1, of(1)?), KEYS_PAST);
        while past - most.0 > 1 {
            let middle = most.0 + (past - most.0) / 2;
            match of(middle) {
                Ok(sizing) => most = (middle, sizing),
                Err(_) => past = middle,
            }
        }
        Ok(most)
    }
}

/// A count of keys that every plan refuses: the layout's entries, the keys and the spare slots, are a `u32`.
const KEYS_PAST: u64 = 1 << 32;

fn rest(storage: &ValidatedConfig) -> Option<u64> {
    let marks = storage.volume().maintenance?;
    let slots = (storage.volume().slot_count).checked_sub(marks.min_free_slots)?;
    let room = (storage.geometry().payload_units()).checked_sub(marks.low_units)?;
    let charges = room.checked_div(storage.largest_geometry().units(0))?;
    Some(u64::try_from(slots).map_or(charges, |slots| slots.min(charges)))
}

fn configured(
    volume_bytes: u64,
    keys_max: u64,
    object_bytes: u64,
    engine_bytes: u64,
) -> Result<Config, String> {
    let limits = ReservationLimits::new(8, RESERVATION_COMMANDS, 100_000, 200_000)
        .map_err(|refusal| format!("reservation limits: {refusal:?}"))?;
    let bounds = Bounds::new(8, 3, 10_000_000, 100_000, 90_000, 1_000)
        .map_err(|refusal| format!("bounds: {refusal:?}"))?;
    let periods = Periods::new(&bounds, 50_000, 1_000_000, (5_000, 6_000))
        .map_err(|refusal| format!("periods: {refusal:?}"))?;
    let attachment = InstanceId::new("i-00000000000000000").ok_or("the attachment's instance")?;
    Ok(Config {
        state: PathBuf::from("/"),
        keys: PathBuf::from("/"),
        endpoint: 0,
        port: 4000,
        clients: vec![Client {
            principal: 0,
            address: SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 2), 4100),
        }],
        put: Vec::new(),
        hugepages: PathBuf::from("/dev/hugepages"),
        no_iommu: false,
        limits,
        bounds,
        clock_error_us: 1_000,
        periods,
        volume_bytes,
        keys_max,
        object_bytes,
        engine_bytes,
        volume_iops: None,
        volume_bytes_per_sec: None,
        attachment,
    })
}

/// The plan of a start over `mapped` with no rate stated. Its attach shape, storage poll and storage buffers
/// follow the device's entry and the host's grant alone, so one volume of 1 GiB stands for every size.
#[cfg(any(test, feature = "measure"))]
pub(crate) fn unrated(mapped: &crate::bind::NvmeBinding) -> Result<Plan, Refused> {
    let unkeyed = |refusal: String| Refused { keys: &[], refusal };
    let engine_bytes = crate::host::config::ENGINE_BYTES;
    let config = configured(1 << 30, 1024, 253_888, engine_bytes).map_err(unkeyed)?;
    Plan::starting(&config, CpuSet::empty(), Some(mapped))
}

#[cfg(test)]
#[path = "plan_sizing_tests.rs"]
mod tests;
