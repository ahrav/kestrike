//! [`Sizing`] derives owner capacity figures from the start plan.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;

use super::{AskedRegion, Form, Plan, Refused, carried, pass_ns, pass_units, unit_ns};
use crate::bind::NvmeBinding;
use crate::failover::attachments::InstanceId;
use crate::failover::bounds::Bounds;
use crate::failover::records::{Layout, delta_blocks};
use crate::host::config::{Client, ClockSource, Config, ENGINE_BYTES, RESERVATION_COMMANDS};
use crate::host::duties::Periods;
use crate::storage::{
    AttachShape, CpuSet, ReservationLimits, Rest, StorageCharges, ValidatedConfig, uploads_in,
};

/// The capacity figures of one plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizing {
    pub layout: Layout,
    pub delta_blocks: u64,
    /// Bytes charged to the engine budget.
    pub engine_charge: usize,
    pub kept_places: usize,
    /// [`Plan::tails_lack`] of the plan.
    pub tails_lack: Option<u64>,
    pub engine_budget: usize,
    pub allowance: usize,
    pub headroom: usize,
    pub budgets: u64,
    /// Metadata and body bytes of the largest object the storage places.
    pub placed_bytes: u64,
    /// The most objects of `placed_bytes` at rest.
    pub rest: u64,
    /// The most objects over which two capture passes leave the region room for all that the owner can seal: the region
    /// that a start lays out for that many keys, or the one of a volume that stands.
    pub carried: u64,
    /// The blocks a second that two passes over `keys_max` objects leave room for, and the most that the owner seals.
    pub blocks: (u64, u64),
    /// The uploads a second that the lesser of `blocks` carries in full blocks: small ones that evict one object each,
    /// and the largest, each for those that hold its units where `keys_max` equal objects, or one a unit, fill the payload.
    pub uploads: [u64; 2],
    /// The fills a second whose removals the free slots of a full table hold for [`Rest::CALLS_WAIT_MS`].
    pub fills: u64,
    /// The name of each device kind and its pressed journal rate in blocks per second.
    pub journal: [(&'static str, u64); 3],
    /// Bytes of the huge pages that the arena maps, a multiple of `arena_page`.
    pub arena_bytes: u64,
    /// Bytes of one page of the arena.
    pub arena_page: u64,
    pub open_writes: u32,
    pub short_open_writes: Option<u32>,
}

impl Sizing {
    /// `engine_bytes` is the key's value, `None` for a file that omits it. `rates` are the operations and the bytes a
    /// second that the owner's file states of its volume, `None` for a file that states neither.
    pub fn of(
        volume_bytes: u64,
        keys_max: u64,
        object_bytes: u64,
        engine_bytes: impl Into<Option<u64>>,
        rates: Option<(u64, u64)>,
    ) -> Result<Self, Refused> {
        Self::on_kind(
            volume_bytes,
            keys_max,
            object_bytes,
            engine_bytes,
            rates,
            None,
        )
    }

    pub fn on_kind(
        volume_bytes: u64,
        keys_max: u64,
        object_bytes: u64,
        engine_bytes: impl Into<Option<u64>>,
        rates: Option<(u64, u64)>,
        kind: Option<&NvmeBinding>,
    ) -> Result<Self, Refused> {
        Self::over(
            volume_bytes,
            keys_max,
            object_bytes,
            engine_bytes,
            rates,
            (kind, None),
        )
    }

    /// The figures of a start over a volume whose record holds the layout `recorded` ([`Plan::recorded`]), or of a
    /// start over a new volume where it is `None` ([`Plan::starting`]).
    pub fn over(
        volume_bytes: u64,
        keys_max: u64,
        object_bytes: u64,
        engine_bytes: impl Into<Option<u64>>,
        rates: Option<(u64, u64)>,
        (kind, recorded): (Option<&NvmeBinding>, Option<&Layout>),
    ) -> Result<Self, Refused> {
        let unkeyed = |refusal: String| Refused { keys: &[], refusal };
        let (volume_iops, volume_bytes_per_sec) = rates.unzip();
        let config = Config {
            volume_iops,
            volume_bytes_per_sec,
            ..configured(volume_bytes, keys_max, object_bytes, engine_bytes).map_err(unkeyed)?
        };
        // A start over a volume that stands has mapped its device, on `ebs` as on the other kinds.
        let standing = NvmeBinding::of_kind(AttachShape::UNMAPPED.name());
        let mapped = match recorded {
            Some(_) => kind.or(standing.as_ref()),
            None => kind.filter(|entry| entry.kind != AttachShape::UNMAPPED),
        };
        let plan = match recorded {
            Some(recorded) => Plan::recorded(&config, CpuSet::empty(), mapped, recorded)?,
            None => Plan::starting(&config, CpuSet::empty(), mapped)?,
        };
        Self::planned(&config, mapped, plan, recorded.is_some())
    }

    /// `stands` says that the plan is of a volume that stands, whose own region then gives each entry of `journal`.
    fn planned(
        config: &Config,
        mapped: Option<&NvmeBinding>,
        plan: Plan,
        stands: bool,
    ) -> Result<Self, Refused> {
        let unkeyed = |refusal: String| Refused { keys: &[], refusal };
        let mut bare = plan.configured;
        bare.volume.kept_tails = 0;
        let bare = bare.validate().ok();
        let charges = bare.and_then(|bare| StorageCharges::of(&bare, Some(&plan.index)).ok());
        let engine_charge = charges.and_then(|charges| charges.total());
        let Some((engine_charge, rest)) = engine_charge.zip(rest(&plan.storage)) else {
            return Err(unkeyed(
                "the plan lacks an engine charge or watermarks".to_owned(),
            ));
        };
        let marks = plan.storage.volume().maintenance;
        let slots = marks.map_or(0, |marks| marks.min_free_slots.max(plan.slots_most));
        let rates = (config.volume_iops, config.volume_bytes_per_sec);
        let journal = AttachShape::passes(rates.1).map(|(kind, (paced, pressed))| {
            let interval = (unit_ns(paced), unit_ns(pressed));
            let pass_ns = pass_ns(config.keys_max, interval.1, AttachShape::pass_slot_ns(kind));
            let volume = config.volume_bytes;
            let pass = (pass_ns, pass_units(config.keys_max));
            let most = AttachShape::new_delta_region(kind, rates, pass, volume);
            let layout = match stands {
                true => plan.layout,
                false => Plan::laid(
                    config,
                    Form {
                        most,
                        ..plan.region.0
                    },
                )?,
            };
            Some((kind.name(), carried(&layout, interval)?))
        });
        let [Some(ebs), Some(nvme), Some(hdd)] = journal else {
            return Err(unkeyed(
                "a kind's journal blocks a second pass their type".to_owned(),
            ));
        };
        let first = plan.storage.largest_geometry().coverage(0);
        let blocks = (plan.region_blocks_a_second(), plan.region.1.sealed);
        let payload = plan.storage.geometry().payload_units();
        let taken = plan.storage.largest_geometry().units(0) * config.keys_max.min(payload);
        let evicted = taken.div_ceil(payload);
        let short = plan.storage.volume().short_removals;
        let most = blocks.0.min(blocks.1);
        let uploads = [1, evicted].map(|evicted| uploads_in(most, evicted, short));
        Ok(Self {
            layout: plan.layout,
            delta_blocks: delta_blocks(&plan.layout),
            engine_charge,
            kept_places: plan.storage.volume().kept_tails,
            tails_lack: plan.tails_lack(),
            engine_budget: plan.storage.engine_budget().limit(),
            allowance: plan.allowance,
            headroom: plan.headroom,
            budgets: plan.budgets,
            placed_bytes: first.end - first.start,
            rest,
            fills: slots as u64 * 1_000 / Rest::CALLS_WAIT_MS,
            journal: [ebs, nvme, hdd],
            arena_bytes: plan.backing().map_err(unkeyed)?,
            arena_page: plan.arena().hugepage.bytes() as u64,
            open_writes: plan.shaped().open_writes,
            short_open_writes: plan.short_open_writes(),
            blocks,
            uploads,
            carried: most_carried(config.clone(), mapped, plan, stands),
        })
    }
}

/// [`Sizing::carried`], by the region, the pass and the rate that a start counts for other values of `keys_max`. A start
/// lays out the next longer region at a count that the shorter one does not carry, so the count has one edge.
fn most_carried(
    mut config: Config,
    mapped: Option<&NvmeBinding>,
    mut plan: Plan,
    stands: bool,
) -> u64 {
    let mut most = 0;
    for bit in (0..u32::BITS).rev() {
        config.keys_max = most | 1 << bit;
        plan.region.1 = AskedRegion::of(&config, mapped);
        plan.region.0.most = plan.region.1.region;
        let laid = match stands {
            true => Some(plan.layout),
            false => Plan::laid(&config, plan.region.0),
        };
        let Some(layout) = laid else { continue };
        plan.layout = layout;
        if plan.region_blocks_a_second() >= plan.region.1.sealed {
            most = config.keys_max;
        }
    }
    most
}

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
    engine_bytes: impl Into<Option<u64>>,
) -> Result<Config, String> {
    let engine_bytes = engine_bytes.into();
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
        engine_bytes: engine_bytes.unwrap_or(ENGINE_BYTES),
        engine_absent: engine_bytes.is_none(),
        clock: ClockSource::Fixture,
        store_call_us: 0,
        volume_iops: None,
        volume_bytes_per_sec: None,
        owners: crate::host::config::OWNERS,
        attachment,
    })
}

/// A constructor of the plan: [`Plan::starting`], which an owner's start plans by, or [`Plan::of`], which plans
/// the table of a stated rate as well.
#[cfg(any(test, feature = "measure"))]
pub(crate) type Planner = fn(&Config, CpuSet, Option<&NvmeBinding>) -> Result<Plan, Refused>;

/// The plan that `plan` gives a start over `mapped` whose volume states the two rates `operations` and `bytes`
/// of a second, `None` for none. Its attach shape, storage poll and storage buffers follow the device's entry,
/// the host's grant, the rates and the reservation limits alone, so one volume of 1 GiB stands for every size.
/// `limits` stand in the place of the configuration's reservation limits, whose commands and Report deadline
/// a shard of shared reach is planned under.
#[cfg(any(test, feature = "measure"))]
pub(crate) fn rated(
    mapped: &NvmeBinding,
    (operations, bytes): (Option<u64>, Option<u64>),
    limits: Option<ReservationLimits>,
    plan: Planner,
) -> Result<Plan, Refused> {
    let unkeyed = |refusal: String| Refused { keys: &[], refusal };
    let config = configured(1 << 30, 1024, 253_888, ENGINE_BYTES).map_err(unkeyed)?;
    let config = Config {
        volume_iops: operations,
        volume_bytes_per_sec: bytes,
        limits: limits.unwrap_or(config.limits),
        ..config
    };
    plan(&config, CpuSet::empty(), Some(mapped))
}

#[cfg(any(test, feature = "measure"))]
pub(crate) fn share(plan: &Plan) -> crate::storage::HostShare {
    plan.configured.volume.recovery.io
}

#[cfg(test)]
#[path = "plan_sizing_tests.rs"]
mod tests;
