//! The cases on the bound volume. Each first refuses a start that is not alone in its process on one test
//! thread, with nothing attached. It then attaches its drivers, runs the trials of its form through the steps of
//! `session` and `issue`, writes its record's end and its `RESULT`, ends every driver through the shared proven
//! stop, and only then reports its status. Behind each trial the issuer records, it hands the holder its word,
//! and fences no further trial behind a word it did not hand. The holder's loop starts a trial behind its
//! first only behind that word, and goes on to its stop behind its last only behind
//! that word or the end of its look for it; a last trial that ends the run early is followed by no look, and
//! the loop then goes on to the stop no sooner than the window and five seconds behind that trial's meeting,
//! or at once where the trial holds none. The holder quiesces its table
//! through `session` ahead of its record's
//! end, so that its last trial holds each terminal the stop returns; a quiesce that stays unproven within the
//! stop's patience parks the holder behind its `RESULT`, with the table, its buffers and its registration held.
//! A bring-up that fails starts no trial: an attach that failed and kept its controller parks, a driver that had
//! attached goes through the shared proven stop, and the side then ends its record with no trial and fails.
//! Where that stop failed behind its proven disable, the side fails under an abort guard: the controller is
//! disabled, proven so, and may still be attached with the arena registered, so nothing of the case runs on
//! behind it.
//! `restart_form` holds the restart's form.
//! `own_key` holds the own key's form.
//! Both of those attach under the pair of the local record, which each takes at its start through
//! [`recorded_pair`] and from nowhere else. Each takes its owner lock, runs that check under the lock and starts
//! its environment only behind what the check admitted ([`start_behind`]): a record that the owner lock's
//! restart admission does not pair with the host's present mappings ends the case there, with no environment
//! started, ahead of its side's record and of any attach. The check hands the case what it admitted
//! ([`Recorded`]), and the case attaches under the pair of that. The restart's case enrolls the admitted record
//! in its successor's fixture inside the same check, so a pair that fixture cannot enroll ends the case there
//! too, ahead of the earlier incarnation's first write.

use std::time::{Duration, Instant};

use super::super::super::connect;
use super::super::super::disk::{SpdkConfig, SpdkDisk};
use super::super::super::native::Native;
use super::super::{
    AbortOnUnwind, CONFIG, Refused, Unready, arena_on, attach_as, bound, diagnose, stop_released,
};
use super::issue::issuing;
use super::pace::Wall;
use super::record::standard_output;
use super::reserve::Steps;
use super::session::{Inputs, Side, holding, limits, pair, settle};
use super::stamp::Form;
use crate::bind::{Host, NvmeBinding, OwnerLock};
use crate::failover::evidence::Pair;
use crate::failover::record::LocalRecord;
use crate::failover::restart::LocalSource;
use crate::native::{ArenaRegistration, DmaPolicy, Environment, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CommandTable, Disk, ReservationLimits};

mod own_key;
mod restart_form;

pub(super) use own_key::own_key;
pub(super) use restart_form::{
    Incarnations, Restart, Written, ended, last_stop, restart, tapped, trials,
};

/// The stamped writes a writer keeps in flight, where its region and its attach grant as many.
const DEPTH: u32 = 64;
const POLICY: DmaPolicy = DmaPolicy {
    allow_no_iommu: true,
};
/// The patience of every proven stop of a case: the holder's quiesce and the stop of its driver share one, and
/// the record's lines between the two are charged to neither.
const STOP: Duration = Duration::from_secs(30);

/// The side's inputs from its `KESTRIKE_FENCE_` variables.
///
/// # Panics
///
/// With the refusal of [`Inputs::read`], which names the variable.
fn inputs() -> Inputs {
    let read = Inputs::read(|name| std::env::var_os(name));
    read.unwrap_or_else(|refusal| panic!("{refusal}"))
}

/// Opens the side `name` of `form` under `own` on this host, with its lines on a duplicate of descriptor 1
/// that the side's record holds. The case opens its side ahead of its attach, so a descriptor 1 that cannot be
/// duplicated ends the case with nothing attached. The boot identifier of the record's header is read as the
/// attach reads it (`Host::shown_instance_and_boot`), so a mount over an identifier ends the case here too.
///
/// # Panics
///
/// When the host's boot identifier does not read or a mount covers it, when descriptor 1 cannot be duplicated,
/// or as [`inputs`] and [`Side::open`] do.
fn open<'p>(
    (form, name): (Form, &str),
    (own, limits): (Pair, ReservationLimits),
    pace: &'p Wall,
    pairs: &[(&str, Pair)],
) -> Side<'p> {
    let boot = Host::system().shown_instance_and_boot();
    let (_, boot) = boot.expect("the host's instance and boot identifier read");
    let steps = Steps::new(own, limits, pace);
    let lines = standard_output().expect("the side duplicates descriptor 1 ahead of its attach");
    let lines = Box::new(lines);
    Side::open((form, name), inputs(), steps, (&boot, pairs), lines)
}

/// The start of a case that attaches under the recorded pair, behind its owner lock: `check`, and only behind
/// what it admits, `start`, which starts the case's environment. The case hands in its check of the local
/// record and the environment's start as two steps, so the order of the two is this function's alone, and a
/// stand-in for the start shows without a device that a refused record starts nothing.
///
/// # Errors
///
/// The refusal of `check`, with `start` not called.
pub(super) fn start_behind<A, E>(
    check: impl FnOnce() -> Result<A, String>,
    start: impl FnOnce() -> E,
) -> Result<(A, E), String> {
    let admitted = check()?;
    Ok((admitted, start()))
}

/// What the check of a case that attaches under the recorded pair admitted: the local record as the check read
/// it, and the device entry of the locked mappings file that the owner lock's restart admission paired it
/// with. The case attaches under [`Recorded::pair`], and the restart's case builds its successor's fixture from
/// [`Recorded::record`], so neither the pair a case attaches under nor that fixture stands apart from the
/// record the check admitted.
pub(super) struct Recorded {
    record: LocalRecord,
    mapped: NvmeBinding,
}

impl Recorded {
    /// The pair of the admitted record.
    pub(super) fn pair(&self) -> Pair {
        self.record.pair()
    }

    /// The admitted record.
    pub(super) fn record(&self) -> &LocalRecord {
        &self.record
    }

    /// The device entry the admission paired the record with.
    pub(super) fn mapped(&self) -> &NvmeBinding {
        &self.mapped
    }
}

/// What a case attaches under where it attaches under the recorded pair: the local record that a production
/// attach wrote, with its pair, taken only from the authority that the owner lock's restart admission gives for
/// that record, and returned with the device entry of that authority. The admission holds the record, under the
/// same `lock`, against the instance and boot `host`
/// shows and against the locked mappings file, and neither connects nor runs a restart. The own key's case and
/// the restart's case each call this once, at their start, through [`start_behind`] and so ahead of their
/// environment, of their side's record and of their bring-up,
/// and attach under no other pair: the restart's earlier incarnations attach under the pair their side holds.
///
/// # Errors
///
/// In words, with nothing attached: a local record that does not read; a mappings file that does not read; and
/// a record the admission refuses, since the host shows no instance and boot, the file names another instance
/// or boot, the record names another instance, or the file holds no device entry of the record's volume.
pub(super) fn recorded_pair(lock: &OwnerLock, host: &Host) -> Result<Recorded, String> {
    let record = lock.local().map_err(|unread| {
        format!("the local record does not read: {unread:?}; nothing is attached")
    })?;
    match lock.restart_authority(host, record) {
        Ok(Ok(authority)) => {
            let mapped = authority.mapped().clone();
            let record = authority.into_record();
            Ok(Recorded { record, mapped })
        }
        Ok(Err(refused)) => Err(format!(
            "the host's mappings do not admit the local record: {refused:?}; nothing is attached"
        )),
        Err(unread) => Err(format!(
            "the owner lock's mappings file does not read: {unread:?}; nothing is attached"
        )),
    }
}

/// A writer's driver under `own`, in a table as deep as the attach grants up to [`DEPTH`] writes beside the
/// reservation commands, and the count of writes the table keeps in flight.
///
/// # Errors
///
/// The step of the bring-up that failed: the registration, the attach, a step of the readiness behind
/// it, or the table. No controller of this bring-up is then attached with its disable unproven: an attach that
/// failed and kept its controller parks, and a driver that had attached went through the shared proven stop
/// within [`STOP`], which parks where the disable stays unproven. Where that stop failed behind its proven
/// disable, the failure is of that kind, and the case ends on it under an abort guard ([`Unready::end`]).
fn writing<'a, 'l>(
    (lock, env, arena): (
        &'l OwnerLock,
        &'a Environment,
        &'a BufferArena<TestPlatform>,
    ),
    (own, limits): (Pair, ReservationLimits),
) -> Result<(ArenaRegistration<'a>, CommandTable<'a, SpdkDisk<'l>>, usize), Unready> {
    let config = SpdkConfig {
        queue_depth: DEPTH.saturating_add(limits.commands()),
        ..CONFIG
    };
    let refused = Refused::Stops(STOP);
    let (registration, disk) =
        attach_as(lock, env, arena, (config, POLICY), (own, limits), refused)?;
    let granted = disk.geometry().queue_depth.min(config.queue_depth);
    tabled(
        (registration, disk),
        arena,
        (granted, limits.commands()),
        refused,
    )
}

/// The table of a writer's attached driver, `granted` commands deep, and the count of writes it keeps in flight
/// beside the `commands` the reservation steps take.
///
/// # Errors
///
/// Behind the stop of `refused`: the table's own refusal, whose driver the table hands back. A grant
/// that leaves no write beside the reservation commands is such a refusal, so no writer starts over it.
pub(super) fn tabled<'a, 'l, N: Native>(
    held: (ArenaRegistration<'a>, SpdkDisk<'l, N>),
    arena: &'a BufferArena<TestPlatform>,
    (granted, commands): (u32, u32),
    refused: Refused,
) -> Result<
    (
        ArenaRegistration<'a>,
        CommandTable<'a, SpdkDisk<'l, N>>,
        usize,
    ),
    Unready,
> {
    let depth = u16::try_from(granted).unwrap_or(u16::MAX);
    let in_flight = usize::from(depth).saturating_sub(commands as usize);
    let (registration, table) = super::super::tabled(held, arena, depth, refused)?;
    Ok((registration, table, in_flight))
}

/// Finishes the environment behind the case's last proven stop, under `watchdog`, and fails the case unless
/// its side ended clean. The holder's and the issuer's case hand in the watchdog their one stop returned armed,
/// whose deadline covers the environment's finish as the stop states: the finish then runs under the teardown's
/// own watchdog, which parks where it expires, and under no second one armed behind it. The finish's result is
/// kept, with the abort guard, across the watchdog's drop, which joins the watchdog's supervisor: where the
/// watchdog expired, that drop waits for the supervisor's containment, which for a stop's watchdog is a park,
/// so an expired finish ends the case parked, and the refusal unwinds under the guard only behind a
/// containment that returned.
pub(super) fn finish(env: Environment, watchdog: Watchdog, guard: AbortOnUnwind, clean: bool) {
    let finished = env.finish(&watchdog);
    // A refused finish may have read no clock: the disarm latches a deadline that passed unlatched, so the
    // drop below waits for its containment.
    if finished.is_err() {
        let _ = watchdog.disarm();
    }
    drop(watchdog);
    finished.unwrap();
    drop(guard);
    assert!(
        clean,
        "the side ends with a landing, a failure, a refused line or a word that did not come or was not handed"
    );
}

/// The arguments of libtest that a case on the bound volume takes beside its own name. `--exact` and
/// `--test-threads=1` are required, the others allowed.
const START: [&str; 5] = [
    "--exact",
    "--test-threads=1",
    "--ignored",
    "--include-ignored",
    "--nocapture",
];

/// Whether `arguments`, libtest's own, start one case alone in its process on one test thread: `--exact` and
/// `--test-threads=1` each given, one argument beside the words of [`START`] that opens with no dash, which is
/// then the case's name, and nothing else.
///
/// Beside more than one test thread libtest's own thread writes to descriptor 1 while a case runs, its notice
/// of a case that has run for a minute. Neither the side's latch nor the signal mask of the case's thread
/// covers that write, and where descriptor 1 refuses it the process ends with the controller attached. Alone
/// in its process is `--exact` with one name: the environment initializes once in a process, and no other
/// case of the run stands beside this one. The set of words is closed, since libtest gives an option that
/// takes a value the next word whatever it opens with: behind `--skip`, a `--test-threads=1` is a filter and
/// selects no count. So a passing start holds words of the set and one bare word, which libtest reads as this
/// check does, and any other argument is refused: an option this check does not know, beside a name or in a
/// name's place, `--test-threads` with its count as a word of its own, a count taken from
/// `RUST_TEST_THREADS` alone, and a second name.
///
/// # Errors
///
/// In words, with the arguments the start gave.
pub(super) fn alone(arguments: &[String]) -> Result<(), String> {
    let given = |word: &str| arguments.iter().any(|argument| argument == word);
    let mut others = arguments
        .iter()
        .filter(|argument| !START.contains(&argument.as_str()));
    let named = others.next().is_some_and(|name| !name.starts_with('-')) && others.next().is_none();
    if given("--exact") && given("--test-threads=1") && named {
        return Ok(());
    }
    Err(format!(
        "a case on the bound volume starts alone in its process on one test thread, with `--exact`, its own \
         name and `--test-threads=1`, and beside them `--ignored`, `--include-ignored` or `--nocapture` \
         alone; this start gave {arguments:?}: nothing is attached"
    ))
}

/// The start of a case on the bound volume, in its one order. It refuses a start that is not [`alone`] on one
/// test thread: ahead of that check it reads the process's arguments and nothing else, so a refused start has
/// bound and attached nothing. It then runs `bind`, the case's binding step, and behind it blocks the file size
/// signal on the case's thread, ahead of the side's record and of any attach: while the thread keeps the signal
/// blocked, a line past the file size limit is a refused write, which the record latches, and the signal is
/// not delivered, whose default action would end the process with the controller attached. The block stays to
/// the case's end, since the signal of a refused write stays pending. The block stands behind the binding step,
/// which takes the owner lock and starts the environment with nothing attached, so a signal there ends a
/// process that holds no controller. Each case runs this as its first statement.
///
/// # Panics
///
/// With the refusal of [`alone`], and where the thread's mask does not take the block.
pub(super) fn start_alone<B>(bind: impl FnOnce() -> B) -> B {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Err(refusal) = alone(&arguments) {
        panic!("{refusal}");
    }
    let bound = bind();
    assert!(
        connect::file_size_signal_blocked(),
        "the case blocks the file size signal on its thread"
    );
    bound
}

pub(super) fn holder() {
    let (lock, env) = start_alone(bound);
    let (pace, own, issuer) = (Wall(Instant::now()), pair(1), pair(2));
    let pairs = [("holder", own), ("issuer", issuer)];
    let mut side = open((Form::OtherKeys, "holder"), (own, limits()), &pace, &pairs);
    let arena = arena_on(TestPlatform::linux(), 16, DEPTH);
    let written = writing((&lock, &env, &arena), (own, limits()));
    let (registration, mut table, in_flight) = written.unwrap_or_else(|unready| {
        // No trial on a failed bring-up: the record ends behind its header, and `RESULT` counts nothing.
        side.end();
        unready.end("the holder's bring-up failed")
    });
    // Declared after the table, so an unwind aborts before the table returns a buffer the controller may still access.
    let guard = AbortOnUnwind;
    let owed = holding(&mut side, &mut table, &arena, in_flight, issuer);
    let quiesced = settle(&mut side, &mut table, owed, STOP.as_nanos() as u64);
    let clean = side.end();
    let refused = side.record.refused().map(str::to_owned);
    let Some(quiesced) = quiesced else {
        // The table still owns a command whose buffer the controller may write: nothing of the case is dropped.
        connect::hold("the holder's table stayed unquiesced")
    };
    let left = STOP.saturating_sub(Duration::from_nanos(quiesced));
    let watchdog = connect::stop_table(table, registration, left).unwrap();
    say_refused(refused);
    finish(env, watchdog, guard, clean);
}

pub(super) fn issuer() {
    let (lock, env) = start_alone(bound);
    let (pace, own, holder) = (Wall(Instant::now()), pair(2), pair(1));
    let pairs = [("issuer", own), ("holder", holder)];
    let mut side = open((Form::OtherKeys, "issuer"), (own, limits()), &pace, &pairs);
    let arena = arena_on(TestPlatform::linux(), 16, 5);
    let attached = attach_as(
        &lock,
        &env,
        &arena,
        (CONFIG, POLICY),
        (own, limits()),
        Refused::Stops(STOP),
    );
    let (registration, disk) = attached.unwrap_or_else(|unready| {
        // No trial on a failed bring-up: the record ends behind its header, and `RESULT` counts nothing.
        side.end();
        unready.end("the issuer's bring-up failed")
    });
    // Declared after the driver, so an unwind aborts before a returned buffer is acquired again or the registration ends.
    let guard = AbortOnUnwind;
    // SAFETY: `guard` aborts the process on an unwind; the driver comes from its attach, so it holds no command; and what the trials hand back ends through the proven stop below.
    let held = unsafe { issuing(&mut side, disk, &arena, holder) };
    let clean = side.end();
    let refused = side.record.refused().map(str::to_owned);
    let watchdog = stop_released(held, registration, STOP).unwrap();
    say_refused(refused);
    finish(env, watchdog, guard, clean);
}

/// Says the line a side's record refused on standard error, behind the case's proven stop or ahead of its park
/// where the restart form's stop stayed unproven, through the stop's bounded writer: the line is given up
/// where standard error refuses it too or does not take it within the bound of a line. At its end a case says
/// it under the watchdog its finish runs under, whose deadline a line with no bound could outlast, and a
/// line with no bound ahead of a park could hold the case from it. Behind an earlier diagnostic of the thread
/// that standard error did not take, the writer's latch stands and the line is not written at all.
pub(super) fn say_refused(refused: Option<String>) {
    if let Some(refused) = refused {
        diagnose(format_args!("{refused}"));
    }
}
