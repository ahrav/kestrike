//! The hit span over the volume that a measured run bound: what the tenure takes of the cell's rig, the host-local record
//! that the tenure's fence asks for, and the plan of the tenure.
//!
//! Invariants:
//!
//! - ZEROED-AHEAD: the volume's metadata prefix, as the cell's shape lays it, is zeroed ahead of the tenure, over a rig
//!   of its own whose driver has stopped. This tree's fresh start refuses a volume whose root slots hold another
//!   tenure's root, and an earlier run leaves one there. The same step removes the store that an earlier run left in the
//!   state directory, whose name the tenure refuses.
//! - ONE-PAIR: the rig issues as the gate fixture's pair, which each other run of the kind's cell issues as. The tenure
//!   takes the volume's reservation under it, and the product gives none up. So the volume stays reserved behind the
//!   run, to the pair that the cell's next run issues as.
//! - KEPT-UNPROVEN: a tenure whose cut reads unproven leaves the stand's rig marked as not stopped, whatever the rig read
//!   itself. The stand then finishes no environment and unmaps no arena, and the cell writes the boot's mark.

use std::sync::atomic::{AtomicBool, Ordering};

use super::super::cell::device::Spdk;
use super::super::cell::measure::inside;
use super::super::cell::owner::{CellRig, Cut, Shape, zero};
use super::super::cell::phases;
use super::super::cell::shape::Record;
use super::super::cell::state;
use super::super::cell::tape::Tape;
use super::super::cell::timed::Row;
use super::super::gated::owner::{Direct, Inside, limits};
use super::super::io2::stand::Volume;
use super::super::io2::tenure::held_path;
use super::client::Objects;
use super::hit::{HitSpan, Left, Played};
use super::sizing::{Plan, RECORD};
use super::span::{hits, steady};
use super::tenure::{Adapter, tenure};
use crate::bind::{FreshRecords, Host, Metadata, OwnerLock};
use crate::failover::evidence::Pair;
use crate::failover::identity::Key;
use crate::failover::record::{Binding, LocalRecord};
use crate::host::Exit;
use crate::storage::ReservationLimits;
use crate::storage::gate_fixture::own;
use crate::storage::warm_cycle::Rig;

/// The least time between two unit writes of a pass of the measure, which the plan is configured with: a setting, and no
/// reading of a run. A checkpoint of the workload's 600,000 objects takes 14,636 units of up to 41 entries each, so by
/// the pace alone a pass lasts at least 1.46 seconds, a span of 300 seconds holds up to 206 namings, and its bound comes
/// to 93.1 percent, under the share that a row asks. The pace sets a least time between two writes and predicts no bound
/// of a run on a volume. There a unit's write and read-back lengthen a pass, which takes gaps off what the bound
/// subtracts, while longer turns add to it, and a stretch with no pass seen that outlasts a gap leaves the span no
/// bound. A hit span prints its row by the storage's own word, whatever its bound reads.
pub(super) const PACED_UNIT_NS: u64 = 100_000;

/// The name of the host-local record in a state directory. The binder keeps its constant private.
pub(super) const LOCAL_RECORD: &str = "authority";
/// The attachment that the host-local record binds. The cell's binder records none, and the tenure compares the record's
/// with this one alone.
const ATTACHMENT: &str = "duties-measure";

/// The bound volume's rig as the tenure takes it: the rig's driver unchanged, under the gated owner's limits.
pub(super) struct Bound {
    limits: ReservationLimits,
    direct: Direct,
}

impl Bound {
    /// # Errors
    ///
    /// The cut names the refusal of the gated owner's limits.
    pub(super) fn new() -> Result<Self, Cut> {
        let limits = limits().map_err(Cut::from)?;
        Ok(Self {
            limits,
            direct: Direct::new(limits),
        })
    }
}

impl<'a, 'l> Adapter<'a, Spdk<'a, 'l>> for Bound {
    type Disk = <Spdk<'a, 'l> as Rig<'a>>::Disk;

    fn limits(&self) -> ReservationLimits {
        self.limits
    }

    fn pair(&self) -> Pair {
        own()
    }

    fn unproven(&self, rig: &Spdk<'a, 'l>) -> bool {
        Inside::unproven(&self.direct, rig)
    }

    fn binds(&self, rig: &Spdk<'a, 'l>, local: &FreshRecords<'_>) -> Result<(), String> {
        Inside::binds(&self.direct, rig, local)
    }

    fn wrap(&self, disk: Self::Disk) -> Self::Disk {
        disk
    }

    fn unwrap(&self, disk: Self::Disk) -> Self::Disk {
        disk
    }
}

/// The host-local record of a tenure, as the run wrote it, with what the tenure's fence asks beside it.
pub(super) struct Local {
    binding: Binding,
    key: Key,
}

/// The answer to the fence's question of its instance: the one that the locked mappings name, which the fence holds to the
/// host's own as well. The run asks no metadata service.
impl Metadata for Local {
    fn get(&self, path: &str) -> std::io::Result<String> {
        match path {
            "instance-id" => Ok(self.binding.instance.clone()),
            _ => Err(std::io::ErrorKind::NotFound.into()),
        }
    }
}

impl Local {
    /// Writes the record of `pair` for the volume that `lock`'s mappings bind, in the directory that `lock` holds. The
    /// fence takes a record that stands under its key for its own and draws no other host id.
    ///
    /// # Errors
    ///
    /// The cut names the read of the mappings, or the refusal of the record or of its write.
    pub(super) fn written(lock: &OwnerLock, pair: Pair) -> Result<Self, Cut> {
        let failed = |what: String| Cut::new(format!("the local record: {what}"));
        let mappings = (lock.mappings()).map_err(|error| failed(format!("{error:?}")))?;
        let nvme =
            (mappings.nvme).ok_or_else(|| failed("the mappings hold no volume".to_owned()))?;
        let binding = Binding {
            instance: mappings.instance,
            volume: nvme.volume,
            attachment: ATTACHMENT.to_owned(),
        };
        let record = LocalRecord::fresh(binding.clone(), pair.key, || Some(pair.exhid.bytes()));
        let record = record.ok_or_else(|| failed("no host id".to_owned()))?;
        let bytes = (record.encode()).map_err(|error| failed(format!("{error:?}")))?;
        state::publish(&lock.directory().anchored(), LOCAL_RECORD, &bytes)
            .map_err(|error| failed(format!("{:?}", error.kind())))?;
        Ok(Self {
            binding,
            key: pair.key,
        })
    }

    /// The records of a tenure under `lock`, the lock that the record was written under.
    pub(super) fn records<'r>(&'r self, lock: &'r OwnerLock, host: &'r Host) -> FreshRecords<'r> {
        FreshRecords {
            lock,
            host,
            metadata: self,
            binding: self.binding.clone(),
            key: self.key,
        }
    }
}

/// What a run asks of its tenure.
pub(super) struct Asked<'r> {
    pub(super) tape: &'r Tape,
    /// The span's rows.
    pub(super) hits: Vec<Row>,
    pub(super) shape: Shape,
    pub(super) plan: Plan,
    /// The run's name, which the samples file's header states.
    pub(super) run: &'r str,
    /// The most bytes of the samples file.
    pub(super) samples: u64,
    /// The end of the command's time, on the clock of the run.
    pub(super) limit_us: u64,
}

impl<'r> Asked<'r> {
    /// The tenure of a run whose workload is planned as `cell` and whose tape is `tape`: over the population alone, since a
    /// hit span adds no key to it, and with a checkpoint slot for each of the most passes that the volume holds beside it.
    ///
    /// # Errors
    ///
    /// The text names a tape with no whole steady section, rows that find no memory, or the refusal of the plan.
    pub(super) fn of(cell: &'r phases::Plan, tape: &'r Tape) -> Result<Self, String> {
        let shape = shaped(cell)?;
        let mut residents = vec![0; shape.classes.len()];
        for row in tape.load() {
            let class = residents.get_mut(row.request.class);
            *class.ok_or("the tape's load: a class of no size")? += 1;
        }
        let steady = steady(tape.open(), (cell.rate, cell.steady_s));
        let steady = steady.ok_or("the tape's open section: under the steady span's rows")?;
        let hits = hits(steady, cell.population).map_err(|cut| cut.what)?;
        let fills = tape.load().len() as u64;
        let mut plan = most(|passes| Plan::new(&shape, &residents, fills, passes))?;
        (plan.paced_unit_ns, plan.timed) = (PACED_UNIT_NS, true);
        Ok(Self {
            tape,
            hits,
            shape,
            plan,
            run: &cell.run,
            samples: cell.samples_limit,
            limit_us: cell.limit_us,
        })
    }

    /// The bytes of the two arenas that the run's tenure stands on, the plan's and the stand's own, in that order, for the
    /// run's check of the host's pages of 2 MiB. The stand maps the pools of the tenure's shape from those pages. The
    /// plan's packets stand in the fixture's heap arena in this tree, which maps none of them, so the plan's figure is 0
    /// here, and takes the packets' bytes with the change that maps them.
    ///
    /// # Errors
    ///
    /// The refusal of the shape's pools.
    pub(super) fn arenas(&self) -> Result<[usize; 2], String> {
        Ok([0, self.shape.pools()?.backing_len()])
    }
}

/// The tenure's shape for a workload that is planned as `cell`: its population under the module's shape record.
///
/// # Errors
///
/// The refusal of the record.
pub(super) fn shaped(cell: &phases::Plan) -> Result<Shape, String> {
    let record = Record::parse(RECORD.as_bytes())?;
    Ok(Shape {
        keys: cell.population,
        record: Some(record),
        ..cell.shape.clone()
    })
}

/// The plan of the most passes that `of` admits, where it admits each count under one that it admits. The last count is
/// asked as every other count is: none is taken for refused that was not asked.
///
/// # Errors
///
/// The refusal of one pass.
pub(super) fn most(of: impl Fn(u32) -> Result<Plan, String>) -> Result<Plan, String> {
    let mut best = of(1)?;
    if let Ok(plan) = of(u32::MAX) {
        return Ok(plan);
    }
    let (mut admitted, mut refused) = (1, u32::MAX);
    while refused - admitted > 1 {
        let passes = admitted + (refused - admitted) / 2;
        match of(passes) {
            Ok(plan) => (best, admitted) = (plan, passes),
            Err(_) => refused = passes,
        }
    }
    Ok(best)
}

/// Plays the hit span of `asked` over one tenure of `rig`, and stops the tenure behind it or at the run's limit. The stop
/// stands from the first call of the watch that asks for it. Any other end of the tenure is a cut of the span, behind the
/// span's own where it had one.
///
/// # Errors
///
/// The cut of a samples file that takes no header.
pub(super) fn played<'a, R, W>(
    rig: &mut R,
    adapter: &W,
    local: FreshRecords<'_>,
    asked: &Asked<'_>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<Left, Cut>
where
    R: CellRig<'a>,
    W: Adapter<'a, R>,
{
    let header = asked.tape.header();
    let played = Played {
        load: asked.tape.load(),
        hits: &asked.hits,
        objects: Objects {
            seed: header.seed,
            classes: &asked.shape.classes,
        },
        flights: asked.shape.concurrency as usize,
    };
    let mut span = HitSpan::new(played, (header, asked.run, asked.samples))?;
    let stop = AtomicBool::new(false);
    let ended = tenure(rig, adapter, (&asked.plan, local), &stop, &mut |turn| {
        let over = span.turn(turn, clock) || !inside(clock(), asked.limit_us);
        // The stop is kept once it is given: a reading inside the limit takes back none that a reading behind the limit,
        // or one that gave no time, asked for.
        stop.fetch_or(over, Ordering::AcqRel);
    });
    let mut left = span.left();
    let ended = match ended {
        Ok(Exit::Stopped) => return Ok(left),
        Ok(exit) => Cut::new(format!("the tenure: {exit:?}")),
        Err(cut) => cut,
    };
    left.span.cut = Some(match left.span.cut.take() {
        Some(cut) => cut.behind(Err(ended)),
        None => ended,
    });
    Ok(left)
}

/// Plays the hit span of `asked` over the stand's bound volume: a zeroing over a rig of its own, and the tenure over the
/// next one.
///
/// # Errors
///
/// The cut of the zeroing, or of a step ahead of the tenure. The tenure's own cut stands in the span.
pub(super) fn spanned(
    volume: &mut Volume<'_, '_>,
    asked: &Asked<'_>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<Left, Cut> {
    let adapter = Bound::new()?;
    volume.rigged(|rig| {
        let held = held_path(rig.lock);
        let mut admit = || match inside(clock(), asked.limit_us) {
            true => Ok(()),
            false => Err(Cut::new("the limit passed in the zeroing")),
        };
        zero(rig, &held, &asked.shape, &mut admit)
    })??;
    volume.rigged(|rig| {
        rig.limits = Some(adapter.limits);
        let (lock, host) = (&rig.lock.0, rig.host.0.clone());
        let local = Local::written(lock, adapter.pair())?;
        let records = local.records(lock, &host);
        let left = played(rig, &adapter, records, asked, clock)?;
        rig.unstopped |= (left.span.cut.as_ref()).is_some_and(|cut| cut.unproven);
        Ok(left)
    })?
}
