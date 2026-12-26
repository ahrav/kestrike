//! The non-holder's runs: a host that does not hold the volume's reservation attaches its own controller withheld,
//! runs the stage's check and stops it, beside the other host's holder; and, as a run of its own, registers its
//! pair once.
//!
//! - CLAIMS-BEFORE-IT-READS: ahead of the environment's initialization a withheld run takes the bound claim of its
//!   device entry and reads the function, its configuration space and its registers, only behind that claim, so a
//!   function the claim refuses is never read. The registration run reads where the host shows the recorded PCI
//!   pair at the address. Either run reads only a function whose recorded kind and pair are a reservation
//!   device's in the identity table: the mappings file's format admits any pair, and the registers the read loads
//!   are an NVMe controller's. Behind the owner lock, the entry both were taken for is held to the lock's.
//! - NO-COMMAND-OF-ITS-OWN: a withheld run's driver stands on the counting seam with every counted kind barred:
//!   reservation commands, a Report among them, reads, writes, Set Features, Get Features and Get Log Page. A call
//!   of one would be refused ahead of the library and counted, and the run's verdict holds every count to zero.
//!   The run installs nothing, and its handle offers no command.
//! - FORMS: the pending form holds the handle as the owner's stage holds it and stops it as `Handed::Pending`. It
//!   makes no driver, so it reads neither the driver's witness nor its controller event, and says so. The driver
//!   form makes the driver by the conversion that stands for tests alone, prints the native calls counted on both
//!   sides of the conversion, the witness and the controller event, and stops the driver as `Handed::Driver`,
//!   which the stop treats as it treats a pending handle. A conversion that made a native call fails the run.
//! - WAITS-FOR-A-KILL: a kill run prints, behind its check, that the controller is attached and the process waits,
//!   and then waits. On a device the wait never returns. Over a scripted layer it returns, and the run goes on to
//!   its stop, so the scripted layer ends every run detached. A kill run whose verdict already failed at the
//!   wait, by a counted command or a conversion that made a native call, does not wait: it stops, detaches and
//!   fails, so no `waiting` line asks for a kill of a run that has already failed.
//! - ONE-REGISTRATION: the registration run is a standing attach under the state directory's records, as the
//!   production attach makes it, and then one Register of the pair's key. Its seam admits one Get Features, the
//!   attach's confirmation of the host identifier the library set inside the connect, and one Register; every
//!   other counted kind is barred, an Acquire, a Report, a read and a write among them. It is never part of a
//!   withheld run.
//! - STOPS-BEFORE-IT-JUDGES: each run stops and detaches its controller and only then gives its verdict. A stop
//!   that stays unproven says so, and the run then waits as a kill run waits, with the controller and the
//!   registration it holds: the controller may still write the arena, so the process keeps both until it is
//!   ended from outside. On a host with no IOMMU nothing bounds that controller's writes once the process has
//!   ended, so there the waiting process is not killed: the host is contained first, and the `held` line says so.
//!   Only where that wait returns, as a scripted one does, does the run hand both back to its caller.

use std::sync::Arc;
use std::time::Duration;

use super::super::super::checks::{IdentityPart, recorded_identity};
use super::super::super::disk::{BoundClaim, SpdkAttachError, SpdkDisk};
use super::super::super::native::Native;
use super::super::super::withheld::{Handed, Pending, Unproven};
use super::super::cell::tools::hex;
use super::super::{PATIENCE, Unreachable, masks, stop, teardown};
use super::command::{Untabled, awaited, tabled};
use super::found::Found;
use super::inputs::{End, Form, Run};
use super::lines::{Recorded, ending, register_fields, status_field};
use super::seam::{self, Counts, Seam};
use super::station::{Console, Station};
use crate::bind::{Host, InstanceMark, Mappings, Metadata, NvmeBinding, OwnerLock};
use crate::failover::admission::AdmissionError;
use crate::native::{ArenaRegistration, DmaPolicy, Watchdog};
use crate::storage::device::{Exclusion, exclusion};
use crate::storage::{
    AcceptedIdentity, DeviceStatus, Disk, QuiesceProgress, ReservationCommand, Terminal,
};

/// A withheld run whose stop stayed unproven: what the stop handed back, and the registration that leased the
/// controller. The controller may still write the arena, so the caller keeps both, and the arena, for the
/// process's life.
pub(super) struct Unstopped<'a, 'l, N: Native> {
    pub(super) held: Unproven<'a, 'l, Seam<N>>,
    pub(super) registration: ArenaRegistration<'a>,
}

/// The lines every run opens with, ahead of its attach: the run with the wall clock, the bound entry, `found`, what
/// sysfs showed of the function ahead of the environment's initialization, and the line that names the library's
/// own read as unseen. Returns the inventory.
fn opened(run: Run, found: &Found, lock: &OwnerLock, console: &mut Console<'_>) -> Mappings {
    let unix_ms = console.unix_ms;
    console.say(format!("non-holder run: {} unix-ms {unix_ms}", run.word()));
    let inventory = lock
        .mappings()
        .expect("the owner lock's mappings file reads");
    let entry = (inventory.nvme.as_ref()).expect("the mappings record a volume");
    console.say(format!(
        "non-holder identity: instance {} boot {} volume {} address {} kind {:?} pci {:04x}:{:04x}",
        inventory.instance,
        inventory.boot,
        entry.volume,
        entry.bdf,
        entry.kind,
        entry.pci.0,
        entry.pci.1
    ));
    let masks = masks();
    console.say(format!("non-holder found: {}", found.fields(masks)));
    let ahead = match found.enabled(masks.0) {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unread",
    };
    console.say(format!(
        "non-holder library: enabled-ahead {ahead}; what the library read of the controller at its connect, and \
         whether it took the disable, are unseen: the pinned install compiles the library's debug lines out"
    ));
    inventory
}

/// The fields of an `attached` line: the accepted serial, namespace and model, and the controller ID of the
/// Identify data the driver read through the seam.
fn attached_fields(identity: &AcceptedIdentity) -> String {
    let controller = (seam::tally().controller).map_or("-".to_owned(), |id| format!("{id:#06x}"));
    format!(
        "serial {} namespace {} controller {controller} model {}",
        identity.serial, identity.nsid, identity.model
    )
}

/// Prints the seam's counts as they stand.
fn counted(console: &mut Console<'_>) {
    let (at, fields) = (console.ms(), seam::tally().fields());
    console.say(format!("non-holder counts: at-ms {at} {fields}"));
}

/// The fields of a `stop` line behind `proven`: the last CC and CSTS words the stop read through the seam, and
/// how many register reads it made.
fn stop_fields(proven: bool) -> String {
    let read = seam::tally()
        .registers
        .map_or("unread".to_owned(), |registers| {
            format!(
                "{} reads {}",
                register_fields(registers.cc, registers.csts),
                registers.reads
            )
        });
    format!("proven {} {read}", u8::from(proven))
}

/// Prints the verdict and passes it on.
fn verdict(console: &mut Console<'_>, judged: Result<(), String>) -> Result<(), String> {
    let word = match &judged {
        Ok(()) => "passed".to_owned(),
        Err(why) => format!("failed: {why}"),
    };
    console.say(format!("non-holder verdict: {word}"));
    judged
}

/// A withheld run over `station` (NO-COMMAND-OF-ITS-OWN, FORMS): the opening lines with `found`, which the caller
/// read ahead of the environment's initialization, the withheld attach under `claim`, the bound claim of the
/// inventory's device entry, which the caller took ahead of that initialization as well, the registration's map
/// and verify, the stage's check, then under `End::Kill` the wait `park` (WAITS-FOR-A-KILL), the stop within
/// `patience`, the registration's undo and the detach. `Ok` carries the verdict behind the detach
/// (STOPS-BEFORE-IT-JUDGES): every counted kind at zero, nothing refused at the seam, and no native call across
/// the driver form's conversion.
///
/// # Errors
///
/// [`Unstopped`] where the stop stayed unproven and the wait behind it returned: behind the `stop` line that
/// says so, the `held` line and `park`, which on a device does not return.
///
/// # Panics
///
/// Where the attach refuses, the registration does not map, verify or undo, the check refuses, or the stopped
/// controller's detach is refused. A caller on a device aborts on such an unwind.
pub(super) fn withheld<'a, 'l, N: Native>(
    station: Station<'_, 'a, 'l>,
    found: &Found,
    claim: BoundClaim,
    (form, end): (Form, End),
    patience: Duration,
    console: &mut Console<'_>,
    park: &mut dyn FnMut(),
) -> Result<Result<(), String>, Box<Unstopped<'a, 'l, N>>> {
    let Station {
        host,
        lock,
        mut registration,
        config,
        limits,
        ..
    } = station;
    seam::open(Counts::default());
    let inventory = opened(Run::Withheld(form, end), found, lock, console);
    let claimed = (limits, claim);
    let mut pending =
        super::super::super::connect::attach_or_hold(&mut registration, |registration| {
            Pending::<Seam<N>>::attach(host, lock, registration, config, &inventory, claimed)
        })
        .unwrap_or_else(|error| panic!("the withheld attach refused: {error}"));
    let at = console.ms();
    let attached = attached_fields(pending.acceptance().identity());
    console.say(format!("non-holder attached: at-ms {at} {attached}"));
    let checked = (registration.map())
        .and_then(|()| registration.verify().map(drop))
        .map_err(|error| format!("the registration did not map and verify: {error:?}"))
        .and_then(|()| {
            let checked = pending.check(&registration);
            checked.map_err(|refusal| format!("the stage's check refused: {refusal:?}"))
        });
    if checked.is_ok() {
        let at = console.ms();
        console.say(format!("non-holder checked: at-ms {at}"));
    }
    counted(console);
    let mut converted = Ok(());
    let handed = match form {
        _ if checked.is_err() => Handed::Pending(pending),
        Form::Pending => {
            console.say(
                "non-holder unread: this form makes no driver, so it reads neither the witness nor the \
                 controller event"
                    .to_owned(),
            );
            Handed::Pending(pending)
        }
        Form::Driver => {
            let before = seam::tally().calls;
            let mut disk = pending.into_disk();
            let after = seam::tally().calls;
            console.say(format!(
                "non-holder driver: made by the test-only conversion, native calls before {before} after {after}"
            ));
            if after != before {
                converted = Err(format!(
                    "the conversion made {} native calls",
                    after - before
                ));
            }
            let witness = disk.witness();
            console.say(format!(
                "non-holder witness: accepted {} staged {} certified {} strays {} leased {} stop {}",
                witness.accepted,
                witness.staged,
                witness.certified,
                witness.strays,
                u8::from(witness.leased),
                witness.stop.map_or("none".to_owned(), |report| {
                    register_fields(report.cc, report.csts)
                })
            ));
            let gone = disk.lost();
            let recorded = Recorded::of(&mut disk, gone).fields();
            console.say(format!("non-holder event: {recorded}"));
            Handed::Driver(disk)
        }
    };
    // A kill run waits only where its verdict still stands at the wait: one that already handed the seam a counted
    // command, or whose conversion made a native call, goes on to its stop and fails behind its detach.
    let clean =
        checked.is_ok() && converted.is_ok() && seam::tally().judged(Counts::default()).is_ok();
    if end == End::Kill && clean {
        let (at, pid) = (console.ms(), std::process::id());
        console.say(format!(
            "non-holder waiting: at-ms {at} pid {pid} attached behind the check; kill this process"
        ));
        park();
    }
    let mut stopped = match handed.stop(patience) {
        Ok(stopped) => stopped,
        Err(held) => {
            let at = console.ms();
            console.say(format!(
                "non-holder stop: at-ms {at} {} cause: {}",
                stop_fields(false),
                held.cause
            ));
            counted(console);
            // The controller may still write the arena, so the process keeps what it holds and waits: its end
            // here would give that memory back under a controller whose stop is unproven. A stop run registers
            // its arena on a host with no IOMMU as well, where the process's end bounds no write of the
            // controller, so the line names the host's containment ahead of any kill.
            let (at, pid) = (console.ms(), std::process::id());
            console.say(format!(
                "non-holder held: at-ms {at} pid {pid} the stop stayed unproven; this process keeps the controller \
                 and its memory and waits; on a host with no IOMMU do not kill it: contain the host first"
            ));
            park();
            return Err(Box::new(Unstopped { held, registration }));
        }
    };
    let at = console.ms();
    console.say(format!("non-holder stop: at-ms {at} {}", stop_fields(true)));
    let proof = stopped.proof().expect("a proven stop holds its proof");
    registration
        .device_stopped(proof)
        .expect("the registration takes its controller's stop proof");
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable))
        .expect("a watchdog for the registration's undo");
    let undone = registration
        .unregister(&watchdog)
        .expect("the registration undoes behind the proven stop");
    assert!(
        stopped.detach(&undone).is_ok(),
        "the stopped controller detaches against its registration's undo"
    );
    let at = console.ms();
    console.say(format!("non-holder detached: at-ms {at}"));
    counted(console);
    let judged = (checked.and(converted)).and_then(|()| seam::tally().judged(Counts::default()));
    Ok(verdict(console, judged))
}

/// The calls of each counted kind the registration's road hands the native layer: the attach's one Get Features
/// and the one Register.
pub(super) const REGISTRATION: Counts = Counts {
    register: 1,
    report: 0,
    acquire: 0,
    read: 0,
    write: 0,
    set_features: 0,
    get_features: 1,
    log_page: 0,
};

/// The registration run over `station` (ONE-REGISTRATION): the opening lines with `found`, the production attach
/// under the state directory's records, which `metadata` confirms, the registration's map and verify, one
/// Register of the pair's key through a command table, then the driver's proven stop, the registration's undo and
/// the detach. The verdict comes back behind the detach (STOPS-BEFORE-IT-JUDGES): the Register ended in a success
/// status, and the seam counted exactly [`REGISTRATION`] with nothing refused.
///
/// # Panics
///
/// Where the attach refuses, the registration does not map or verify, the table stays unquiesced, or the stop or
/// the teardown fails. A caller on a device aborts on such an unwind.
pub(super) fn register<N: Native>(
    station: Station<'_, '_, '_>,
    found: &Found,
    metadata: &dyn Metadata,
    console: &mut Console<'_>,
) -> Result<(), String> {
    let Station {
        host,
        lock,
        arena,
        mut registration,
        config,
        limits,
    } = station;
    seam::open(REGISTRATION);
    opened(Run::Register, found, lock, console);
    let mut disk =
        super::super::super::connect::attach_or_hold(&mut registration, |registration| {
            SpdkDisk::<Seam<N>>::attach(host, lock, metadata, registration, config, limits)
        })
        .unwrap_or_else(|error| panic!("the registration's attach refused: {error}"));
    if let Err(unready) = super::super::super::connect::ready(&mut registration, &mut disk) {
        // If `stop` cannot prove the controller disabled within `PATIENCE`, it parks with the registration live.
        let stop = super::super::super::connect::stop(disk, registration, PATIENCE).map(drop);
        panic!("the registration's driver did not turn ready: {unready:?}; its stop: {stop:?}");
    }
    let own = disk.own();
    let at = console.ms();
    console.say(format!(
        "non-holder attached: at-ms {at} {} host {} key {:#018x}",
        attached_fields(disk.acceptance().identity()),
        hex(&own.exhid.bytes()),
        own.key.encode()
    ));
    let mut table = match tabled(disk, arena) {
        Ok(table) => table,
        Err(refused) => {
            let Untabled { error, disk } = *refused;
            // The driver came back with the refusal, attached: it stops and detaches before the run fails.
            released(registration, disk, console);
            let refused = format!("the command table refused the attached driver: {error:?}");
            return verdict(console, Err(refused));
        }
    };
    let depth = table.report().depth;
    let command = ReservationCommand::Register { new: own.key };
    // The Register's token where its wait ended ahead of its terminal, which the stop's polls then deliver.
    let mut late = None;
    let registered = match awaited(&mut table, command, 1, &mut *console.clock) {
        Ok((token, awaited)) => match awaited.end {
            Some((status, _)) => {
                let at = console.ms();
                console.say(register_end(at, Some(status)));
                match ending(status) {
                    "success" => Ok(()),
                    other => Err(format!("the Register ended in {other}")),
                }
            }
            None => {
                late = awaited.pending.then_some(token);
                Err("the Register did not end".to_owned())
            }
        },
        Err(refusal) => Err(format!("the table refused the Register: {refusal:?}")),
    };
    counted(console);
    let mut out = Vec::with_capacity(usize::from(depth));
    let started = (console.clock)();
    loop {
        let progress = table.quiesce(&mut out);
        for terminal in out.drain(..) {
            if let Terminal::Reservation { token, status, .. } = terminal
                && late == Some(token)
            {
                let at = console.ms();
                console.say(register_end(at, status));
            }
        }
        if matches!(progress, QuiesceProgress::Quiesced(_)) {
            break;
        }
        if (console.clock)().saturating_sub(started) > PATIENCE {
            // The controller may write the buffer of a command the table still owns, so the thread parks with
            // the table and the registration live.
            super::super::super::connect::hold(&format!(
                "the registration's table stayed unquiesced: {progress:?}"
            ));
        }
    }
    let Ok(disk) = table.release_idle() else {
        panic!("a quiesced table holds no command");
    };
    released(registration, disk, console);
    console.say(format!(
        "non-holder left: host {} key {:#018x} as the Register's end shows; the run acquired nothing, read no \
         Report and wrote nothing to the medium",
        hex(&own.exhid.bytes()),
        own.key.encode()
    ));
    let judged = registered.and_then(|()| seam::tally().judged(REGISTRATION));
    verdict(console, judged)
}

/// The end of the registration's driver: its proven stop, the registration's undo and the detach, each with its
/// line, and the seam's counts behind them.
fn released<N: Native>(
    registration: ArenaRegistration<'_>,
    mut disk: SpdkDisk<'_, Seam<N>>,
    console: &mut Console<'_>,
) {
    stop(&mut disk);
    let at = console.ms();
    console.say(format!("non-holder stop: at-ms {at} {}", stop_fields(true)));
    teardown(registration, disk);
    let at = console.ms();
    console.say(format!("non-holder detached: at-ms {at}"));
    counted(console);
}

/// The line of the registration's one Register at its end: its raw status and the word it ended under, or
/// `stopped` for a Register the stop ended with no status.
fn register_end(at: u128, status: Option<DeviceStatus>) -> String {
    let (field, word) = status.map_or(("none".to_owned(), "stopped"), |status| {
        (status_field(status), ending(status))
    });
    format!("non-holder end: n 1 at-ms {at} op register block - status {field} end {word}")
}

/// What a run takes of the bound function ahead of the environment's initialization (CLAIMS-BEFORE-IT-READS): a
/// withheld run's bound claim of `function` under `mark`, the mark its entry's bind recorded, and then what sysfs
/// shows of the function. The registration run claims nothing, as the standing attach it makes claims nothing
/// ahead of its environment, and reads only where the host shows the recorded PCI pair at the address. Either run
/// reads only where the recorded kind and pair have a row of the identity table whose ownership mechanism is NVMe
/// reservations. An attach holds its entry to that row ahead of its connect, and the withheld attach holds the
/// mechanism there as well; the registration's standing attach would connect to a single-reach entry and fail
/// behind it.
///
/// # Errors
///
/// The claim's refusal for a withheld run, and `Identity(IdentityPart::Pci)` with the pair the host read, or
/// none, for a registration run whose function does not show the recorded pair. Then, for either run, the
/// identity table's refusal of the recorded entry as `Identity`, and `Authority(AdmissionError::Binding)` for an
/// entry whose ownership mechanism is not NVMe reservations. Each leaves the function's configuration space and
/// its registers unread.
pub(super) fn ahead(
    host: &Host,
    function: &NvmeBinding,
    run: Run,
    mark: Option<InstanceMark>,
) -> Result<(Option<BoundClaim>, Found), SpdkAttachError> {
    let claim = match run {
        Run::Withheld(..) => Some(BoundClaim::acquire(host, function, mark)?),
        Run::Register => {
            let live = host.pci_id(&function.bdf);
            if live != Some(function.pci) {
                return Err(SpdkAttachError::Identity(IdentityPart::Pci { read: live }));
            }
            None
        }
    };
    recorded_identity(function).map_err(SpdkAttachError::Identity)?;
    if exclusion(function.kind.name(), function.pci) != Some(Exclusion::Reservations) {
        return Err(SpdkAttachError::Authority(AdmissionError::Binding));
    }
    Ok((claim, Found::read(&host.pci(&function.bdf))))
}

/// The DMA policy a run registers its arena under. A kill run's process dies with its controller enabled, and in
/// no-IOMMU mode neither that death nor a later controller reset proves its DMA stopped, so a kill run registers
/// only under an IOMMU, as the warm cycle's process-kill rig does: on a no-IOMMU host its registration refuses
/// before any controller is enabled. Every other run stops its controller before its process ends, and keeps the
/// no-IOMMU posture of the other volume cases.
pub(super) fn dma(run: Run) -> DmaPolicy {
    DmaPolicy {
        allow_no_iommu: !matches!(run, Run::Withheld(_, End::Kill)),
    }
}

fn parked() {
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// The non-holder's side of the observation on a pair of hosts, on the bound volume: the one run
/// `KESTRIKE_PAIR_RUN` names. `pending-stop` and `driver-stop` are [`withheld`] in its two forms; `pending-kill`
/// and `driver-kill` are the same with the wait for a kill behind the check, which on a device never returns;
/// `register` is [`register`], behind the state directory's records for the second attach entry of the volume,
/// which the case writes where they are absent and refuses where they are another entry's. Every line goes to
/// standard error as it is formed, and the case judges behind the detach, where a line whose write failed fails
/// it as well. A stop that stays unproven gives no verdict: the case then waits with its controller, as a kill
/// run waits, and on a host with no IOMMU that process is not killed before the host is contained.
///
/// The volume is the holder's Multi-Attach io2 volume, attached to this host as well and bound as a disposable
/// test binding; `register` needs the binding's state directory outside `/run`. A withheld run writes nothing to
/// the volume and registers nothing. It attaches under the bound claim of the mapped entry, which the case takes
/// ahead of the environment's initialization and of its read of the function ([`ahead`]), as the owner's stage
/// takes it. The mappings file's format holds no
/// mark of the instance its bind bound, so that claim is refused for an entry read from the file and a withheld
/// run ends there, ahead of every lock and native call, until a bind records a mark. The registration leaves
/// this host's pair registered, holding nothing: the driver binds no command that ends a registration.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume shared with the holder's host, and KESTRIKE_MAPPINGS and KESTRIKE_PAIR_RUN of the module documentation"]
fn the_non_holder_hands_the_library_no_command_its_run_does_not_name() {
    use super::super::super::native::Spdk;
    use super::super::{
        AbortOnUnwind, CONFIG, arena_on, bound, held_to_entry, locked_as_read, mapped, recorded,
    };
    use super::inputs;
    use super::station::{Started, limits, on_stderr};
    use crate::bind::Imds;
    use crate::storage::owner_fixture::TestPlatform;
    let run = inputs::run(std::env::var(inputs::RUN).ok().as_deref())
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    // Read ahead of the environment's initialization, so the lines' times count from ahead of it.
    let started = Started::now();
    let host = Host::system();
    let read = mapped().1;
    let function = (read.nvme.clone()).expect("the mappings record a volume");
    // Ahead of the environment's initialization and of every open of the function: a withheld run's bound claim
    // and, only behind it, the read of the function. An entry read from the mappings file carries no mark.
    let (claim, found) = ahead(&host, &function, run, None)
        .unwrap_or_else(|error| panic!("the run refused ahead of its environment: {error}"));
    let (mut lock, env) = bound();
    // The claim and `found` are of the entry the owner lock holds: mappings that changed between this case's
    // read and the lock's end the case here, ahead of every attach.
    locked_as_read(&lock, &read).unwrap_or_else(|why| panic!("{why}"));
    if run == Run::Register {
        recorded(&mut lock, &host, &Imds::connect(60).unwrap(), 1);
        held_to_entry(&lock, 1).unwrap_or_else(|why| panic!("{why}"));
    }
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let registration = ArenaRegistration::register(&env, &arena, dma(run)).unwrap();
    // Declared behind the registration, so an unwind aborts before the arena unmaps under a controller that may
    // still be attached.
    let guard = AbortOnUnwind;
    let station = Station {
        host: &host,
        lock: &lock,
        arena: &arena,
        registration,
        config: CONFIG,
        limits: limits(),
    };
    let (judged, dropped) = on_stderr(&started, |console| match run {
        Run::Register => {
            let metadata = Imds::connect(60).unwrap();
            register::<Spdk>(station, &found, &metadata, console)
        }
        Run::Withheld(form, end) => {
            let run = (form, end);
            let claim = claim.expect("a withheld run took its bound claim");
            match withheld::<Spdk>(station, &found, claim, run, PATIENCE, console, &mut parked) {
                Ok(judged) => judged,
                Err(unstopped) => {
                    // Reached only where the wait behind an unproven stop returned, which on a device it does
                    // not. The controller may still write the arena, so the custody is never dropped: the
                    // guard aborts the process on this unwind.
                    std::mem::forget(unstopped);
                    panic!("the withheld attach's stop stayed unproven");
                }
            }
        }
    });
    drop(guard);
    let watchdog = Watchdog::arm(Duration::from_secs(30), Arc::new(Unreachable)).unwrap();
    env.finish(&watchdog).unwrap();
    assert!(matches!(
        arena.release(),
        Ok(crate::storage::Released::Complete)
    ));
    // The verdict first: where lines were dropped, its panic is the one place that says why the run failed.
    if let Err(why) = judged {
        panic!("{why}");
    }
    assert_eq!(
        dropped, 0,
        "lines of the run were not written to standard error"
    );
}
