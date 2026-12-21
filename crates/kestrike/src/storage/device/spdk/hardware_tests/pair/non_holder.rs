//! The non-holder's runs: a host that does not hold the volume's reservation attaches its own controller withheld,
//! runs the stage's check and stops it, beside the other host's holder; and, as a run of its own, registers its
//! pair once.
//!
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
//!   its stop, so the scripted layer ends every run detached.
//! - ONE-REGISTRATION: the registration run is a standing attach under the state directory's records, as the
//!   production attach makes it, and then one Register of the pair's key. Its seam admits one Get Features, the
//!   attach's confirmation of the host identifier the library set inside the connect, and one Register; every
//!   other counted kind is barred, an Acquire, a Report, a read and a write among them. It is never part of a
//!   withheld run.
//! - STOPS-BEFORE-IT-JUDGES: each run stops and detaches its controller and only then gives its verdict. A stop
//!   that stays unproven hands what it held back to the caller with the registration, which the caller keeps for
//!   the process's life.

use std::sync::Arc;
use std::time::Duration;

use super::super::super::disk::{BoundClaim, SpdkDisk};
use super::super::super::native::Native;
use super::super::super::withheld::{Handed, Pending, Unproven};
use super::super::{PATIENCE, Unreachable, masks, stop, teardown};
use super::command::awaited;
use super::found::Found;
use super::inputs::{End, Form, Run};
use super::lines::{Recorded, ending, hex, register_fields, status_field};
use super::seam::{self, Counts, Seam};
use super::station::{Console, Station};
use crate::bind::{Host, Mappings, Metadata, OwnerLock};
use crate::native::{ArenaRegistration, Watchdog};
use crate::storage::{
    AcceptedIdentity, CommandTable, Disk, EngineBudget, QuiesceProgress, ReservationCommand,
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
/// [`Unstopped`] where the stop stayed unproven, behind the `stop` line that says so.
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
        Pending::<Seam<N>>::attach(host, lock, &mut registration, config, &inventory, claimed)
            .unwrap_or_else(|error| panic!("the withheld attach refused: {error}"));
    let at = console.ms();
    let attached = attached_fields(pending.acceptance().identity());
    console.say(format!("non-holder attached: at-ms {at} {attached}"));
    registration.map().expect("the registration maps its arena");
    registration
        .verify()
        .expect("the registration verifies its pages");
    pending
        .check(&registration)
        .expect("the stage's check passes over the verified registration");
    let at = console.ms();
    console.say(format!("non-holder checked: at-ms {at}"));
    counted(console);
    let mut converted = Ok(());
    let handed = match form {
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
    if end == End::Kill {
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
    let judged = converted.and_then(|()| seam::tally().judged(Counts::default()));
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
        SpdkDisk::<Seam<N>>::attach(host, lock, metadata, &mut registration, config, limits)
            .unwrap_or_else(|error| panic!("the registration's attach refused: {error}"));
    registration.map().expect("the registration maps its arena");
    registration
        .verify()
        .expect("the registration verifies its pages");
    disk.enable_reservations(&registration)
        .expect("the verified registration enables the reservation commands");
    let own = disk.own();
    let at = console.ms();
    console.say(format!(
        "non-holder attached: at-ms {at} {} host {} key {:#018x}",
        attached_fields(disk.acceptance().identity()),
        hex(&own.exhid.bytes()),
        own.key.encode()
    ));
    let depth = u16::try_from(config.queue_depth).expect("the queue depth fits a table's");
    let mut table = CommandTable::new(disk, arena, depth, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .expect("a table over the attached driver");
    let command = ReservationCommand::Register { new: own.key };
    let registered = match awaited(&mut table, command, 1, &mut *console.clock) {
        Ok((_, awaited)) => match awaited.end {
            Some((status, _)) => {
                let at = console.ms();
                console.say(format!(
                    "non-holder end: n 1 at-ms {at} op register block - status {} end {}",
                    status_field(status),
                    ending(status)
                ));
                match ending(status) {
                    "success" => Ok(()),
                    other => Err(format!("the Register ended in {other}")),
                }
            }
            None => Err("the Register did not end".to_owned()),
        },
        Err(refusal) => Err(format!("the table refused the Register: {refusal:?}")),
    };
    counted(console);
    let mut out = Vec::with_capacity(usize::from(depth));
    let started = (console.clock)();
    loop {
        let progress = table.quiesce(&mut out);
        out.clear();
        if matches!(progress, QuiesceProgress::Quiesced(_)) {
            break;
        }
        assert!(
            (console.clock)().saturating_sub(started) <= PATIENCE,
            "the registration's table stayed unquiesced: {progress:?}"
        );
    }
    let Ok(mut disk) = table.release_idle() else {
        panic!("a quiesced table holds no command");
    };
    stop(&mut disk);
    let at = console.ms();
    console.say(format!("non-holder stop: at-ms {at} {}", stop_fields(true)));
    teardown(registration, disk);
    let at = console.ms();
    console.say(format!("non-holder detached: at-ms {at}"));
    counted(console);
    console.say(format!(
        "non-holder left: host {} key {:#018x} as the Register's end shows; the run acquired nothing, read no \
         Report and wrote nothing to the medium",
        hex(&own.exhid.bytes()),
        own.key.encode()
    ));
    let judged = registered.and_then(|()| seam::tally().judged(REGISTRATION));
    verdict(console, judged)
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
/// which the case writes where they are absent. Every line goes to standard error as it is formed, and the case
/// judges behind the detach.
///
/// The volume is the holder's Multi-Attach io2 volume, attached to this host as well and bound as a disposable
/// test binding; `register` needs the binding's state directory outside `/run`. A withheld run writes nothing to
/// the volume and registers nothing. It attaches under the bound claim of the mapped entry, which the case takes
/// ahead of the environment's initialization, as the owner's stage takes it. The mappings file's format holds no
/// mark of the instance its bind bound, so that claim is refused for an entry read from the file and a withheld
/// run ends there, ahead of every lock and native call, until a bind records a mark. The registration leaves
/// this host's pair registered, holding nothing: the driver binds no command that ends a registration.
#[test]
#[ignore = "needs a disposable Multi-Attach io2 volume attached to this host beside its holder's, which scripts/bind-holders.sh showed no process of this host holds and kestrike-bind then bound under /var/lib, named by KESTRIKE_MAPPINGS, with KESTRIKE_PAIR_RUN naming the run"]
fn the_non_holder_hands_the_library_no_command_its_run_does_not_name() {
    use super::super::super::native::Spdk;
    use super::super::{AbortOnUnwind, CONFIG, arena_on, bound, mapped, recorded};
    use super::inputs;
    use super::station::{limits, on_stderr};
    use crate::bind::Imds;
    use crate::native::DmaPolicy;
    use crate::storage::owner_fixture::TestPlatform;
    let run = inputs::run(std::env::var(inputs::RUN).ok().as_deref())
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    let host = Host::system();
    // Read ahead of the environment's initialization and of every open of the function.
    let function = (mapped().1.nvme).expect("the mappings record a volume");
    let found = Found::read(&host.pci(&function.bdf));
    // Taken ahead of the environment's initialization. An entry read from the mappings file carries no mark.
    let claim = matches!(run, Run::Withheld(..)).then(|| {
        BoundClaim::acquire(&host, &function, None)
            .unwrap_or_else(|error| panic!("the withheld run's bound claim refused: {error}"))
    });
    let (mut lock, env) = bound();
    if run == Run::Register {
        recorded(&mut lock, &host, 1);
    }
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    let registration = ArenaRegistration::register(&env, &arena, policy).unwrap();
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
    let judged = on_stderr(|console| match run {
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
                    // The controller may still write the arena, so the custody is never dropped: the guard
                    // aborts the process on this unwind.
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
    if let Err(why) = judged {
        panic!("{why}");
    }
}
