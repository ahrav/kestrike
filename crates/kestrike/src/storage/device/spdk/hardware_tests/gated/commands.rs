macro_rules! unit_test {
    ($($test:tt)*) => { $crate::command_unit_test! { $($test)* } };
}

use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use super::super::AbortOnUnwind;
use super::super::cell::binding::{Binder, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound};
pub(crate) use super::super::cell::commands::usage;
use super::super::cell::commands::{
    self, Hand, Kind, Owner, Put, Var, held_last, open_published, own_euid, refusal, relinquished,
    taken, told,
};
use super::super::cell::device::{
    Spdk, Teardown, arena, finish, halted_event, no_iommu_allowed, reported, unbound,
};
use super::super::cell::exercise::{
    Exercise, USAGE, clocking, composing, entered, in_host_time, last_start, started,
};
use super::super::cell::inputs::{Base, Reader, Workload};
use super::super::cell::measure::{
    Ahead, Left, Reads, Steps, Stopped, Unlocated, Untenured, clock_us, kernel_node,
};
use super::super::cell::ops::Op;
use super::super::cell::owner::{Cpus, ENGINE_BUDGET, OpenRecord, Opened, Refused, Shape};
use super::super::cell::rules::Composition;
use super::super::cell::said::Deferred;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::{Systemd, Units, named as shown, prefix, unit_name};
pub(crate) use super::authority::demanded;
use super::clock::{self, Provider};
use super::endings;
use super::hold::{self, Arming, Header, WRITES, Writes};
pub(crate) use super::instant::once;
use super::instant::{self, Instant};
use super::instants::{self, Armed, Given};
use super::late_completion::{self, Counts, Keeping, Timeout};
use super::owner::{
    BOUNDS, Direct, Gated, Inside, TIME_CEILING_NS, Tenured, boot_clock, boot_ticks, fills_held,
    limits,
};
use super::reading::{self, Admission, Prebind};
use super::sizing::{self, Pattern, Wide};
use super::takeover;
use crate::bind::{format_pci, identity_reach};
use crate::failover::evidence::Pair;
use crate::failover::record::Binding;
use crate::failover::records::{Reach, delta_blocks};
use crate::failover::restart::LocalSource;
use crate::native::Environment;
use crate::net::serving::Serving;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{ControllerEvent, PoolKind};

const VERSION_BYTES: usize = 8;
/// The variable that states the count of the device's bytes the exercise's commands may touch.
const BYTES: &str = "BYTES";

pub(crate) const OWNER_CASE: &str = "storage::device::spdk::hardware_tests::gated::commands::owner";

/// `Cased` is the binder of the gated cases with what its start was given of the cycle's crash, of the endings
/// record, of the capture ceiling and of a takeover's form, which the start hands its owner's unit.
pub(crate) struct Cased<B = Binder>(pub(crate) B, pub(crate) Given);

pub(crate) trait Cast: Owner {
    const OWNER: &'static str;
}

impl Cast for Binder {
    const OWNER: &'static str = OWNER_CASE;
}

pub(crate) fn ebs(binder: Binder, _: Option<&str>) -> Result<Box<dyn Owner>, String> {
    Ok(Box::new(Cased(binder, Given::default())))
}

/// `Worded` is the owner object of a gated start: the gated cases' binder, [`Cased`], with what the start's
/// words arm of the writes record and, for a start that finds its cycle's writes record, what the reading
/// ahead of its bind takes. Its bind step makes that reading first, the words it hands the owner's unit and
/// the names that unit reads are the binder's with the writes record's two, and every other call passes to
/// the binder unchanged. The owner's own command takes the binder alone and reads its words in
/// [`owner_under`].
pub(crate) struct Worded<B = Binder>(
    pub(crate) Cased<B>,
    pub(crate) hold::Armed,
    pub(crate) Option<Prebind>,
    pub(crate) Provider,
);

/// `named` reads the instant the words of `var` name for a command of the network-disk kind. `root-slot-landed`
/// names the completion of a cold open's second write into the root area, the point of a kind with no
/// activation record; this kind holds one, so its commands refuse the word.
///
/// # Errors
///
/// As [`instant::named`], and [`instant::refused`] for `root-slot-landed`.
pub(super) fn named(var: Var<'_>) -> Result<Option<Instant>, String> {
    let named = instant::named(var)?;
    if named == Some(Instant::RootSlotLanded) {
        return Err(instant::refused(NO_ROOT_SLOT_LANDED));
    }
    Ok(named)
}

/// The rule the network-disk kind's commands refuse `root-slot-landed` by.
const NO_ROOT_SLOT_LANDED: &str = "root-slot-landed is no point of the network-disk kind";

/// `judging` reads the instant a gated check of the network-disk kind judges by: as [`named`], with one
/// refusal more. Under the event arm the check judges the reading of a cycle that holds a state of the write
/// path. A word of a crash's instant names no such state, and a start and an owner route it to the crash's
/// reader; a check that read it as no instant would hold nothing, read no reading and let the cell's pass
/// stand as the verdict of an event check. So the check refuses the word under the event arm; under the
/// control arm the case reads no instant's word and prints the cell's verdict. That rule of the word is
/// `gated::commands::check`'s alone. A crash exercise's cycle is judged by `gated::crash::check`, which
/// reads no instant's word and takes each interrupted start's instant from its `cell-armed.<ordinal>`
/// record under either arm.
///
/// # Errors
///
/// As [`named`], and [`instant::refused`] for a word of a crash's instant under the event arm.
pub(super) fn judging(var: Var<'_>) -> Result<Option<Instant>, String> {
    if instants::pointed(var)?.is_some() {
        let point = Reader::name(instants::POINT);
        return Err(format!("{point}: {CRASH_AT_CHECK}\n{}", instant::WORDS));
    }
    match instant::worded(var)? {
        instant::Word::Crash => Err(instant::refused(CRASH_AT_CHECK)),
        instant::Word::Unset => Ok(None),
        instant::Word::State(Instant::RootSlotLanded) => Err(instant::refused(NO_ROOT_SLOT_LANDED)),
        instant::Word::State(instant) => Ok(Some(instant)),
    }
}

/// The rule `gated::commands::check` refuses a crash's instant by under the event arm.
pub(super) const CRASH_AT_CHECK: &str = "a crash's instant names no state of the write path, and this \
    check under the event arm judges a state's reading: it takes no pass on such a word; a crash \
    exercise's cycle is judged by gated::crash::check, which reads no instant's word and takes each \
    interrupted start's instant from its cell-armed.<ordinal> record under either arm";

/// `arms` reads what the words of `var` arm beside the writes record of `dir`, for a command of `(run, cycle)`
/// on the network-disk kind. A command that finds no writes record arms the cycle's first tenure in the form
/// its words name: a state, a state behind a publication ([`instant::behind`]) or a point. A command that
/// finds the cycle's record arms a later tenure only where its words name the form that the record's
/// `armed` line states ([`hold::formed`]).
///
/// # Errors
///
/// As [`named`], [`instant::behind`], [`instant::refused`] with the reason of [`hold::armed`] or with the form
/// that armed the cycle beside the form the command names, and [`super::ceiling::apart`].
pub(super) fn arms(var: Var<'_>, dir: &Path, scope: (&str, u64)) -> Result<hold::Armed, String> {
    let (point, state) = (instants::pointed(var)?, named(var)?);
    let (pointed, instant) = (
        Reader::name(instants::POINT),
        Reader::name(instant::INSTANT),
    );
    if point.and(state).is_some() {
        return Err(format!(
            "{pointed}: it admits no word beside a state of {instant}"
        ));
    }
    let worded = |word: Option<String>| word.is_some_and(|word| !word.is_empty());
    if point.is_some() && worded(Reader(var).set(instant::INSTANT)?) {
        return Err(format!(
            "{pointed}: it admits no word beside a word of {instant}"
        ));
    }
    let refused = |why: String| unarmed(point.is_some(), &why);
    let behind = instant::behind(var)?;
    let armed = hold::armed(point.or(state), dir, scope).map_err(refused)?;
    // What this command's words arm, and what the cycle's record states that armed it: the record's
    // `armed` line tells the three forms apart, and a command names another by no guess.
    let own = match (point, behind) {
        (Some(_), _) => hold::Form::Point,
        (None, Some(_)) => hold::Form::Behind,
        (None, None) => hold::Form::State,
    };
    let standing = match armed {
        hold::Armed::Later(..) => hold::formed(dir).map_err(refused)?,
        _ => None,
    };
    if let Some(cycle) = standing.filter(|cycle| *cycle != own) {
        return Err(refused(format!(
            "{WRITES} states a hold that {} armed, and this command names {}: both starts of a \
             cycle take the same words",
            armer(cycle),
            armer(own)
        )));
    }
    let armed = match armed {
        hold::Armed::First(instant) if point.is_some() => hold::Armed::Pointed(instant),
        hold::Armed::First(instant) if behind.is_some() => hold::Armed::Behind(instant),
        armed => armed,
    };
    super::ceiling::apart(var, armed)?;
    Ok(armed)
}

/// The words that arm a hold of `form`, as a refusal names them: the point's variable, the instant's, or
/// the instant's with the variable of the word `publication` beside it.
pub(super) fn armer(form: hold::Form) -> String {
    match form {
        hold::Form::Point => Reader::name(instants::POINT),
        hold::Form::State => Reader::name(instant::INSTANT),
        hold::Form::Behind => format!(
            "{} behind a publication, with {}",
            Reader::name(instant::INSTANT),
            Reader::name(instant::BEHIND)
        ),
    }
}

/// `worded` is [`ebs`] for a start: it refuses what [`arms`] and [`written`] refuse for the start's words and
/// carries what they arm. It reads the run and the cycle; the cell's readers of a start's and a tenure's record
/// take a `Base` and read its run, cycle and state directory, so the other members stay empty. A start that
/// finds its cycle's writes record also reads the device's node name, the bytes the exercise may touch on the
/// device, which bound the reading's reads, and the limit, for the reading ahead of
/// its bind, which waits [`READING_SHARE`] of the limit for the reading. A start hands this function the
/// words in which it observed the count of bytes once ([`start_under`]), so the cap read here is the count
/// the cell's start admits. `cased` is the binder with what the
/// start was given of the cycle's crash, of the endings record and of the capture ceiling.
pub(crate) fn worded<B: Cast + 'static>(
    var: Var<'_>,
    cased: Cased<B>,
) -> Result<Box<dyn Owner>, String> {
    let reader = Reader(var);
    let base = Base {
        run: reader.text("RUN")?,
        cycle: reader.number("CYCLE")?,
        ..super::authority::based(Steps::state_dir(&cased).to_path_buf())
    };
    let armed = arms(var, &base.state, (&base.run, base.cycle))?;
    let armed = written(armed, &base)?;
    let clock = clock::named(var)?;
    let ahead = match armed {
        hold::Armed::Later(..) => {
            let device = reader.device()?;
            let namespace = device.file_name().and_then(|name| name.to_str());
            Some(Prebind {
                run: base.run,
                cycle: base.cycle,
                namespace: namespace.ok_or("the device's name")?.to_owned(),
                bytes: reader.bytes()?,
                bound: Duration::from_secs(reader.limit_s()?) / READING_SHARE,
                open: Arc::new(reading::direct),
                wait: Arc::new(reading::timed),
            })
        }
        hold::Armed::Nothing
        | hold::Armed::First(_)
        | hold::Armed::Behind(_)
        | hold::Armed::Pointed(_) => None,
    };
    Ok(Box::new(Worded(cased, armed, ahead, clock)))
}

/// The part of a start's limit its reading takes: a quarter, of which the reading waits seven eighths for the
/// kernel node's reads and one eighth for its thread's answer behind the stop.
const READING_SHARE: u32 = 4;

impl<B: Cast> Reads for Cased<B> {
    fn host(&self) -> &Host {
        Reads::host(&self.0)
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        Reads::held(&self.0, lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Reads::resolved(&self.0, serial)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        Reads::located(&self.0, serial)
    }
}

impl<B: Cast> Cased<B> {
    /// `admission` takes the admission of the binder's state directory to the kernel's node and to the
    /// driver bind ([`Admission::taken`]): every bind step of a gated start takes it first, with or
    /// without a reading, and holds it through the binder's own bind.
    ///
    /// # Errors
    ///
    /// The bind step's refusal with the admission's reason: another start's reading or bind holds the
    /// admission, or the exclusion cannot be established. The binder is not entered.
    fn admission(&self) -> Result<Arc<Admission>, Unbound> {
        Admission::taken(Steps::state_dir(&self.0)).map_err(|why| Unbound {
            why,
            unrestored: false,
            manifest: false,
        })
    }

    /// `bind_under` is the binder's own bind under the state directory's admission, which its caller took
    /// ahead of it and holds until it returns. It is the one call of that bind on a gated start's road.
    fn bind_under(
        &self,
        _held: &Admission,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        Steps::bind(&self.0, serial, manifest, allow_no_iommu)
    }
}

impl<B: Cast> Steps for Cased<B> {
    fn attached(&self, kind: &str) -> Result<(), String> {
        Steps::attached(&self.0, kind)
    }

    fn state_dir(&self) -> &Path {
        Steps::state_dir(&self.0)
    }

    /// The binder's bind under the state directory's admission, which this step takes first and refuses
    /// without: a bind that makes no reading is as much another start's to be kept from as one that does.
    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        let admission = self.admission()?;
        self.bind_under(&admission, serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        Steps::bound(&self.0, state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        Steps::release(&self.0, serial, whole, left)
    }
}

impl<B: Cast> Owner for Cased<B> {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        Owner::admitted(&self.0, lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        B::OWNER
    }

    fn passed(&self) -> Vec<(String, String)> {
        let mut passed = Owner::passed(&self.0);
        passed.extend(self.1.passed());
        passed
    }

    fn read_names(&self) -> Vec<String> {
        let mut names = Owner::read_names(&self.0);
        names.extend(Given::names());
        names.push(Reader::name(instants::ENDINGS));
        names.push(Reader::name(super::ceiling::CEILING));
        names.push(Reader::name(takeover::TAKEOVER));
        names
    }

    #[cfg(test)]
    fn stated_volume(&self) -> Option<String> {
        Owner::stated_volume(&self.0)
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        Owner::recorded_serial(&self.0)
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<Recorded, String> {
        Owner::release_within(&self.0, lock, serial, whole, left, ahead)
    }

    fn waits_behind_its_bind(&self) -> bool {
        Owner::waits_behind_its_bind(&self.0)
    }
}

impl<B: Cast> Reads for Worded<B> {
    fn host(&self) -> &Host {
        Reads::host(&self.0)
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        Reads::held(&self.0, lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Reads::resolved(&self.0, serial)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        Reads::located(&self.0, serial)
    }
}

impl<B: Cast> Steps for Worded<B> {
    fn attached(&self, kind: &str) -> Result<(), String> {
        Steps::attached(&self.0, kind)
    }

    fn state_dir(&self) -> &Path {
        Steps::state_dir(&self.0)
    }

    /// A start that finds its cycle's writes record reads the device through the kernel's node here, ahead of
    /// the driver bind, which takes the node away. [`worded`] builds the reading for such a start alone. The
    /// reading's outcome stands in its report and ends no bind here. Two cases end a start behind its
    /// reading, each by this step's refusal with the reading's reason, ahead of the binder's own bind. A
    /// reading whose thread still holds its admission to the node at the end of the start's wait: the thread
    /// may open, read or hold the node, and no bind starts beside it. And a report that did not publish, whose
    /// entry the reading could neither cut to no byte nor remove:
    /// the check would judge that entry with no proof of a published report.
    ///
    /// The step takes the state directory's admission first ([`Admission`]), with or without a reading, and
    /// holds it through the binder's bind. The gate above is this start's own memory, and a start whose
    /// bind step refused gives the cell's lifecycle lock up while its reading's thread may still open, read
    /// or hold the node; that thread keeps a reference to the admission until it has let the node go. So a
    /// later start of the directory that finds the admission held refuses here, ahead of its own reading's
    /// open of the node and of the binder's bind, and does not wait.
    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        let admission = self.0.admission()?;
        if let Some(ahead) = &self.2 {
            let (host, dir) = (Reads::host(&self.0), Steps::state_dir(&self.0));
            let refused = ahead.read_under(host, dir, serial, &admission);
            if let Some(why) = refused {
                return Err(Unbound {
                    why,
                    unrestored: false,
                    manifest: false,
                });
            }
        }
        self.0
            .bind_under(&admission, serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        Steps::bound(&self.0, state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        Steps::release(&self.0, serial, whole, left)
    }
}

impl<B: Cast> Owner for Worded<B> {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        Owner::admitted(&self.0, lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        Owner::case(&self.0)
    }

    /// The binder's words, and the writes record's two where the start's words arm it. The instant's variable
    /// carries one word, the crash's or the write path's, so at most one of the two readers hands it on.
    /// Beside a state that waits for a publication the unit gets that word too, in every start of the
    /// cycle: its owner arms by its own words and holds them to the record. The first start's arming
    /// states the word, and a later start's words were held to the form the record states ([`arms`]).
    fn passed(&self) -> Vec<(String, String)> {
        let mut passed = Owner::passed(&self.0);
        let pointed = (self.0.1.instant).is_some_and(|instant| instant.point().is_some());
        if !pointed {
            passed.extend(self.1.instant().into_iter().flat_map(Instant::passed));
        }
        let behind = match self.1 {
            hold::Armed::Behind(_) => true,
            hold::Armed::Later(..) => {
                hold::formed(Steps::state_dir(&self.0)) == Ok(Some(hold::Form::Behind))
            }
            hold::Armed::Nothing | hold::Armed::First(_) | hold::Armed::Pointed(_) => false,
        };
        if behind {
            let word = hold::PUBLICATION.to_owned();
            passed.push((Reader::name(instant::BEHIND), word));
        }
        passed.extend(self.3.passed());
        passed
    }

    /// The binder's names, and of the writes record's three those the binder does not list: both readers read
    /// the instant's variable, and the unit unsets each name once.
    fn read_names(&self) -> Vec<String> {
        let mut names = Owner::read_names(&self.0);
        let unlisted = |name: &String| !names.contains(name);
        let own: Vec<String> = (instant::read_names().into_iter())
            .chain([Reader::name(clock::CLOCK)])
            .filter(unlisted)
            .collect();
        names.extend(own);
        names
    }

    #[cfg(test)]
    fn stated_volume(&self) -> Option<String> {
        Owner::stated_volume(&self.0)
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        Owner::recorded_serial(&self.0)
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<Recorded, String> {
        Owner::release_within(&self.0, lock, serial, whole, left, ahead)
    }

    fn waits_behind_its_bind(&self) -> bool {
        Owner::waits_behind_its_bind(&self.0)
    }
}

pub(crate) struct Records<'r> {
    pub(crate) host: &'r crate::bind::Host,
    pub(crate) metadata: &'r dyn crate::bind::Metadata,
    pub(crate) successor: Option<&'r super::successor::Taking>,
}

impl Records<'_> {
    pub(crate) fn pair(&self) -> Pair {
        (self.successor).map_or_else(demanded, |_| super::successor::pair())
    }
}

struct Unanswered;

impl crate::bind::Metadata for Unanswered {
    fn get(&self, _: &str) -> std::io::Result<String> {
        Err(std::io::ErrorKind::NotConnected.into())
    }
}

/// The local source of a gated tenure over `lock`. Its read refuses a record whose binding differs from the
/// one [`local_binding`] gives, or whose key's incarnation differs from the demanded pair's; the tenure's
/// preflight compares the whole pair.
pub(crate) fn local_records<'r>(
    lock: &'r crate::bind::OwnerLock,
    records: &Records<'r>,
) -> crate::bind::FreshRecords<'r> {
    crate::bind::FreshRecords {
        lock,
        host: records.host,
        metadata: records.metadata,
        binding: local_binding(lock),
        key: records.pair().key,
    }
}

/// The binding a gated tenure demands of the local record: the record's own, its attachment included, where
/// the record decodes and its instance and volume are the locked mappings file's; else the mappings file's
/// instance and volume, each empty where the file gives none, with an empty attachment, which no record holds.
/// So the tenure compares a record's attachment with nothing but itself. The record's binding is taken between
/// its decode and the read of its refusal marker, so a record whose own marker is retained keeps its binding,
/// and the tenure's local step refuses it as `Retained`.
pub(crate) fn local_binding(lock: &crate::bind::OwnerLock) -> Binding {
    let mappings = lock.mappings().ok();
    let volume = (mappings
        .as_ref()
        .and_then(|mappings| mappings.nvme.as_ref()))
    .map(|nvme| nvme.volume.clone());
    let mapped = Binding {
        instance: (mappings.map(|mappings| mappings.instance)).unwrap_or_default(),
        volume: volume.unwrap_or_default(),
        attachment: String::new(),
    };
    let stored = std::cell::RefCell::new(None);
    // The read's answer decides nothing here: `live` sees each record that decodes, whatever its marker reads.
    let _ = LocalSource::local_where(lock, &|record| {
        *stored.borrow_mut() = Some(record.binding().clone());
        Ok(())
    });
    match stored.into_inner() {
        Some(binding)
            if (binding.instance.as_str(), binding.volume.as_str())
                == (mapped.instance.as_str(), mapped.volume.as_str()) =>
        {
            binding
        }
        _ => mapped,
    }
}

pub(crate) fn counted(pattern: &super::super::cell::pattern::Pattern) -> Pattern {
    let count = |op| pattern.steps().filter(|act| act.op == op).count() as u64;
    Pattern {
        fills: count(Op::Fill),
        invalidations: count(Op::Invalidate),
    }
}

/// `carried` returns the tenure's pattern and its workload's PUT width once the sizing and the storage carry both and
/// the tenure's arena holds the storage's fills: the workload's acts, beside `streaming` the stream's refills and
/// beside `late` one round of `reuse`, as `crash` counts them, and the concurrency that the workload's admitted
/// bytes state. The exercise's shape keeps its own concurrency, and the sizing reads the width beside it. The
/// tenure places the arena of that shape's pool plan ([`arena`]), whose receive-write buffers follow no width, so
/// [`fills_held`] refuses here, on the plan, a width that the tenure's own check would refuse behind its bind.
/// For a start that was given a takeover's form it sizes the shape that [`takeover::shortened`] returns, and
/// refuses one that the named extents fill.
pub(crate) fn carried(
    exercise: &Exercise,
    workload_sha256: &str,
    crash: &Given,
    cpus: Option<Cpus>,
) -> Result<(Pattern, u32), String> {
    exercise.supported_under(Composition::Cache { named: None })?;
    let workload = commands::admitted_workload(exercise)?;
    if sha256_of(&workload) != workload_sha256 {
        return Err(format!(
            "{}: the workload changed behind its first read",
            super::super::cell::inputs::Reader::name("WORKLOAD")
        ));
    }
    let (acts, shape) = exercise.shaped(&workload, cpus)?;
    let base = &exercise.base;
    let (shape, cut) = super::cut::shaped(
        &base.state,
        takeover::shortened(sizing::kinded(shape)?, crash.takeover)?,
    )?;
    let width = Workload::parse(&workload)
        .map(|read| read.plan(&base.run, base.bytes, u64::MAX).shape.concurrency)
        .map(|width| cut.map_or(width, |(puts, _)| puts))
        .map_err(|error| format!("{}: {error}", Reader::name("WORKLOAD")))?;
    let puts = sizing::puts_in_flight(width).map_err(|why| {
        format!(
            "{}: a PUT width of {width} (rates.concurrency): {why}; this command launches nothing and \
             binds no device",
            Reader::name("WORKLOAD")
        )
    })?;
    if let Some(short) = (shape.classes.iter()).find(|class| class.staged() < VERSION_BYTES) {
        return Err(format!(
            "the sizing: a class of {} bytes; a gated class holds at least {VERSION_BYTES}",
            short.staged()
        ));
    }
    let pattern = (crash.refills(&acts))
        .and_then(|refills| counted(&acts).refilling(refills))
        .ok_or("the sizing: the tenure's refills pass u64")?;
    let wide = Wide {
        shape: &shape,
        width: puts,
        cut: cut.map(|(_, fills)| fills),
    };
    let sized = sizing::sized(&wide, pattern, &wide.bounds())
        .map_err(|why| format!("the sizing: {why}"))?;
    let storage = sizing::storage(&wide, pattern, &sized.layout)
        .map_err(|why| format!("the sizing: {why}"))?;
    let planned = shape.pools().map_err(|why| format!("the arena: {why}"))?;
    let lent = crash.takeover.map_or(0, |_| takeover::EXTENTS as u32);
    let buffers = planned.pool(PoolKind::ReceiveWrite).count;
    fills_held(buffers.saturating_sub(lent), &storage).map_err(|why| {
        format!(
            "{}: a PUT width of {width} (rates.concurrency): {why}; this command launches nothing and \
             binds no device",
            Reader::name("WORKLOAD")
        )
    })?;
    Ok((pattern, puts))
}

/// `formed` is the acts and the shape that [`carried`] sizes a start's tenure over, by the steps of
/// `carried` up to its shape: the workload's one admitted read, held to `workload_sha256`, the digest of
/// the start's first read; the exercise's acts and shape of those bytes; and that shape of the sizing's
/// kind, behind a takeover's cut of the named extents and as a standing cut of the cycle shapes it.
/// `carried` hands those steps to no caller, and cases hold its text as it stands, so they are stated
/// again here, and a case holds the two texts equal. A start's rule on a state of a fill ([`reached`])
/// decides on what this returns.
///
/// # Errors
///
/// As [`carried`] up to its shape.
fn formed(
    exercise: &Exercise,
    workload_sha256: &str,
    crash: &Given,
    cpus: Option<Cpus>,
) -> Result<(super::super::cell::pattern::Pattern, Shape), String> {
    exercise.supported_under(Composition::Cache { named: None })?;
    let workload = commands::admitted_workload(exercise)?;
    if sha256_of(&workload) != workload_sha256 {
        return Err(format!(
            "{}: the workload changed behind its first read",
            super::super::cell::inputs::Reader::name("WORKLOAD")
        ));
    }
    let (acts, shape) = exercise.shaped(&workload, cpus)?;
    let base = &exercise.base;
    let (shape, _) = super::cut::shaped(
        &base.state,
        takeover::shortened(sizing::kinded(shape)?, crash.takeover)?,
    )?;
    Ok((acts, shape))
}

fn owner_command(var: Var<'_>) -> i32 {
    owner_of(var, &ebs)
}

pub(crate) fn owner_of(var: Var<'_>, kind: Kind<'_>) -> i32 {
    owner_taking(var, kind, None)
}

pub(crate) fn owner_taking(
    var: Var<'_>,
    kind: Kind<'_>,
    successor: Option<&super::successor::Taking>,
) -> i32 {
    recorded_by(successor, |records| {
        let caller = (0, (own_euid(), &Host::system()));
        owner_under(var, caller, kind, records)
    })
}

/// If `Imds::connect` fails, `recorded_by` still calls `run` with `Unanswered` as the metadata provider.
pub(super) fn recorded_by(
    successor: Option<&super::successor::Taking>,
    run: impl FnOnce(&Records<'_>) -> i32,
) -> i32 {
    let host = crate::bind::Host::system();
    let imds = crate::bind::Imds::connect(60);
    let metadata: &dyn crate::bind::Metadata = match &imds {
        Ok(imds) => imds,
        Err(error) => {
            told(format_args!("the instance metadata: {:?}", error.kind()));
            &Unanswered
        }
    };
    let records = Records {
        host: &host,
        metadata,
        successor,
    };
    run(&records)
}

pub(crate) fn owner_under(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    kind: Kind<'_>,
    records: &Records<'_>,
) -> i32 {
    let var: Var<'_> = &instant::observed(var);
    let crash = match Given::launching(&instant::crash_words(var)) {
        Ok(crash) => crash,
        Err(why) => return usage(&instant::beside(&why)),
    };
    let crash = match crash.recording(var).and_then(|crash| crash.taking(var)) {
        Ok(crash) => crash,
        Err(why) => return usage(&why),
    };
    let var: Var<'_> = &instants::pointing(var, &crash);
    // The cell's reader of the exercise and the writes record's reader each read the arm's word: both
    // take the one value observed here, behind the crash's read, which knows no arm.
    let var: Var<'_> = &instant::once(var, Reader::name(instant::ARM));
    let var: Var<'_> = &instant::once(var, Reader::name(instant::BEHIND));
    let clock = match clock::named(var) {
        Ok(clock) => clock,
        Err(why) => return usage(&why),
    };
    // The word of a state's second form is refused here where it names no cycle, ahead of the owner's
    // admission, its lock and every record of its own.
    if let Err(why) = instant::behind(var) {
        return usage(&why);
    }
    commands::owner_by(var, caller, kind, |exercise, given, binder| match admitted(
        var,
        &exercise.base,
        given.0,
    ) {
        Ok(armed) => served(exercise, given, binder, (records, &crash), armed, clock),
        Err(why) => usage(&why),
    })
}

/// `admitted` is what the owner of the start `ordinal` arms: what the words of `var` arm beside the writes
/// record of `base`'s state directory, with a standing record held to an earlier start by [`earlier`] and
/// the owner of a later tenure held to the report of its own start by [`read_first`]. This admission
/// stands ahead of the owner's lock, its tenure record and its first device step.
///
/// # Errors
///
/// As [`arms`], [`earlier`] and [`read_first`].
pub(super) fn admitted(var: Var<'_>, base: &Base, ordinal: u64) -> Result<hold::Armed, String> {
    let armed = arms(var, &base.state, (&base.run, base.cycle))?;
    let armed = earlier(armed, base, ordinal)?;
    read_first(armed, base, ordinal)
}

/// `read_first` refuses, for the owner of the start `ordinal`, a later tenure beside a standing writes
/// record where no report of the owner's own start stands in the state directory ([`reading::tied`]): a
/// report that reads, of the owner's run, cycle and ordinal, that states the digest of the start record
/// that stands for the start. The device then holds what the interruption left and no reading of this
/// start read it. A start leaves no such report where it read its words beside no writes record and
/// launched its owner behind another start's whole tenure, where it reused a standing bind and ran no bind
/// step, and where its report did not publish; a report another start left is none of this owner's. A
/// tenure through the plain adapter would write over that device unread, so the owner runs none. A report
/// of the owner's own start passes whatever it states, a failed piece and a record that did not replay
/// among it: the check judges it, and the tenure's adapter then reads what the report leaves the driver
/// ([`recorded`]). Every other `armed` passes as it is: the cycle's first tenure, and a command that names
/// no instant.
///
/// # Errors
///
/// [`instant::refused`] with the owner's start and the report that does not stand.
pub(super) fn read_first(
    armed: hold::Armed,
    base: &Base,
    ordinal: u64,
) -> Result<hold::Armed, String> {
    if let hold::Armed::Later(..) = armed {
        let by = reading::Start {
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
        };
        reading::tied(&base.state, &by).map_err(|why| {
            let rule = unread(ordinal, &why);
            let rule = format!("{rule}: this owner issues no device command");
            unarmed(point_armed(base), &rule)
        })?;
    }
    Ok(armed)
}

/// The rule a later tenure is refused by where no report of its own start stands: `why` is the report
/// that is missing, as [`reading::tied`] states it.
fn unread(ordinal: u64, why: &str) -> String {
    let report = reading::READING;
    format!(
        "{WRITES} stands and no {report} of this owner's start {ordinal} does: {why}; the start made no \
         reading of the device ahead of this tenure, and a later tenure writes to no device that its own \
         start did not read"
    )
}

/// `written` holds a standing writes record to the start its header states: that start's record and its tenure
/// record stand in the state directory as this run's and cycle's, and the start record that stands is, by its
/// digest, the one the header states ([`hold::created_by`]): the record of the start that created the writes
/// record, and of no other start that drew the same ordinal. The cell's start publishes its record ahead of
/// its bind, and its owner publishes the tenure's record ahead of its first device step, so the writes record a
/// later command finds states a start that left both. A start draws its ordinal above every start record that
/// stands, behind its words' reading, so the start it holds the header to is an earlier one.
///
/// A command that finds no writes record would begin it, as the cycle's first tenure under the instant. For
/// that command `written` holds the cycle instead ([`unpreceded`]): no start that stands entered a tenure.
/// A start has drawn no ordinal yet, so every tenure record that stands is an earlier start's.
///
/// # Errors
///
/// [`instant::refused`] with the start the record states and the record of it that does not stand or read, or
/// that is another start's than the one the header states; and as [`unpreceded`].
pub(super) fn written(armed: hold::Armed, base: &Base) -> Result<hold::Armed, String> {
    let writer = match armed {
        hold::Armed::Later(_, writer) => writer,
        hold::Armed::First(_) | hold::Armed::Behind(_) | hold::Armed::Pointed(_) => {
            return unpreceded(armed, base, u64::MAX);
        }
        hold::Armed::Nothing => return Ok(armed),
    };
    let dir = base.state.as_path();
    let stands = started(dir, writer, base).and_then(|_| entered(dir, writer, base));
    let why = match stands {
        Ok(true) => match hold::created_by(dir, writer) {
            Ok(()) => return Ok(armed),
            Err(why) => why,
        },
        Ok(false) => "its tenure record does not stand".to_owned(),
        Err(why) => why,
    };
    Err(unwritten(base, writer, &why))
}

fn unwritten(base: &Base, writer: u64, why: &str) -> String {
    let rule = format!(
        "{WRITES} states the start {writer}, no earlier start that entered its tenure: {why}"
    );
    unarmed(point_armed(base), &rule)
}

fn point_armed(base: &Base) -> bool {
    matches!(hold::formed(&base.state), Ok(Some(hold::Form::Point)))
}

/// `unpreceded` holds a command that would begin the writes record to the cycle's first tenure: no start below
/// `ordinal` entered a tenure of `base`'s run and cycle, by the cell's owner records ([`hold::preceded`]).
/// Behind an earlier entered tenure with no writes record, the record that tenure began is lost, or the tenure
/// ended ahead of its record or ran under no instant. The tenure records do not tell these apart, and a record
/// begun now would state this tenure's writes alone over a device that may hold the earlier tenure's: the
/// command begins none and is refused. Every other `armed` passes as it is.
///
/// # Errors
///
/// [`instant::refused`] with the earlier start that entered a tenure, or with the tenure record below
/// `ordinal` that does not read or is not the run's and cycle's.
fn unpreceded(armed: hold::Armed, base: &Base, ordinal: u64) -> Result<hold::Armed, String> {
    let begins = matches!(
        armed,
        hold::Armed::First(_) | hold::Armed::Behind(_) | hold::Armed::Pointed(_)
    );
    if !begins {
        return Ok(armed);
    }
    let quiet = super::authority::QUIET;
    let rule = match hold::preceded(&base.state, base, ordinal) {
        Ok(None) => return Ok(armed),
        Ok(Some(earlier)) => format!(
            "no {WRITES} stands and the start {earlier} entered a tenure of this cycle: the record of the \
             cycle's first tenure is lost or was never begun, and a later start begins none in its place; a \
             wipe begins a cycle, only {quiet}"
        ),
        Err(why) => format!(
            "no {WRITES} stands beside a tenure record this cycle cannot place: {why}; a wipe removes it \
             ahead of a cycle's first start, only {quiet}"
        ),
    };
    Err(unarmed(matches!(armed, hold::Armed::Pointed(_)), &rule))
}

fn unarmed(pointed: bool, why: &str) -> String {
    match pointed {
        true => {
            let point = Reader::name(instants::POINT);
            format!("{point}: {why}\n{}", instant::WORDS)
        }
        false => instant::refused(why),
    }
}

/// `earlier` refuses, for the owner of the start `ordinal`, a writes record that [`written`] refuses or whose
/// header states the owner's own start or a later one. The cell's owner enters a start at most once, and a
/// cycle's starts are numbered in their order, so the record a later tenure finds states an earlier start.
/// An owner that finds no writes record would begin it, and is held to the cycle's first tenure: no start
/// below its own entered a tenure ([`unpreceded`]). The owner publishes its own tenure record behind this
/// admission.
///
/// # Errors
///
/// As [`written`] and [`unpreceded`], and [`instant::refused`] with the start the record states where it is
/// no earlier one.
pub(super) fn earlier(
    armed: hold::Armed,
    base: &Base,
    ordinal: u64,
) -> Result<hold::Armed, String> {
    if let hold::Armed::First(_) | hold::Armed::Behind(_) | hold::Armed::Pointed(_) = armed {
        return unpreceded(armed, base, ordinal);
    }
    match written(armed, base)? {
        hold::Armed::Later(_, writer) if writer >= ordinal => {
            let why = format!("this owner is of the start {ordinal}");
            Err(unwritten(base, writer, &why))
        }
        armed => Ok(armed),
    }
}

/// `served` runs the tenure of start `ordinal` under the watch of its instant. The unit's variables state the
/// instant and the driver's I/O timeout, and the state directory's open records state whether an earlier start of
/// the cycle stands. `armed` is what the owner's words arm of the writes record, as [`admitted`] read it.
///
/// A start that was given a takeover's form runs over the shape that [`takeover::shortened`] returns. Ahead of every
/// record of its own, `served` exits 2 for a form that is not the cycle's ([`takeover::same`]) and for an entry at
/// the armed record's name that is not this start's ([`Armed::unopposed`]).
///
/// The owner's entry lodges the form's record and behind it the armed record, under the owner lock and ahead of the
/// tenure record. An owner whose record is not confirmed there exits 1 with no tenure. So no accepted open of a
/// start with an instant stands without its armed record, and an owner that its clock, its form or the owner lock
/// refuses leaves none.
///
/// Beside `late` the watch keeps the counts of the tenure's late terminals, and `late` with no timeout exits 2
/// here as it does at the owner's entry, so no tenure that was given `late` runs uncounted.
pub(crate) fn served(
    exercise: &Exercise,
    (ordinal, loaded, shape): (u64, (&str, &str), &Shape),
    binder: &dyn Owner,
    (records, crash): (&Records<'_>, &Given),
    armed: hold::Armed,
    clock: Provider,
) -> i32 {
    let state = &exercise.base.state;
    let named = (exercise.base.run.clone(), exercise.base.cycle);
    let _cut = match super::cut::armed_in(state, ordinal, &named) {
        Ok(cut) => cut,
        Err(why) => return usage(&why),
    };
    let kinded = sizing::kinded(shape.clone())
        .and_then(|kinded| takeover::shortened(kinded, crash.takeover))
        .and_then(|kinded| super::cut::shaped(state, kinded));
    let kinded = match kinded {
        Ok((kinded, _)) => kinded,
        Err(why) => return usage(&why),
    };
    let shape = &kinded;
    let pattern = match carried(exercise, loaded.1, crash, shape.cpus) {
        Ok(pattern) => pattern,
        Err(why) => return usage(&why),
    };
    let (base, of) = (&exercise.base, (ordinal, exercise.keys));
    if let Err(why) = super::pass::Loaded::unwritten(&base.state, ordinal) {
        return usage(&why);
    }
    let timeout = match (crash.instant, crash.timeout_us) {
        (Some(instants::Instant::Late), Some(micros)) => {
            Some(Timeout::Counted(Rc::new(Counts::against(micros))))
        }
        (Some(instants::Instant::Late), None) => return usage(&Given::untimed()),
        (_, micros) => micros.map(Timeout::Plain),
    };
    if let Err(why) = timed_on(&Owned::default(), timeout.as_ref()) {
        return usage(&why);
    }
    if let Err(why) = untimed_form(timeout.is_some(), crash.takeover) {
        return usage(&why);
    }
    let watch = instants::Watch::of(&base.state, base, of, crash.instant, instants::parked());
    let watch = match (watch, &timeout) {
        (Ok(watch), Some(Timeout::Counted(counts))) => {
            watch.keeping(Keeping::of(Rc::clone(counts)))
        }
        (Ok(watch), _) => watch,
        (Err(why), _) => return usage(&why),
    };
    if let Err(why) = clock::ahead(clock.source()) {
        return usage(&why);
    }
    if let Err(why) = takeover::same(base, ordinal, crash.takeover) {
        return usage(&why);
    }
    if let Err(why) = Armed::unopposed(&base.state, base, ordinal, crash) {
        return usage(&why);
    }
    if let Err(why) = clock::entered(clock, &base.state, base, ordinal) {
        return usage(&why);
    }
    let _composed = composing(Composition::Cache { named: None });
    let _clocked = clocking(clock == Provider::Segment);
    let watching = instants::watching(watch);
    let armed = (armed, timeout);
    let mut road = Owned::default();
    let lodge = || {
        takeover::lodged(base, ordinal, crash.takeover)?;
        Armed::lodged(&base.state, base, ordinal, crash)
    };
    // The step leaves the form's record and the armed record, each only where the start was given one.
    let names = usize::from(crash.takeover.is_some()) + usize::from(crash.instant.is_some());
    let exit = commands::owner_held(&exercise.base, ordinal, Some((names, &lodge)), |lock| {
        let clean = tenure(
            exercise,
            (ordinal, lock),
            loaded,
            (shape, pattern),
            binder,
            (records, crash),
            (armed, clock, &mut road),
        );
        commands::Parted {
            clean,
            cause: road.0,
        }
    });
    drop(watching);
    exit
}

/// A `Road` gives the gated tenure its adapter and judges the tenure's end. The tenure calls `adapter` once
/// after rig construction, `caused` once after the serving loop returns, and `served` once after parting.
pub(super) trait Road {
    type Adapter<'a, 'l>: Inside<'a, Spdk<'a, 'l>>;

    /// Whether `adapter` hands the device rig's [`Direct`] on as it is. A tenure under the driver's I/O timeout
    /// builds its adapter over that `Direct` and asks its road for none ([`under_timeout`]), so it runs on such
    /// a road alone ([`timed_on`]).
    const DIRECT: bool = false;

    fn adapter<'a, 'l>(
        &mut self,
        direct: Direct,
        rig: &Spdk<'a, 'l>,
        local: &crate::bind::FreshRecords<'_>,
    ) -> Self::Adapter<'a, 'l>;

    fn caused(&mut self, _: Option<String>) {}

    /// `ended` states whether the driver's stop is proven with the environment's teardown finished, and whether
    /// the device was handed back.
    fn served(
        &mut self,
        tenured: &Tenured,
        ended: (bool, bool),
        readied: Option<&Result<Vec<String>, Vec<String>>>,
    ) -> bool;
}

#[derive(Default)]
pub(super) struct Owned(pub(super) Option<String>);

pub(super) const STOP_REQUESTED: &str = "a stop was requested";

/// `cause` supplies the end record's `cause` member.
pub(super) fn cause(
    ended: Option<&str>,
    event: Option<ControllerEvent>,
    stop_requested: bool,
) -> Option<String> {
    let mut cause = ended?.to_owned();
    if let Some(event) = event {
        cause.push_str(&format!(": {event:?}"));
    }
    if stop_requested {
        cause.push_str("; ");
        cause.push_str(STOP_REQUESTED);
    }
    Some(cause)
}

impl Road for Owned {
    type Adapter<'a, 'l> = Direct;

    const DIRECT: bool = true;

    fn adapter<'a, 'l>(
        &mut self,
        direct: Direct,
        _: &Spdk<'a, 'l>,
        _: &crate::bind::FreshRecords<'_>,
    ) -> Direct {
        direct
    }

    fn caused(&mut self, cause: Option<String>) {
        self.0 = cause;
    }

    fn served(
        &mut self,
        tenured: &Tenured,
        (clean, _): (bool, bool),
        readied: Option<&Result<Vec<String>, Vec<String>>>,
    ) -> bool {
        tenure_served(tenured, clean, readied)
    }
}

/// `recorded` is what the tenure of the start `ordinal` runs under. The cycle's first tenure under an instant
/// begins the writes record, whose header it binds to its own start by the digest of the start record that
/// stands for it. A later tenure of the cycle says in one line that it runs unrecorded, and owes a
/// reading through its driver where its start's reading through the kernel's node left something unread. The
/// record is one more entry of the state directory, inside the reserve the start confirms.
///
/// A later tenure runs through the plain adapter only behind a report of its own start that leaves the
/// driver nothing to read. The owner's admission refused the tenure where no such report stood
/// ([`read_first`]); this selection looks for the report again, behind the bind and the custody steps, and
/// holds the tenure to the same rule, so a later tenure reaches the plain adapter by no other road.
///
/// # Errors
///
/// The refusal `writes` where the start's own record does not read or the record's creation fails, and the
/// refusal `reading` where a later tenure finds no report of its own start; the tenure then ends with a
/// refused open of that code.
pub(super) fn recorded(base: &Base, ordinal: u64, armed: hold::Armed) -> Result<Arming, Refused> {
    let instant = match armed {
        hold::Armed::First(instant)
        | hold::Armed::Behind(instant)
        | hold::Armed::Pointed(instant) => instant,
        hold::Armed::Later(..) => {
            told(format_args!("{WRITES} stands: this tenure is unrecorded"));
            let by = reading::Start {
                run: base.run.clone(),
                cycle: base.cycle,
                ordinal,
            };
            // A later tenure runs only behind a report of the owner's own start. Where none stands the
            // tenure is refused; where one does, the driver reads what that report leaves it, or nothing.
            let tied = reading::tied(&base.state, &by).map(|_| reading::owed(&base.state, &by));
            let owed = tied.map_err(|why| {
                let rule = unread(ordinal, &why);
                told(format_args!(
                    "{rule}: the open is refused and the cache gets no driver"
                ));
                Refused::new("reading")
            })?;
            return Ok(owed.map_or(Arming::Plain, Arming::Owed));
        }
        hold::Armed::Nothing => return Ok(Arming::Plain),
    };
    // The header binds the record to this start by its start record's digest: a start publishes that record
    // ahead of its bind, so it stands for the owner, and a record no start record vouches for is not begun.
    let Some(started) = reading::launched(&base.state, ordinal) else {
        told(format_args!(
            "{WRITES}: the start record of the start {ordinal} does not read"
        ));
        return Err(Refused::new("writes"));
    };
    let header = Header {
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        started,
        instant,
    };
    let begun = Writes::begin(&base.state, &header).map(|mut writes| {
        match armed {
            hold::Armed::Pointed(_) => writes.pointed(),
            hold::Armed::Behind(_) => writes.behind(),
            _ => {}
        }
        Arming::Recorded(writes)
    });
    begun.map_err(|error| {
        told(format_args!("{WRITES}: {:?}", error.kind()));
        Refused::new("writes")
    })
}

/// `holding` arms the hold of a tenure that begins the writes record: the first write the record's instant
/// names, by the regions of the layout the owner sizes for `shape` and `pattern`. That layout is the
/// tenure's where the cycle began at a wipe, which removes the store: the cycle's first tenure then seeds
/// the layout it sized. Over a store that stands with another layout the arming is void: the gated owner
/// tells its adapter the layout of the volume record its sizing read, and the hold then takes no write
/// ([`Writes::laid`]). `park` runs once the hold stands: the owner's command passes the unit's, which
/// returns only with the process's end. Where the record armed a hold, it then states the regions that
/// hold was armed by, in a line of its own behind its header ([`Writes::regioned`]). Every other arming, and a
/// record over a shape that does not size, pass as they are: the owner's own sizing refuses that tenure.
pub(super) fn holding(
    mut arming: Arming,
    shape: &Wide<'_>,
    pattern: Pattern,
    park: Box<dyn FnMut()>,
) -> Arming {
    if let Arming::Recorded(writes) = &mut arming
        && let Ok(sized) = sizing::sized(shape, pattern, &shape.bounds())
        && writes.arm(&sized.layout, park).is_some()
    {
        // The record states the regions its hold was armed by, ahead of the tenure's first driver: a
        // replay holds the hold to the write its state names by them. A line that does not sync has
        // latched the record, and the tenure then passes no write on.
        let _latched_where_unsynced = writes.regioned();
    }
    arming
}

/// `handed` pairs the shape a tenure runs over with what [`carried`] returned for it: the wide shape, whose width is
/// the workload's PUT width, beside the pattern. The tenure's sizing, its check of the arena and its endpoint
/// read the width from the wide shape, and the shape's own concurrency stays the exercise's.
pub(super) fn handed(shape: &Shape, (pattern, width): (Pattern, u32)) -> (Wide<'_>, Pattern) {
    let cut = super::cut::armed_here().map(|armed| armed.fills);
    (Wide { shape, width, cut }, pattern)
}

/// `ceiling` is the capture policy's time ceiling of a tenure of `armed`, in nanoseconds of the turn clock: a
/// sixteenth of the limit at an armed checkpoint's write, else `planned`, the plan's where the start's word names it,
/// and [`TIME_CEILING_NS`] where the word is unset.
pub(super) fn ceiling(armed: hold::Armed, planned: Option<u64>, limit_s: u64) -> u64 {
    match super::ceiling::own(armed) {
        Some(_) => limit_s.saturating_mul(1_000_000_000 / 16),
        None => planned.unwrap_or(TIME_CEILING_NS),
    }
}

/// `tenure` runs the gated tenure over the bound volume and the cell's rig through [`hold::tenured`]: under the
/// road's adapter, over the recording disk where the start was given a takeover's form ([`takeover::tenured`]),
/// or, for a start that was given a timeout, under the late adapter through
/// [`under_timeout`], which builds that adapter over the device rig's and asks the road for none. A timeout
/// therefore comes with a road that [`timed_on`] passed and with no form ([`untimed_form`]). The arming that the
/// tenure begins can carry an armed hold of the writes record ([`holding`]), behind which the owner parks.
fn tenure(
    exercise: &Exercise,
    (ordinal, lock): (u64, OwnerLock),
    (serial, workload_sha256): (&str, &str),
    (shape, carried): (&Shape, (Pattern, u32)),
    binder: &dyn Owner,
    (records, crash): (&Records<'_>, &Given),
    ((armed, timeout), clock, road): ((hold::Armed, Option<Timeout>), Provider, &mut impl Road),
) -> bool {
    // A timeout comes with a road that `timed_on` passed ahead of the start's first record and with no
    // takeover's form (`untimed_form`), so neither the timeout, a road's adapter nor a form's recording disk is
    // dropped below.
    let passed = timed_on(road, timeout.as_ref())
        .and_then(|()| untimed_form(timeout.is_some(), crash.takeover));
    if let Err(why) = passed {
        panic!("{why}");
    }
    let (wide, pattern) = handed(shape, carried);
    let shape = &wide;
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let noted = |record: &OpenRecord| open_published(base, ordinal, record, &mut commands::put);
    let hand = Hand {
        base,
        ordinal,
        serial,
        binder,
        early: no_iommu_allowed(),
        clock: &clock_us,
        read: &kernel_node,
        wait: &super::super::cell::measure::read_within,
        stop_asked: &Serving::requested,
        pause: &super::super::cell::measure::pause_node,
    };
    let binding = (binder.host().instance_and_boot())
        .ok_or_else(|| Refused::new("host"))
        .and_then(|(instance, boot)| {
            let admitted = binder.admitted(&lock, (&instance, &boot), serial, None);
            admitted.map(|binding| (binding, boot))
        });
    let (binding, boot) = match binding {
        Ok(binding) => binding,
        Err(refused) => {
            noted(&refusal(&refused.code));
            hand.back(lock, None, false);
            return false;
        }
    };
    drop(lock);
    let Some((lock, env)) = hand.attached(binder.bound(dir, &binding, &boot, shape.cpus), &binding)
    else {
        return false;
    };
    let Some((lock, env)) = held_last(base, ordinal, (lock, env), unbound) else {
        return false;
    };
    if let Err(refused) = taken(dir, ordinal, &boot, hand.early) {
        told(format_args!("{}", refused.why()));
        noted(&refusal("custody"));
        match relinquished(dir, (ordinal, &boot, hand.early), &refused, unbound(env)) {
            true => hand.back(lock, Some(&binding), false),
            false => drop(lock),
        }
        return false;
    }
    // A refusal behind the arena's placement carries the arena, so the arm below releases it with the environment.
    let begun = |limits| {
        let held = |arming| holding(arming, shape, pattern, instants::parked());
        let arming = recorded(base, ordinal, armed).map(held);
        let spare = crash.takeover.map_or(0, |_| takeover::EXTENTS as u16);
        arming.map(|arming| (Direct::sparing(limits, spare), limits, arming))
    };
    let placed = match arena(shape, TestPlatform::linux()) {
        Ok(arena) => match limits().and_then(begun) {
            Ok(begun) => Ok((arena, begun)),
            Err(refused) => Err((refused, Some(arena))),
        },
        Err(refused) => Err((refused, None)),
    };
    let (arena, (direct, limits, arming)) = match placed {
        Ok(placed) => placed,
        Err((refused, placed)) => {
            noted(&refusal(&refused.code));
            let ended = match placed {
                Some(arena) => finish(env, arena),
                None => unbound(env),
            };
            if let Err(unfinished) = ended {
                told(format_args!("{unfinished}"));
            }
            hand.back(lock, Some(&binding), true);
            return false;
        }
    };
    let guard = AbortOnUnwind;
    let unwound = Deferred::begin();
    let parting = hand.looked();
    let readying = std::cell::RefCell::new(None);
    let ready_dir = std::cell::RefCell::new(Some(Readying::held(&lock)));
    let (requested, stop) = (AtomicBool::new(false), Arc::new(AtomicBool::new(false)));
    let ticks = || {
        if hand.asked(&parting) {
            requested.store(true, Ordering::Release);
        }
        boot_ticks()
    };
    let opened = || {
        let Some(held) = ready_dir.borrow_mut().take() else {
            return;
        };
        let published = (base, ordinal, workload_sha256);
        let publish = Box::new(commands::put);
        let started = Readying::start(held, published, publish, Arc::clone(&stop));
        *readying.borrow_mut() = Some(started);
    };
    let intake = || (readying.borrow().as_ref()).is_some_and(Readying::confirmed);
    let timed = || in_host_time(Path::new("/proc")).unwrap_or(false);
    let time = crate::host::time_namespace::Source::host();
    let mut rig = Spdk {
        lock: &lock,
        host: Host::system(),
        env: &env,
        arena: &arena,
        registration: None,
        authorities: std::collections::VecDeque::new(),
        pair: records.pair(),
        records: None,
        failed: None,
        closed: 0,
        serial: serial.to_owned(),
        run: base.run.clone(),
        cycle: base.cycle,
        bytes: base.bytes,
        depth: shape.values().table_depth,
        tick: shape.tick(),
        bounded: shape.bounded(),
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
        limits: Some(limits),
    };
    let gated = Gated {
        ordinal,
        pair: records.pair(),
        local: local_records(&lock.0, records),
        shape,
        pattern,
        seed: exercise.seed,
        keys: exercise.keys,
        requested: &requested,
        stop: &stop,
        stop_asked: &Serving::requested,
        limit_s: base.limit_s,
        patience_us: u64::try_from(super::super::PATIENCE.as_micros()).unwrap_or(u64::MAX),
        ceiling_ns: ceiling(armed, crash.ceiling_ns, base.limit_s),
        opened: &opened,
        intake: &intake,
        ticks_ns: &ticks,
        serving_clock: &boot_clock,
        clock_us: &clock_us,
        timed: &timed,
        time: &time,
        publish: &commands::put,
        launch: base.launch.as_ref().map(|launch| launch.id.clone()),
        successor: records.successor,
        clock: clock.source(),
        endings: (crash.endings).then_some(&endings::filed as &endings::Create<'_>),
    };
    let taking = crash.takeover.map(|form| takeover::Armed {
        former: records.successor.is_none(),
        form,
        dir: lock.0.directory().anchored(),
        base: base.clone(),
        ordinal,
        ends: shape.bytes,
        clock: clock_us,
        patience_us: takeover::PATIENCE_US,
    });
    // A start that was given a timeout runs under the late adapter, whose driver takes that timeout and which
    // stands over the device rig's adapter, so its road is asked for none; every other start runs the standing
    // call under its road's adapter, over the recording disk where it was given a takeover's form. Both run
    // over the cell's rig.
    let (tenured, latched);
    if let Some(timeout) = timeout {
        (tenured, latched) = under_timeout(&mut rig, direct, timeout, arming, gated);
    } else {
        let direct = road.adapter(direct, &rig, &gated.local);
        if let Some(line) = connecting((base, ordinal), &lock.0, shape, pattern) {
            told(format_args!("CONNECT {line}"));
        }
        (tenured, latched) = takeover::tenured(&mut rig, direct, arming, gated, taking);
    }
    let stop_requested = requested.load(Ordering::Acquire);
    road.caused(cause(
        tenured.ended.as_deref(),
        halted_event().filter(|_| !latched),
        stop_requested,
    ));
    if let Some(readying) = readying.borrow().as_ref() {
        readying.withdraw();
    }
    reported(&mut rig.started);
    let idle = rig.idle();
    drop(rig);
    drop(unwound);
    drop(guard);
    let stopped = tenure_stopped_by(idle, &tenured.stopped, (env, arena), |(env, arena)| {
        finish(env, arena)
    });
    let accepted = ended_clean(&tenured);
    let clean = stopped == Stopped::Clean;
    let until = hand.until(&parting);
    let parted = hand.parted(boot, &binding, stopped, (lock, until));
    let readied = (readying.into_inner()).map(Readying::reported);
    let served = road.served(&tenured, (clean, parted), readied.as_ref());
    for why in tenured.reason.iter().chain(&tenured.ended) {
        told(format_args!("{why}"));
    }
    match readied {
        Some(Ok(notes) | Err(notes)) => notes.iter().for_each(|note| told(format_args!("{note}"))),
        None if accepted => told(format_args!("the tenure wrote no ready record")),
        None => {}
    }
    if latched {
        told(format_args!(
            "{WRITES} latched with no hold standing: the record lacks a line, its hold's trip record \
             did not publish or was withdrawn behind a mark that did not come away, a token was \
             submitted again over a write whose submit unwound, or the wait for the read at the hold \
             unwound"
        ));
    }
    parted && served && !latched
}

pub(super) fn connecting(
    (base, ordinal): (&Base, u64),
    lock: &crate::bind::OwnerLock,
    shape: &Wide<'_>,
    pattern: Pattern,
) -> Option<String> {
    let mapped = lock.mappings().ok()?.nvme?;
    if identity_reach(mapped.kind, mapped.pci) == Reach::Shared {
        return None;
    }
    let values = shape.values();
    let sized = sizing::sized(shape, pattern, &shape.bounds()).ok();
    let line = serde_json::json!({
        "run": base.run,
        "cycle": base.cycle,
        "ordinal": ordinal,
        "connector": "product",
        "kind": mapped.kind.to_string(),
        "pci": format_pci(mapped.pci),
        "serial": mapped.serial,
        "shape": {
            "read_ops": values.read_ops,
            "read_commands": values.read_commands,
            "read_ahead": values.read_ahead,
            "buffer_bytes": values.buffer_bytes,
            "table_depth": values.table_depth,
            "metadata_commands": values.metadata_commands,
            "write_join": values.write_join,
        },
        "sizing": "carried",
        "fills_in_flight": sizing::put_cap(shape),
        "log_blocks": sized.map(|sized| delta_blocks(&sized.layout)),
    });
    Some(line.to_string())
}

pub(super) fn tenure_on(
    exercise: &Exercise,
    start: (u64, OwnerLock),
    loaded: (&str, &str),
    sized: (&Shape, (Pattern, u32)),
    binder: &dyn Owner,
    records: &Records<'_>,
    (armed, road): (hold::Armed, &mut impl Road),
) -> bool {
    tenure(
        exercise,
        start,
        loaded,
        sized,
        binder,
        (records, &Given::default()),
        ((armed, None), Provider::Scripted, road),
    )
}

/// `launched_start` returns the ordinal behind `before` where that start stands last in `state`.
pub(super) fn launched_start(state: &Path, before: u64) -> Result<u64, String> {
    let ordinal = before.saturating_add(1);
    let last = last_start(state);
    let last = last.map_err(|error| format!("the start history: {:?}", error.kind()))?;
    match last == ordinal {
        true => Ok(ordinal),
        false => Err(format!("the launch left no start {ordinal}")),
    }
}

/// `tenure_stopped_by` passes the pair to [`commands::tenure_stopped_by`] as idle only where `idle` is true and `ended` is `Clean` or `Unfinished`. Clean teardown preserves `ended`. If both teardown and `ended` report `Unproven`, the reason from `ended` takes precedence.
pub(crate) fn tenure_stopped_by(
    idle: bool,
    ended: &Stopped,
    pair: Teardown,
    finish: impl FnOnce(Teardown) -> Result<(), String>,
) -> Stopped {
    let proven = matches!(ended, Stopped::Clean | Stopped::Unfinished(_));
    match (
        commands::tenure_stopped_by(idle && proven, pair, finish),
        ended,
    ) {
        (Stopped::Clean, ended) => ended.clone(),
        (Stopped::Unproven(_), Stopped::Unproven(why)) => Stopped::Unproven(why.clone()),
        (stopped, _) => stopped,
    }
}

pub(crate) type Publishing = Box<dyn FnMut(&Path, &str, &[u8], Put) -> std::io::Result<()> + Send>;

/// `timed_on` holds the driver's I/O timeout of a start to the road its tenure takes. A tenure under a timeout
/// runs under the late adapter, which stands over the device rig's own adapter, and asks its road for none
/// ([`under_timeout`]): on a road that hands another adapter the tenure would run without that adapter, and
/// without the timeout it would run another driver than the start asked for. So a timeout stands on a road whose
/// adapter is the device rig's own ([`Road::DIRECT`]), and a start with no timeout passes on every road.
///
/// # Errors
///
/// `timed_on` returns one sentence that names the timeout's variable and the road.
pub(super) fn timed_on<R: Road>(_: &R, timeout: Option<&Timeout>) -> Result<(), String> {
    match timeout {
        Some(_) if !R::DIRECT => Err(format!(
            "{}: a start takes no timeout on the road {}, whose adapter is not the device rig's own: the \
             tenure under a timeout builds its adapter over the rig's and asks its road for none",
            late_completion::TIMEOUT,
            std::any::type_name::<R>(),
        )),
        _ => Ok(()),
    }
}

/// `untimed_form` holds a start to the one rule between the driver's I/O timeout and a takeover's form: a start
/// that was given the timeout of [`late_completion::TIMEOUT`] is given no form of [`takeover::TAKEOVER`]. The
/// tenure of a takeover runs over its recording disk ([`takeover::tenured`]), and a tenure under a timeout runs
/// under the late adapter, whose driver takes that timeout ([`under_timeout`]). No tenure is specified for that
/// disk inside a driver that was started with the timeout, and no exercise asks both. `timed` states whether the
/// start was given the timeout. The rule reads the two settings and no record of the state directory.
///
/// # Errors
///
/// `untimed_form` returns one line that names the timeout's variable, the form and the takeover's variable.
pub(super) fn untimed_form(timed: bool, form: Option<takeover::Form>) -> Result<(), String> {
    match form {
        Some(form) if timed => Err(format!(
            "{}: a start takes no timeout beside the form {} of {}: the takeover's tenure runs over its \
             recording disk, for which no tenure under the timeout is specified",
            late_completion::TIMEOUT,
            form.word(),
            Reader::name(takeover::TAKEOVER),
        )),
        _ => Ok(()),
    }
}

/// `WRITERS` keeps the handle of each ready-record writer that `Readying::reported` sampled.
pub(crate) static WRITERS: kept_threads::Kept<()> = kept_threads::Kept::new();

/// `under_timeout` runs the gated tenure of a start that was given a timeout, through [`hold::tenured`] and over
/// the cell's rig as every tenure runs. Its adapter is [`late_completion::Start`] over the device rig's adapter,
/// whose driver takes that I/O timeout, and with counts beside the timeout [`late_completion::kept`] over it,
/// which hands the cache a driver that raises them. With no timeout a tenure runs under its road's adapter
/// alone, as every other exercise's does, and does not come here.
fn under_timeout(
    rig: &mut Spdk<'_, '_>,
    direct: Direct,
    timeout: Timeout,
    arming: Arming,
    gated: Gated<'_>,
) -> (Tenured, bool) {
    let start = late_completion::Start::over(direct, timeout.micros());
    match timeout {
        Timeout::Plain(_) => hold::tenured(rig, start, arming, gated),
        Timeout::Counted(counts) => {
            hold::tenured(rig, late_completion::kept(start, counts), arming, gated)
        }
    }
}

#[cfg(test)]
thread_local! {
    /// `ADMITTED` runs once on the ready record's writer, between a granted admission and the confirmed
    /// publication. `Readying::start` takes it on the thread that starts the writer.
    pub(crate) static ADMITTED: std::cell::RefCell<Option<Box<dyn FnOnce() + Send>>> =
        const { std::cell::RefCell::new(None) };
    /// `STARTING` runs once on the ready record's writer, ahead of its pending publication. `Readying::start`
    /// takes it on the thread that starts the writer.
    pub(crate) static STARTING: std::cell::RefCell<Option<Box<dyn FnOnce() + Send>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) struct Readying {
    done: mpsc::Receiver<Result<Vec<String>, Vec<String>>>,
    writer: Option<std::thread::JoinHandle<()>>,
    unstarted: Option<Vec<String>>,
    confirmed: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

impl Readying {
    /// `held` opens the directory `lock` holds for the ready record's writer. `tenure` opens it before the
    /// serving turn, and the `opened` hook passes the saved result to [`Readying::start`].
    pub(crate) fn held(lock: &OwnerLock) -> std::io::Result<std::fs::File> {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(super::super::cell::binding::held_state(lock))
    }

    /// `start` spawns the writer of the ready record in the directory `held` opened.
    pub(crate) fn start(
        held: std::io::Result<std::fs::File>,
        (base, ordinal, workload_sha256): (&Base, u64, &str),
        mut publish: Publishing,
        stop: Arc<AtomicBool>,
    ) -> Self {
        let (report, done) = mpsc::channel();
        let (base, digest) = (base.clone(), workload_sha256.to_owned());
        let raised = Arc::clone(&stop);
        let (confirmed, cancelled) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (readied, withdrawn) = (Arc::clone(&confirmed), Arc::clone(&cancelled));
        #[cfg(test)]
        let (ahead, mut between) = (STARTING.take(), ADMITTED.take());
        let writer = move |held: std::fs::File| {
            move || {
                #[cfg(test)]
                if let Some(ahead) = ahead {
                    ahead();
                }
                let within = commands::pinned(&held);
                let mut notes = Vec::new();
                let published = (&base, ordinal, digest.as_str());
                let admitted = std::cell::Cell::new(false);
                let mut guarded = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
                    if !admitted.get() && withdrawn.load(Ordering::Acquire) {
                        return Err(commands::withdrawal());
                    }
                    publish(dir, name, bytes, form)
                };
                let mut admission = || {
                    let granted = !withdrawn.load(Ordering::Acquire);
                    admitted.set(granted);
                    #[cfg(test)]
                    if let Some(between) = between.take().filter(|_| granted) {
                        between();
                    }
                    granted
                };
                let write = || {
                    let writer: (commands::Publish<'_>, commands::Admission<'_>) =
                        (&mut guarded, &mut admission);
                    commands::ready_confirmed(&within, published, writer, &mut notes)
                };
                let written = std::panic::catch_unwind(std::panic::AssertUnwindSafe(write));
                let confirmed = matches!(written, Ok(true));
                let result = match written {
                    Ok(true) => Ok(notes),
                    Ok(false) => Err(notes),
                    Err(_) => Err(vec!["the ready record's writer panicked".to_owned()]),
                };
                drop(report.send(result));
                if confirmed {
                    readied.store(true, Ordering::Release);
                } else {
                    raised.store(true, Ordering::Release);
                }
            }
        };
        let spawned = (held.map_err(|error| format!("the ready record: {:?}", error.kind())))
            .and_then(|held| {
                let thread = std::thread::Builder::new().name("ready-record-writer".to_owned());
                (thread.spawn(writer(held)))
                    .map_err(|error| format!("the ready record's writer: {:?}", error.kind()))
            });
        let (writer, unstarted) = match spawned {
            Ok(writer) => (Some(writer), None),
            Err(why) => {
                stop.store(true, Ordering::Release);
                (None, Some(vec![why]))
            }
        };
        Self {
            done,
            writer,
            unstarted,
            confirmed,
            cancelled,
        }
    }

    pub(crate) fn confirmed(&self) -> bool {
        self.confirmed.load(Ordering::Acquire)
    }

    /// `withdraw` requests cancellation and returns immediately.
    pub(crate) fn withdraw(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub(crate) fn reported(self) -> Result<Vec<String>, Vec<String>> {
        if let Some(notes) = self.unstarted {
            return Err(notes);
        }
        WRITERS.keep(self.writer);
        self.done.try_recv().unwrap_or_else(|error| {
            Err(vec![format!(
                "the ready record's writer has no answer: {error}"
            )])
        })
    }

    /// `finished` returns `unstarted` notes immediately as an error. Otherwise, it waits until the writer
    /// answers or the channel disconnects, then joins the writer's thread.
    #[cfg(test)]
    pub(crate) fn finished(self) -> Result<Vec<String>, Vec<String>> {
        if let Some(notes) = self.unstarted {
            return Err(notes);
        }
        let lost = |_| {
            Err(vec![
                "the ready record's writer ended with no answer".to_owned(),
            ])
        };
        let mut answer = self.done.recv().unwrap_or_else(lost);
        if let Some(joined) = self.writer.map(std::thread::JoinHandle::join) {
            let panicked = joined.is_err();
            kept_threads::forget_payload(joined);
            if panicked {
                let (Ok(notes) | Err(notes)) = &mut answer;
                notes.push("the ready record's writer panicked behind its answer".to_owned());
            }
        }
        answer
    }
}

pub(crate) fn ended_clean(tenured: &Tenured) -> bool {
    let accepted = matches!(tenured.open, Opened::Warm | Opened::Cold);
    accepted && tenured.ended.is_none() && tenured.record == super::owner::Recorded::Written
}

pub(crate) fn tenure_served(
    tenured: &Tenured,
    stopped_clean: bool,
    readied: Option<&Result<Vec<String>, Vec<String>>>,
) -> bool {
    ended_clean(tenured) && stopped_clean && matches!(readied, Some(Ok(_)))
}

/// The gated start's command: [`start_under`] over [`hosted`]'s caller and launch and the host's service manager.
fn start_command(var: Var<'_>) -> i32 {
    start_with(var, &networked)
}

fn networked(
    var: Var<'_>,
    binder: Binder,
    _: Option<&str>,
    crash: Given,
) -> Result<Box<dyn Owner>, String> {
    worded(var, Cased(binder, crash))
}

pub(crate) type Crashed<'k> =
    &'k dyn Fn(Var<'_>, Binder, Option<&str>, Given) -> Result<Box<dyn Owner>, String>;

/// `crash_alone` is what a kind that one host reaches admits of a gated command's words: a crash's instant or none,
/// and no takeover, which preempts a registration that such a disk's owner never takes.
pub(crate) fn crash_alone(var: Var<'_>) -> Result<(), String> {
    if let Some(form) = takeover::Form::read(var)? {
        let name = takeover::TAKEOVER;
        return Err(Reader::refused(name, form.word(), TAKEOVER_ON_ONE_HOST));
    }
    match instant::worded(var)? {
        instant::Word::State(_) => Err(instant::refused(STATE_ON_ONE_HOST)),
        instant::Word::Unset | instant::Word::Crash => Ok(()),
    }
}

const STATE_ON_ONE_HOST: &str = "a state of the write path is read on the network-disk kind alone";
const TAKEOVER_ON_ONE_HOST: &str = "a takeover runs on the network-disk kind alone";

pub(crate) fn start_with(var: Var<'_>, kinded: Crashed<'_>) -> i32 {
    hosted(var, |var, caller, launch| {
        start_kinded(
            var,
            caller,
            kinded,
            |base| Systemd::new(base.limit_s),
            launch,
        )
    })
}

pub(super) type Launch<'l, U = Systemd> =
    &'l dyn Fn(&Exercise, &std::fs::File, &Manifest, &mut U, &dyn Owner, &str) -> i32;

/// `Launched` is the launch callback of a gated start. [`hosted`] passes [`commands::launched`].
pub(super) type Launched<'l, U> = &'l dyn Fn(
    Var<'_>,
    &std::fs::File,
    &dyn Owner,
    (&Exercise, &Manifest, &str),
    &mut U,
    ((Option<u64>, Option<u64>, Option<u64>), bool),
    (u32, &Host),
) -> i32;

pub(super) fn hosted(
    var: Var<'_>,
    start: impl FnOnce(Var<'_>, (u32, (u32, &Host)), Launch<'_>) -> i32,
) -> i32 {
    hosted_over(var, start, &commands::launched)
}

pub(super) fn hosted_over<U>(
    var: Var<'_>,
    start: impl FnOnce(Var<'_>, (u32, (u32, &Host)), Launch<'_, U>) -> i32,
    launched: Launched<'_, U>,
) -> i32 {
    let var: Var<'_> = &commands::passed_once(var);
    let micros = |clock| crate::storage::os::clock_ticks(clock).map(|ticks| ticks / 1_000);
    let clocks = (
        clock_us(),
        micros(libc::CLOCK_BOOTTIME),
        micros(libc::CLOCK_REALTIME),
    );
    let host_time = in_host_time(Path::new("/proc")).unwrap_or(false);
    let host = Host::system();
    start(
        var,
        (0, (own_euid(), &host)),
        &|exercise, held, manifest, units, binder, workload_sha256| {
            launched(
                var,
                held,
                binder,
                (exercise, manifest, workload_sha256),
                units,
                (clocks, host_time),
                (0, &host),
            )
        },
    )
}

/// `start_under` launches the owner of a cycle whose crash `var` names: the one composition the command and its
/// cases run, over the caller, the units and the launch each gives. It exits 2 ahead of the launch where
/// [`Given::launching`] refuses a variable, the timeout's among them, where the instant is `late` and no timeout
/// is given, where [`Given::recording`] refuses the endings record's word or the capture ceiling's, where
/// [`Given::taking`] refuses the takeover's, where [`untimed_hold`] refuses the timeout beside a word or a point
/// that arms the writes record or beside a takeover's form, where [`arms`] refuses what the words arm and where
/// [`ahead_of_launch`] refuses the workload, the crash or a form that is not the cycle's. The start observes the
/// instant's variable once ([`instant::observed`]) and routes that one value: the crash's reader takes it
/// through [`instant::crash_words`], so a state of the write path names no crash to it, and a word neither
/// reader takes ends the start with that reader's line and the writes record's text beside it
/// ([`instant::beside`]). It observes the count of the device's bytes once as well ([`instant::once`]), behind
/// the crash's read: the cell's admission of that count against the workload and the device and the cap of
/// the reading through the kernel's node ([`worded`]) are one value, whatever `var` gives for the name later.
/// It observes the arm's word once in the same place: the cell's start reads it for its exercise and
/// [`worded`] for what the start arms of the writes record, and both take the one value.
/// Under the word of the capture ceiling ([`super::ceiling`]) the owner it launches captures on the ceiling of the
/// product's plan, 60 seconds. Each start reads the word for its own tenure. The owner opens its channel, and its
/// ready record stands, only behind its tenure's first committed Publish. A tenure that opens cold owes that Publish
/// from its open, whatever the ceiling; where the pass that served it staged a unit write and committed none, the
/// retry is due one ceiling behind that pass's start. A restart that opens warm owes none for its open alone, and its
/// first pass is due at the first of two: about one ceiling behind its open, or its open itself, where the journal
/// that the store records behind the named cut, whichever tenure reserved it, is longer than the margin of the
/// tenure's bounds ([`Wide`]), or where its load or that journal asks for a Publish on other grounds. A tenure asks
/// for one step of those bounds, twice the margin, when it opens its journal, so as a rule the first pass of a
/// restart behind it is due at its open. Where nothing asks for one, a restart waits the 60 seconds, inside the
/// start's limit, as behind a first tenure that was ended ahead of its journal's opening.
/// Its owner object is
/// [`worded`]'s, which reads the start's words of the writes record and hands the owner's unit what `var` names.
/// Behind the launch it exits as [`behind_launch`] does.
pub(crate) fn start_under<U: super::super::cell::units::Units>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    units: impl FnOnce(&super::super::cell::inputs::Base) -> U,
    launch: impl FnOnce(&Exercise, &std::fs::File, &Manifest, &mut U, &dyn Owner, &str) -> i32,
) -> i32 {
    start_kinded(var, caller, &networked, units, launch)
}

pub(crate) fn start_kinded<U: super::super::cell::units::Units>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    kinded: Crashed<'_>,
    units: impl FnOnce(&super::super::cell::inputs::Base) -> U,
    launch: impl FnOnce(&Exercise, &std::fs::File, &Manifest, &mut U, &dyn Owner, &str) -> i32,
) -> i32 {
    let var: Var<'_> = &instant::observed(var);
    let crash = match Given::launching(&instant::crash_words(var)) {
        Ok(crash) => crash,
        Err(why) => return usage(&instant::beside(&why)),
    };
    let crash = match crash.recording(var).and_then(|crash| crash.taking(var)) {
        Ok(crash) => crash,
        Err(why) => return usage(&why),
    };
    let var: Var<'_> = &instants::pointing(var, &crash);
    let var: Var<'_> = &instant::once(var, Reader::name(BYTES));
    let var: Var<'_> = &instant::once(var, Reader::name(instant::ARM));
    let var: Var<'_> = &instant::once(var, Reader::name(clock::CLOCK));
    let clock = match clock::named(var) {
        Ok(clock) => clock,
        Err(why) => return usage(&why),
    };
    if let Err(why) = untimed_hold(var, &crash).and_then(|()| one_exercise(var, &crash)) {
        return usage(&why);
    }
    // The word of a state's second form is observed once and refused here where it names no cycle,
    // ahead of the start's bind, its units and its first read of the state directory.
    let var: Var<'_> = &instant::once(var, Reader::name(instant::BEHIND));
    if let Err(why) = instant::behind(var) {
        return usage(&why);
    }
    let kind = |binder: Binder, word: Option<&str>| kinded(var, binder, word, crash);
    commands::start_by(
        var,
        caller,
        &kind,
        units,
        |exercise, held, manifest, units, binder, workload_sha256| {
            if let Err(why) = ahead_of_launch(exercise, workload_sha256, &crash) {
                return usage(&why);
            }
            if let Err(why) = reached(var, exercise, workload_sha256, &crash) {
                return usage(&why);
            }
            let base = &exercise.base;
            if let Err(why) = clock::held(clock, &base.state, base, u64::MAX) {
                return usage(&why);
            }
            let exit = launch(exercise, held, manifest, units, binder, workload_sha256);
            behind_launch(exit, exercise, &crash)
        },
    )
}

/// `untimed_hold` holds a start to the one rule between the driver's I/O timeout and the writes record: a
/// start that was given the timeout of [`late_completion::TIMEOUT`] names no state of the write path, by a word
/// of the instant's variable or by a point. Under the event arm such a word arms the writes record, a point
/// arms it under either arm, and the tenure that begins the record holds the first write the
/// state names ([`holding`]); the read at the hold waits on the driver alone, under no bound. A tenure that
/// was given a timeout runs under the late adapter, whose driver takes that timeout ([`under_timeout`]), so
/// the pair would stand the hold's wrapper inside a driver that was started with the timeout, and no tenure
/// is specified for that. The rule reads the two settings and no record of the state directory: it refuses
/// the state in every start of the cycle, a start behind the record's first tenure among them, and stands
/// ahead of the start's bind and of its first read of the state directory.
///
/// A start that was given no timeout passes, and so does one that was given no form and whose crash names no
/// point and whose words name no state to [`named`]: an unset or empty word, a word of a crash's instant, and
/// every word under the control arm. A word that [`named`] refuses passes here as well and is left to
/// [`worded`], which refuses it with its own line.
///
/// The start's rule between the timeout and a takeover's form stands here as well ([`untimed_form`]), behind
/// the read of that form ([`Given::taking`]): a start that was given the timeout is given no form.
///
/// # Errors
///
/// `untimed_hold` returns one line that names the timeout's variable and, with its variable, the point, the
/// word or the takeover's form.
pub(super) fn untimed_hold(var: Var<'_>, crash: &Given) -> Result<(), String> {
    if crash.timeout_us.is_none() {
        return Ok(());
    }
    let refusal = |kind: &str, state: Instant, short: &str| {
        format!(
            "{}: a start takes no timeout beside the {kind} {} of {}: the {kind} arms the writes record, whose \
             hold reads through the driver under no bound",
            late_completion::TIMEOUT,
            state.name(),
            Reader::name(short),
        )
    };
    if let Some(point) = crash.instant.and_then(instants::Instant::point) {
        return Err(refusal("point", point, instants::POINT));
    }
    if let Ok(Some(state)) = named(var) {
        return Err(refusal("word", state, instant::INSTANT));
    }
    untimed_form(true, crash.takeover)
}

/// `one_exercise` holds a start to one exercise: a start whose word names a state of the write path, which
/// arms the writes record for the exercise of a held write, is given no form of a takeover. The crash's check
/// judges a takeover's cycle and the gated check a state's, and each refuses the other's cycle, so a start
/// that armed both would begin a cycle that no check gives a verdict. A state beside a point is refused by
/// what the words arm ([`arms`]). The rule reads the start's words alone and stands ahead of its bind and
/// of its first read of the state directory.
///
/// # Errors
///
/// One line that names the takeover's variable with its form and the instant's variable with its state.
pub(super) fn one_exercise(var: Var<'_>, crash: &Given) -> Result<(), String> {
    let (Ok(Some(state)), Some(form)) = (named(var), crash.takeover) else {
        return Ok(());
    };
    Err(format!(
        "{}: a start takes no form of a takeover ({}) beside the state {} of {}: the crash's check judges \
         a takeover's cycle and the gated check a state's, and neither judges a cycle of both",
        Reader::name(takeover::TAKEOVER),
        form.word(),
        state.name(),
        Reader::name(instant::INSTANT),
    ))
}

/// `ahead_of_launch` is the start's own refusal of its workload and of `crash` ahead of its launch.
///
/// # Errors
///
/// `ahead_of_launch` returns [`carried`]'s errors: an exercise the composition does not take, the workload's
/// admission, a digest that changed behind its first read, the sizing's refusals, among them the pattern with the
/// stream's refills or with the one round of `reuse` that `late` holds, a pool plan that does not validate and a
/// PUT width the tenure's arena cannot hold. Behind
/// them it returns [`takeover::next`]'s, among them a form that is not the cycle's, and then
/// [`instants::same_stream`]'s, as that function states them, among them a start that stands
/// behind an earlier start of its cycle that was armed with another stream or of which one of the two alone has
/// `late`.
pub(super) fn ahead_of_launch(
    exercise: &Exercise,
    workload_sha256: &str,
    crash: &Given,
) -> Result<(), String> {
    carried(exercise, workload_sha256, crash, None)?;
    takeover::next(&exercise.base, crash.takeover)?;
    instants::same_stream(&exercise.base.state, &exercise.base, crash)
}

/// `reached` holds what a start's workload gives its owner, `formed`, to the state of a fill that the words
/// of `var` name, ahead of the start's bind: the hold of that state takes the write its name tells only
/// over a fill of more than one write command. A fill's record, its header's bytes and the object's, leaves
/// in commands of one buffer of the shape, and its first buffer, which holds the header, leaves last. A
/// record that is no longer than that buffer is one write command, which holds the header as well.
///
/// Under `segment-write` and `segment-landed` the hold takes the tenure's first payload write, whichever
/// fill issues it, so every class of the workload gives a record longer than the buffer: a record of one
/// command would have its header's write held where the line names a later segment. Under `header-write`
/// and `header-landed` the hold takes the first payload write that starts below the one before it, which
/// only a fill of more than one command gives, so the record of one fill of the pattern is longer than the
/// buffer. Both starts of a cycle take the same words and the same workload, and each is held to the rule.
/// Every other state, and a start whose words name none, pass.
///
/// The rule decides on what the start's owner gets: the acts, the shape and the record's layout that
/// [`carried`] sizes the tenure over, the shape of a standing cut and of a takeover's form among them, as
/// [`formed`] states them again, from bytes held to `workload_sha256`, the digest of the start's first
/// read. It reads the record's length as the sizing's own storage lays it out. It does not read what a
/// volume that joins its writes makes of two records.
///
/// # Errors
///
/// As [`formed`], a workload that changed behind the start's first read among them; the refusal of the
/// shape's record; and the rule, with the state, the record's length and the buffer's.
pub(super) fn reached(
    var: Var<'_>,
    exercise: &Exercise,
    workload_sha256: &str,
    crash: &Given,
) -> Result<(), String> {
    let Ok(Some(state)) = named(var) else {
        return Ok(());
    };
    let every = matches!(state, Instant::SegmentWrite | Instant::SegmentLanded);
    if !every && !matches!(state, Instant::HeaderWrite | Instant::HeaderLanded) {
        return Ok(());
    }
    let (acts, shape) = formed(exercise, workload_sha256, crash, None)?;
    let buffer = u64::from(shape.values().buffer_bytes);
    let record = shape
        .fixture(crate::storage::IO_UNIT, 1, 1)?
        .record
        .validate();
    let record = record.map_err(|error| format!("the sizing: the record: {error:?}"))?;
    let length = |class: &super::super::cell::ops::Class| {
        let lengths = (u32::try_from(class.metadata), u32::try_from(class.body));
        match lengths {
            (Ok(metadata), Ok(body)) => record.layout(metadata, body).record_len(),
            _ => u64::MAX,
        }
    };
    let (held, judged) = match every {
        true => {
            let shortest = acts.classes().iter().map(length).min();
            ("the shortest class of the workload", shortest)
        }
        false => {
            let fills = acts.acts().into_iter().filter(|act| act.op == Op::Fill);
            let longest = fills.map(|act| length(&acts.classes()[acts.class(act.key)]));
            ("the longest fill of the pattern", longest.max())
        }
    };
    match judged {
        Some(length) if length > buffer => Ok(()),
        _ => Err(format!(
            "{}: the state {} is not reached: the record of {held} is {} bytes with its header, no longer \
             than the shape's buffer of {buffer} bytes, so that fill is one write command, which holds \
             the header; {}",
            Reader::name("WORKLOAD"),
            state.name(),
            judged.unwrap_or(0),
            match every {
                true =>
                    "a segment state holds the tenure's first payload write, so every class of the \
                     workload gives a record longer than that buffer",
                false =>
                    "a header state holds the header's segment of a fill of more than one command",
            }
        )),
    }
}

/// `behind_launch` is the start's exit behind a launch that returned `exit`: [`armed`]'s exit behind a launch that
/// returned 0, and `exit` behind every other, which writes no armed record.
pub(super) fn behind_launch(exit: i32, exercise: &Exercise, crash: &Given) -> i32 {
    match exit {
        0 => armed(exercise, crash),
        _ => exit,
    }
}

/// `armed` lodges the armed record of the start that just launched, the state directory's last start, where
/// `crash` names an instant, as [`Armed::lodged`] does. The owner's entry lodged the record ahead of its tenure,
/// so the start finds it standing and counts it as written where it reads as the record this start writes. A start
/// that was given no instant looks at no record here: its owner's entry refused one that stood.
///
/// It exits 0 behind the record and for a start that was given no instant. Where the record is not confirmed it
/// exits 1 and tells that it did not stop the owner's unit, which stays active with its instant until `stop` or
/// `kill` ends it.
pub(super) fn armed(exercise: &Exercise, crash: &Given) -> i32 {
    if crash.instant.is_none() {
        return 0;
    }
    let (base, dir) = (&exercise.base, exercise.base.state.as_path());
    let unread = |error: std::io::Error| (0, format!("the start history: {:?}", error.kind()));
    let recorded = (last_start(dir).map_err(unread)).and_then(|ordinal| match ordinal {
        0 => Err((0, "the launch left no start record".to_owned())),
        _ => Armed::lodged(dir, base, ordinal, crash).map_err(|why| (ordinal, why)),
    });
    match recorded {
        Ok(()) => 0,
        Err((ordinal, why)) => {
            told(format_args!("{why}"));
            let unit = match ordinal {
                0 => "of this start".to_owned(),
                _ => unit_name(base, ordinal),
            };
            told(format_args!(
                "the armed record of the owner's unit {unit} is not confirmed and this start did not stop the unit: it stays active with its instant until stop or kill ends it"
            ));
            1
        }
    }
}

/// A wipe preserves the lifecycle, owner, and node admission lock files.
const KEPT: [&str; 3] = [
    commands::LIFECYCLE,
    super::super::cell::exercise::OWNER_LOCK,
    reading::ADMISSION,
];

/// The opening words of the cell's refusal beside an entry at `cell-discard` (`discard_vacant` of the cell's
/// binding file). Behind them that refusal tells its reader to move the entry and to run the command again.
const PARKED_ENTRY: &str = "cell-discard holds an entry: ";

/// What the wipe tells beside an entry at `cell-discard`. Behind a moved entry both names of a handback read
/// free and nothing was shown of the device, so the sentence puts the host's own reading ahead of any move.
/// The wipe tells it only where no entry stands at `mappings`. There no `stop` of the cell ends with 0: its
/// read of a standing binding refuses beside the entry, and the `stop` ends with 1 whatever its read of the
/// volume's block node gives, or with 2 where it refuses ahead of its release.
const PARKED: &str = "an entry stands at cell-discard, so the device of an earlier cycle is not confirmed \
                      handed back: the entry is evidence of that cycle's binding and is kept; the cell's stop \
                      confirms nothing beside it, since with no mappings record it ends with 1 or 2 there \
                      and never with 0, whatever its read of the volume's block node gives, so the handback \
                      is read on the host ahead of a retry and ahead of a detach of the volume: the volume's \
                      controller stands on the kernel's nvme driver and the volume's block node reads its \
                      serial; behind that reading alone, and with no command of the cell running, the \
                      operator sets the entry aside at a free name outside the state directory and keeps it";

/// The wipe's reason for `refused`, a refusal of the cell's look at `cell-discard`. Beside an entry there the
/// wipe tells `PARKED` and no word of the cell's refusal, which opens with `PARKED_ENTRY`; every other refusal
/// of that look, a name that does not read among them, keeps the cell's words.
pub(crate) fn discard_reason(refused: &str) -> String {
    match refused.starts_with(PARKED_ENTRY) {
        true => PARKED.to_owned(),
        false => format!("the mappings file: {refused}"),
    }
}

fn wiped_of(var: Var<'_>, placed: super::super::cell::inputs::Placed<'_>) -> Result<Base, String> {
    let reader = Reader(var);
    let (run, cycle) = (reader.run()?, reader.number("CYCLE")?);
    let (state, unread) = reader.state(placed)?;
    if let Some(kind) = unread {
        return Err(format!("device-directory view {kind:?}"));
    }
    let limit_s = reader.limit_s()?;
    Ok(Base {
        run,
        cycle,
        limit_s,
        ..super::authority::based(state)
    })
}

fn emptied(dir: &Path) -> Result<usize, String> {
    let unlisted =
        |error: std::io::Error| format!("the state directory does not list: {:?}", error.kind());
    let mut removed = 0;
    for entry in std::fs::read_dir(dir).map_err(unlisted)? {
        let entry = entry.map_err(unlisted)?;
        let name = entry.file_name();
        if KEPT.iter().any(|kept| name == *kept) {
            continue;
        }
        let unremoved =
            |error: std::io::Error| format!("{}: {:?}", name.to_string_lossy(), error.kind());
        let tree = entry.file_type().map_err(unremoved)?.is_dir();
        let path = dir.join(&name);
        let gone = match tree {
            true => std::fs::remove_dir_all(path),
            false => std::fs::remove_file(path),
        };
        gone.map_err(unremoved)?;
        removed += 1;
    }
    Ok(removed)
}

pub(crate) fn unused(
    held: &std::fs::File,
    base: &Base,
    units: &mut dyn Units,
    boot: Option<&str>,
) -> Result<(std::fs::File, OwnerLock), String> {
    use super::super::cell::commands::{pinned, within};
    use std::io::ErrorKind;
    let dir = within(held);
    let cycle = commands::lifecycle(&dir).map_err(|error| match error.kind() {
        ErrorKind::WouldBlock => format!("the lifecycle lock is held: {}", commands::BUSY),
        kind => format!("{}: {kind:?}", commands::LIFECYCLE),
    })?;
    let lock = OwnerLock::acquire(&pinned(held))
        .map_err(|error| super::authority::unlocked(error.kind()))?;
    let limit =
        super::super::cell::tools::window(&mut clock_us, base.limit_s).ok_or("the clock")?;
    let live = units
        .active(&prefix(base), limit)
        .map_err(|why| format!("the units of {} are unread: {why}", prefix(base)))?;
    if !live.is_empty() {
        return Err(format!("the unit {} is still active", shown(&live)));
    }
    match std::fs::symlink_metadata(dir.join("mappings")) {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Ok(_) => {
            return Err(
                "a mappings record stands, so the device of an earlier cycle is not confirmed handed \
                 back: run the cell's stop until it ends with 0"
                    .to_owned(),
            );
        }
        Err(error) => return Err(format!("the mappings record is unread: {:?}", error.kind())),
    }
    // The lock's acquisition returns a record parked at `cell-discard` to the mappings name only where the
    // record decodes, so an entry that still stands there can be the record of a device the host holds bound:
    // the handback is confirmed by both names.
    super::super::cell::binding::discard_vacant(&lock)
        .map_err(|refused| discard_reason(&refused))?;
    let boot = boot.ok_or("the host's boot id is unreadable")?;
    // `emptied` removes unread every entry but those at the three names of `KEPT`, each in its exact spelling,
    // so the wipe asks an owner's admission for its judgment under the owner lock: it judges the entry at the
    // mark's own name and each entry at a name that a removal set the mark aside to, holds every entry it
    // judges to the directory's mount, and changes no entry.
    (lock.0.unmarked_boot(Some(boot)))
        .map_err(|refusal| format!("a custody mark stands: {refusal}"))?;
    Ok((cycle, lock))
}

/// One run of the wipe over the state directory that `held` holds: its checks under the two locks, its removal
/// and its line on `out`. `Err` holds the one line that the wipe tells on the error stream as it ends with 1;
/// the run has dropped each lock that it took by then.
pub(crate) fn wipe_run(
    held: &std::fs::File,
    base: &Base,
    units: &mut dyn Units,
    boot: Option<&str>,
    out: &mut impl std::io::Write,
) -> Result<(), String> {
    let (cycle, mut lock) =
        unused(held, base, units, boot).map_err(|why| format!("wipe removed nothing: {why}"))?;
    // The taking of the owner lock swept these staging files ahead of the checks. They left the directory in
    // this wipe, so its count holds them beside the entries that `emptied` removes.
    let swept = (lock.0.take_kept().iter())
        .filter(|line| line.removed())
        .count();
    let removed = emptied(&commands::within(held)).and_then(|removed| {
        let synced = held.sync_all();
        synced
            .map(|()| removed + swept)
            .map_err(|error| format!("the state directory's sync: {:?}", error.kind()))
    });
    drop((cycle, lock));
    let removed =
        removed.map_err(|why| format!("wipe stopped at an entry it could not remove: {why}"))?;
    let line = serde_json::json!({"removed": removed, "kept": KEPT});
    super::super::cell::measure::tagged(out, "WIPED", &line.to_string()).map_err(|error| {
        format!(
            "standard output: {:?}; the state directory is wiped",
            error.kind()
        )
    })
}

pub(crate) fn wiped(
    held: &std::fs::File,
    base: &Base,
    units: &mut dyn Units,
    boot: Option<&str>,
    out: &mut impl std::io::Write,
) -> i32 {
    match wipe_run(held, base, units, boot, out) {
        Ok(()) => 0,
        Err(line) => {
            told(format_args!("{line}"));
            1
        }
    }
}

pub(crate) fn wipe_under<U: Units>(
    var: Var<'_>,
    (owner, caller): (u32, (u32, &Host)),
    units: impl FnOnce(&Base) -> U,
    out: &mut impl std::io::Write,
    placed: super::super::cell::inputs::Placed<'_>,
) -> i32 {
    let base = match wiped_of(var, placed) {
        Ok(base) => base,
        Err(why) => return usage(&why),
    };
    let held = super::super::cell::commands::ruled(&base, owner, caller)
        .and_then(|()| super::authority::held_by(&base.state, owner, placed));
    let held = match held {
        Ok(held) => held,
        Err(why) => return usage(&why),
    };
    let boot = caller.1.instance_and_boot().map(|(_, boot)| boot);
    wiped(&held, &base, &mut units(&base), boot.as_deref(), out)
}

fn wipe_command(var: Var<'_>) -> i32 {
    let host = Host::system();
    let units = |base: &Base| Systemd::new(base.limit_s);
    let out = &mut super::super::cell::tools::Printed;
    let placed = super::super::cell::inputs::placed;
    wipe_under(var, (0, (own_euid(), &host)), units, out, &placed)
}

#[test]
#[ignore = "needs a cell: root, a state directory of this cell alone that no command, owner or unit of the cycle uses and that holds no mappings record, and the variables KESTRIKE_CELL_STATE, KESTRIKE_CELL_RUN, KESTRIKE_CELL_CYCLE and KESTRIKE_CELL_LIMIT_S of the usage text; the exercise's step wipe runs it ahead of prepare"]
fn wipe() {
    commands::run(wipe_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound, a state directory whose host-local record holds the fixture pair and the KESTRIKE_CELL_* variables of the usage text; gated start runs it as a unit"]
fn owner() {
    commands::run(owner_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable, a state directory whose host-local record holds the fixture pair and the KESTRIKE_CELL_* variables of the usage text"]
fn start() {
    commands::run(start_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume whose gated start was given a takeover's form, its state directory and the KESTRIKE_CELL_* variables of the usage text with KESTRIKE_CELL_TAKEOVER; the exercise's step pending runs it behind the fill"]
fn pending() {
    commands::run(takeover::pending_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume whose successor's gated start was given a takeover's form, its state directory and the KESTRIKE_CELL_* variables of the usage text with KESTRIKE_CELL_TAKEOVER; the exercise's step successor runs it behind that start"]
fn successor() {
    commands::run(takeover::successor_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume whose successor's gated start was given a takeover's form, its state directory and the KESTRIKE_CELL_* variables of the usage text with KESTRIKE_CELL_TAKEOVER; the exercise's step overwrite runs it behind the successor's open"]
fn overwrite() {
    commands::run(takeover::overwrite_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume whose named extents the step overwrite wrote in the tenure that serves, its state directory and the KESTRIKE_CELL_* variables of the usage text with KESTRIKE_CELL_TAKEOVER and, where the wait is another than 2000 ms, KESTRIKE_CELL_READBACK_MS; the exercise's step readback runs it behind the step overwrite"]
fn readback() {
    commands::run(takeover::readback_command);
}

#[test]
#[ignore = "needs a cell: root, the state directory of a gated start that was given a takeover's form and that the second host displaced, and the KESTRIKE_CELL_* variables of the usage text with KESTRIKE_CELL_TAKEOVER; the exercise's step late runs it on the former owner's host behind the successor's open"]
fn late() {
    commands::run(takeover::late_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory that holds no host-local record, and the variables KESTRIKE_CELL_STATE, KESTRIKE_CELL_INSTANCE, KESTRIKE_CELL_VOLUME and KESTRIKE_CELL_ATTACHMENT of the gated guide; the exercise's step prepare runs it once a cycle, ahead of the first gated start"]
fn prepare() {
    commands::run(super::authority::prepare_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that gated start bound, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text with the two words of the gated guide; the exercise's step check runs it behind the cycle's second gated start"]
fn check() {
    commands::run(super::check::check_command);
}

#[test]
#[ignore = "needs a cell: root, the volume another host took over and returned_start bound, the state directory of this host's own cycle and the KESTRIKE_CELL_* variables of the usage text with KESTRIKE_CELL_RETURNED_AT of the gated guide; returned_start runs it as a unit"]
fn returned_owner() {
    commands::run(super::returned::owner_command);
}

#[test]
#[ignore = "needs a cell: root, the volume another host took over, attached to this host again, the state directory of this host's own cycle and the KESTRIKE_CELL_* variables of the usage text with KESTRIKE_CELL_RETURNED_AT of the gated guide"]
fn returned_start() {
    commands::run(super::returned::start_command);
}

#[test]
#[ignore = "needs the variables KESTRIKE_CELL_RETURNED, KESTRIKE_CELL_PEER_OPEN and KESTRIKE_CELL_PEER_SUCCESSOR of the gated guide: a record of returned_owner and the peer's two records"]
fn returned_read() {
    commands::run(super::returned::read_command);
}

#[test]
#[ignore = "needs a cell: root, the state directory of a start on a volume of attached reach whose owner serves, the KESTRIKE_CELL_* variables of the usage text and the four words of the gated guide's refused successor section; the exercise's step refused runs it on the owner's host behind the provider's refusal of the second host's attach"]
fn refused() {
    commands::run(super::boundary::refused_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory that holds no host-local record, and the variables KESTRIKE_CELL_STATE, KESTRIKE_CELL_INSTANCE, KESTRIKE_CELL_VOLUME and KESTRIKE_CELL_ATTACHMENT of the gated guide; a takeover's second host runs it once, ahead of its successor_start"]
fn successor_prepare() {
    commands::run(super::successor::prepare_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable, a state directory that holds the record successor_prepare laid and the former owner's copied store, and the KESTRIKE_CELL_* variables of the usage text with the takeover's five of the gated guide"]
fn successor_start() {
    commands::run(super::successor::start_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that successor_start bound, its state directory and its KESTRIKE_CELL_* variables; successor_start runs it as a unit"]
fn successor_owner() {
    commands::run(super::successor::owner_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable, the state directory of a host whose successor_start opened, and the KESTRIKE_CELL_* variables of the usage text"]
fn successor_restart() {
    commands::run(super::successor::restart_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that successor_restart bound, its state directory and its KESTRIKE_CELL_* variables; successor_restart runs it as a unit"]
fn successor_restart_owner() {
    commands::run(super::successor::restart_owner_command);
}

#[test]
#[ignore = "needs a cell: root, the state directory of a gated start whose volume the provider detached, or of one that was given the takeover's form foreign or refused and that the second host displaced, and the KESTRIKE_CELL_* variables of the usage text with the five words of the gated guide's takeover section, or with KESTRIKE_CELL_TAKEOVER, KESTRIKE_CELL_FORMER and KESTRIKE_CELL_SUCCESSOR; the exercise's step mark runs it on the former owner's host behind the second listing, or behind the second host's readback"]
fn mark() {
    commands::run(super::boundary::mark_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory in which mark left the boundary record, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_SUCCESSOR_SESSION of the gated guide's takeover section, with KESTRIKE_CELL_TAKEOVER where the start was given a takeover's form; the exercise's step probe runs it on the former owner's host behind the successor's open"]
fn probe() {
    commands::run(super::boundary::probe_command);
}

#[test]
#[ignore = "needs a gated owner that serves under a cell-cut record, reached over UDP, and the KESTRIKE_CELL_CUT_* variables of the gated guide's cut section"]
fn cut_client() {
    commands::run(super::cut::commands::client_command);
}

#[test]
#[ignore = "needs the client's two logs, the former owner's ring and the next owner's open record of one cut, named by the KESTRIKE_CELL_CUT_* variables of the gated guide's cut section"]
fn cut_check() {
    commands::run(super::cut::commands::check_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory whose last gated start stopped cleanly with its device handed back, a second disposable EBS volume attached to this instance at KESTRIKE_CELL_DEVICE, and the variables of the gated guide's step replace; the exercise's step replace runs it once a cycle, between stop and the second gated start"]
fn replace() {
    commands::run(super::replace::replace_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable and attached to both hosts, a state directory whose host-local record holds the fixture pair and the KESTRIKE_CELL_* variables of the usage text; the step start of the two exercises of the planned handoff runs it on the first host"]
fn handoff_start() {
    commands::run(super::handoff::commands::start_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that handoff_start bound, its state directory and its KESTRIKE_CELL_* variables; handoff_start runs it as a unit"]
fn handoff_owner() {
    commands::run(super::handoff::commands::owner_command);
}

#[test]
#[ignore = "needs a cell: root, the state directory of a handoff_start whose fill ended, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_STANDBY_INSTANCE of the gated guide; the step handoff of the two exercises of the planned handoff runs it on the first host behind successor_prepare on the second"]
fn handoff() {
    commands::run(super::handoff::commands::handoff_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that is bound or bindable, a state directory that holds the record successor_prepare laid and the store that the step handoff left on the first host, and the KESTRIKE_CELL_* variables of the usage text; the step successor of the exercise planned-handoff and the second step start of planned-handoff-refused run it on the second host"]
fn handoff_successor() {
    commands::run(super::handoff::commands::successor_command);
}

#[test]
#[ignore = "needs a cell: root, a disposable EBS volume that handoff_successor bound, its state directory and its KESTRIKE_CELL_* variables; handoff_successor runs it as a unit"]
fn handoff_successor_owner() {
    commands::run(super::handoff::commands::successor_owner_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory whose last start is a handoff_successor that no fill has reached, or a handoff_start that still serves, the KESTRIKE_CELL_* variables of the usage text and on the second host the two of the peer's records; the step check of the two exercises of the planned handoff runs it"]
fn handoff_check() {
    commands::run(super::handoff::check::check_command);
}

#[test]
#[ignore = "needs a cell: root, a state directory that holds the store that the step handoff left on the first host and the KESTRIKE_CELL_* variables of the usage text; the step resolve of the exercise planned-handoff-refused runs it on the second host behind the store's copy"]
fn handoff_resolve() {
    commands::run(super::handoff::commands::resolve_command);
}

#[test]
#[ignore = "needs a cell: root, the state directory of a cycle of the exercise planned-handoff-refused and the KESTRIKE_CELL_* variables of the usage text; the step stop of that exercise runs it on each host that started, in the sibling on the first alone"]
fn handoff_stop() {
    commands::run(super::handoff::commands::stop_command);
}

#[test]
#[ignore = "needs a cell: root, the disposable EBS volume and the state directory of a cycle whose gated start was stopped or killed, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_DAMAGE of the gated guide's damage section; the step damage of the damage exercise runs it ahead of the next gated start of the cycle"]
fn damage() {
    commands::run(super::damage::damage_command);
}

#[test]
#[ignore = "needs a cell: root, the disposable EBS volume that the last gated start of the cycle serves behind the step damage, its state directory, the KESTRIKE_CELL_* variables of the usage text and KESTRIKE_CELL_DAMAGE of the gated guide's damage section; the step check of the damage exercise runs it"]
fn damage_check() {
    commands::run(super::damage::check_command);
}
