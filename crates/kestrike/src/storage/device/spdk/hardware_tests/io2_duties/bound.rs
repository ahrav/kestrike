//! The two spans over the volume that a measured run bound: what the tenure takes of the cell's rig, the host-local record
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

use std::collections::BTreeMap;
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
use super::fill::{FillLeft, FillSpan, Filling};
use super::hit::{HitSpan, Left, Played};
use super::sizing::{Plan, RECORD};
use super::span::{Spanned, hits, steady};
use super::tenure::{Adapter, tenure};
use crate::bind::{FreshRecords, Host, Metadata, OwnerLock};
use crate::failover::evidence::Pair;
use crate::failover::identity::Key;
use crate::failover::record::{Binding, LocalRecord};
use crate::host::Exit;
use crate::storage::ReservationLimits;
use crate::storage::gate_fixture::own;
use crate::storage::warm_cycle::Rig;

/// The least time between two unit writes of a pass of the measure, which is the plan's own. A checkpoint of the
/// workload's 600,000 objects takes 14,636 units of up to 41 entries each, so a pass lasts at least 1.46 seconds. By the
/// pace alone a span of 300 seconds holds up to 206 namings, and its bound comes to 93.1 percent, under the share that a
/// row asks. On a volume each unit is written and read back beside the pace, so a pass lasts longer and the bound is
/// higher. The first run on the cell shows it.
pub(super) const PACED_UNIT_NS: u64 = 100_000;

/// The name of the host-local record in a state directory. The binder keeps its constant private.
const LOCAL_RECORD: &str = "authority";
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
    /// The hit span's rows.
    pub(super) hits: Vec<Row>,
    /// The fill span's rows, the tape's steady ones.
    pub(super) steady: &'r [Row],
    /// The loaded keys.
    pub(super) population: u64,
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
    /// The tenure of a run whose workload is planned as `cell` and whose tape is `tape`: over the population and each key
    /// that the fill span adds to it, and with a checkpoint slot for each of the most passes that the volume holds beside
    /// them. Its journal holds a block for each fill of the load and of the fill span.
    ///
    /// # Errors
    ///
    /// The text names a tape with no whole steady section, rows that find no memory, or the refusal of the plan.
    pub(super) fn of(cell: &'r phases::Plan, tape: &'r Tape) -> Result<Self, String> {
        let steady = steady(tape.open(), (cell.rate, cell.steady_s));
        let steady = steady.ok_or("the tape's open section: under the steady span's rows")?;
        let hits = hits(steady, cell.population).map_err(|cut| cut.what)?;
        let added = steady
            .iter()
            .filter(|row| row.request.key >= cell.population);
        let added: BTreeMap<u64, usize> = added
            .map(|row| (row.request.key, row.request.class))
            .collect();
        let shape = shaped(cell)?;
        let shape = Shape {
            keys: shape.keys + added.len() as u64,
            ..shape
        };
        let mut residents = vec![0; shape.classes.len()];
        let loaded = tape.load().iter().map(|row| &row.request.class);
        for &class in loaded.chain(added.values()) {
            *(residents.get_mut(class)).ok_or("the tape: a class of no size")? += 1;
        }
        let fills = (tape.load().len() + added.len()) as u64;
        let mut plan = most(|passes| Plan::new(&shape, &residents, fills, passes))?;
        (plan.paced_unit_ns, plan.timed) = (PACED_UNIT_NS, true);
        Ok(Self {
            tape,
            hits,
            steady,
            population: cell.population,
            shape,
            plan,
            run: &cell.run,
            samples: cell.samples_limit,
            limit_us: cell.limit_us,
        })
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

/// The plan of the most passes that `of` admits, where it admits each count under one that it admits.
///
/// # Errors
///
/// The refusal of one pass.
pub(super) fn most(of: impl Fn(u32) -> Result<Plan, String>) -> Result<Plan, String> {
    let mut best = of(1)?;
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

/// Plays the hit span of `asked` over one tenure of `rig` and the fill span behind it, and stops the tenure behind both or
/// at the run's limit. A hit span that was cut has no fill span behind it. Any other end of the tenure is a cut of the span
/// that it stood in, behind the span's own where it had one. A hit span that ended ahead of it keeps its own end.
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
) -> Result<(Left, FillLeft), Cut>
where
    R: CellRig<'a>,
    W: Adapter<'a, R>,
{
    let header = asked.tape.header();
    let objects = Objects {
        seed: header.seed,
        classes: &asked.shape.classes,
    };
    let flights = asked.shape.concurrency as usize;
    let played = Played {
        load: asked.tape.load(),
        hits: &asked.hits,
        objects,
        flights,
    };
    let filling = Filling {
        rows: asked.steady,
        population: asked.population,
        objects,
        flights,
    };
    let file = (header, asked.run, asked.samples);
    let mut hits = Some(HitSpan::new(played, file)?);
    let (mut fills, mut hit) = (FillSpan::new(filling, file)?, None);
    let stop = AtomicBool::new(false);
    let ended = tenure(rig, adapter, (&asked.plan, local), &stop, &mut |turn| {
        let over = match hits.take_if(|span| span.turn(turn, clock)) {
            Some(span) => {
                let (left, passes) = span.over();
                fills.behind(passes, left.span.load);
                hit.insert(left).span.cut.is_some()
            }
            None => hits.is_none() && fills.turn(turn, clock),
        };
        let over = over || !inside(clock(), asked.limit_us);
        stop.store(over, Ordering::Release);
    });
    let mut hit = (hit.or_else(|| hits.map(HitSpan::left))).expect("a hit span ends once");
    let mut fill = fills.left();
    match ended {
        Ok(Exit::Stopped) => {}
        Ok(exit) => {
            let ended = Cut::new(format!("the tenure: {exit:?}"));
            cut_by(ended, (&mut hit.span, &mut fill.span.span));
        }
        Err(cut) => cut_by(cut, (&mut hit.span, &mut fill.span.span)),
    }
    Ok((hit, fill))
}

/// Cuts by `ended`, the end of a tenure that nobody asked to stop, the span that it stood in, behind the span's own cut
/// where it had one. That is the fill span where the hit span had closed, and else the hit span.
pub(super) fn cut_by(ended: Cut, (hit, fill): (&mut Spanned, &mut Spanned)) {
    let span = match hit.cut {
        None => fill,
        Some(_) => hit,
    };
    span.cut = Some(match span.cut.take() {
        Some(cut) => cut.behind(Err(ended)),
        None => ended,
    });
}

/// Plays the spans of `asked` over the stand's bound volume: a zeroing over a rig of its own, and the tenure over the
/// next one.
///
/// # Errors
///
/// The cut of the zeroing, or of a step ahead of the tenure. The tenure's own cut stands in a span.
pub(super) fn spanned(
    volume: &mut Volume<'_, '_>,
    asked: &Asked<'_>,
    clock: &mut dyn FnMut() -> Option<u64>,
) -> Result<(Left, FillLeft), Cut> {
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
        let (hit, fill) = played(rig, &adapter, records, asked, clock)?;
        let cuts = [&hit.span.cut, &fill.span.span.cut];
        rig.unstopped |= cuts.into_iter().flatten().any(|cut| cut.unproven);
        Ok((hit, fill))
    })?
}
