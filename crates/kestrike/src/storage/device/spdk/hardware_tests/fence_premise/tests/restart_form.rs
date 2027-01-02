//! The restart's form without hardware: which of the earlier incarnation's writes count as in flight at its
//! disable, what its record's header states the form does not show, what the form's last stop leaves at each
//! end of the form, how a finish at each end ends where it outlasts its deadline, and how the cases' shared
//! finish ends where it is refused with its watchdog at its deadline. Each writing case's writer is of the
//! restart's form, whose meeting is the disable: the writes the stop ended, which have no status, are what
//! that meeting holds. The last three cases hold the enrollment of the recorded pair in the successor's
//! fixture, which the restart's case runs inside its check, over an owner lock's scratch state directory and a
//! host double.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::cases::{
    Incarnations, Restart, Written, ended, finish, last_stop, recorded_pair, start_behind, trials,
};
use super::super::pace::{Pace, Wall};
use super::super::reading::{Trial, Word};
use super::super::reserve::Steps;
use super::super::session::{Side, limits, pair, take};
use super::super::stamp::Form;
use super::own_key::inputs;
use super::{MS, PLAN, Rig, kept, record_in, remove_made, status};
use crate::bind::authority_tests::Setup;
use crate::failover::assignment::Assignment;
use crate::failover::assignment_tests::{HOST_KEY, record, sample};
use crate::failover::evidence::{PREEMPT_ABORTED, Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::identity::{Incarnation, Key};
use crate::failover::record::LocalRecord;
use crate::failover::restart::Local;
use crate::host::fencer::Release;
use crate::native::{
    ArenaRegistration, Environment, RegistrationError, Supervisor, Watchdog, registration_tests,
    watchdog_tests,
};
use crate::storage::device::identify_tests::SERIAL;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::device::spdk::attach_tests::{configure, script};
use crate::storage::device::spdk::connect;
use crate::storage::device::spdk::disk::address_attached;
use crate::storage::device::spdk::disk_tests::{SCRIPT, Scripted};
use crate::storage::device::spdk::hardware_tests::{
    AbortOnUnwind, Enrolled, StopFailure, Unready, arena_on, census, enrolled, masks,
    script_disable, scripted, scripted_table, stop_outstanding, witness,
};
use crate::storage::gate_fixture::encode_report;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, Failure, Operation, PoolKind, QuiesceProgress, Quiesced, ReservationLimits,
    Terminal,
};

/// A clock that reads a second later at each reading and that no turn moves: a wait on it ends by its
/// readings alone, over a driver that no turn steps.
struct Leaping(Cell<u64>);

impl Pace for Leaping {
    fn now(&self) -> u64 {
        self.0.set(self.0.get() + 1_000 * MS);
        self.0.get()
    }

    fn turn(&self) {}
}

/// A side of the restart's form, named `restart`, for `trials` trials on `clock`, under the scripted driver's
/// own pair and limits, which its check of a Report holds the Report to.
fn restart_side<'p>(rig: &Rig, clock: &'p Leaping, trials: u32) -> Side<'p> {
    let own = Pair {
        exhid: crate::failover::identity::Exhid::new([1; 16]).unwrap(),
        key: Key::decode((1 << 32) | 1).unwrap(),
    };
    let driver = ReservationLimits::new(2, 2, 10, 10).unwrap();
    let (steps, about) = (
        Steps::new(own, driver, clock),
        ("boot", &[("own", own)][..]),
    );
    let (names, lines) = ((Form::Restart, "restart"), Box::new(rig.lines.clone()));
    Side::open(names, inputs(rig, 9, trials), steps, about, lines)
}

/// The header's form and the form of the side's `TRIAL` line, of a record a side of the restart's form wrote.
fn restart_named(header: &Value, said: &str) -> bool {
    header["form"] == json!("restart") && said.contains("TRIAL restart 0 failure")
}

/// The restart's form counts as in flight the writes its disable ended. Of two kept writes, the one whose
/// terminal came ahead of the disable is a success and the one the proven stop ended was in flight, so the trial
/// reads `counted`. A disable with no write outstanding reads `apart`.
#[test]
fn the_writes_a_proven_stop_ended_are_the_writes_in_flight_at_the_disable() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let mut table = rig.table(holder, 2);
    let (mut trial, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
    let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
    let [ended, stopped] = writer.tokens()[..] else {
        panic!("two kept writes");
    };
    let terminals = vec![
        Terminal::Quiesced {
            token: stopped,
            op: Operation::Write,
            buffer: buffer(),
        },
        Terminal::Written {
            token: ended,
            buffer: buffer(),
            status: status(0),
        },
    ];
    writer.stopped(terminals, 50 * MS).unwrap();
    let met = writer.met.expect("the disable meets the writer");
    assert_eq!((met.at, met.in_flight, met.ready), (50 * MS, 1, true));
    let counts = " writes=4 not-submitted=0 success=3 failed=0 in-flight=1";
    assert_eq!(writer.counts(), counts);
    let flying = writer.writes.iter().find(|write| write.in_flight);
    assert_eq!(
        flying.and_then(|write| write.end),
        None,
        "the stop ended it"
    );
    assert!(writer.tokens().is_empty(), "every terminal is taken");
    trial.writes = Some(writer);
    assert_eq!(trial.word(), Word::Counted);
    let mut idle = Trial::new(1, side.inputs.region_of(1));
    let mut writer = side.writer(1, 2);
    writer.stopped(Vec::new(), 60 * MS).unwrap();
    idle.writes = Some(writer);
    assert_eq!(idle.word(), Word::Apart);
}

/// A refused completion ahead of the disable is no meeting of the restart's form. Of two kept writes, one ends
/// with a reservation conflict in the stop's first poll and the stop ends the other: the stop takes both
/// terminals and gives the refusal back as a fault, so the trial reads `failure`, where the refusal's own count
/// of one write in flight would have read `counted`.
#[test]
fn a_refused_completion_ahead_of_the_disable_fails_the_restarts_trial() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let mut table = rig.table(holder, 2);
    let (mut trial, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
    let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
    let [refused, stopped] = writer.tokens()[..] else {
        panic!("two kept writes");
    };
    let terminals = vec![
        Terminal::Quiesced {
            token: stopped,
            op: Operation::Write,
            buffer: buffer(),
        },
        Terminal::Failed {
            token: refused,
            op: Operation::Write,
            buffer: buffer(),
            status: status(RESERVATION_CONFLICT),
            failure: Failure::Deposed,
        },
    ];
    let fault = writer.stopped(terminals, 50 * MS);
    let fault = fault.expect_err("the refusal ahead of the disable");
    assert_eq!(
        fault,
        "a refused completion met the writer ahead of its disable"
    );
    assert!(writer.tokens().is_empty(), "every terminal is taken");
    let met = writer.met.expect("the refusal met the writer");
    assert_eq!((met.in_flight, met.ready), (1, true));
    trial.writes = Some(writer);
    assert_eq!(
        trial.word(),
        Word::Counted,
        "the refusal's count alone would count the trial"
    );
    trial.fault = Some(fault);
    assert_eq!(trial.word(), Word::Failure);
}

/// A refusal in the stop's first poll with every write returned, so that the stop ended none, fails the trial
/// the same way: no write was outstanding at the disable, and the refusal's own meeting, with none in flight,
/// would have read `apart`.
#[test]
fn a_refused_completion_with_every_write_returned_fails_the_restarts_trial() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let mut table = rig.table(holder, 2);
    let (mut trial, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
    let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
    let [written, refused] = writer.tokens()[..] else {
        panic!("two kept writes");
    };
    let terminals = vec![
        Terminal::Written {
            token: written,
            buffer: buffer(),
            status: status(0),
        },
        Terminal::Failed {
            token: refused,
            op: Operation::Write,
            buffer: buffer(),
            status: status(RESERVATION_CONFLICT),
            failure: Failure::Deposed,
        },
    ];
    let fault = writer.stopped(terminals, 50 * MS);
    let fault = fault.expect_err("the refusal ahead of the disable");
    assert_eq!(
        fault,
        "a refused completion met the writer ahead of its disable"
    );
    assert!(writer.tokens().is_empty(), "every terminal is taken");
    assert_eq!(writer.met.map(|met| met.in_flight), Some(0));
    trial.writes = Some(writer);
    assert_eq!(trial.word(), Word::Apart);
    trial.fault = Some(fault);
    assert_eq!(trial.word(), Word::Failure);
}

/// A refused completion that meets the restart's writer in a round ahead of the stop is no fence to probe
/// behind. A success stands ahead of the preempt's abort status in one poll: the round sets up no replacement,
/// so the trial holds the two writes it started with and none the device served behind the refusal. The stop,
/// which finds no write outstanding, gives the refusal back as the fault, and the trial reads `failure`, where
/// a replacement the double served would have read `landing`.
#[test]
fn a_refusal_in_a_round_ahead_of_the_stop_sets_up_no_replacement_and_fails_the_restarts_trial() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let (mut table, arena, device) = (rig.table(holder, 2), &rig.arenas[0], &rig.pace.devices[0]);
    let mut trial = Trial::new(1, side.inputs.region_of(1));
    take(&mut side, &mut table, &mut trial, pair(2)).unwrap();
    let mut writer = side.writer(1, 2);
    writer.start(&mut table, arena, &rig.pace);
    let tokens = device.ready(Stage::Execute);
    device.fault(tokens[1], Fault::Status(status(PREEMPT_ABORTED)));
    tokens.iter().for_each(|token| device.post(*token));
    writer.round(&mut table, arena, &rig.pace).unwrap();
    let held = (
        writer.writes.len(),
        writer.tokens().len(),
        table.report().pending,
    );
    assert_eq!(held, (2, 0, 0), "no write is set up behind the refusal");
    let fault = writer.stopped(Vec::new(), 50 * MS);
    let fault = fault.expect_err("the refusal ahead of the disable");
    let served = writer.served_behind().map(|write| write.sequence);
    trial.writes = Some(writer);
    trial.fault = Some(fault);
    assert_eq!((served, trial.word()), (None, Word::Failure));
}

/// The restart form's record states in its header what that form does not show. Behind the four limits that
/// every record states, and that the other keys' form states alone, it holds two more: what the form records,
/// with what stands between the disable and the self-preempt, and that it shows no abrupt death, with the three
/// things an abrupt death holds and this form does not.
#[test]
fn the_restart_forms_record_states_that_it_shows_no_abrupt_death() {
    let (rig, _) = Rig::new();
    let other = rig.side(1, 9, PLAN);
    let steps = Steps::new(pair(1), limits(), &rig.pace);
    let (inputs, about) = (other.inputs.clone(), ("boot", &[("own", pair(1))][..]));
    let lines = Box::new(rig.lines.clone());
    let _restart = Side::open((Form::Restart, "restart"), inputs, steps, about, lines);
    let stated = |side: &str| -> Vec<String> {
        let header = &rig.record(side).1[0];
        let limits = header["limits"].as_array().expect("the stated limits");
        let limits = limits.iter().filter_map(Value::as_str);
        limits.map(str::to_owned).collect()
    };
    let (every, restart) = (stated("holder"), stated("restart"));
    let header = &rig.record("restart").1[0];
    assert_eq!(
        (&header["form"], &header["word_ns"]),
        (&json!("restart"), &json!(null)),
        "the restart's form hands no word and states no margin for one"
    );
    assert_eq!((every.len(), restart.len()), (4, 6));
    assert_eq!(restart[..4], every[..]);
    let shown = "the restart's form records, for each write outstanding at a controller disable, a successor's \
                 connect and a completed self Preempt-and-Abort, the status with which that write ended or, \
                 where the disable ended it with no status, that it had no end there; between the disable \
                 and the self-preempt stand the reset the disable is, the detach, the connect, the ready \
                 check, the first Report and the epoch's bump";
    assert_eq!(restart[4], shown);
    let unshown = &restart[5];
    assert!(
        unshown.starts_with("the restart's form shows no abrupt death: "),
        "{unshown}"
    );
    let held = [
        "the time from a process's death to the reset the kernel makes for it",
        "a successor in a new process with a new attach",
        "a transfer into memory the dead process held",
    ];
    for part in held {
        assert!(unshown.contains(part), "{unshown}");
    }
}

/// The stop of an earlier incarnation with writes outstanding keeps its failure as a value where standard error
/// refuses every line. Over the scripted driver the disable stays unproven past the stop's patience, and the
/// first of the stop's diagnostics is a line that standard error refuses and that is given up, behind which
/// the thread writes none: the stop returns its
/// unproven failure with all eight commands and their buffers still held, and a later proving read ends them.
/// The case runs in a child of its own, whose standard error it points at a device that refuses every write.
#[test]
fn an_unproven_stop_with_writes_outstanding_returns_its_failure_where_standard_error_refuses() {
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::restart_form";
    let name =
        "an_unproven_stop_with_writes_outstanding_returns_its_failure_where_standard_error_refuses";
    let deadline = std::time::Duration::from_secs(120);
    crate::exact_child::run(&format!("{tests}::{name}"), deadline, || {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let registration = registration_tests::ready(&env, &arena);
        let address = "scripted:unproven-stop-refused-diagnostics";
        let (_registration, mut table, tokens) = scripted(&arena, registration, address);
        script_disable(4);
        let mut out = Vec::with_capacity(tokens.len());
        witness(&mut table, &mut out).unwrap();
        {
            use std::os::fd::AsRawFd;
            let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
            // SAFETY: both descriptors are open, and `dup2` only repoints descriptor 2.
            assert_eq!(unsafe { libc::dup2(full.unwrap().as_raw_fd(), 2) }, 2);
        }
        let mut calls = 0;
        let failure = stop_outstanding(&mut table, &arena, &mut out, || {
            calls += 1;
            calls <= 2
        })
        .unwrap_err();
        let StopFailure::Unproven {
            progress,
            census: held,
            report: Some(report),
            ..
        } = failure
        else {
            panic!("{failure:?}")
        };
        assert_eq!(progress, QuiesceProgress::Draining { outstanding: 8 });
        assert!(!report.proven);
        assert_eq!(held, (8, 4, 4));
        assert!(out.is_empty(), "an unproven stop returns nothing");
        SCRIPT.with_borrow_mut(|script| script.registers.clear());
        let proven = QuiesceProgress::Quiesced(Quiesced::DeviceStopped);
        assert_eq!(table.quiesce(&mut out), proven);
        assert_eq!(out.len(), tokens.len());
        drop(out);
        assert_eq!(census(&table, &arena), (0, 0, 0));
    });
}

/// An earlier incarnation whose stop fails behind its proven disable leaves the trial its line and the record
/// its end. Two writes of the incarnation are outstanding over the scripted driver. In the first run the stop's
/// first poll returns neither, so the disable is written with both outstanding and proven, and the script
/// refuses the detach behind it. In the second that poll returns both, the shared stop writes the disable,
/// which reads unproven three times ahead of its proving read, and the detach is refused again. In both the end
/// returns the stop's error as a value: it leads the trial's fault, the trial's line holds both writes, the
/// record takes its end line with the trial counted as a failure, and the side ends at a status other than 0.
/// The control is the first run with the detach taken: no error, and the incarnation's last note is its detach.
/// In the fourth run the disable stays unproven past the stop's patience, on a clock that reads a second later
/// at each reading. The controller can then still write every outstanding buffer, so the end neither returns
/// nor unwinds: it writes the trial's line, with the stop's failure as its fault and both writes in flight,
/// and the record's end, and then parks with its table, its registration and every buffer held. The run is on
/// a thread of its own and is read at its park, through the connect module's held hook, which also reads how
/// many reads of the registers the stop made: nine, its patience of ten seconds on that clock, so a stop that
/// parked ahead of its patience is told from this one.
/// The case runs in a child of its own, since a refused detach keeps its controller for the process's life.
#[test]
fn the_earlier_incarnations_stop_returns_a_refused_detach_as_the_trials_fault() {
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::restart_form";
    let name = "the_earlier_incarnations_stop_returns_a_refused_detach_as_the_trials_fault";
    let deadline = std::time::Duration::from_secs(120);
    crate::exact_child::run(&format!("{tests}::{name}"), deadline, || {
        let runs = [
            ("scripted:restart-outstanding", false, true),
            ("scripted:restart-returned", true, true),
            ("scripted:restart-detached", false, false),
        ];
        for (address, returned, refused) in runs {
            let (env, arena) = (
                Environment::detached(),
                arena_on(TestPlatform::heap(4096), 16, 5),
            );
            let registration = registration_tests::ready(&env, &arena);
            let (registration, mut table) = scripted_table(&arena, registration, address);
            let (rig, _) = Rig::new();
            // The form stands ahead of the side's opening, so the record's header states it.
            let mut side = rig.side_planned(1, 9, (Form::Restart, 1));
            let mut trial = Trial::new(0, side.inputs.region_of(0));
            let mut writer = side.writer(0, 2);
            writer.start(&mut table, &arena, &rig.pace);
            assert_eq!(writer.tokens().len(), 2, "two writes are outstanding");
            let (enabled, _) = masks();
            SCRIPT.with_borrow_mut(|script| {
                if returned {
                    let unproven = std::iter::repeat_n((enabled, 0), 3);
                    script.registers.extend(unproven);
                } else {
                    script.poll.push_back((0, false));
                }
                if refused {
                    script.detach.push_back(-libc::ENOMEM);
                }
            });
            let stop = ended(&mut side, (registration, table), &arena, &mut trial, writer);
            let failed = "the earlier incarnation's stop failed behind its proven disable: the controller \
                          stayed attached";
            assert_eq!(stop.as_deref(), refused.then_some(failed), "{address}");
            let word = side.record.trial(&trial);
            let clean = side.end();
            let (_, lines) = rig.record("holder");
            let [header, line, end] = lines.as_slice() else {
                panic!("a header, the trial's line and the end: {lines:?}");
            };
            assert_eq!(
                (&header["form"], &header["trials"]),
                (&json!("restart"), &json!(1)),
                "{address}: the header states the form of the run it opens"
            );
            let notes = line["notes"].as_array().expect("the trial's notes");
            let noted = |text: &str| {
                let held =
                    |note: &Value| note[1].as_str().is_some_and(|note| note.starts_with(text));
                notes.iter().any(held)
            };
            let (stopped, class) = match returned {
                true => ("every write ended ahead of the stop call", "success"),
                false => (
                    "the disable with writes outstanding was proven: CC ",
                    "in-flight",
                ),
            };
            assert!(noted(stopped), "{address}: {notes:?}");
            let rows = line["writes"]["rows"].as_array().expect("the writes' rows");
            let classes: Vec<&Value> = rows.iter().map(|row| &row[4]).collect();
            assert_eq!(classes, [&json!(class), &json!(class)], "{address}");
            assert!(end["end"]["clocks"].is_object(), "{end}");
            if !refused {
                assert!(noted("the earlier incarnation detached"), "{notes:?}");
                assert_eq!((&line["fault"], word), (&json!(null), Word::Apart));
                continue;
            }
            assert_eq!((&line["fault"], word), (&json!(failed), Word::Failure));
            let counts = json!(["counted=0", "apart=0", "landing=0", "failure=1"]);
            assert_eq!((&end["counts"], clean), (&counts, false), "{address}");
        }
        let (parking, parked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (env, arena) = (
                Environment::detached(),
                arena_on(TestPlatform::heap(4096), 16, 5),
            );
            let registration = registration_tests::ready(&env, &arena);
            let address = "scripted:restart-unproven";
            let (registration, mut table) = scripted_table(&arena, registration, address);
            let ((rig, _), clock) = (Rig::new(), Leaping(Cell::new(0)));
            let mut side = restart_side(&rig, &clock, 1);
            let mut trial = Trial::new(0, side.inputs.region_of(0));
            let mut writer = side.writer(0, 2);
            writer.start(&mut table, &arena, &clock);
            let (enabled, _) = masks();
            SCRIPT.with_borrow_mut(|script| {
                script.poll.push_back((0, false));
                let unproven = std::iter::repeat_n((enabled, 0), 64);
                script.registers.extend(unproven);
            });
            let (dir, made, said) = (rig.dir.clone(), rig.made, rig.lines.clone());
            connect::HELD.set(Some(Box::new(move |why: &str| {
                // The register reads the stop made ahead of its park: the script queued 64 of them.
                let read = 64 - SCRIPT.with_borrow(|script| script.registers.len());
                let (_, lines) = record_in(&dir, "restart");
                let said = String::from_utf8(said.0.borrow().clone()).unwrap();
                // The rig stays with this thread, which never returns, so its drop never runs: the record is
                // read whole here, behind its end, and the hook removes the directory the rig made.
                remove_made(&dir, made);
                parking
                    .send((why.to_owned(), lines, dir, said, read))
                    .unwrap();
            })));
            ended(&mut side, (registration, table), &arena, &mut trial, writer);
        });
        let parked = parked.recv_timeout(deadline / 4);
        let (why, lines, dir, said, read) = parked.expect("the end parks behind its record's end");
        // The clock reads a second later at each reading and the stop's patience is ten seconds: the stop reads
        // its clock once ahead of its first call and once ahead of each later one, so nine later calls stand
        // inside the patience, each with one read of the registers, and the tenth reading ends the wait.
        assert_eq!(
            read, 9,
            "the stop read the registers through its patience ahead of its park"
        );
        assert!(!dir.exists(), "the parked run leaves no record directory");
        let unproven = "the earlier incarnation's stop stayed unproven: Unproven { ";
        assert!(why.starts_with(unproven), "{why}");
        let [header, line, end] = lines.as_slice() else {
            panic!("a header, the trial's line and the end: {lines:?}");
        };
        assert!(restart_named(header, &said), "{header}: {said}");
        assert_eq!(
            (&line["word"], &line["fault"]),
            (&json!("failure"), &json!(why))
        );
        let rows = line["writes"]["rows"].as_array().expect("the writes' rows");
        let classes: Vec<&Value> = rows.iter().map(|row| &row[4]).collect();
        assert_eq!(classes, [&json!("in-flight"), &json!("in-flight")]);
        let met = &line["writes"]["fence_met"];
        assert_eq!(
            (&met["in_flight"], &met["endings"]["none"]),
            (&json!(2), &json!(2)),
            "the stop's record of the two writes with no terminal: {met}"
        );
        let counts = json!(["counted=0", "apart=0", "landing=0", "failure=1"]);
        assert_eq!(end["counts"], counts);
    });
}

/// The restart form's device steps, scripted. The earlier incarnation's bring-up fails with `unready` where the
/// history holds one; else its driver comes up in a scripted table, under a Report that shows the own pair as
/// the one holder. The successor's registration fails, with the arena kept where `retained`, and is kept in
/// `refused` as it failed. The script refuses that registration whatever is attached, so the step itself asks
/// that the earlier incarnation's address is detached by then, and fails its case where it is not. No history
/// reaches a restart. `asked` counts the bring-ups the trials asked.
struct Histories<'a> {
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
    address: String,
    unready: Option<Unready>,
    retained: bool,
    refused: Option<RegistrationError>,
    asked: usize,
}

impl<'a> Incarnations<'a, 'a, Scripted> for Histories<'a> {
    fn bring_up(
        &mut self,
        own: Pair,
        _: ReservationLimits,
    ) -> Result<Written<'a, 'a, Scripted>, Unready> {
        self.asked += 1;
        if let Some(unready) = self.unready.take() {
            return Err(unready);
        }
        let registration = registration_tests::ready(self.env, self.arena);
        let (registration, table) = scripted_table(self.arena, registration, &self.address);
        let holder = Registrant {
            cntlid: 1,
            holder: true,
            pair: own,
        };
        SCRIPT.with_borrow_mut(|script| script.report_bytes = encode_report(2, &[holder]));
        Ok((registration, table, 2))
    }

    fn register(&mut self) -> Result<ArenaRegistration<'a>, RegistrationError> {
        // The script refuses whatever is attached, so the helper holds the form's order itself: a successor
        // registers only behind the earlier incarnation's detach.
        assert!(
            !address_attached(&self.address),
            "the successor registers behind the earlier incarnation's detach"
        );
        let refused = registration_tests::refused(self.env, self.arena, self.retained);
        self.refused = Some(refused);
        Err(refused)
    }

    fn restart(&mut self, _: &mut ArenaRegistration<'a>) -> Restart<'a, 'a, Scripted> {
        unreachable!("no history registers its successor")
    }
}

/// A trial of the restart's form whose earlier incarnation's bring-up fails, or whose successor's registration
/// fails, is written into the record with the failed step, and the trials end there: each history plans two
/// trials, its record holds one trial's line, and its devices are asked one bring-up. Each history runs the
/// form's trials over scripted device steps, on a clock that reads a second later at each reading.
///
/// In the first two the bring-up fails, once behind a stop that failed behind its proven disable and once with
/// nothing kept: the trial takes no step, its line holds the bring-up's failure as its fault and no write, no
/// registration is asked, and the failure is handed on in both, as the step that may have kept the
/// controller, for the case's abort behind its record's end. In the third and the fourth the earlier
/// incarnation comes up, writes, and ends at its proven stop and its detach, and the successor's registration
/// then fails: the trial's line holds the incarnation's writes and the registration's failure as its fault,
/// and the failure is handed on only where it kept the arena held. Each trial reads `failure`, no driver is
/// left for the case's last stop, and the record's end counts the one failure.
#[test]
fn a_trial_whose_bring_up_or_successors_registration_fails_is_recorded_with_the_failed_step() {
    let unready = "the table: refused; behind the proven disable, the controller stayed attached";
    let histories = [
        ("bring-up", Some((unready, true)), false),
        ("bring-up-ended", Some(("the table: refused", false)), false),
        ("registration", None, false),
        ("registration-kept", None, true),
    ];
    for (history, unready, retained) in histories {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let mut devices = Histories {
            env: &env,
            arena: &arena,
            address: format!("scripted:restart-trials-{history}"),
            unready: unready.map(|(words, kept)| Unready {
                words: words.to_owned(),
                kept,
            }),
            retained,
            refused: None,
            asked: 0,
        };
        let ((rig, _), clock) = (Rig::new(), Leaping(Cell::new(0)));
        let mut side = restart_side(&rig, &clock, 2);
        let wall = Wall(Instant::now());
        // SAFETY: no history's restart releases a driver, so the trials take no scan.
        let left = unsafe { trials(&mut side, (&arena, &wall), &mut devices) };
        let (successor, failed, watched, step) = left;
        assert!(
            successor.is_none() && failed.is_none() && watched.is_empty(),
            "{history}: the trials leave no driver and no scan"
        );
        assert!(!side.end(), "{history}: a failure ends the side unclean");
        assert_eq!(
            devices.asked, 1,
            "{history}: no trial follows the failed one"
        );
        let (_, lines) = rig.record("restart");
        let [header, line, end] = lines.as_slice() else {
            panic!("{history}: a header, the trial's line and the end: {lines:?}");
        };
        assert!(restart_named(header, &rig.said()), "{history}: {header}");
        let fault = match (unready, devices.refused) {
            (Some((unready, _)), None) => {
                assert_eq!(line["writes"], json!(null), "{history}");
                format!("the earlier incarnation's bring-up failed: {unready}")
            }
            (None, Some(refused)) => {
                let notes = line["notes"].as_array().expect("the trial's notes");
                let detached = |note: &Value| note[1] == json!("the earlier incarnation detached");
                let rows = line["writes"]["rows"].as_array().map(Vec::len);
                assert!(notes.iter().any(detached), "{history}: {notes:?}");
                assert!(rows.is_some_and(|rows| rows > 0), "{history}: {line}");
                assert_eq!(refused.retained, retained, "{history}");
                format!("the successor's registration failed: {refused:?}")
            }
            asked => panic!("{history}: the steps the trial asked of its devices: {asked:?}"),
        };
        assert_eq!(
            (&line["word"], &line["fault"]),
            (&json!("failure"), &json!(fault)),
            "{history}"
        );
        let handed = (unready.is_some() || retained).then_some(fault);
        assert_eq!(step, handed, "{history}");
        let counts = json!(["counted=0", "apart=0", "landing=0", "failure=1"]);
        assert_eq!(end["counts"], counts, "{history}");
    }
}

/// A trial of the restart's form that would read `counted` over a table that read a loss reads `failure`.
/// Each history runs a writer over the scripted driver through the earlier incarnation's end, ready in a
/// round ahead of the stop and with two writes outstanding unless it says otherwise, and each stop is proven.
///
/// In the first two the stop's first poll runs one write's callback, under generic status 0x05, an abort for
/// a power loss notification, or under 0x08, a submission queue's deletion, and answers an error: the driver
/// certifies nothing of that poll and its proven disable discards the staged status, so the table returns
/// both writes with no status. The meeting holds two writes with no end, the form's witness, and no act
/// beside the fence, and by itself reads `counted`; the table read the loss, so the trial takes the fault. In
/// the third a round ahead of the stop delivers an abort request, generic status 0x07, for one write, and the
/// driver turns gone: the event stands ahead of the meeting, which holds the other write alone, with no end,
/// and by itself reads `counted`; the table read the loss in that round, so the trial takes the fault.
///
/// A meeting that reads `apart` keeps its word. In the fourth the stop's first poll delivers 0x08 and answers
/// no error: the table read a loss, the delivered write ended ahead of the disable and is its veto, the
/// meeting holds the other write alone, with no end, and the trial reads `apart` with no fault. In the fifth
/// that poll delivers 0x05, from which the table reads no loss, and the trial reads `apart` by its veto the
/// same way. In the control it runs no callback and answers no error: the table read no loss and the trial
/// reads `counted`. A stop that did not read its table would count the first three, and one that gave every
/// table that read a loss the fault would fail the fourth. The abort request of the third history, which a
/// round ahead of the stop delivered, is in no veto.
///
/// The seventh and the eighth stand on the second history's stop: its first poll runs one write's callback
/// under 0x08 and answers an error, so the table read the loss, the meeting holds two writes with no end and
/// the veto is empty. In the seventh no round ran ahead of the stop, so the writer was not ready in an
/// earlier round and the trial's first two writes are the ones outstanding: the meeting reads `apart` by
/// itself, and the trial takes no fault from the loss and reads `apart`. In the eighth the trial enters the
/// end with a fault of its writing, a deadline its writer passed: it reads `failure`, and its fault is that
/// earlier one and not the loss. An end that read the veto alone, and not the writer's reading of the
/// trial as apart, would give the seventh the loss as its fault, and one that set the loss over a fault the
/// trial held would name the loss in the eighth.
#[test]
fn a_restarts_trial_that_would_count_over_a_table_that_read_a_loss_reads_failure() {
    let lost = "the earlier incarnation's table read a loss of its device behind its proven stop";
    // The fault of a writing that passed its deadline.
    let passed = "the writer passed its deadline";
    // A history's name; whether a round ahead of the stop left the writer ready, and whether the trial holds
    // that fault of its writing as it enters the end; the status that a round ahead of the stop delivers for
    // one write; and the status of the one callback the stop's first poll runs, with whether that poll then
    // answers an error.
    let histories = [
        ("failed-0x05", (true, false), None, Some((0x05, true))),
        ("failed-0x08", (true, false), None, Some((0x08, true))),
        ("earlier-0x07", (true, false), Some(0x07), None),
        ("delivered-0x08", (true, false), None, Some((0x08, false))),
        ("delivered-0x05", (true, false), None, Some((0x05, false))),
        ("quiet", (true, false), None, None),
        ("unready-0x08", (false, false), None, Some((0x08, true))),
        ("faulted-0x08", (true, true), None, Some((0x08, true))),
    ];
    // What each history's line holds: its word, its fault, whether its side ended at status 0, and its
    // meeting's count in flight with its endings under `event`, `none` and `other` and the trial's veto.
    let expected = json!([
        ["failed-0x05", "failure", lost, false, [2, [0, 2, 0], []]],
        ["failed-0x08", "failure", lost, false, [2, [0, 2, 0], []]],
        ["earlier-0x07", "failure", lost, false, [1, [0, 1, 0], []]],
        ["delivered-0x08", "apart", null, true, [1, [0, 1, 0], [2]]],
        ["delivered-0x05", "apart", null, true, [1, [0, 1, 0], [2]]],
        ["quiet", "counted", null, true, [2, [0, 2, 0], []]],
        ["unready-0x08", "apart", null, true, [2, [0, 2, 0], []]],
        ["faulted-0x08", "failure", passed, false, [2, [0, 2, 0], []]],
    ]);
    let mut read = Vec::new();
    for (history, (ready, faulted), ahead, first) in histories {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let registration = registration_tests::ready(&env, &arena);
        let address = format!("scripted:restart-{history}");
        let (registration, mut table) = scripted_table(&arena, registration, &address);
        let (rig, _) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        side.form = Form::Restart;
        let mut trial = Trial::new(0, side.inputs.region_of(0));
        let mut writer = side.writer(0, 2);
        writer.start(&mut table, &arena, &rig.pace);
        if ready {
            let rounded = writer.round(&mut table, &arena, &rig.pace);
            assert_eq!(
                rounded,
                Ok(2),
                "{history}: the first round ends both writes"
            );
            assert_eq!(writer.tokens().len(), 2, "{history}: two more are set up");
        }
        if let Some(code) = ahead {
            SCRIPT.with_borrow_mut(|script| {
                script.finished.push_back(1);
                script.status.push_back(code << 1);
            });
            let rounded = writer.round(&mut table, &arena, &rig.pace);
            assert_eq!(
                rounded,
                Ok(1),
                "{history}: the round takes the event's write"
            );
        }
        SCRIPT.with_borrow_mut(|script| match first {
            Some((code, error)) => {
                script.finished.push_back(1);
                script.status.push_back(code << 1);
                script.poll.extend(error.then_some((-libc::ENXIO, true)));
            }
            // A driver that turned gone polls no completion, so its stop's first poll reads no script.
            None if ahead.is_some() => {}
            None => script.poll.push_back((0, false)),
        });
        // A fault of the writing stands on the trial as it enters the end.
        trial.fault = faulted.then(|| passed.to_owned());
        let stop = ended(&mut side, (registration, table), &arena, &mut trial, writer);
        assert_eq!(stop, None, "{history}: the stop and the detach are clean");
        side.record.trial(&trial);
        let clean = side.end();
        let (_, lines) = rig.record("holder");
        let [_, line, _] = lines.as_slice() else {
            panic!("a header, the trial's line and the end: {lines:?}");
        };
        let notes = line["notes"].as_array().expect("the trial's notes");
        let proven = "the disable with writes outstanding was proven: CC ";
        let noted = |note: &Value| {
            note[1]
                .as_str()
                .is_some_and(|note| note.starts_with(proven))
        };
        assert!(notes.iter().any(noted), "{history}: {notes:?}");
        let met = &line["writes"]["fence_met"];
        let ends = ["event", "none", "other"].map(|end| &met["endings"][end]);
        let held = (&met["in_flight"], ends, &line["writes"]["veto"]);
        read.push(json!([history, line["word"], line["fault"], clean, held]));
    }
    assert_eq!(Value::Array(read), expected);
}

/// The census of the restart's disable holds the writes still held behind the stop's first poll, and a write
/// that this poll returned with a failure that is not the fence's is the disable's veto, a fact apart from
/// the census. Each history runs a ready writer over the scripted driver through the earlier incarnation's
/// end, with its third and fourth writes outstanding, sequence numbers 2 and 3, and the stop's first poll
/// answers no error.
///
/// In the first, that poll returns the third write with a data transfer error, generic status 0x04, and the
/// proven disable ends the fourth with no status. The stop ended one write: the meeting holds one in flight,
/// under `none`, and nothing under `event` or `other`; the third write's row reads `failed` with its status,
/// and the veto names it; the `TRIAL` line counts one write failed and one in flight; and the trial reads
/// `apart`, where the witness alone would count it. In the second the poll returns both writes with that
/// status, so the stop ended none: the meeting holds none in flight and no witness, both rows read `failed`,
/// the veto names both, and the trial reads `apart`.
///
/// A disable that counted a returned write as in flight would hold two writes in flight in each history, one
/// of them under `other` in the first and both in the second, with each returned write's row `in-flight`. A
/// disable that left the returned write out and kept no veto would read the first history `counted`.
#[test]
fn the_restarts_disable_counts_the_writes_still_held_and_names_a_returned_failure_as_its_veto() {
    let error = format!("{:?}", status(0x04));
    // A history's name, and the count of its two outstanding writes that the stop's first poll returns,
    // each with a data transfer error.
    let histories = [("mixed", 1), ("all-returned", 2)];
    // What each history's line holds: its word and its fault; its meeting's count in flight with its endings
    // under `event`, `none` and `other`; its veto; and the sequence number, the class and the status of its
    // third and of its fourth write's row. Behind them, the counts its `TRIAL` line says.
    let expected = json!([
        [
            "mixed",
            ["apart", null],
            [1, [0, 1, 0]],
            [2],
            [[2, "failed", error], [3, "in-flight", null]],
            "writes=4 not-submitted=0 success=2 failed=1 in-flight=1"
        ],
        [
            "all-returned",
            ["apart", null],
            [0, [0, 0, 0]],
            [2, 3],
            [[2, "failed", error], [3, "failed", error]],
            "writes=4 not-submitted=0 success=2 failed=2 in-flight=0"
        ],
    ]);
    let mut read = Vec::new();
    for (history, returned) in histories {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let registration = registration_tests::ready(&env, &arena);
        let address = format!("scripted:restart-veto-{history}");
        let (registration, mut table) = scripted_table(&arena, registration, &address);
        let (rig, _) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        side.form = Form::Restart;
        let mut trial = Trial::new(0, side.inputs.region_of(0));
        let mut writer = side.writer(0, 2);
        writer.start(&mut table, &arena, &rig.pace);
        let rounded = writer.round(&mut table, &arena, &rig.pace);
        assert_eq!(
            rounded,
            Ok(2),
            "{history}: the first round ends both writes"
        );
        assert_eq!(writer.tokens().len(), 2, "{history}: two more are set up");
        SCRIPT.with_borrow_mut(|script| {
            script.finished.push_back(returned);
            let errors = std::iter::repeat_n(0x04 << 1, returned);
            script.status.extend(errors);
        });
        let stop = ended(&mut side, (registration, table), &arena, &mut trial, writer);
        assert_eq!(stop, None, "{history}: the stop and the detach are clean");
        side.record.trial(&trial);
        let (_, lines) = rig.record("holder");
        let [_, line] = lines.as_slice() else {
            panic!("a header and the trial's line: {lines:?}");
        };
        let met = &line["writes"]["fence_met"];
        let ends = ["event", "none", "other"].map(|end| &met["endings"][end]);
        let rows = [2, 3].map(|row| &line["writes"]["rows"][row]);
        let rows = rows.map(|row| json!([row[0], row[4], row[5]]));
        let said = rig.said();
        let mut trials = said.lines().filter(|line| line.starts_with("TRIAL "));
        let counts = trials.next().and_then(|line| line.split_once(" writes="));
        let counts = counts.map(|(_, counts)| format!("writes={counts}"));
        assert!(trials.next().is_none(), "{history}: one `TRIAL` line");
        read.push(json!([
            history,
            [line["word"], line["fault"]],
            [met["in_flight"], ends],
            line["writes"]["veto"],
            rows,
            counts
        ]));
    }
    assert_eq!(Value::Array(read), expected);
}

/// The words that end the line the connect module's hold writes on standard error as it parks.
const HELD: &str = "custody stays held until the host is contained";
/// What a child of the finish case reports as it enters the cases' finish.
const FINISHING: &str = "the child enters the finish";
/// The time a child of a finish case has to report its entry into the finish and its park, or its containment.
const EXPIRY: Duration = Duration::from_secs(120);
/// How long behind the last such report a finish case reads whether each child still runs.
const PARKED_FOR: Duration = Duration::from_secs(1);
/// The life of a child of the finish cases that no parent reaps. A parent that a signal ended leaves its parked
/// children behind, and each then ends by itself.
const STRAY: Duration = Duration::from_secs(600);
/// Four of the six ends of the restart's form that its last stop takes: a successor's driver, the driver of a
/// restart that failed, a fencer released unconnected, and no stop. The other two have no child here. A restart
/// that failed and released a table that still owns a command shares the failed release's arm of the last stop.
/// A fencer released with the word that its connect refused shares the unconnected release's arm, and the last
/// stop's control runs it beside these four as `refused`. No child runs an unregistration that outlasts its
/// deadline.
const ENDS: [&str; 4] = ["successor", "failed", "unconnected", "none"];

/// Ends the calling child with status 4 behind [`STRAY`], from a thread of its own.
fn end_a_stray_child() {
    std::thread::spawn(|| {
        std::thread::sleep(STRAY);
        std::process::exit(4);
    });
}

/// Gives the end `end` to the form's last stop, over the scripted driver at `bdf` where the end holds one and
/// over a registration on `env`, and returns the watchdog the last stop returned. The end is one of [`ENDS`]
/// or `refused`, a fencer released with the word that its connect refused.
fn last_stop_at(
    end: &str,
    bdf: &str,
    env: &Environment,
    arena: &BufferArena<TestPlatform>,
) -> Watchdog {
    let attached = || {
        let mut registration = registration_tests::ready(env, arena);
        script(bdf, SERIAL, 9);
        let disk = configure(bdf, &mut registration).unwrap();
        (disk, registration)
    };
    match end {
        "successor" => last_stop(Some(attached()), None),
        "failed" => {
            let (disk, registration) = attached();
            last_stop(None, Some((Release::Driver(disk), registration)))
        }
        "unconnected" => {
            let registration = registration_tests::registered(env, arena);
            last_stop::<Scripted>(None, Some((Release::Unconnected, registration)))
        }
        "refused" => {
            let registration = registration_tests::registered(env, arena);
            last_stop::<Scripted>(None, Some((Release::Refused, registration)))
        }
        "none" => last_stop::<Scripted>(None, None),
        other => panic!("no end of the restart's form is named {other}"),
    }
}

/// A finish of the restart's form that outlasts its deadline ends parked, at each of the four ends of
/// [`ENDS`]: behind a
/// successor's stop, behind the stop of a restart that failed, behind the unregistration of a fencer released
/// unconnected, and where no stop stands. A child for each end gives that end to the form's last stop, over
/// the scripted driver where the end holds one, waits until the watchdog it got back has expired, and runs
/// the cases' finish under that watchdog, as the form does, over the stand-in environment its registration
/// stood on. The child's standard error is a pipe from ahead of the last stop, and a thread it
/// starts behind the last stop reports the pipe by the line: the hold's line is reported whenever the
/// watchdog's supervisor wrote it, and a hold inside the stop, which parks the child ahead of that thread, is
/// never reported. Each child reports that it enters the finish and the line of the hold, which the
/// watchdog's supervisor writes as it parks, and still runs a second behind the last of those lines: its
/// finish waits on the park and does not reach the guard. A `last_stop` that dropped its stop's watchdog and
/// returned one whose supervisor unwinds would report no hold's line at any end and end each child by the
/// guard's abort. No child runs the form itself: that `restart` hands the watchdog `last_stop` returned to
/// its finish is read from the code. A child that no parent reaps ends by itself behind [`STRAY`].
#[test]
fn a_finish_of_the_restarts_form_that_outlasts_its_deadline_ends_parked_at_each_end() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    const END: &str = "KESTRIKE_FENCE_RESTART_END";
    const BDF: &str = "scripted:restart-last-stop";
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::restart_form";
    let name = "a_finish_of_the_restarts_form_that_outlasts_its_deadline_ends_parked_at_each_end";
    let id = format!("{tests}::{name}");
    if is_child(&id) {
        use std::io::BufRead;
        use std::os::fd::AsFd;
        report(&entered(&id));
        end_a_stray_child();
        let (reader, writer) = std::io::pipe().unwrap();
        let ran = crate::exact_child::on_standard_error(writer.as_fd(), move || {
            let (env, arena) = (
                Environment::detached(),
                arena_on(TestPlatform::heap(4096), 16, 5),
            );
            let end = std::env::var(END).expect("the child names the end it runs");
            let watchdog = last_stop_at(&end, BDF, &env, &arena);
            std::thread::spawn(move || {
                let lines = std::io::BufReader::new(reader).lines();
                lines.map_while(Result::ok).for_each(|line| report(&line));
            });
            while !watchdog.due() {
                std::thread::sleep(Duration::from_millis(10));
            }
            report(FINISHING);
            finish(env, watchdog, AbortOnUnwind, true);
        });
        if let Err(panic) = ran {
            std::panic::resume_unwind(panic);
        }
        return;
    }
    let spawned = |end: &str| {
        ExactChild::spawn(&id, &[(END, std::ffi::OsStr::new(end))]).expect("the child starts")
    };
    let mut children = ENDS.map(spawned);
    let until = Instant::now() + EXPIRY;
    let parked = children.each_mut().map(|child| {
        let (mut finishing, mut held) = (false, false);
        while !(finishing && held) {
            match child.next_report(until) {
                Some(line) if line == FINISHING => finishing = true,
                Some(line) if line.ends_with(HELD) => held = true,
                Some(_) => {}
                None => break,
            }
        }
        finishing && held
    });
    let until = Instant::now() + PARKED_FOR;
    let ended = children.map(|child| child.finish(until));
    let runs = |outcome: &Outcome| matches!(outcome, Outcome::Stalled { .. });
    let read: Vec<(&str, bool, bool)> = (0..ENDS.len())
        .map(|end| (ENDS[end], parked[end], runs(&ended[end])))
        .collect();
    assert_eq!(read, ENDS.map(|end| (end, true, true)), "{ended:?}");
}

/// The form's last stop ends what its end holds, at each of the four ends of [`ENDS`]: behind it no driver
/// of the process holds the
/// scripted address, and the stand-in environment, which counts its registrations, finishes under the
/// watchdog returned, whose deadline has time left, with no native finalizer run. An unconnected arm that left
/// its registration standing, where the form ends it through the connect module's unregistration, would have
/// that finish refused as registered. The finish case does not tell such an arm: each of its children finishes
/// under an expired watchdog, whose drop parks ahead of the finish's result. This control runs in the test
/// process under the watchdog the last stop returned, which parks where it expires: a pause of the process past
/// that watchdog's bound between the last stop and the finish parks the test binary where the case should fail.
/// One more end runs here beside those of [`ENDS`]: a fencer released with the word that its connect refused,
/// which holds a registration and no driver as an unconnected one does and ends through the same
/// unregistration. A last stop that sent that word to the stop of a released driver, which takes a driver or a
/// table alone, would not return here.
#[test]
fn the_restarts_last_stop_leaves_no_driver_attached_and_no_registration_live_at_each_end() {
    const BDF: &str = "scripted:restart-last-stop-ends";
    for end in ENDS.into_iter().chain(["refused"]) {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let watchdog = last_stop_at(end, BDF, &env, &arena);
        assert!(
            !address_attached(BDF),
            "{end}: the last stop detached its driver"
        );
        let finished = env.finish_with(&watchdog, |_| {});
        assert!(
            finished.is_ok(),
            "{end}: the environment finishes behind the last stop: {finished:?}"
        );
    }
}

/// What the supervisor of the refused finish case's watchdog reports as it is asked to contain.
const CONTAINED: &str = "the supervisor was asked to contain";

/// The supervisor of the refused finish case's watchdog. It reports that it was asked to contain and then
/// holds its caller for good through the connect module's hold, as the supervisor of a teardown watchdog does.
struct Holds;

impl Supervisor for Holds {
    fn contain(&self) {
        crate::exact_child::report(CONTAINED);
        connect::hold("the refused finish stood at its deadline");
    }
}

/// A finish that the environment refuses for a registration still standing, with its watchdog at its deadline
/// and the watchdog's worker still in its wait, ends in the watchdog's containment and not by the unwind. The
/// environment refuses such a finish ahead of any reading of the clock, so the cases' finish disarms the
/// watchdog ahead of its drop: the disarm reads the clock and latches the deadline that passed, and the drop
/// then waits for the supervisor, which for a teardown watchdog parks. A child counts one registration on a
/// stand-in environment, puts a scripted clock at the deadline of a watchdog whose worker stays in its wait,
/// and runs the cases' finish under the abort guard. It reports that its supervisor was asked to contain and
/// still runs a second later. A finish that dropped the watchdog with no disarm would end the unlatched
/// deadline by that drop: no containment is asked, the refusal unwinds under the guard, and the child ends by
/// the abort with no such report.
#[test]
fn a_finish_refused_for_a_live_registration_at_its_deadline_ends_in_the_watchdogs_containment() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    let tests = "storage::device::spdk::hardware_tests::fence_premise::tests::restart_form";
    let name = "a_finish_refused_for_a_live_registration_at_its_deadline_ends_in_the_watchdogs_containment";
    let id = format!("{tests}::{name}");
    if is_child(&id) {
        report(&entered(&id));
        end_a_stray_child();
        let (watchdog, deadline) = watchdog_tests::scripted(Arc::new(Holds));
        let env = Environment::detached();
        env.registered();
        deadline.cross();
        assert!(!watchdog.expired(), "the worker published no expiry");
        finish(env, watchdog, AbortOnUnwind, true);
        return;
    }
    let mut child = ExactChild::spawn(&id, &[]).expect("the child starts");
    let until = Instant::now() + EXPIRY;
    let contained = loop {
        match child.next_report(until) {
            Some(line) if line == CONTAINED => break true,
            Some(_) => {}
            None => break false,
        }
    };
    let ended = child.finish(Instant::now() + PARKED_FOR);
    let runs = matches!(ended, Outcome::Stalled { .. });
    assert_eq!((contained, runs), (true, true), "{ended:?}");
}

/// The words in which the restart's fixture refuses a pair under another key than its live attach's.
const UNENROLLED: &str =
    "the restart's fixture does not enroll the local record's pair: Key; nothing is attached";

/// A local record of the sample binding whose key is the key of the volume's attach entry 0, epoch 1 and
/// incarnation 1, under a host ID of sixteen bytes `id`.
fn of_entry_0(id: u8) -> LocalRecord {
    let key = Key::decode((1 << 32) | 1).expect("a key of epoch 1 and incarnation 1");
    let fresh = LocalRecord::fresh(record().binding().clone(), key, || Some([id; 16]));
    fresh.expect("a record of the sample binding")
}

/// The check of the restart's case over `setup`'s owner lock and host double: the admission of the recorded
/// pair, then the enrollment of the admitted record in the successor's fixture.
fn checked(setup: &Setup) -> Result<Enrolled, String> {
    let recorded = recorded_pair(&setup.lock, setup.host())?;
    enrolled(recorded, limits())
}

/// A recorded pair that the restart's fixture cannot enroll is refused inside the case's check, with no
/// environment started. The sample record's key carries incarnation 2, and the fixture's volume record holds
/// its one live attach at entry 0, whose key carries incarnation 1. The mappings admit the record, and the
/// enrollment refuses its pair with `Key`, in words; through the case's check under `start_behind`, the
/// stand-in for the environment's start is not called. A fixture that unwraps its enrollment panics here in the
/// refusal's place.
#[test]
fn a_recorded_pair_the_restarts_fixture_cannot_enroll_is_refused_with_no_environment_started() {
    let setup = Setup::new();
    let sample = record().pair().key.incarnation().get();
    assert_eq!(sample, 2, "the sample record's key incarnation");
    let refused = Some(UNENROLLED.to_owned());
    assert_eq!(enrolled(record(), limits()).err(), refused);
    let starts = Cell::new(0);
    let behind = start_behind(|| checked(&setup), || starts.set(starts.get() + 1));
    assert_eq!((behind.err(), starts.get()), (refused, 0));
}

/// The restart's fixture enrolls a pair under the key of the volume's attach entry 0. For a record of the
/// sample binding whose key is that key, written out as epoch 1 and incarnation 1, the fixture's volume record
/// holds the record's pair for the holder's live attach. A fixture that refused every pair, under which the
/// case above holds as well, refuses this one.
#[test]
fn the_restarts_fixture_enrolls_a_pair_under_the_key_of_attach_entry_0() {
    let first = of_entry_0(9);
    let fixture = enrolled(first.clone(), limits()).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(
        fixture.volume.enrolled(fixture.holder.host),
        Some(first.pair())
    );
}

/// The restart's second step holds the lock's record to the pair the case's check enrolled. The state
/// directory's local record carries the key of attach entry 0, its signed assignment names that entry's key
/// incarnation, 1, where the sample's names 2, and the case's check admits and enrolls the record.
/// With the record as the check read it, the restart sequence's second step over the check's fixture gives the
/// record's pair. The record is then replaced by one of the same binding and key under another host ID, which
/// the admission admits as well: the second step over the check's fixture refuses it with `Altered`, the
/// refusal that stands ahead of the successor's connect. A fixture enrolled from a second read of the record
/// holds the replaced record's pair and passes it, which the last assertion shows.
#[test]
fn the_restarts_second_step_holds_the_locks_record_to_the_pair_the_check_enrolled() {
    let mut setup = Setup::new();
    let entry_0 = Assignment {
        incarnation: Incarnation::new(1).expect("an incarnation in range"),
        ..sample()
    };
    let signed = entry_0.sign(&HOST_KEY).expect("the sample's fields sign");
    std::fs::write(setup.state.join("assignment"), signed).unwrap();
    let (first, later) = (of_entry_0(9), of_entry_0(4));
    let second_step = |fixture: &Enrolled, setup: &Setup| {
        crate::failover::restart::bound(&fixture.holder, &setup.lock, &fixture.volume)
    };
    setup.lock.persist_local(&first).unwrap();
    let fixture = checked(&setup).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(second_step(&fixture, &setup), Ok(first.pair()));
    setup.lock.persist_local(&later).unwrap();
    assert_eq!(
        second_step(&fixture, &setup),
        Err(Local::Altered),
        "a record replaced behind the check"
    );
    let reread = checked(&setup).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(
        second_step(&reread, &setup),
        Ok(later.pair()),
        "a fixture enrolled from a second read"
    );
}
