//! The run of `kestrike-reconciler run`. [`serve`] installs the stop handlers, opens and locks the state
//! directory, opens the store table, and runs the loop: one store client over the table and the state directory's
//! watermark, the zone's `Reconciler` and `ZoneLoop`, and one tick per tick period until a stop request or a
//! withdrawn client. Each tick publishes its status files into the state directory, then prints its status line
//! ([`status`]), so a printed line's files are in place. The loop core reads no clock: this module reads the clock
//! [`serve`] is given, in the binary `CLOCK_BOOTTIME` ([`signal::boot_us`]), which counts the time the host spends
//! suspended, for each tick's `now_us`, its end and each mark of its progress, reads the wall clock for each
//! status's stamp, and sleeps on the
//! given clock until the loop's deadline. The loop checks the stop flag before it starts each tick.
//!
//! SURVEY-WRITES-NOTHING: each tick calls `ZoneLoop::tick`, whose survey makes store reads and source reads only.
//! The survey accesses its sources through the three read traits.
//!
//! LAB-SOURCE: a lab build alone, one compiled under the cfg `kestrike_lab`, installs the report source that reads
//! the hosts' report records of the zone's store (`StoreReports` of `kestrike::failover::store_reports`, counted
//! by [`sources::Counted`](crate::sources::Counted)). Every other build installs
//! [`sources::NoReports`](crate::sources::NoReports), which answers `Unreachable` for every host, so a shipped
//! build's loop chooses no candidate and the confirmations that bind from a service with a report source bind
//! for no build that ships. `installed` and `LAB_LINE` are the items that name the cfg, each once for each of
//! the two: a lab build's run names itself a lab build on standard error ahead of its first line, and the run of
//! every other build prints no such line.
//!
//! READ-FAULT: behind each tick's publish, and ahead of its status line, the loop names on standard error each
//! source whose reads failed in the tick, one line a source, so the tick's files are in place before a line waits
//! on that stream; a tick that ends at a failed clock read names them ahead of its return. A line holds the store
//! or the hosts' report records with the key and the fault of its first failed read, or a zone listing with the
//! first failure it names, and the
//! count where more than one read of the source failed ([`sources::Failures`](crate::sources::Failures)). When
//! the tick reports store calls that ended before a complete reply, the line of the first source that reads
//! through the store exchange, the report records' or the store's, ends with the fault from the first such call.
//! Where
//! every failed store read of the tick returned one fault, the tick's `status.json` names it in each row that
//! reads `Unavailable` ([`status::Context::fault`]).
//!
//! WATERMARK: a tick after which the store client reads withdrawn ends the run with [`Exit::Withdrawn`], after the
//! tick's status names the client `ClientWithdrawn`; a publish failure on that tick, or a failed read of the
//! clock for the tick's end, is reported on standard error and the exit stays [`Exit::Withdrawn`].
//!
//! SCHEMA-LINE: the run prints `status_schema=<n>` ([`status::schema_line`]) once, ahead of the status line of the
//! first tick whose sealed status it published. `<n>` is the schema of that status.
//!
//! REFUSED-REPORT: After each tick's status line, the run prints `tick <number>: <change>` for each
//! [`RefusedChange`](kestrike::failover::zone_loop::observe::RefusedChange) of the tick's observation.
//!
//! UNDECODED-LOOKUP: the run reports decoding failures for looked-up records on standard error after the tick's
//! status line and any refused-report lines. Each undecoded-lookup line names at most [`NAMED_MAX`] records.

use std::fmt;
use std::io::{self, Write};
use std::num::NonZeroU64;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kestrike::bind::HeldDirectory;
use kestrike::failover::reconcile::Reconciler;
use kestrike::failover::records::{CodecError, Namespace};
use kestrike::failover::report::status::{StatusWriter, StoreAlarm};
use kestrike::failover::standbys::Zone;
#[cfg(kestrike_lab)]
use kestrike::failover::store_reports::StoreReports;
use kestrike::failover::zone_loop::ZoneLoop;
use kestrike::failover::zone_loop::config::CapBelowShards;
use kestrike::failover::zone_loop::directory::{Directory, ReconcilerProjection};
use kestrike::failover::zone_loop::evidence::{LISTING_GAP_TICKS, gap_origin};
use kestrike::failover::zone_loop::observe::{RefusedReports, Source, UndecodedLookups};
use kestrike::failover::zone_loop::sources::{
    InstanceSource, ReportSource, Unreachable, VolumeSource,
};
use kestrike::storage::store::dynamo::{Dynamo, Exchange, text};
use kestrike::storage::store::{Client, Key};
use kestrike_aws::CallFaults;

use crate::change::{self, Keyed};
use crate::config::{ConfigError, GuardError, Service, Target};
use crate::directory::SUCCESSION;
#[cfg(not(kestrike_lab))]
use crate::sources::NoReports;
#[cfg(kestrike_lab)]
use crate::sources::{Counted, Shared};
use crate::sources::{Failures, Marks, Noted, REPORTS, Refused, STORE, Sources, Timed};
use crate::state::{LockedState, StateError, Watermarks};
use crate::status::DirectoryRead;
use crate::{base, check, cli, directory, signal, status};

/// How a run ended.
#[derive(Debug)]
pub enum Exit {
    /// A stop request arrived; the tick in progress finished first.
    Stopped,
    /// The store client withdrew under this alarm.
    Withdrawn(StoreAlarm),
    /// The state directory failed a check, the store client failed to load or reload its watermark, or a status
    /// failed to publish into the state directory. It displays the error alone: the binary names the state
    /// directory's path ahead of it, as it does for `init`.
    State(StateError),
    /// The stop handlers failed to install, the store table failed to open, the boot clock failed to read, or the
    /// status writer's boot nonce draw failed; the text names which.
    Open(String),
    Config(ConfigError),
}

impl Exit {
    /// The process exit code of this end: [`cli::EXIT_OK`], [`cli::EXIT_WITHDRAWN`], [`cli::EXIT_STATE`] or
    /// [`cli::EXIT_OPEN`].
    pub fn code(&self) -> u8 {
        match self {
            Self::Stopped => cli::EXIT_OK,
            Self::Withdrawn(_) => cli::EXIT_WITHDRAWN,
            Self::State(_) => cli::EXIT_STATE,
            Self::Open(_) => cli::EXIT_OPEN,
            Self::Config(_) => cli::EXIT_CONFIG,
        }
    }
}

impl fmt::Display for Exit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => f.write_str("stopped"),
            Self::Withdrawn(alarm) => {
                write!(
                    f,
                    "ClientWithdrawn: the store client's alarm reads {alarm:?}"
                )
            }
            Self::State(error) => write!(f, "{error}"),
            Self::Open(error) => f.write_str(error),
            Self::Config(error) => write!(f, "{error}"),
        }
    }
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// The count measures store reads the tick sent a second time.
struct SecondSends(u32);

impl fmt::Display for SecondSends {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            0 => Ok(()),
            count => write!(f, ", second sends: {count}"),
        }
    }
}

const NAMED_MAX: usize = 3;

/// `Undecoded` identifies each named record by its item's `pk`, the key `kestrike-record` takes.
struct Undecoded<'a>(&'a [(Key, CodecError)]);

impl fmt::Display for Undecoded<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some((first, error)) = self.0.first() else {
            return Ok(());
        };
        let first = text(first);
        if self.0.len() == 1 {
            return write!(
                f,
                "looked-up record {first} does not decode ({error:?}); read it with kestrike-record '{first}'"
            );
        }
        write!(f, "{} looked-up records do not decode: ", self.0.len())?;
        for (at, (key, error)) in self.0.iter().take(NAMED_MAX).enumerate() {
            let gap = if at == 0 { "" } else { ", " };
            write!(f, "{gap}{} ({error:?})", text(key))?;
        }
        match self.0.len().saturating_sub(NAMED_MAX) {
            0 => {}
            more => write!(f, " and {more} more")?,
        }
        write!(
            f,
            "; read each with kestrike-record, the first as kestrike-record '{first}'"
        )
    }
}

/// Microseconds since the Unix epoch on the wall clock, 0 for a clock before the epoch.
pub fn wall_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, micros)
}

fn read_directory(path: &Path, zone: Zone) -> (Option<String>, Result<Keyed, check::Unread>) {
    check::read(path, zone)
}

fn name_admitted(
    held: &mut Option<Keyed>,
    next: &Directory<ReconcilerProjection>,
    keys: directory::Keys,
    path: &Path,
) {
    let shown = path.display();
    match held {
        Some(prior) if next.repeats(&prior.0) => (),
        Some(prior) => {
            let next = (next.clone(), keys);
            let phrases = change::phrases(&next, prior).join("; ");
            cli::report(format_args!("directory file {shown}: admitted: {phrases}"));
            *held = Some(next);
        }
        None => {
            cli::report(format_args!(
                "directory file {shown}: admitted version {} as this run's first directory, compared with no \
                 earlier directory",
                next.version()
            ));
            *held = Some((next.clone(), keys));
        }
    }
}

fn name_cap(
    held: &mut Option<CapBelowShards>,
    next: Option<CapBelowShards>,
    capped: bool,
    tick: u64,
) {
    if *held == next {
        return;
    }
    match next {
        Some(CapBelowShards { cap, shards }) if capped => cli::report(format_args!(
            "tick {tick}: the directory lists {shards} shards, above the configuration's `population_cap` of {cap}: \
             the census adds no shard once it lists {cap}"
        )),
        Some(CapBelowShards { cap, shards }) => cli::report(format_args!(
            "tick {tick}: the directory lists {shards} shards and the census cap stays {cap}, the shard count of the \
             directory this run loaded at its start: the configuration holds no `population_cap`, and the next \
             start takes the directory's count"
        )),
        None => cli::report(format_args!(
            "tick {tick}: the directory's shard count is at or below the census cap again"
        )),
    }
    *held = next;
}

/// `READ_US` bounds the deadline, in microseconds, for a single zone listing or store read within a tick.
const READ_US: u64 = {
    let listing = kestrike_aws::EC2.deadline.as_micros();
    let store = kestrike_aws::DYNAMODB.deadline.as_micros();
    let longest = if listing > store { listing } else { store };
    assert!(longest <= u64::MAX as u128);
    longest as u64
};

/// Clock readings count as tick progress when their interval is at most two read deadlines and one tick period.
fn late_us(tick_us: u64) -> u64 {
    READ_US.saturating_mul(2).saturating_add(tick_us)
}

fn table_id(instance: Namespace) -> String {
    let id = u128::from_be_bytes(instance.bytes());
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        id >> 96,
        (id >> 80) & 0xffff,
        (id >> 64) & 0xffff,
        (id >> 48) & 0xffff,
        id & 0xffff_ffff_ffff
    )
}

/// Microseconds on `clock` since `origin`.
///
/// # Errors
///
/// [`Exit::Open`] naming the clock when the read fails.
fn loop_us(clock: &mut impl FnMut() -> io::Result<u64>, origin: u64) -> Result<u64, Exit> {
    clock()
        .map(|now| now.saturating_sub(origin))
        .map_err(|error| Exit::Open(format!("the boot clock: {error}")))
}

/// The line by which a lab build's run names itself on standard error ahead of its first line, and `None` in
/// every other build (LAB-SOURCE).
#[cfg(kestrike_lab)]
pub const LAB_LINE: Option<&str> = Some(
    "lab build: this binary was compiled under the cfg kestrike_lab and reads the hosts' report records of the \
     store table as its report source; it stays on the lab host that built it and is no release artifact",
);

/// The line by which a lab build's run names itself on standard error ahead of its first line, and `None` in
/// every other build (LAB-SOURCE).
#[cfg(not(kestrike_lab))]
pub const LAB_LINE: Option<&str> = None;

/// The report source of a shipped build, beside the exchange as it was given (LAB-SOURCE).
#[cfg(not(kestrike_lab))]
pub(crate) fn installed<X: Exchange, C>(
    exchange: X,
    _: &Failures,
    _: &Rc<Marks<C>>,
) -> (NoReports, X) {
    (NoReports, exchange)
}

/// The report source of a lab build: the store's, over the exchange that the store client sends through as well
/// (LAB-SOURCE).
#[cfg(kestrike_lab)]
pub(crate) fn installed<X: Exchange, C>(
    exchange: X,
    failures: &Failures,
    marks: &Rc<Marks<C>>,
) -> (StoreReports<Shared<X>, Counted<C>>, Shared<X>) {
    let exchange = Shared::new(exchange);
    let reports = StoreReports::new(exchange.clone(), Counted::new(failures, marks));
    (reports, exchange)
}

/// Runs the zone `service` configures. It installs the stop handlers, opens and locks `service`'s state directory,
/// takes its watermark log and loads the watermark, then calls `table` for the store exchange, so a refused state
/// directory or a watermark that fails to load ends the run before any store request. `clock` reads the loop's
/// clock in microseconds; the binary passes [`signal::boot_us`].
pub fn serve<X, F, I, V>(
    service: &Service,
    table: impl FnOnce() -> Result<(X, F), String>,
    instances: I,
    volumes: V,
    clock: impl FnMut() -> io::Result<u64>,
    wall: impl FnMut() -> u64,
) -> Exit
where
    X: Exchange,
    F: FnMut() -> Option<CallFaults>,
    I: InstanceSource + Refused,
    V: VolumeSource + Refused,
{
    if let Err(error) = signal::install().and_then(|()| kestrike::soak::limits_as_errors()) {
        return Exit::Open(format!("signal handlers: {error}"));
    }
    let locked = match LockedState::open(&service.state) {
        Ok(locked) => locked,
        Err(error) => return Exit::State(error),
    };
    match service.outside(&locked) {
        Ok(()) => {}
        Err(GuardError::Input(refused)) => return Exit::Config(refused),
        Err(GuardError::State(error)) => return Exit::State(error),
    }
    let state = match locked.swept() {
        Ok(state) => state,
        Err(error) => return Exit::State(error),
    };
    let directory = match state.directory() {
        Ok(directory) => directory,
        Err(error) => return Exit::State(error),
    };
    let log = match state.log() {
        Ok(log) => log,
        Err(error) => return Exit::State(error),
    };
    if let Err(error) = log.looked() {
        return Exit::State(error);
    }
    let (exchange, faults) = match table() {
        Ok(opened) => opened,
        Err(error) => {
            let (table, host) = (&service.table, service.dynamodb.host());
            return Exit::Open(format!("store table {table:?} at {host}: {error}"));
        }
    };
    let (failures, marks) = (Failures::default(), Marks::new(clock));
    let (reports, exchange) = installed(exchange, &failures, &marks);
    let exchange = Noted::new(exchange, &failures, &marks);
    let mut sources = Sources {
        reports,
        instances,
        volumes,
        failures,
        marks,
        late_us: late_us(service.bounds.config().tick_us),
    };
    run(
        service,
        &directory,
        log,
        (exchange, faults),
        &mut sources,
        wall,
    )
}

/// The store client uses `log` for its watermark. The loop publishes each tick's status to the state directory
/// `state` holds open, and reports a tick on standard error if its start follows the previous tick's
/// [`gap_origin`] by more than `LISTING_GAP_TICKS` tick periods, its duration exceeds one tick period, its publish
/// and print take longer than one tick period, the interval between tick clock readings exceeds the limit returned
/// by [`late_us`], or the loop refused its directory by succession. The loop reports a tick's end to the
/// zone loop unless two of the tick's clock readings stand that far apart. The loop checks each reread against the directory it last admitted, so a refused file that stays
/// unchanged fails the same check on every tick. A tick refused by succession ends its observation before the
/// store reads. Behind each tick's reads the loop takes `sources.failures`, and behind the tick's publish it
/// reports one line for each source in it (READ-FAULT).
fn run<X, F, R, I, V, C>(
    service: &Service,
    state: &HeldDirectory,
    log: Watermarks,
    (exchange, mut faults): (X, F),
    sources: &mut Sources<R, I, V, C>,
    mut wall: impl FnMut() -> u64,
) -> Exit
where
    X: Exchange,
    F: FnMut() -> Option<CallFaults>,
    R: ReportSource,
    I: InstanceSource + Refused,
    V: VolumeSource + Refused,
    C: FnMut() -> io::Result<u64>,
{
    let marks = Rc::clone(&sources.marks);
    let mut clock = || marks.mark();
    let instance = exchange.namespace();
    let client = match Client::open(Dynamo(exchange), Timed::new(log, &marks)) {
        Ok(client) => client,
        Err(error) => return Exit::State(StateError::log(error)),
    };
    let config = service.bounds.config();
    let (zone, tick_us) = (config.zone, config.tick_us);
    let gap_us = tick_us.saturating_mul(LISTING_GAP_TICKS);
    let period = NonZeroU64::new(tick_us).expect("ZoneConfig::validate refuses a zero tick_us");
    let mut writer = match StatusWriter::new(service.writer, service.status_key, period) {
        Ok(writer) => writer,
        Err(error) => return Exit::Open(format!("the status writer's nonce draw: {error:?}")),
    };
    let mut announced = false;
    let mut foreign = false;
    let directory_path = config.directory.clone();
    let facts = status::Run::of(config, std::env::var_os(status::INVOCATION).as_deref());
    let mut zone_loop = ZoneLoop::new(Reconciler::new(client), service.bounds.clone());
    let origin = match loop_us(&mut clock, 0) {
        Ok(origin) => origin,
        Err(exit) => return exit,
    };
    let mut previous: Option<u64> = None;
    let mut admitted: Option<Keyed> = None;
    let (mut left, unkept) = match base::left(&Target {
        zone,
        directory: directory_path.clone(),
        state: service.state.clone(),
        capped: service.capped,
        tick_us,
    }) {
        Ok(left) => (left, None),
        Err(unkept) => (None, Some(unkept)),
    };
    let mut held = left.as_ref().map(|left| left.held.clone());
    let mut below: Option<CapBelowShards> = None;
    if let Some(line) = LAB_LINE {
        cli::report(format_args!("{line}"));
    }
    cli::report(format_args!("{}", service.opening()));
    cli::report(format_args!(
        "store table {:?} at {}: opened, TableId {}, state {}",
        service.table,
        service.dynamodb.host(),
        table_id(instance),
        service.state.display()
    ));
    if let Some(unkept) = unkept {
        cli::report(format_args!("{unkept}"));
    }
    let (last_us, mut unstamped) =
        match status::sealed_stamp(state, service.writer, service.status_key) {
            Ok(last_us) => (Some(last_us), None),
            Err(unstamped) => (None, Some(unstamped)),
        };
    let floor_us = last_us.map_or(0, |last_us| last_us.saturating_add(1));
    let mut stamped_us = 0;
    let mut lifted = false;
    let mut unread = status::Unread::default();
    let mut refused = RefusedReports::default();
    let mut undecoded = UndecodedLookups::default();
    loop {
        if signal::stopping() {
            return Exit::Stopped;
        }
        let now_us = match loop_us(&mut clock, origin) {
            Ok(now_us) => now_us,
            Err(exit) => return exit,
        };
        let _ = marks.take();
        marks.spans();
        if let Some(previous) = previous
            && now_us.saturating_sub(previous) > gap_us
        {
            cli::report(format_args!(
                "tick started {} us after the previous one, more than {LISTING_GAP_TICKS} tick periods ({gap_us} us), \
                 where a previous tick that ran over counts from one tick period before its end, so the zone's \
                 dwells and error runs restart",
                now_us - previous
            ));
        }
        let wall_us = wall();
        let (read_sha256, read) = read_directory(&directory_path, zone);
        let refused_before = (left.as_ref())
            .filter(|left| read.is_ok() && read_sha256.as_deref() == Some(left.sha256.as_str()));
        let (read, keys, rejected) = match read {
            Ok(_) if refused_before.is_some() => (Err(Unreachable), None, None),
            Ok((directory, keys)) => (Ok(directory), Some(keys), None),
            Err(unread) => (Err(Unreachable), None, Some(unread)),
        };
        let version = read.as_ref().ok().map(Directory::version);
        let mut tick = zone_loop.tick(read, sources, now_us);
        if let Some(before) = refused_before {
            before.count(&mut tick.part);
        }
        // The loop admits the directory before reading the stores, so a store read failure still updates `held`
        // with the admitted directory's version and SHA-256.
        let unadmitted = matches!(
            tick.survey.observation().zone,
            Err(Source::Directory | Source::Succession(_))
        );
        if let (false, Some(version), Some(sha256)) = (unadmitted, version, &read_sha256) {
            let sha256 = sha256.clone();
            held = Some(status::Held { version, sha256 });
        }
        let (failed, lost) = (sources.failures.take(), faults());
        let spans = marks.spans();
        let directory_read = match (&rejected, refused_before) {
            (Some(unread), _) => DirectoryRead::failed(unread),
            (None, Some(before)) => DirectoryRead::Left(before.succession.clone()),
            (None, None) => DirectoryRead::observed(&tick.survey.observation().zone),
        };
        if !unadmitted {
            left = None;
        }
        let report_failed = || {
            let number = tick.survey.status().tick;
            if let Some(rejected) = &rejected {
                let shown = directory_path.display();
                cli::report(format_args!(
                    "tick {number}: directory file {shown}: {rejected}"
                ));
            }
            let mut lost = lost.as_ref();
            for failed in &failed {
                match lost.take_if(|_| matches!(failed.source, STORE | REPORTS)) {
                    Some(lost) => cli::report(format_args!(
                        "tick {number}: {failed}; the first call that ended before a complete reply: {:?}",
                        lost.first
                    )),
                    None => cli::report(format_args!("tick {number}: {failed}")),
                }
            }
        };
        let report_refused = || {
            if let DirectoryRead::Succession(refusal) = &directory_read {
                cli::report(format_args!(
                    "tick {}: directory file {}: refused by succession ({refusal:?}) over the directory last admitted, \
                     so the tick read no store record; {SUCCESSION}",
                    tick.survey.status().tick,
                    directory_path.display()
                ));
            }
            if let (DirectoryRead::Left(rule), Some(held)) = (&directory_read, &held) {
                cli::report(format_args!(
                    "tick {}: directory file {}: refused by succession ({rule}) in the run before this one, which held \
                     version {}, so the tick read no store record; {SUCCESSION}",
                    tick.survey.status().tick,
                    directory_path.display(),
                    held.version
                ));
            }
        };
        let fault = (failed.iter().find(|failed| failed.source == STORE))
            .and_then(|failed| failed.fault.as_deref());
        let stamp_us = wall_us.max(floor_us);
        let sealed = writer.seal(std::slice::from_ref(&tick.part), stamp_us, now_us);
        match &sealed {
            Ok(_) => stamped_us = stamped_us.max(stamp_us),
            Err(error) => cli::report(format_args!("the tick's status did not seal: {error:?}")),
        }
        let ended_us = match loop_us(&mut clock, origin) {
            Ok(ended_us) => ended_us,
            Err(exit) if tick.part.store.alarm == StoreAlarm::Clear => {
                report_failed();
                report_refused();
                return exit;
            }
            Err(exit) => {
                report_failed();
                report_refused();
                cli::report(format_args!("the tick's status did not publish: {exit}"));
                return Exit::Withdrawn(tick.part.store.alarm);
            }
        };
        let status = tick.survey.status();
        let runs = unread.count(status);
        let context = status::Context {
            zone: zone.0,
            alarm: tick.part.store.alarm,
            run: &facts,
            read: &directory_read,
            read_sha256: read_sha256.as_deref(),
            held: held.as_ref(),
            now_us,
            ended_us,
            tick_us,
            wall_us,
            classes: &tick.classes,
            unread: runs,
            fault,
        };
        let document = status::document(status, &tick.part, &context);
        let alarm = context.alarm;
        let published = status::publish(state, &document, sealed.as_deref().ok());
        let _ = marks.mark();
        report_failed();
        if let Some(unstamped) = unstamped.take() {
            cli::report(format_args!(
                "{unstamped}, so this run's seals carry the wall clock's reading"
            ));
        }
        if let Some(last_us) = last_us
            && sealed.is_ok()
            && wall_us <= last_us
            && stamped_us == floor_us
            && !std::mem::replace(&mut lifted, true)
        {
            cli::report(format_args!(
                "tick {}: the wall clock reads {wall_us} us, {} us below the last seal stamp this state directory \
                 held at the start ({last_us} us), so each seal carries {floor_us} us until the clock passes it",
                tick.survey.status().tick,
                last_us - wall_us
            ));
        }
        match published {
            Ok(()) => {
                if sealed.is_ok() && !std::mem::replace(&mut announced, true) {
                    let _ = writeln!(std::io::stdout(), "{}", status::schema_line());
                }
                let _ = writeln!(std::io::stdout(), "{}", status::line(status, &context));
            }
            Err(error) if alarm == StoreAlarm::Clear => {
                report_refused();
                return Exit::State(StateError::Io(error));
            }
            Err(error) => cli::report(format_args!("the tick's status did not publish: {error}")),
        }
        report_refused();
        if let (Ok(view), Some(keys)) = (&tick.survey.observation().zone, keys) {
            name_admitted(&mut admitted, &view.directory, keys, &directory_path);
        }
        let warming = tick.survey.status().holds.warm_up;
        if !foreign && warming && tick.survey.observation().records_foreign() == Some(true) {
            foreign = true;
            cli::report(format_args!(
                "tick {}: no live attach entry in store table {:?} names an instance of this zone in directory file \
                 {}, so the loop holds every step",
                tick.survey.status().tick,
                service.table,
                directory_path.display()
            ));
        }
        let cap_below = tick.survey.status().cap_below;
        name_cap(
            &mut below,
            cap_below,
            service.capped,
            tick.survey.status().tick,
        );
        for change in refused.changes(tick.survey.observation()) {
            cli::report(format_args!("tick {}: {change}", tick.survey.status().tick));
        }
        let records = undecoded.changes(tick.survey.observation(), NAMED_MAX);
        if !records.is_empty() {
            cli::report(format_args!(
                "tick {}: {}",
                tick.survey.status().tick,
                Undecoded(&records)
            ));
        }
        if alarm != StoreAlarm::Clear {
            return Exit::Withdrawn(alarm);
        }
        if context.overran() {
            cli::report(format_args!(
                "tick {} took {} us, longer than tick_us ({tick_us} us): instances {} us, volumes {} us, store {} us in \
                 {} reads, watermark {} us in {} raises{}, store calls: {}",
                tick.survey.status().tick,
                context.duration_us(),
                spans.instances_us,
                spans.volumes_us,
                spans.store_us,
                spans.store_reads,
                spans.watermark_us,
                spans.watermark_raises,
                SecondSends(tick.resent),
                spans.store_calls
            ));
        }
        let number = tick.survey.status().tick;
        let observed = tick.survey.observation().id.clone();
        drop((tick, document, sealed));
        let mut done_us = loop_us(&mut clock, origin);
        if let Ok(printed_us) = done_us
            && printed_us.saturating_sub(ended_us) > tick_us
        {
            cli::report(format_args!(
                "tick {number} published and printed its status for {} us, longer than tick_us ({tick_us} us)",
                printed_us.saturating_sub(ended_us)
            ));
            done_us = loop_us(&mut clock, origin);
        }
        let done_us = match done_us {
            Ok(done_us) => done_us,
            Err(exit) => return exit,
        };
        let bound_us = sources.late_us;
        previous = Some(now_us);
        match marks.take() {
            Err(error) => cli::report(format_args!(
                "tick {number}: a reading of the boot clock failed at a mark of the tick's progress ({error}), so \
                 its listings count from its start"
            )),
            Ok(still_us) if still_us > bound_us => cli::report(format_args!(
                "tick {number} made no progress for {still_us} us, longer than two reads' deadlines and one tick \
                 period ({bound_us} us), so its listings count from its start"
            )),
            Ok(_) => {
                zone_loop.ended(&observed, done_us);
                previous = Some(gap_origin(now_us, done_us, tick_us));
            }
        }
        let deadline = zone_loop
            .deadline()
            .unwrap_or(now_us.saturating_add(tick_us));
        match signal::wait_until(origin.saturating_add(deadline), &mut clock) {
            Ok(true) => return Exit::Stopped,
            Ok(false) => {}
            Err(error) => return Exit::Open(format!("the boot clock: {error}")),
        }
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;

/// LAB-SOURCE, held in this file, which alone names the lab cfg: over an exchange that holds one host's report
/// record, a lab build's source answers the record, and the source of every other build answers `Unreachable`
/// and sends no read. A lab build holds the line that names it, in these words, and every other build holds
/// none; the case of the run's first line in the crate's `service` target reads the line on a run's standard
/// error.
#[cfg(test)]
mod lab_source_tests {
    use kestrike::failover::records::{Host, Namespace};
    use kestrike::failover::zone_loop::sources::{ReportSource, Unreachable};
    use kestrike::storage::store::dynamo::{Exchange, Fault};
    use kestrike::storage::store::{Item, Version, Write};

    use super::installed;
    use crate::sources::{Failures, Marks};

    /// An exchange that answers each read with one record and counts its reads into the cell it shares.
    struct Held(std::rc::Rc<std::cell::Cell<u64>>);

    impl Exchange for Held {
        fn get(&mut self, _: &str) -> Result<Option<Item>, Fault> {
            self.0.set(self.0.get() + 1);
            Ok(Some(Item {
                version: Version::FIRST,
                value: b"a host's record".to_vec(),
            }))
        }

        fn write(&mut self, _: &str, _: &Write) -> Result<Version, Fault> {
            Err(Fault::Unsent)
        }

        fn namespace(&self) -> Namespace {
            Namespace::new([7; 16]).unwrap()
        }

        fn request_us(&self) -> Option<u64> {
            None
        }
    }

    #[test]
    fn a_lab_build_alone_installs_the_report_source_that_reads_the_store() {
        let reads = std::rc::Rc::new(std::cell::Cell::new(0));
        let (failures, marks) = (Failures::default(), Marks::new(|| Ok(0)));
        let (mut reports, _exchange) = installed(Held(reads.clone()), &failures, &marks);
        let answers = reports.latest(&[Host::new(7).unwrap()]);
        if cfg!(kestrike_lab) {
            assert_eq!(answers, [Ok(Some(b"a host's record".to_vec()))]);
            assert_eq!(reads.get(), 1);
            let line = "lab build: this binary was compiled under the cfg kestrike_lab and reads the hosts' \
                        report records of the store table as its report source; it stays on the lab host that \
                        built it and is no release artifact";
            assert_eq!(super::LAB_LINE, Some(line));
        } else {
            assert_eq!(answers, [Err(Unreachable)]);
            assert_eq!(reads.get(), 0);
            assert_eq!(super::LAB_LINE, None);
        }
    }
}
