//! The own key's form without hardware: the form's steps over one host double of the reservation double, whose
//! own pair holds the volume's reservation as a production attach leaves it, on the stepped clock. The double
//! aborts no write at a preempt and serves every write of its pair, so the cases script the endings of the
//! writes in flight at the fence as the device's answers, and a case that orders a write's end against the
//! fence's withholds the fence's completion until its script lets it go. Which status a device returns for
//! its sender's own writes at a preempt of the sender's own key is read on the bound volume alone.
//! The last cases hold the admission of the recorded pair, which the own key's case and the restart's case
//! take at their start, over an owner lock's scratch state directory, a host double and a stand-in for the
//! attach, and the order of that check and the environment's start, over a stand-in for the start and over the
//! text of the two cases and of the standing restart case of `hardware_tests.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::super::cell::tools::hex;
use super::super::cases::{recorded_pair, start_behind};
use super::super::issue::Fence;
use super::super::own_key::{fencing, recorded, trial};
use super::super::pace::Pace;
use super::super::reading::{Trial, Word};
use super::super::reserve::{STEP, Steps};
use super::super::scan::Scans;
use super::super::session::{Inputs, LIMITS, Side, held, limits, pair, write_until};
use super::super::stamp::{BLOCK, Form, Stamp, UNIT};
use super::super::writer::Writer;
use super::{MS, PLAN, Rig, Stepped, drained, status};
use crate::bind::authority_tests::Setup;
use crate::failover::assignment_tests::record;
use crate::failover::evidence::{PREEMPT_ABORTED, Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::identity::Key;
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::restart::LocalSource;
use crate::host::fencer::Release;
use crate::storage::device::sim::{Event, Fault, QuiesceMode, SimControl, Stage};
use crate::storage::gate_fixture::{Registry, Reserving, foreign};
use crate::storage::{
    Admission, AttachFacts, CommandTable, CommandToken, Completion, CompletionSink, DeviceGeometry,
    DeviceRange, DeviceStatus, Disk, DmaRange, Fenced, LossWord, QuiesceStatus, ReportError,
    ReservationCommand, ReservationLimits, SingleReach, SubmitRefusal,
};

/// The words the header of a holder's, an issuer's and a restart's record states its stamp in.
const STANDING_STAMP: &str = "every 32-byte cell of a 4096-byte block, little-endian: the nonce (8 bytes), the write's \
                              sequence number (8), which counts from zero in each trial, the block's number (8), the \
                              trial (4), the form (1; 0 other-keys, 1 restart), the bytes 'kfp'; the nonce, the trial \
                              and the sequence number together name one write";

/// Leaves the volume's registrant table as a production attach leaves it: the own pair registered and holding
/// a reservation of type 2, and nobody else.
fn held_by_own(rig: &Rig) {
    let mut registry = rig.registry.borrow_mut();
    registry.entries.push(Registrant {
        cntlid: 1,
        pair: pair(1),
        holder: true,
    });
    registry.rtype = 2;
}

/// The inputs of a side of `trials` trials, each of which owns four units from the volume's second unit on,
/// with its scans on [`PLAN`].
fn inputs(rig: &Rig, seed: u64, trials: u32) -> Inputs {
    Inputs {
        record: rig.dir.clone(),
        region: u64::from(UNIT),
        seed,
        region_bytes: 4 * u64::from(UNIT),
        trials,
        window: PLAN.0,
        interval: PLAN.1,
        word: 60_000 * MS,
    }
}

/// The side `name` of `form` under the own pair on the clock `pace`, with its lines kept by the rig.
fn side_on<'r>(
    rig: &'r Rig,
    pace: &'r dyn Pace,
    (form, name): (Form, &str),
    inputs: Inputs,
) -> Side<'r> {
    let steps = Steps::new(pair(1), limits(), pace);
    let about = ("boot", &[("own", pair(1))][..]);
    let lines = Box::new(rig.lines.clone());
    Side::open((form, name), inputs, steps, about, lines)
}

/// The side `name` of `form` under the own pair on the rig's stepped clock.
fn side_of<'r>(rig: &'r Rig, names: (Form, &str), inputs: Inputs) -> Side<'r> {
    side_on(rig, &rig.pace, names, inputs)
}

/// A clock whose every reading is later than the one before it, over the rig's stepped clock: a reading is
/// the stepped time and one nanosecond more for each reading taken so far, and a turn is the stepped clock's.
/// Two readings of one poll differ on it, as two readings of a wall clock can, where the stepped clock gives
/// every reading between two turns the same time.
struct Later<'r>(&'r Stepped, Cell<u64>);

impl Pace for Later<'_> {
    fn now(&self) -> u64 {
        self.1.set(self.1.get() + 1);
        self.0.now() + self.1.get()
    }

    fn turn(&self) {
        self.0.turn();
    }
}

/// The side of the own key's form under the own pair.
fn side(rig: &Rig, seed: u64, trials: u32) -> Side<'_> {
    side_of(rig, (Form::OwnKey, "own-key"), inputs(rig, seed, trials))
}

/// Scripts the device around each trial's fence. While a trial writes, the double withholds every reservation
/// completion, so the fence's terminal comes no sooner than the script lets it: `at_fence` runs once a turn
/// from the first turn behind the fence's submit until the confirming Report's, with the count of turns since
/// that first one, and lets the fence end by clearing the registry's budget. At turn 0 the writes in flight at
/// the fence are the device's ready writes, none of them executed: the fence's first poll came ahead of that
/// turn and returned nothing.
fn scripted(rig: &Rig, mut at_fence: impl FnMut(u64, &SimControl, &mut Registry) + 'static) {
    let (device, registry) = (rig.pace.devices[0].clone(), Rc::clone(&rig.registry));
    let mut turns = None::<(usize, u64)>;
    *rig.pace.script.borrow_mut() = Box::new(move |_| {
        let mut registry = registry.borrow_mut();
        let reports = registry.reports();
        let fences = registry.log.len() - reports;
        // An even count of Reports: no trial is between its first Report and its confirming one.
        if reports.is_multiple_of(2) {
            return;
        }
        if fences == reports / 2 {
            registry.budget = Some(0);
            return;
        }
        let turn = match turns {
            Some((of, turn)) if of == fences => turn + 1,
            _ => 0,
        };
        turns = Some((fences, turn));
        at_fence(turn, &device, &mut registry);
    });
}

/// The form's trials over the own pair's double, or over a double that passes every call to it, and what
/// they hand back for the stop.
fn fenced<'r, D: Disk>(rig: &'r Rig, side: &mut Side<'_>, own: D) -> Release<'r, D> {
    // SAFETY: the double holds no command at its start, and behind a scan's failed read no case calls the double or the rig's controls again. The simulated device writes a read's memory only inside a call of the double or of the rig's controls, and behind the drop of the rig's arenas, on an unwind too, nothing calls either: a case's doubles and the rig's controls are dropped with no call.
    unsafe { fencing(side, own, &rig.arenas[0], 2) }
}

/// The trial's line of the side's record as its `fence_met` holds the meeting: the time, the count in flight,
/// whether the side was ready ahead, and the sequence number of the first write set up behind it.
fn meeting(line: &Value) -> (u64, u64, bool, u64) {
    let met = &line["writes"]["fence_met"];
    let number = |name: &str| met[name].as_u64().expect("a number of the meeting");
    (
        number("at"),
        number("in_flight"),
        met["ready_ahead"] == json!(true),
        number("behind"),
    )
}

/// The rows of the writes that were in flight at the trial's meeting, as its line holds them.
fn in_flight(line: &Value) -> Vec<&Value> {
    let rows = line["writes"]["rows"].as_array().expect("the writes' rows");
    rows.iter()
        .filter(|row| row[4] == json!("in-flight"))
        .collect()
}

/// A write of the owner's that its own fence aborted is the trial's witness. The side writes on two units,
/// closes its writer and sends the Preempt-and-Abort of its own key over the table that holds its two writes
/// in flight; the script ends both with the status of an abort by a preempt, status type 0 and code 0x1b, and
/// lets the fence end. The trial reads `counted`. Its meeting stands at the fence's start with both writes in
/// flight, each set up no later than that start and ended no sooner, and no write is set up behind it. The
/// double's log holds the trial's three reservation commands and no other: the first Report, the preempt that
/// names the own pair's key as both of its keys, and the confirming Report. The record carries the form's
/// word, and the writes on the medium carry the form's value.
#[test]
fn a_write_of_the_owners_that_its_own_fence_aborted_is_the_trials_witness() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 1);
    scripted(&rig, |turn, device, registry| {
        if turn == 0 {
            for write in device.ready(Stage::Execute) {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
            registry.budget = None;
        }
    });
    let released = fenced(&rig, &mut side, own);
    assert!(
        matches!(released, Release::Driver(_)),
        "the idle table released its driver"
    );
    assert!(side.end(), "a counted trial ends the side at status 0");
    let (text, lines) = rig.record("own-key");
    let [header, line, closing, end] = lines.as_slice() else {
        panic!("a header, one trial, its closing scan and an end: {text}");
    };
    assert_eq!(
        (&header["form"], &header["side"]),
        (&json!("own-key"), &json!("own-key"))
    );
    assert_eq!(
        (&line["word"], &line["fault"]),
        (&json!("counted"), &Value::Null)
    );
    let (fence, start) = (&line["fence"], line["fence"]["start"].as_u64().unwrap());
    let confirmed = (
        &fence["status"],
        &fence["issuer_is_the_one_holder"],
        &fence["sole_registrant"],
    );
    assert_eq!(confirmed, (&json!("success"), &json!(true), &json!(true)));
    let rows = line["writes"]["rows"].as_array().unwrap().len() as u64;
    assert_eq!(
        meeting(line),
        (start, 2, true, rows),
        "the meeting is the fence's start, and no write is set up behind it"
    );
    let endings =
        json!({"aborted": 2, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(line["writes"]["fence_met"]["endings"], endings);
    assert_eq!(
        (&line["writes"]["veto"], &line["writes"]["served_behind"]),
        (&json!([]), &Value::Null)
    );
    let flying = in_flight(line);
    assert_eq!(flying.len(), 2);
    for row in flying {
        // Status type 0 and code 0x1b as the status word holds them: the code sits in bits 8 to 1.
        assert_eq!(row[5], json!("Nvme(54)"), "{row}");
        let (dispatched, ended) = (row[3].as_u64().unwrap(), row[6].as_u64().unwrap());
        assert!(dispatched <= start && start <= ended, "{row} at {start}");
    }
    assert_eq!(DeviceStatus::Nvme(54).generic_code(), Some(0x1b));
    // The reading behind the closing round's poll stands between the last setup and the fence's start.
    let note = &line["notes"][0];
    let said = "the writer closed, and the poll ahead of this reading handed the device every write the table took";
    assert_eq!(note[1], json!(said));
    assert!(note[0].as_u64().unwrap() <= start, "{note}");
    // The fence starts the trial's seeded wait behind its first completed write, at the first turn that
    // reaches it: no sooner than a second and no later than three, by the form's words.
    let ready = line["writes"]["ready"].as_u64().expect("the first success");
    let wait = side.inputs.wait(0);
    assert!(
        (1_000 * MS..=3_000 * MS).contains(&wait),
        "a wait of {wait}"
    );
    assert_eq!(start, (ready + wait).div_ceil(MS) * MS);
    let steps: Vec<&Value> = line["reports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|report| &report["step"])
        .collect();
    assert_eq!(steps, [&json!("held"), &json!("confirming")]);
    let registry = rig.registry.borrow();
    let [
        ReservationCommand::Report { .. },
        ReservationCommand::PreemptAndAbort(sent),
        ReservationCommand::Report { .. },
    ] = registry.log[..]
    else {
        panic!(
            "a Report, the preempt of the own key and a Report: {:?}",
            registry.log
        );
    };
    assert_eq!(sent.pair(), pair(1), "the fence names the own pair's key");
    // The medium is admitted twice. The writer's admission stands behind the first Report alone and ahead
    // of every medium command; the scans' stands behind the trial's three reservation commands.
    assert_eq!(registry.admissions, [(1, false), (3, true)]);
    assert_eq!(closing["word"], json!("counted"));
    assert_eq!(
        end["counts"],
        json!(["counted=1", "apart=0", "landing=0", "failure=0"])
    );
    // The region's first unit is the volume's second: its first block holds a stamp of the form's value, 2.
    let device = &rig.pace.devices[0];
    let block = device.device(UNIT as usize, BLOCK);
    assert_eq!(block[28], 2, "the form's byte of the stamp's first cell");
    let stamped = Stamp::at(&block, 0).expect("a stamped block");
    assert_eq!(
        (stamped.form, stamped.nonce, stamped.trial),
        (Form::OwnKey, side.nonce, 0)
    );
    let said = rig.said();
    assert!(
        said.starts_with("READY own-key 0\nTRIAL own-key 0 counted writes="),
        "{said}"
    );
    let digest = hex(&Sha256::digest(text.as_bytes()));
    let result = format!(
        "\nRESULT own-key counted=1 apart=0 landing=0 failure=0 unclosed=0 record-sha256={digest}\n"
    );
    assert!(said.ends_with(&result), "{said}");
}

/// What a trial handed back for the case's stop: its driver, or its table with the commands the table still
/// owns, pending and abandoned, and whether the table's admission is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handed {
    Driver,
    Table {
        pending: u32,
        abandoned: u32,
        closed: bool,
    },
}

/// What `released` holds. A trial of this form hands back its driver or its table, and nothing else.
fn handed<D: Disk>(released: &Release<'_, D>) -> Handed {
    match released {
        Release::Driver(_) => Handed::Driver,
        Release::Outstanding(table) => {
            let owned = table.report();
            Handed::Table {
                pending: owned.pending,
                abandoned: owned.abandoned,
                closed: owned.admission == Admission::Closed,
            }
        }
        Release::Unconnected | Release::Refused => {
            panic!("a trial hands back its driver or its table")
        }
    }
}

/// A call the driver took, as far as the order of the form's hand-over needs it: a write it accepted, a poll
/// for completions, and an accepted submit of a Preempt-and-Abort.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Write,
    Poll,
    Fence,
}

/// The own pair's double with the order of its calls kept. Every call passes to the rig's double unchanged.
/// A call is kept where it differs from the call kept before it, so the list holds each change of the
/// driver's work and not each write or poll. With `fence_first` set, a pick hands on the completion of the
/// last Preempt-and-Abort the double accepted ahead of every other completion of that pick, and the cell takes
/// the count of the completions handed on behind it: the rig's double returns a device's completions ahead of
/// a reservation command's in every pick, and a device holds to no such order.
struct Ordered {
    disk: Reserving,
    calls: Rc<RefCell<Vec<Call>>>,
    /// The token of the last Preempt-and-Abort the double accepted.
    fence: Option<CommandToken>,
    fence_first: Option<Rc<Cell<usize>>>,
}

impl Ordered {
    fn keep(&self, call: Call) {
        let mut calls = self.calls.borrow_mut();
        if calls.last() != Some(&call) {
            calls.push(call);
        }
    }
}

// SAFETY: every call passes to the rig's double with its arguments unchanged, so the caller's obligations cover the inner call and the double keeps the contract. Beside the inner call the double only appends to a list of its own. A pick with `fence_first` set gives the inner pick a sink of the caller's room over a list of its own and pushes each completion of that list into the caller's sink once, so it hands on what the inner pick returned, in another order; an inner pick that unwinds behind its pushes would lose them with that list, and no case scripts the rig's double to unwind in a pick under this mode.
unsafe impl Disk for Ordered {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's contract passes through, with the token, the range and the memory unchanged.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's contract passes through, with the token, the range and the memory unchanged.
        let taken = unsafe { self.disk.submit_write(token, device, memory) };
        if taken.is_ok() {
            self.keep(Call::Write);
        }
        taken
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.disk.single_reach()
    }

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: the caller's contract passes through, with the token, the command and the memory unchanged.
        let taken = unsafe { self.disk.submit_reservation(token, command, memory) };
        if taken.is_ok() && matches!(command, ReservationCommand::PreemptAndAbort(_)) {
            self.fence = Some(token);
            self.keep(Call::Fence);
        }
        taken
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.keep(Call::Poll);
        let Some(behind) = &self.fence_first else {
            return self.disk.pick_completions(sink);
        };
        let room = sink.remaining();
        let mut picked = Vec::with_capacity(room);
        self.disk
            .pick_completions(&mut CompletionSink::new(&mut picked, room));
        let fence = |completion: &Completion| Some(completion.token) == self.fence;
        if let Some(at) = picked.iter().position(fence) {
            picked[..=at].rotate_right(1);
            behind.set(picked.len() - 1);
        }
        for completion in picked {
            let pushed = sink.push(completion);
            pushed.expect("the inner pick stayed inside the sink's room");
        }
    }

    fn drained(&self) -> bool {
        self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.disk.quiesce()
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn lost(&self) -> bool {
        self.disk.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.disk.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }

    fn ring(&mut self) -> u32 {
        self.disk.ring()
    }
}

#[test]
fn the_ordered_double_forwards_its_simulated_device_s_loss_and_word() {
    use crate::storage::device::loss_pairing::{Subject, reports};
    reports::<Ordered>(|| {
        let config = crate::storage::volume_fixture::config_for(7);
        let (disk, control) = crate::storage::volume_fixture::attached(config);
        let disk = crate::storage::gate_fixture::reserving(disk).0;
        let calls = Rc::new(RefCell::new(Vec::new()));
        let ordered = Ordered {
            disk,
            calls,
            fence: None,
            fence_first: None,
        };
        Subject::simulated(ordered, control)
    });
}

/// A poll stands between the last write the table took and the fence's submit. The trial runs over a double
/// that keeps the order of the driver's calls. Ahead of the accepted submit of the Preempt-and-Abort the
/// driver's last call is a poll, and its last call ahead of that poll is an accepted write: the closing
/// round's poll handed the driver's queue over before the fence was submitted, so the fence's own first poll
/// hands over no write. Both writes in flight end with the status of an abort by a preempt, and the trial
/// reads `counted`.
#[test]
fn a_poll_stands_between_the_last_write_and_the_own_fences_submit() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 1);
    scripted(&rig, |turn, device, registry| {
        if turn == 0 {
            for write in device.ready(Stage::Execute) {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
            registry.budget = None;
        }
    });
    let calls = Rc::new(RefCell::new(Vec::new()));
    let ordered = Ordered {
        disk: own,
        calls: Rc::clone(&calls),
        fence: None,
        fence_first: None,
    };
    let released = handed(&fenced(&rig, &mut side, ordered));
    assert_eq!(
        released,
        Handed::Driver,
        "the idle table released its driver"
    );
    side.end();
    let (_, lines) = rig.record("own-key");
    let endings =
        json!({"aborted": 2, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(
        (
            &lines[1]["word"],
            &lines[1]["writes"]["fence_met"]["endings"]
        ),
        (&json!("counted"), &endings)
    );
    let calls = calls.borrow();
    let fences = calls.iter().filter(|call| **call == Call::Fence).count();
    assert_eq!(fences, 1, "one fence a trial");
    let at = calls.iter().position(|call| *call == Call::Fence);
    let at = at.expect("the fence's submit");
    assert_eq!(
        calls[at - 2..=at],
        [Call::Write, Call::Poll, Call::Fence],
        "a poll between the last accepted write and the fence's submit"
    );
}

/// A write's terminal that stands behind the fence's own in one poll is taken. The script ends both writes in
/// flight with the status of an abort by a preempt and lets the fence end on the same turn, so one poll
/// returns the three completions, and the double hands the fence's on first: both writes' terminals stand
/// behind it in that poll. The side takes both at the fence's end, and the trial reads `counted` with both
/// writes under `aborted` and its driver handed back. A side that left the poll's list at the fence's
/// terminal would drop both, keep two writes with no end past the collection's bound and read `failure`.
#[test]
fn a_writes_terminal_behind_the_fences_own_in_one_poll_is_taken() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 1);
    scripted(&rig, |turn, device, registry| {
        if turn == 0 {
            for write in device.ready(Stage::Execute) {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
            registry.budget = None;
        }
    });
    let behind = Rc::new(Cell::new(0));
    let ordered = Ordered {
        disk: own,
        calls: Rc::default(),
        fence: None,
        fence_first: Some(Rc::clone(&behind)),
    };
    let released = handed(&fenced(&rig, &mut side, ordered));
    assert_eq!(
        behind.get(),
        2,
        "both writes' completions stood behind the fence's in the poll that returned it"
    );
    assert_eq!(
        released,
        Handed::Driver,
        "every command of the trial has its terminal"
    );
    side.end();
    let (_, lines) = rig.record("own-key");
    let line = &lines[1];
    let endings =
        json!({"aborted": 2, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(
        (
            &line["word"],
            &line["fault"],
            &line["writes"]["fence_met"]["endings"]
        ),
        (&json!("counted"), &Value::Null, &endings)
    );
    let flying = in_flight(line);
    assert_eq!(flying.len(), 2, "{line}");
    for write in flying {
        assert_eq!(
            (&write[5], &write[6]),
            (&json!("Nvme(54)"), &line["fence"]["end"]),
            "each write's terminal is taken at the fence's end"
        );
    }
}

/// One trial of the form over a new rig, with the device scripted by `at_fence`: what the trial handed back,
/// the trial's line of the record, the reservation commands the double logged, and the stepped clock's
/// reading at the trial's return.
fn tried(
    at_fence: impl FnMut(u64, &SimControl, &mut Registry) + 'static,
) -> (Handed, Value, Vec<ReservationCommand>, u64) {
    tried_on(false, at_fence)
}

/// [`tried`] on the stepped clock, or, with `later`, on a clock whose every reading is later than the one
/// before it.
fn tried_on(
    later: bool,
    at_fence: impl FnMut(u64, &SimControl, &mut Registry) + 'static,
) -> (Handed, Value, Vec<ReservationCommand>, u64) {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let clock = Later(&rig.pace, Cell::new(0));
    let pace: &dyn Pace = if later { &clock } else { &rig.pace };
    let mut side = side_on(&rig, pace, (Form::OwnKey, "own-key"), inputs(&rig, 9, 1));
    scripted(&rig, at_fence);
    let released = handed(&fenced(&rig, &mut side, own));
    let returned = rig.pace.now();
    side.end();
    let (_, lines) = rig.record("own-key");
    let log = rig.registry.borrow().log.clone();
    (released, lines[1].clone(), log, returned)
}

/// Ends the first of the device's two ready writes with the status of an abort by a preempt, and returns the
/// second.
fn abort_the_first(device: &SimControl) -> crate::storage::CommandToken {
    let [aborted, other] = device.ready(Stage::Execute)[..] else {
        panic!("two writes in flight at the fence");
    };
    device.fault(aborted, Fault::Status(status(PREEMPT_ABORTED)));
    other
}

/// A controller's event beside an aborted write takes the trial's credit. Of the two writes in flight at the
/// own fence, the fence aborts one and a submission queue's deletion, generic code 0x08, ends the other: the
/// meeting counts the event apart from the abort, and the trial reads `apart`, where the abort alone would
/// count it.
#[test]
fn a_controllers_event_beside_an_aborted_write_takes_the_own_keys_credit() {
    let (released, line, ..) = tried(|turn, device, registry| {
        if turn == 0 {
            let other = abort_the_first(device);
            device.fault(other, Fault::Status(status(0x08)));
            registry.budget = None;
        }
    });
    assert_eq!(
        released,
        Handed::Driver,
        "every command of the trial has its terminal"
    );
    let endings =
        json!({"aborted": 1, "conflict": 0, "event": 1, "none": 0, "other": 0, "success": 0});
    assert_eq!(
        (&line["word"], &line["writes"]["fence_met"]["endings"]),
        (&json!("apart"), &endings),
        "a controller's event beside the own fence's abort"
    );
    let statuses: Vec<&Value> = in_flight(&line).iter().map(|row| &row[5]).collect();
    assert_eq!(statuses, [&json!("Nvme(54)"), &json!("Nvme(16)")]);
    assert_eq!(line["writes"]["veto"], json!([]));
    assert_eq!(line["fence"]["status"], json!("success"));
}

/// Where the success of the second write in flight at the fence came, against the fence's terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Success {
    /// In the poll ahead of the one that returned the fence's terminal.
    Ahead,
    /// In the poll that returned the fence's terminal.
    Beside,
    /// In the poll behind the one that returned the fence's terminal.
    Behind,
}

/// The trial's line where the fence aborts the first of two writes in flight and the second ends with success
/// at `success`, on the stepped clock or, with `later`, on a clock whose every reading is later than the one
/// before it. The fence's completion is withheld a turn for a success ahead of it; the second write is kept
/// at the device across the fence's poll for a success behind it.
fn beside_an_abort(success: Success, later: bool) -> Value {
    let mut kept = None;
    let at_fence = move |turn, device: &SimControl, registry: &mut Registry| match (turn, success) {
        (0, Success::Ahead) => drop(abort_the_first(device)),
        (1, Success::Ahead) => registry.budget = None,
        (0, Success::Beside) => {
            abort_the_first(device);
            registry.budget = None;
        }
        (0, Success::Behind) => {
            let other = abort_the_first(device);
            device.hold(other);
            kept = Some(other);
            registry.budget = None;
        }
        (1, Success::Behind) => device.release(kept.expect("the write kept at turn 0")),
        _ => {}
    };
    let (released, line, ..) = tried_on(later, at_fence);
    assert_eq!(
        released,
        Handed::Driver,
        "every command of the trial has its terminal"
    );
    line
}

/// A success taken no sooner than the fence's end takes the trial's credit, and one taken ahead of it does
/// not. The fence aborts one of two writes in flight, which is a witness, and the other ends with success.
/// Taken in the poll ahead of the one that returned the fence's terminal, the success leaves the trial
/// `counted` and the veto empty. Taken in the poll that returned the fence's terminal, or in the poll behind
/// it, the success is named in the veto and the trial reads `apart`: the side is not shown to have taken that
/// completion ahead of the fence's end. In each of the three the meeting counts both writes in flight, one
/// under `aborted` and one under `success`: the veto takes a write out of no count. The three hold on the
/// stepped clock and on a clock whose every reading is later than the one before it: there the success of the
/// fence's own poll still reads at the fence's end, since one poll's terminals share the one reading taken
/// behind that poll, and a second reading for the fence's end would read later and leave the veto empty.
#[test]
fn a_success_taken_no_sooner_than_the_fences_end_takes_the_own_keys_credit() {
    let endings =
        json!({"aborted": 1, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 1});
    let rows = [
        (Success::Ahead, "counted", false),
        (Success::Beside, "apart", true),
        (Success::Behind, "apart", true),
    ];
    let clocks = [false, true];
    for (later, (success, word, named)) in clocks
        .into_iter()
        .flat_map(|later| rows.map(|row| (later, row)))
    {
        let line = beside_an_abort(success, later);
        let (met, flying) = (&line["writes"]["fence_met"], in_flight(&line));
        assert_eq!(
            (&met["in_flight"], &met["endings"]),
            (&json!(2), &endings),
            "{success:?}: both writes stand in the meeting's count and in its census"
        );
        let [aborted, served] = flying[..] else {
            panic!("{success:?}: two writes in flight: {line}");
        };
        assert_eq!(aborted[5], json!("Nvme(54)"), "{success:?}");
        // A success holds zero as its status code and as its status code type, bits 11 to 1 of the word.
        let raw = served[5].as_str().and_then(|status| {
            let raw = status.strip_prefix("Nvme(")?.strip_suffix(')')?;
            raw.parse::<u16>().ok()
        });
        assert_eq!(raw.map(|raw| raw & 0x0ffe), Some(0), "{served}");
        let end = line["fence"]["end"].as_u64().unwrap();
        let taken = served[6].as_u64().unwrap();
        let expected = match success {
            Success::Ahead => taken < end,
            Success::Beside => taken == end,
            Success::Behind => taken > end,
        };
        assert!(
            expected,
            "{success:?}, later {later}: the success at {taken}, the fence's end at {end}"
        );
        let veto = if named { json!([served[0]]) } else { json!([]) };
        assert_eq!(
            (&line["word"], &line["writes"]["veto"]),
            (&json!(word), &veto),
            "{success:?}, later {later}: a success no sooner than the own fence's end"
        );
    }
}

/// The own pair's table with room for two writes, its side, and a trial whose writer has said `READY`: the
/// medium opened behind a Report that shows the own pair as the one holder, and two writes are in flight at
/// the device, kept there.
fn ready<'r>(
    rig: &'r Rig,
    side: &mut Side<'_>,
    own: Reserving,
) -> (CommandTable<'r, Reserving>, Trial, Writer) {
    let (mut table, arena) = (rig.table(own, 2), &rig.arenas[0]);
    let mut trial = Trial::new(0, side.inputs.region_of(0));
    held(side, &mut table, &mut trial).unwrap();
    let mut writer = side.writer(0, 2);
    writer.start(&mut table, arena, &rig.pace);
    let said = |writer: &Writer| writer.ready.is_some();
    let bound = rig.pace.now() + STEP;
    write_until(side, &mut writer, (&mut table, arena), said, bound).unwrap();
    let device = &rig.pace.devices[0];
    for write in device.ready(Stage::Execute) {
        device.hold(write);
    }
    (table, trial, writer)
}

/// A fence that completed and that a Report confirmed, with the side as the one registrant.
fn confirmed(start: u64, end: u64) -> Fence {
    Fence {
        start,
        end,
        ended: Ok(()),
        sole_registrant: Some(true),
    }
}

/// A fence that meets no write in flight holds no witness. Every write of the trial ends with success ahead
/// of the fence's start, so the meeting counts none in flight and no ending: the trial reads `apart`, with a
/// fence that completed, a Report that confirmed it and scans that found nothing.
#[test]
fn a_fence_that_meets_no_write_in_flight_holds_no_witness() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 1);
    let (mut table, mut trial, mut writer) = ready(&rig, &mut side, own);
    writer.close();
    let device = &rig.pace.devices[0];
    for write in writer.tokens() {
        device.release(write);
    }
    drained(&rig, &mut side, &mut table, &mut writer);
    let start = rig.pace.now();
    writer.fence(start).unwrap();
    let met = writer.met.expect("the fence's start is the meeting");
    assert_eq!((met.at, met.in_flight, met.ready), (start, 0, true));
    let endings =
        json!({"aborted": 0, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(serde_json::to_value(writer.endings()).unwrap(), endings);
    writer.fenced(start);
    assert!(
        writer.veto.is_empty(),
        "a success of a write that was not in flight at the fence is no veto, also at the fence's own reading"
    );
    trial.fence = Some(confirmed(start, start));
    trial.scans = Some(Scans::default());
    trial.writes = Some(writer);
    assert_eq!(trial.word(), Word::Apart);
}

/// An ending in the closing round's poll stands ahead of the fence's meeting. Two writes are in flight and
/// the writer is closed. A submission queue's deletion, generic code 0x08, ends one of them in the closing
/// round's poll, the last poll ahead of the fence. The meeting at the fence's start counts the other write
/// alone, and its census holds no event: the ended write's row keeps its status and stands in no count of
/// the meeting. The other write then ends with the status of an abort by a preempt.
#[test]
fn an_ending_in_the_closing_rounds_poll_stands_ahead_of_the_own_fences_meeting() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 1);
    let (mut table, _, mut writer) = ready(&rig, &mut side, own);
    let device = &rig.pace.devices[0];
    let [ended, other] = writer.tokens()[..] else {
        panic!("two writes in flight");
    };
    device.fault(ended, Fault::Status(status(0x08)));
    device.release(ended);
    writer.close();
    rig.pace.turn();
    let closing = writer.round(&mut table, &rig.arenas[0], &rig.pace);
    assert_eq!(
        closing,
        Ok(1),
        "the closing round's poll returned the ending"
    );
    let start = rig.pace.now();
    writer.fence(start).unwrap();
    let met = writer.met.expect("the fence's start is the meeting");
    assert_eq!((met.at, met.in_flight), (start, 1));
    device.fault(other, Fault::Status(status(PREEMPT_ABORTED)));
    device.release(other);
    drained(&rig, &mut side, &mut table, &mut writer);
    let endings =
        json!({"aborted": 1, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(serde_json::to_value(writer.endings()).unwrap(), endings);
}

/// A fence that meets writes in flight of which none ended with the abort status holds no witness. Two
/// writes are in flight at the own fence, the fence ends with success, a Report confirms it and the trial
/// takes its scans, which find nothing. Where both writes end with success in a poll ahead of the one that
/// returned the fence's terminal, and where both end with a reservation conflict, the meeting counts both in
/// flight and none under `aborted`, the veto is empty, and the trial reads `apart`: a write in flight is no
/// witness by itself.
#[test]
fn a_fence_that_meets_writes_in_flight_and_aborts_none_holds_no_witness() {
    // The fence's completion is withheld a turn, so both successes come a poll ahead of it.
    let served = tried(|turn, _, registry| {
        if turn == 1 {
            registry.budget = None;
        }
    });
    let refused = tried(|turn, device, registry| {
        if turn == 0 {
            for write in device.ready(Stage::Execute) {
                device.fault(write, Fault::Status(status(RESERVATION_CONFLICT)));
            }
            registry.budget = None;
        }
    });
    let success =
        json!({"aborted": 0, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 2});
    let conflict =
        json!({"aborted": 0, "conflict": 2, "event": 0, "none": 0, "other": 0, "success": 0});
    // A status word holds its status code and its status code type in bits 11 to 1: zero for a success,
    // and 262 for a reservation conflict, status type 0 and code 0x83.
    let rows = [(served, success, 0), (refused, conflict, 262)];
    for ((released, line, ..), endings, status) in rows {
        assert_eq!(released, Handed::Driver, "{status}");
        let (met, fence) = (&line["writes"]["fence_met"], &line["fence"]);
        assert_eq!(
            (&met["in_flight"], &met["endings"]),
            (&json!(2), &endings),
            "{status}"
        );
        let end = fence["end"].as_u64().expect("the fence's end");
        let flying = in_flight(&line);
        assert_eq!(flying.len(), 2, "{status}");
        for row in flying {
            let raw = row[5].as_str().and_then(|status| {
                let raw = status.strip_prefix("Nvme(")?.strip_suffix(')')?;
                raw.parse::<u16>().ok()
            });
            assert_eq!(raw.map(|raw| raw & 0x0ffe), Some(status), "{row}");
            let taken = row[6].as_u64().expect("the write's end");
            assert!(
                status != 0 || taken < end,
                "a success at {taken}, the fence's end at {end}"
            );
        }
        let confirmed = (&fence["status"], &fence["issuer_is_the_one_holder"]);
        assert_eq!(confirmed, (&json!("success"), &json!(true)), "{status}");
        let scans = &line["scans"];
        let taken = scans["rows"].as_array().map(Vec::len);
        assert!(taken.is_some_and(|scans| scans > 0), "{status}: {scans}");
        assert_eq!(
            (&scans["landing"], &scans["failure"], &line["fault"]),
            (&Value::Null, &Value::Null, &Value::Null),
            "{status}"
        );
        assert_eq!(
            (&line["word"], &line["writes"]["veto"]),
            (&json!("apart"), &json!([])),
            "{status}: a witness taken from any write in flight"
        );
    }
}

/// A trial of the own key's form that took no scans reads `failure`. Its two writes in flight at the fence end
/// with the status of an abort by a preempt, its fence completed and a Report confirmed it, so by its writes
/// and its fence alone the trial's reading counts it; the form's record gives it the fault of its missing
/// scans and reads it `failure`.
#[test]
fn a_trial_of_the_own_key_that_took_no_scans_reads_failure() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 1);
    let (mut table, mut trial, mut writer) = ready(&rig, &mut side, own);
    writer.close();
    writer.round(&mut table, &rig.arenas[0], &rig.pace).unwrap();
    let start = rig.pace.now();
    writer.fence(start).unwrap();
    let device = &rig.pace.devices[0];
    for write in writer.tokens() {
        device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
        device.release(write);
    }
    drained(&rig, &mut side, &mut table, &mut writer);
    let end = rig.pace.now();
    writer.fenced(end);
    let endings =
        json!({"aborted": 2, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(serde_json::to_value(writer.endings()).unwrap(), endings);
    trial.fence = Some(confirmed(start, end));
    trial.writes = Some(writer);
    assert_eq!(
        trial.word(),
        Word::Counted,
        "the writes and the fence alone would count the trial"
    );
    assert_eq!(recorded(&mut side, &mut trial), Word::Failure);
    assert_eq!(trial.fault.as_deref(), Some("the trial took no scans"));
    assert!(
        !side.end(),
        "a failure ends the side at a status other than 0"
    );
    let said = rig.said();
    assert!(said.contains("TRIAL own-key 0 failure writes="), "{said}");
    assert!(
        said.contains("\nRESULT own-key counted=0 apart=0 landing=0 failure=1 record-sha256="),
        "{said}"
    );
}

/// The own key's fence follows no controller disable. Two trials run one behind the other on the one driver,
/// each with its two writes in flight aborted by its own fence: both read `counted`, the double's log holds
/// each trial's first Report, its preempt and its confirming Report in that order, and the device's log holds
/// no stop through the closing scans. The device is set to answer a stop request as a controller does, by a
/// reset that it logs, so a stop that reached it ahead of a fence or a scan would stand in that log. The log
/// keeps its last 256 events, and a stopped device still logs each submit it refuses, so the case reads it
/// twice: at the last turn of the first trial's scans, ahead of the second trial's first write, and at the
/// run's end. The driver the trials hand back is the one that took the writes.
#[test]
fn the_own_keys_fence_follows_no_controller_disable() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    rig.pace.devices[0].set_quiesce(QuiesceMode::Reset);
    let mut side = side(&rig, 9, 2);
    scripted(&rig, |turn, device, registry| {
        if turn == 0 {
            for write in device.ready(Stage::Execute) {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
            registry.budget = None;
        }
    });
    // Behind the script's own work, each turn between the first trial's confirming Report and the second
    // trial's first Report reads the device's log for a stop: the last of them stands at the end of the
    // first trial's window.
    let between = Rc::new(Cell::new(None));
    let mut inner = rig.pace.script.replace(Box::new(|_| {}));
    let (device, registry) = (rig.pace.devices[0].clone(), Rc::clone(&rig.registry));
    let read = Rc::clone(&between);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        inner(now);
        if registry.borrow().reports() == 2 {
            read.set(Some(device.events().contains(&Event::Stopped)));
        }
    });
    let released = fenced(&rig, &mut side, own);
    assert!(
        matches!(released, Release::Driver(_)),
        "the trials hand the driver back"
    );
    assert_eq!(
        between.get(),
        Some(false),
        "no stop of the driver through the first trial's scans"
    );
    let stopped = rig.pace.devices[0].events().contains(&Event::Stopped);
    assert!(!stopped, "no stop of the driver ahead of a fence or a scan");
    assert!(side.end(), "two counted trials end the side at status 0");
    let (text, lines) = rig.record("own-key");
    let [_, first, second, _, _, end] = lines.as_slice() else {
        panic!("a header, two trials, their closing scans and an end: {text}");
    };
    assert_eq!(
        [&first["word"], &second["word"]],
        [&json!("counted"), &json!("counted")]
    );
    assert_eq!([&first["trial"], &second["trial"]], [&json!(0), &json!(1)]);
    let reports: Vec<bool> = rig
        .registry
        .borrow()
        .log
        .iter()
        .map(|command| command.is_report())
        .collect();
    assert_eq!(reports, [true, false, true, true, false, true]);
    assert_eq!(
        end["counts"],
        json!(["counted=2", "apart=0", "landing=0", "failure=0"])
    );
}

/// No trial follows a failure, and no closing scan follows a last trial that took no scans. Of three planned
/// trials the first reads `counted` and the second's fence ends with a reservation conflict, so the second
/// reads `failure` and takes no scan. The double's log ends at the second trial's preempt, with no Report of
/// a third trial behind it. The record holds the two trials and its end, with no closing scan of the first
/// trial's region, whose scans the side took: the first trial is counted as unclosed.
#[test]
fn no_trial_and_no_closing_scan_follow_a_failed_trial_of_the_own_key() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 3);
    scripted(&rig, |turn, device, registry| {
        if turn > 0 {
            return;
        }
        // At the first trial's fence the log holds that trial's Report and its preempt, and no more.
        if registry.log.len() == 2 {
            for write in device.ready(Stage::Execute) {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
        } else {
            registry.mutation_status = Some(status(RESERVATION_CONFLICT));
        }
        registry.budget = None;
    });
    let released = handed(&fenced(&rig, &mut side, own));
    assert_eq!(
        released,
        Handed::Driver,
        "every command of the trials has its terminal"
    );
    assert!(
        !side.end(),
        "a failure ends the side at a status other than 0"
    );
    let (text, lines) = rig.record("own-key");
    let [_, first, second, end] = lines.as_slice() else {
        panic!("a header, two trials and an end, with no closing scan: {text}");
    };
    assert_eq!(
        [
            (&first["trial"], &first["word"]),
            (&second["trial"], &second["word"])
        ],
        [
            (&json!(0), &json!("counted")),
            (&json!(1), &json!("failure"))
        ]
    );
    assert_eq!(second["scans"], Value::Null);
    let reports: Vec<bool> = rig
        .registry
        .borrow()
        .log
        .iter()
        .map(|command| command.is_report())
        .collect();
    assert_eq!(
        reports,
        [true, false, true, true, false],
        "no command of a third trial"
    );
    assert_eq!(
        (&end["end"]["closing_scans"], &end["end"]["unclosed"]),
        (&json!(0), &json!([0]))
    );
    assert_eq!(
        end["counts"],
        json!(["counted=0", "apart=0", "landing=0", "failure=1"])
    );
}

/// A refused completion ahead of the own fence fails the trial, and the side sends no fence. Twenty
/// milliseconds into the trial one of its two writes ends with the status of an abort by a preempt, which no
/// fence of the side gave. The trial reads `failure` with that as its fault, and the double's log holds the
/// trial's first Report and nothing behind it: no preempt and no confirming Report. The refusal's own meeting
/// holds a write that ended with the abort status behind a success, which by itself would count the trial.
#[test]
fn a_refused_completion_ahead_of_the_own_fence_fails_the_trial_and_sends_no_fence() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 1);
    let (device, mut refused) = (rig.pace.devices[0].clone(), false);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        if now >= 20 * MS && !refused {
            refused = true;
            let first = device.ready(Stage::Execute)[0];
            device.fault(first, Fault::Status(status(PREEMPT_ABORTED)));
        }
    });
    let released = fenced(&rig, &mut side, own);
    assert!(
        matches!(released, Release::Driver(_)),
        "every command of the trial has its terminal"
    );
    assert!(
        !side.end(),
        "a failure ends the side at a status other than 0"
    );
    let (text, lines) = rig.record("own-key");
    let [_, line, _] = lines.as_slice() else {
        panic!("a header, one trial and an end: {text}");
    };
    let fault = "a refused completion met the writer ahead of its fence";
    assert_eq!(
        (&line["word"], &line["fault"], &line["fence"]),
        (&json!("failure"), &json!(fault), &Value::Null)
    );
    let met = &line["writes"]["fence_met"];
    assert_eq!(
        (&met["ready_ahead"], &met["endings"]["aborted"]),
        (&json!(true), &json!(1)),
        "the refusal's meeting alone would count the trial"
    );
    let beside = (
        &met["endings"]["event"],
        &met["endings"]["other"],
        &line["writes"]["veto"],
    );
    assert_eq!(
        beside,
        (&json!(0), &json!(0), &json!([])),
        "nothing takes that meeting's credit"
    );
    let registry = rig.registry.borrow();
    let [ReservationCommand::Report { .. }] = registry.log[..] else {
        panic!("the first Report and no other command: {:?}", registry.log);
    };
}

/// A write with no terminal behind the own fence fails the trial, which takes no scan. The fence aborts one of
/// two writes in flight and the device keeps the other past the collection's thirty seconds. The trial reads
/// `failure` with the collection's deadline as its fault, its meeting counts the silent write under `none`,
/// it takes no confirming Report and no scan, and it hands back its table, closed to admission and still the
/// owner of the one write, for the case's stop. The steps return more than thirty seconds behind the fence's
/// end and within ten milliseconds of them: the side polled for the write through the collection's bound.
#[test]
fn a_write_with_no_terminal_behind_the_own_fence_reads_failure_and_takes_no_scan() {
    let (released, line, log, returned) = tried(|turn, device, registry| {
        if turn == 0 {
            let other = abort_the_first(device);
            device.hold(other);
            registry.budget = None;
        }
    });
    let owned = Handed::Table {
        pending: 1,
        abandoned: 0,
        closed: true,
    };
    assert_eq!(
        released, owned,
        "the closed table still owns the silent write"
    );
    let waited = returned - line["fence"]["end"].as_u64().expect("the fence's end");
    assert!(
        30_000 * MS < waited && waited < 30_010 * MS,
        "the collection's thirty seconds: {waited}"
    );
    assert_eq!(
        (&line["word"], &line["fault"], &line["scans"]),
        (
            &json!("failure"),
            &json!("the writer passed its deadline"),
            &Value::Null
        )
    );
    let endings =
        json!({"aborted": 1, "conflict": 0, "event": 0, "none": 1, "other": 0, "success": 0});
    assert_eq!(line["writes"]["fence_met"]["endings"], endings);
    let fence = &line["fence"];
    assert_eq!(
        (&fence["status"], &fence["issuer_is_the_one_holder"]),
        (&json!("success"), &json!(false)),
        "the fence ended, and no Report confirmed it"
    );
    let reports: Vec<bool> = log.iter().map(|command| command.is_report()).collect();
    assert_eq!(reports, [true, false], "no confirming Report");
}

/// A fence that ends behind its deadline ends no collection. The fence aborts one of two writes in flight, and
/// the device withholds the fence's own completion past the fence's thirty seconds and keeps the other write.
/// The side gives the fence up with the command still in its table, and collects. Ten turns into the
/// collection the fence's terminal comes, and two turns later the kept write's. The trial reads `failure` with
/// the fence's deadline as its fault, takes no confirming Report and no scan, and names no veto. Its record
/// holds the late terminal's status in a note, the kept write's end behind that note, and no write of the
/// meeting without an end; and the idle table hands the driver back.
///
/// The second row holds a write's terminal that stands behind the late fence's in one poll. The trial runs
/// over the ordered double, which hands the fence's completion on first, and the device releases the kept
/// write on the turn that lets the late fence end, so one poll returns both. The side takes the write's
/// terminal behind its note of the fence's, at the note's reading. A collection that left the poll's list at
/// the late fence's terminal would drop it: the kept write's row would hold no end, and the meeting would
/// count it under `none`.
#[test]
fn a_fence_that_ends_behind_its_deadline_ends_no_collection() {
    for with_the_fence in [false, true] {
        let (rig, [own, _]) = Rig::new();
        held_by_own(&rig);
        let mut side = side(&rig, 9, 1);
        // The fence's wait takes a turn for each millisecond of its thirty seconds and one more.
        let (mut kept, late) = (None, STEP / MS + 10);
        // The kept write's release: two turns behind the turn that lets the late fence end, or on that turn.
        let freed = if with_the_fence { late } else { late + 2 };
        scripted(&rig, move |turn, device, registry| {
            if turn == 0 {
                let other = abort_the_first(device);
                device.hold(other);
                kept = Some(other);
            }
            if turn == late {
                registry.budget = None;
            }
            if turn == freed {
                device.release(kept.expect("the write kept at turn 0"));
            }
        });
        let behind = Rc::new(Cell::new(0));
        let released = if with_the_fence {
            let ordered = Ordered {
                disk: own,
                calls: Rc::default(),
                fence: None,
                fence_first: Some(Rc::clone(&behind)),
            };
            handed(&fenced(&rig, &mut side, ordered))
        } else {
            handed(&fenced(&rig, &mut side, own))
        };
        assert_eq!(
            released,
            Handed::Driver,
            "every command of the trial has its terminal, the late fence among them"
        );
        assert!(
            !side.end(),
            "a failure ends the side at a status other than 0"
        );
        let (text, lines) = rig.record("own-key");
        let [_, line, _] = lines.as_slice() else {
            panic!("a header, one trial and an end: {text}");
        };
        let fence = &line["fence"];
        let fault = fence["status"].as_str().expect("how the fence ended");
        assert!(fault.ends_with(" passed its deadline"), "{fault}");
        assert_eq!(
            (&line["word"], &line["fault"], &line["scans"]),
            (&json!("failure"), &json!(fault), &Value::Null)
        );
        assert_eq!(fence["issuer_is_the_one_holder"], json!(false));
        let (start, end) = (fence["start"].as_u64(), fence["end"].as_u64());
        let (start, end) = (start.unwrap(), end.unwrap());
        assert_eq!(
            end - start,
            STEP + MS,
            "the first reading past thirty seconds"
        );
        let endings =
            json!({"aborted": 1, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 1});
        assert_eq!(
            line["writes"]["fence_met"]["endings"], endings,
            "the collection went on behind the late fence"
        );
        assert_eq!(line["writes"]["veto"], json!([]));
        let said = "the fence ended behind its deadline: ";
        let notes = line["notes"].as_array().expect("the trial's notes");
        let of_the_fence =
            |note: &&Value| note[1].as_str().is_some_and(|note| note.starts_with(said));
        let [note] = notes.iter().filter(of_the_fence).collect::<Vec<_>>()[..] else {
            panic!("one note of the late fence: {notes:?}");
        };
        // The double completes the preempt with success once the script lets it go.
        assert_eq!(note[1], json!(format!("{said}Some(Nvme(0))")));
        let noted = note[0].as_u64().unwrap();
        let [_, served] = in_flight(line)[..] else {
            panic!("two writes in flight: {line}");
        };
        let taken = served[6].as_u64().expect("the kept write's end");
        // The first row's kept write ends behind the note; the second's, of the note's own poll, at its reading.
        let in_order = if with_the_fence {
            noted == taken
        } else {
            noted < taken
        };
        assert!(
            end < noted && in_order && taken - end < STEP,
            "with the fence {with_the_fence}: the fence's end at {end}, its late terminal at {noted}, the kept \
         write's at {taken}"
        );
        assert_eq!(
            behind.get(),
            usize::from(with_the_fence),
            "the completions that stood behind the late fence's in its poll"
        );
        let reports: Vec<bool> = rig
            .registry
            .borrow()
            .log
            .iter()
            .map(|command| command.is_report())
            .collect();
        assert_eq!(reports, [true, false], "no confirming Report");
    }
}

/// A count of writes that passes the table's depth fails the trial by value, whatever the count. With the
/// first count whose sum with the reservation commands passes 16 bits, and with the greatest count a host
/// holds, the trial holds the depth's fault and nothing else, hands the driver back, and no command reaches
/// the double.
#[test]
fn a_count_of_writes_past_the_tables_depth_fails_the_trial_and_hands_the_driver_back() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let mut side = side(&rig, 9, 1);
    let commands = side.steps.limits.commands() as usize;
    let mut held = own;
    for writes in [usize::from(u16::MAX) - commands + 1, usize::MAX] {
        // SAFETY: the double holds no command, and a trial that fails by its depth builds no table and runs none.
        let (released, tried) = unsafe { trial(&mut side, held, &rig.arenas[0], (0, writes)) };
        let Release::Driver(disk) = released else {
            panic!("{writes} writes: the driver is handed back");
        };
        held = disk;
        let fault = "the own key's table would pass a depth of 16 bits";
        assert_eq!(tried.fault.as_deref(), Some(fault), "{writes} writes");
        assert!(
            tried.writes.is_none() && tried.fence.is_none() && tried.reports.is_empty(),
            "{writes} writes: no step of the trial ran"
        );
    }
    let registry = rig.registry.borrow();
    assert!(registry.log.is_empty(), "{:?}", registry.log);
}

/// A run whose regions do not lie whole on the volume takes no step. The volume holds 1,048,576 bytes and
/// the trial's region starts at its end: the trial reads `failure` with that as its fault, sets up no write,
/// and hands the driver back, and the double took no Report, no admission of the medium and no medium
/// command.
#[test]
fn regions_past_the_volume_fail_the_own_keys_trial_ahead_of_its_first_report() {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let past = Inputs {
        region: 1 << 20,
        ..inputs(&rig, 9, 1)
    };
    let mut side = side_of(&rig, (Form::OwnKey, "own-key"), past);
    let released = fenced(&rig, &mut side, own);
    assert!(
        matches!(released, Release::Driver(_)),
        "the idle table released its driver"
    );
    assert!(
        !side.end(),
        "a failure ends the side at a status other than 0"
    );
    let (text, lines) = rig.record("own-key");
    let [_, line, _] = lines.as_slice() else {
        panic!("a header, one trial and an end: {text}");
    };
    let fault = "the trials' regions do not lie whole on the volume";
    assert_eq!(
        (&line["word"], &line["fault"], &line["writes"]["rows"]),
        (&json!("failure"), &json!(fault), &json!([]))
    );
    let registry = rig.registry.borrow();
    assert!(registry.log.is_empty(), "{:?}", registry.log);
    assert_eq!(
        (registry.admissions.len(), registry.medium),
        (0, 0),
        "neither the reservation nor the medium was touched"
    );
}

/// A fence that did not end with success, and one that no Report confirmed, each fail the trial. Where the
/// device answers the preempt with a reservation conflict, the trial holds that status as its fence's and as
/// its fault, takes no confirming Report and no scan, and takes no veto. Where the fence ends with success
/// and the confirming Report shows another pair holding, the trial's fault names that Report, the fence is
/// not confirmed, and the trial takes no scan, also with both writes in flight aborted by the fence.
#[test]
fn a_fence_that_did_not_end_with_success_or_was_not_confirmed_reads_failure() {
    let (released, line, log, ..) = tried(|turn, _, registry| {
        if turn == 0 {
            registry.mutation_status = Some(status(RESERVATION_CONFLICT));
            registry.budget = None;
        }
    });
    assert_eq!(
        released,
        Handed::Driver,
        "every command of the trial has its terminal"
    );
    let ended = line["fence"]["status"]
        .as_str()
        .expect("how the fence ended");
    // A reservation conflict, status type 0 and code 0x83, as the status word holds it.
    assert!(ended.ends_with(" ended Nvme(262)"), "{ended}");
    assert_eq!(
        (&line["word"], &line["fault"], &line["scans"]),
        (&json!("failure"), &json!(ended), &Value::Null)
    );
    assert_eq!(line["writes"]["veto"], json!([]));
    let reports: Vec<bool> = log.iter().map(|command| command.is_report()).collect();
    assert_eq!(reports, [true, false], "no confirming Report");

    let (released, line, log, ..) = tried(|turn, device, registry| match turn {
        0 => {
            for write in device.ready(Stage::Execute) {
                device.fault(write, Fault::Status(status(PREEMPT_ABORTED)));
            }
            registry.budget = None;
        }
        1 => {
            registry.entries[0].holder = false;
            registry.entries.push(Registrant {
                cntlid: 9,
                pair: foreign(),
                holder: true,
            });
        }
        _ => {}
    });
    assert_eq!(
        released,
        Handed::Driver,
        "every command of the trial has its terminal"
    );
    let fault = "the confirming Report does not show the own pair as the one holder";
    assert_eq!(
        (&line["word"], &line["fault"], &line["scans"]),
        (&json!("failure"), &json!(fault), &Value::Null)
    );
    let fence = &line["fence"];
    assert_eq!(
        (&fence["status"], &fence["issuer_is_the_one_holder"]),
        (&json!("success"), &json!(false))
    );
    assert_eq!(line["writes"]["fence_met"]["endings"]["aborted"], json!(2));
    let reports: Vec<bool> = log.iter().map(|command| command.is_report()).collect();
    assert_eq!(reports, [true, false, true]);
}

/// The own key's record names its form, and the standing forms' headers keep their words. The header of a
/// record of the own key's form states the form's word, a stamp whose words name the form's value 2 beside the
/// two others, and the four standing limits with the form's three behind them; it holds no margin of a word.
/// The header of a holder's record and of a restart's states the stamp in the standing words, which name two
/// values, and four and six limits. A stamp carries 0 for the other keys' form, 1 for the restart's and 2 for
/// the own key's, and a block reads back the form it was stamped with.
#[test]
fn the_own_keys_record_names_its_form_and_the_standing_headers_keep_their_words() {
    let (rig, _) = Rig::new();
    let header = |name: &str| rig.record(name).1[0].clone();
    let own = side(&rig, 9, 1);
    let (stated, own_key) = (header("own-key"), "2 own-key");
    assert_eq!(
        (&stated["form"], &stated["side"], &stated["word_ns"]),
        (&json!("own-key"), &json!("own-key"), &Value::Null)
    );
    let stamp = STANDING_STAMP.replace("1 restart", "1 restart, 2 own-key");
    assert!(stamp.contains(own_key) && !STANDING_STAMP.contains(own_key));
    assert_eq!(stated["stamp"], json!(stamp));
    let limits = stated["limits"].as_array().expect("the header's limits");
    assert_eq!(limits.len(), 7);
    let standing: Vec<Value> = LIMITS.iter().map(|limit| json!(limit)).collect();
    assert_eq!(
        limits[..4],
        standing[..],
        "the four standing limits stand first"
    );
    let counted = "the own key's form records, for each stamped write of the sender's own registration that its \
                   host had set up and whose terminal no poll had returned when it sent a Preempt-and-Abort of \
                   its own key over the attach that carries them, the status with which that write ended or, \
                   for a write whose terminal no poll admitted by the collection's bound returned, that it had \
                   no terminal, with \
                   no controller disable ahead of the fence; a counted trial holds an identified earlier write \
                   of the sender's own whose terminal the side received with the status of an abort by a \
                   preempt, status type 0 and code 0x1b; it shows neither that the service held no further \
                   attempt, nor that no byte of that write reached the medium, nor a time at the device";
    assert_eq!(limits[4], json!(counted), "the form's first limit, whole");
    let apart = "so its trials are counted with none of the restart's form";
    let named = "is named in the trial's veto and stands in the meeting's count and in its census under success, \
                 and nothing shows whether or when its bytes reached the medium";
    let held = |at: usize, words: &str| {
        limits[at]
            .as_str()
            .is_some_and(|limit| limit.contains(words))
    };
    assert!(
        held(4, counted) && held(5, apart) && held(6, named),
        "{limits:?}"
    );
    drop(own);
    let holder = rig.side(1, 9, PLAN);
    let stated = header("holder");
    assert_eq!(stated["stamp"], json!(STANDING_STAMP));
    assert_eq!(stated["limits"].as_array().map(Vec::len), Some(4));
    drop(holder);
    let restart = side_of(&rig, (Form::Restart, "restart"), inputs(&rig, 9, 1));
    let stated = header("restart");
    assert_eq!(stated["stamp"], json!(STANDING_STAMP));
    assert_eq!(stated["limits"].as_array().map(Vec::len), Some(6));
    drop(restart);
    for (form, value) in [(Form::OtherKeys, 0), (Form::Restart, 1), (Form::OwnKey, 2)] {
        let stamp = Stamp {
            form,
            nonce: 7,
            trial: 3,
            sequence: 5,
            block: 11,
        };
        let mut block = vec![0; BLOCK];
        stamp.fill(&mut block);
        assert_eq!(block[28], value, "{form:?}");
        assert_eq!(Stamp::at(&block, 0), Some(stamp));
    }
}

/// The window and the interval of the cases at the collection's bound. The window is two of the collection's
/// bounds long, so a trial that took a terminal behind the bound still has slots to scan on: under [`PLAN`]
/// such a trial reads `failure` for a window that holds no image, whatever its collection did. The interval
/// keeps the slots few.
const BOUND_PLAN: (u64, u64) = (2 * STEP, 10_000 * MS);

/// What a trial at the collection's bound showed.
struct AtTheBound {
    /// What the trial handed back for the case's stop.
    handed: Handed,
    /// The trial's line of the side's record.
    line: Value,
    /// For each reservation command the double logged, whether it is a Report.
    reports: Vec<bool>,
    /// The calls the simulated device's driver had taken at the turn that released the kept write, and at
    /// the trial's return: its submits, its picks of completions, its services, admissions and quiesces.
    calls: (usize, usize),
    /// The completions at the simulated device that a pick would deliver, at the trial's return.
    deliverable: usize,
}

/// A clock over the rig's stepped clock that moves ahead of it once. Once the case's script arms it, the
/// first reading behind a call of the simulated device's driver is the reading the clock moves by. With
/// `behind` unset, that reading stands `late` nanoseconds past the stepped clock, and so does every reading
/// behind it. A reading between the turn that armed the clock and the driver's next call is the stepped
/// clock's own: a poll admitted at that reading returns `late` nanoseconds behind it. With `behind` set, that
/// reading is the stepped clock's own as well, and every reading behind it stands `late` nanoseconds past the
/// stepped clock: two readings with no turn between them then differ, as two readings of a wall clock can.
struct Slow<'r> {
    stepped: &'r Stepped,
    late: u64,
    behind: bool,
    armed: Rc<Cell<bool>>,
    /// The driver's calls at the last turn.
    calls: Cell<usize>,
    /// Whether the next reading moves the clock: the reading ahead of it was the one a clock with `behind`
    /// set moves by.
    due: Cell<bool>,
    /// The nanoseconds a reading stands past the stepped clock: zero until the clock moves, `late` behind it.
    past: Cell<u64>,
}

impl Pace for Slow<'_> {
    fn now(&self) -> u64 {
        if self.due.take() {
            self.past.set(self.late);
        } else if self.armed.get() && self.stepped.devices[0].driver_calls() > self.calls.get() {
            self.armed.set(false);
            if self.behind {
                self.due.set(true);
            } else {
                self.past.set(self.late);
            }
        }
        self.stepped.now() + self.past.get()
    }

    fn turn(&self) {
        self.stepped.turn();
        self.calls.set(self.stepped.devices[0].driver_calls());
    }
}

/// The clock a trial at the collection's bound runs on.
#[derive(Clone, Copy)]
enum Reads {
    /// The rig's stepped clock.
    Stepped,
    /// A [`Slow`] clock that the releasing turn arms: the poll admitted on that turn returns so many
    /// nanoseconds behind the reading that admitted it.
    LatePoll(u64),
    /// A [`Slow`] clock that the turn of the fence's end arms, with `behind` set: the reading behind the poll
    /// that returns the fence's terminal, which is the fence's end, is the stepped clock's own, and every
    /// reading behind it stands so many nanoseconds past the stepped clock.
    MovedBehindTheEnd(u64),
}

/// One trial under [`BOUND_PLAN`] in which the fence aborts the first of two writes in flight and the device
/// keeps the second, set to end with the status of an abort by a preempt, until the turn `release` turns
/// behind the fence's end. With `overdue` the double withholds the fence's completion for the whole trial, so
/// the fence ends at the side's first reading past its thirty seconds, with its command still in the table.
/// The trial runs on the clock of `reads`; a clock that moves behind the fence's end is one for a fence that
/// ends on the script's first turn, so it stands with no `overdue`.
fn at_the_bound(overdue: bool, release: u64, reads: Reads) -> AtTheBound {
    let (rig, [own, _]) = Rig::new();
    held_by_own(&rig);
    let plan = Inputs {
        window: BOUND_PLAN.0,
        interval: BOUND_PLAN.1,
        ..inputs(&rig, 9, 1)
    };
    let (late, behind) = match reads {
        Reads::Stepped => (0, false),
        Reads::LatePoll(late) => (late, false),
        Reads::MovedBehindTheEnd(moved) => (moved, true),
    };
    let armed = Rc::new(Cell::new(false));
    let slow = Slow {
        stepped: &rig.pace,
        late,
        behind,
        armed: Rc::clone(&armed),
        calls: Cell::new(0),
        due: Cell::new(false),
        past: Cell::new(0),
    };
    let stepped = matches!(reads, Reads::Stepped);
    let pace: &dyn Pace = if stepped { &rig.pace } else { &slow };
    let mut side = side_on(&rig, pace, (Form::OwnKey, "own-key"), plan);
    // The script's turn at which the side reads the fence's end: its first, or, for a fence that passes its
    // deadline, the first whose reading stands more than thirty seconds behind the fence's start.
    let ended = if overdue { STEP / MS } else { 0 };
    let (mut kept, released) = (None, Rc::new(Cell::new(None)));
    let at_release = Rc::clone(&released);
    scripted(&rig, move |turn, device, registry| {
        if turn == 0 {
            let other = abort_the_first(device);
            device.fault(other, Fault::Status(status(PREEMPT_ABORTED)));
            device.hold(other);
            kept = Some(other);
            if !overdue {
                registry.budget = None;
                // The next poll returns the fence's terminal, and the reading behind it is the fence's end.
                armed.set(behind);
            }
        } else if turn == ended + release {
            device.release(kept.expect("the write kept at turn 0"));
            at_release.set(Some(device.driver_calls()));
            armed.set(!behind);
        }
    });
    let handed = handed(&fenced(&rig, &mut side, own));
    let device = &rig.pace.devices[0];
    let at_release = released
        .get()
        .expect("the turn that released the kept write");
    let (calls, deliverable) = ((at_release, device.driver_calls()), device.deliverable());
    side.end();
    let (_, lines) = rig.record("own-key");
    let registry = rig.registry.borrow();
    let reports = registry.log.iter().map(|command| command.is_report());
    AtTheBound {
        handed,
        line: lines[1].clone(),
        reports: reports.collect(),
        calls,
        deliverable,
    }
}

/// No poll is admitted behind the collection's bound. The fence aborts one of two writes in flight, and the
/// device keeps the other until the turn whose reading is the first behind the bound, thirty seconds behind
/// the fence's end: the kept write's terminal, with the status of an abort by a preempt, stands at the device
/// from that turn on. The side reads its clock behind the turn, finds the bound passed and asks the driver
/// for nothing more. The trial reads `failure`, its meeting counts the kept write under `none` and its row
/// holds no status and no end, it takes no confirming Report and no scan, and it hands back its closed table,
/// still the owner of the write, for the case's stop. The window is a minute long, so a side that polled on
/// that turn would take the terminal, its scans and a count. The second row holds the collection behind a
/// fence that passed its own deadline, whose end is the reading at which the side gave it up: the bound runs
/// from that reading, the trial's fault is the fence's, and the table still owns the fence beside the write.
#[test]
fn no_poll_is_admitted_behind_the_collections_bound() {
    for overdue in [false, true] {
        let shown = at_the_bound(overdue, STEP / MS + 1, Reads::Stepped);
        let (line, fence) = (&shown.line, &shown.line["fence"]);
        let collection = json!("the writer passed its deadline");
        let fault = if overdue {
            &fence["status"]
        } else {
            &collection
        };
        assert_eq!(
            (&line["word"], &line["fault"], &line["scans"]),
            (&json!("failure"), fault, &Value::Null),
            "overdue {overdue}: a poll admitted behind the collection's bound"
        );
        let passed = |fault: &str| fault.ends_with(" passed its deadline");
        assert!(fault.as_str().is_some_and(passed), "{fault}");
        let [_, kept] = in_flight(line)[..] else {
            panic!("two writes in flight: {line}");
        };
        assert_eq!(
            (&kept[5], &kept[6]),
            (&Value::Null, &Value::Null),
            "overdue {overdue}: the kept write's row holds no status and no end"
        );
        let endings =
            json!({"aborted": 1, "conflict": 0, "event": 0, "none": 1, "other": 0, "success": 0});
        assert_eq!(line["writes"]["fence_met"]["endings"], endings);
        assert_eq!(
            shown.calls.0, shown.calls.1,
            "overdue {overdue}: the driver took no call behind the turn that crossed the bound"
        );
        assert_eq!(
            shown.deliverable, 1,
            "overdue {overdue}: the kept write's terminal stands at the device, where a poll would take it"
        );
        assert_eq!(shown.reports, [true, false], "no confirming Report");
        let owned = Handed::Table {
            pending: if overdue { 2 } else { 1 },
            abandoned: 0,
            closed: true,
        };
        assert_eq!(
            shown.handed, owned,
            "overdue {overdue}: the closed table still owns what the bound left outstanding"
        );
    }
}

/// A poll admitted at the collection's bound keeps its terminals where it returns late. The device releases
/// the kept write on the turn whose reading is the bound itself, thirty seconds behind the fence's end, and
/// the poll that this reading admits returns five milliseconds later. The side takes that poll's terminal
/// with the later reading in the write's row, and the trial goes on to its confirming Report and its scans
/// and reads `counted`: the bound holds the reading that admits a poll, and no terminal's time.
#[test]
fn a_poll_admitted_at_the_collections_bound_keeps_its_terminals_where_it_returns_late() {
    const LATE: u64 = 5 * MS;
    let shown = at_the_bound(false, STEP / MS, Reads::LatePoll(LATE));
    let line = &shown.line;
    assert_eq!(
        (&line["word"], &line["fault"]),
        (&json!("counted"), &Value::Null)
    );
    let end = line["fence"]["end"].as_u64().expect("the fence's end");
    let [_, kept] = in_flight(line)[..] else {
        panic!("two writes in flight: {line}");
    };
    assert_eq!(
        (&kept[5], &kept[6]),
        (&json!("Nvme(54)"), &json!(end + STEP + LATE)),
        "the poll was admitted at the bound and returned behind it"
    );
    let endings =
        json!({"aborted": 2, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(line["writes"]["fence_met"]["endings"], endings);
    assert_eq!(line["writes"]["veto"], json!([]));
    assert!(shown.calls.0 < shown.calls.1, "the poll followed the turn");
    assert_eq!(shown.reports, [true, false, true]);
    let scans = line["scans"]["rows"].as_array().map(Vec::len);
    assert!(scans.is_some_and(|scans| scans > 0), "{}", line["scans"]);
    assert_eq!(
        shown.handed,
        Handed::Driver,
        "every command of the trial has its terminal"
    );
}

/// The collection's bound runs from the fence's end, also where the side's clock has moved on by the
/// collection's first turn. The trial's clock stands five milliseconds past the stepped clock from the first
/// reading behind the fence's end on, so a reading taken ahead of the collection's turn is later than the
/// fence's end, where the stepped clock gives both one value. The device keeps the second write until the turn
/// whose reading is the first behind thirty seconds from the fence's end. On that turn the side asks its
/// driver for nothing: the trial reads `failure` by the collection's deadline, the kept write's row holds no
/// status and no end, and its terminal stands at the device. A bound formed from a reading of the clock ahead
/// of the collection's turn stands five milliseconds later: it admits that turn's poll, takes the terminal,
/// and the trial reads `counted`.
#[test]
fn the_collections_bound_runs_from_the_fences_end_on_a_clock_that_moved_on() {
    const MOVED: u64 = 5 * MS;
    let release = (STEP - MOVED) / MS + 1;
    let shown = at_the_bound(false, release, Reads::MovedBehindTheEnd(MOVED));
    let line = &shown.line;
    assert_eq!(
        (&line["word"], &line["fault"], &line["scans"]),
        (
            &json!("failure"),
            &json!("the writer passed its deadline"),
            &Value::Null
        ),
        "a bound formed from a reading behind the fence's end"
    );
    let [_, kept] = in_flight(line)[..] else {
        panic!("two writes in flight: {line}");
    };
    assert_eq!(
        (&kept[5], &kept[6]),
        (&Value::Null, &Value::Null),
        "the kept write's row holds no status and no end"
    );
    assert_eq!(
        shown.calls.0, shown.calls.1,
        "the driver took no call behind the turn that crossed the bound"
    );
    assert_eq!(
        shown.deliverable, 1,
        "the kept write's terminal stands at the device, where a poll would take it"
    );
    assert_eq!(shown.reports, [true, false], "no confirming Report");
}

/// The admission of the recorded pair over `setup`'s owner lock and host double, with a stand-in for the
/// attach behind it: the stand-in runs only under the pair of what the admission gave, as the bring-up of the
/// own key's case and of the restart's case does, and keeps each pair it is called with. Returns the pair the
/// admission gave, or its refusal, and the pairs the stand-in was called with.
fn admitted(setup: &Setup) -> (Result<Pair, String>, Vec<Pair>) {
    let mut connected = Vec::new();
    let admitted = recorded_pair(&setup.lock, setup.host())
        .map(|recorded| recorded.pair())
        .inspect(|own| connected.push(*own));
    (admitted, connected)
}

/// The helper's words for a record the owner lock's restart admission refuses with `Binding`.
const UNADMITTED: &str =
    "the host's mappings do not admit the local record: Binding; nothing is attached";

/// Two setups whose local record the mappings do not admit, each with its name. The owner lock's state
/// directory holds a mappings file that names the sample instance and volume, and the host double shows that
/// instance. Its local record is replaced by a record whose binding names another instance, and in the second
/// setup by one whose binding names another volume. Each reads, and holds a pair of its own, which a case that
/// took its pair from the record as it reads would attach under.
fn elsewhere() -> [(&'static str, Setup); 2] {
    type Rewrite = (&'static str, fn(&mut Binding));
    let foreign: [Rewrite; 2] = [
        ("another instance", |binding| {
            binding.instance = "i-0fedcba9876543210".into();
        }),
        ("another volume", |binding| {
            binding.volume = "vol-0fedcba9876543210".into();
        }),
    ];
    foreign.map(|(name, rewrite)| {
        let mut setup = Setup::new();
        let mut binding = record().binding().clone();
        rewrite(&mut binding);
        let elsewhere = LocalRecord::fresh(binding, record().pair().key, || Some([4; 16]));
        let elsewhere = elsewhere.expect("a record of another binding");
        setup.lock.persist_local(&elsewhere).unwrap();
        assert_eq!(
            setup.lock.local().map(|read| read.pair()),
            Ok(elsewhere.pair()),
            "{name}: the record reads, with a pair of its own"
        );
        assert_ne!(elsewhere.pair(), record().pair(), "{name}");
        (name, setup)
    })
}

/// A local record of another instance, and one of another volume, is refused with nothing connected. Each
/// record of [`elsewhere`] reads and holds a pair of its own. The
/// admission refuses each with the owner lock's `Binding`, and the stand-in for the attach is not called.
#[test]
fn a_local_record_of_another_instance_or_volume_is_refused_with_nothing_connected() {
    for (name, setup) in elsewhere() {
        assert_eq!(
            admitted(&setup),
            (Err(UNADMITTED.to_owned()), Vec::new()),
            "{name}: a pair taken from a record the mappings do not admit"
        );
    }
}

/// A local record that the host's mappings admit and the state directory's signed assignment owns gives the
/// pair the case attaches under. The state
/// directory's local record names the instance the host double shows and the volume of the mappings file's
/// device entry, and the directory's assignment, which verifies under its host key, names that record's
/// instance, volume, attachment and key incarnation: the admission gives that record's pair, and the stand-in
/// for the attach is called once,
/// with that pair. The admission hands the case the record it admitted, the sample record whole, with the
/// device entry of the state directory's mappings file, which it paired that record with.
#[test]
fn a_local_record_the_mappings_admit_gives_the_pair_the_case_attaches_under() {
    let setup = Setup::new();
    let own = record().pair();
    assert_eq!(admitted(&setup), (Ok(own), vec![own]));
    let recorded = recorded_pair(&setup.lock, setup.host()).expect("an admitted record");
    let mapped = setup.lock.mappings().expect("the mappings read").nvme;
    assert_eq!((recorded.record, Some(recorded.mapped)), (record(), mapped));
}

/// The start of a case under the recorded pair is handed the device entry that its check admitted, and no
/// earlier read of the mappings file. The case reads the state directory's mappings as a case's `locked`
/// does, and then writes the file again with its device entry at another function, as nothing does under a
/// held owner lock: the check's admission reads the file as it stands and pairs the local record with the
/// entry at the later function, and the stand-in for the environment's start is handed that entry. A start
/// over the read ahead of the check, as `started` over the mappings of `locked` is, would be given the
/// earlier function.
#[test]
fn the_start_of_a_case_under_the_recorded_pair_is_handed_the_entry_its_check_admitted() {
    let setup = Setup::new();
    let earlier = setup.lock.mappings().expect("the mappings read");
    let mut later = earlier.clone();
    let moved = later.nvme.as_mut().expect("the mappings record a volume");
    moved.bdf = "0000:00:1d.0".to_owned();
    assert_ne!(later.nvme, earlier.nvme, "premise: the entry moves");
    later
        .write(&setup.state.join("mappings"))
        .expect("the mappings are written again");
    let behind = start_behind(
        || recorded_pair(&setup.lock, setup.host()),
        |admitted| admitted.mapped.clone(),
    );
    let (admitted, handed) = behind.expect("an admitted record");
    assert_eq!(
        (Some(handed), Some(admitted.mapped), admitted.record),
        (later.nvme.clone(), later.nvme, record()),
        "(the entry the start was handed, the entry the check admitted, the record it admitted)"
    );
}

/// The start of a case that attaches under the recorded pair, over `setup`'s owner lock and host double: the
/// check of the local record through `start_behind`, as the own key's case runs it, with a stand-in for the
/// environment's start that counts its calls; the restart's check goes on to the enrollment of the admitted
/// record. Returns the pair the check admitted, or its refusal, and the stand-in's count.
fn begun(setup: &Setup) -> (Result<Pair, String>, usize) {
    let starts = Cell::new(0);
    let behind = start_behind(
        || recorded_pair(&setup.lock, setup.host()),
        |_| starts.set(starts.get() + 1),
    );
    (behind.map(|(recorded, ())| recorded.pair()), starts.get())
}

/// A local record that the admission refuses starts no environment. Each record of [`elsewhere`] is refused in
/// the helper's words, and the stand-in for the environment's start is not called: the case ends with its
/// owner lock taken and nothing of the mapped function opened. A start that initialized the environment ahead
/// of its check, as `bound` followed by the check does, calls the stand-in once.
#[test]
fn a_local_record_the_admission_refuses_starts_no_environment() {
    for (name, setup) in elsewhere() {
        assert_eq!(
            begun(&setup),
            (Err(UNADMITTED.to_owned()), 0),
            "{name}: an environment started over a record the mappings do not admit"
        );
    }
}

/// A local record that the mappings admit and the state directory's signed assignment owns starts the
/// environment once, behind the check: the start returns the
/// sample record's pair, and the stand-in for the environment's start is called once. A check that refused
/// every record, under which the case above holds as well, gives a refusal here and no start.
#[test]
fn a_local_record_the_mappings_admit_starts_the_environment_once() {
    assert_eq!(begun(&Setup::new()), (Ok(record().pair()), 1));
}

/// The helper's words for a state directory whose signed assignment does not read.
const UNSIGNED: &str = "the state directory's signed assignment does not read or verify: Assignment(Length); nothing \
                        is attached";

/// The helper's words for a state directory whose signed assignment does not verify under its host key.
const UNVERIFIED: &str = "the state directory's signed assignment does not read or verify: Assignment(Tag); nothing \
                          is attached";

/// The helper's words for a local record that the state directory's signed assignment does not own, with the
/// record rule's `refusal`.
fn unowned(refusal: &str) -> String {
    format!(
        "the state directory's signed assignment does not own the local record: {refusal}; nothing is attached"
    )
}

/// Four setups that the host's mappings admit and the state directory's signed assignment does not, each with
/// its name and the helper's words for it. The directory holds the sample assignment, which names the sample
/// instance and volume, the sample record's attachment and its key incarnation, 2. In the first setup the local
/// record is replaced by one of that instance, volume and key under another attachment, as a run under an
/// earlier attachment whose assignment was since replaced leaves it. In the second it is replaced by one of
/// the sample binding under the key of attach entry 0, incarnation 1. In the third the record is the sample's
/// and the directory holds no assignment. In the fourth the record and the assignment are the sample's, and
/// the directory's `host.key` holds 32 other bytes than the key the assignment was signed under. Each replaced
/// record reads, names the instance the host double shows
/// and the volume of the mappings file's device entry, and is admitted by the owner lock's restart admission,
/// so no refusal of that admission stands ahead of the assignment's.
fn unsigned_for() -> [(&'static str, String, Setup); 4] {
    let sample = record();
    let mut earlier = sample.binding().clone();
    earlier.attachment = "attach-0".into();
    let entry_0 = Key::decode((1 << 32) | 1).expect("a key of epoch 1 and incarnation 1");
    let replaced = [
        (
            "another attachment",
            unowned("Binding"),
            LocalRecord::fresh(earlier, sample.pair().key, || Some([4; 16])),
        ),
        (
            "another key incarnation",
            unowned("Key"),
            LocalRecord::fresh(sample.binding().clone(), entry_0, || Some([5; 16])),
        ),
    ];
    let [attachment, incarnation] = replaced.map(|(name, words, replaced)| {
        let mut setup = Setup::new();
        let replaced = replaced.expect("a record of the sample instance and volume");
        setup.lock.persist_local(&replaced).unwrap();
        let paired = setup.lock.restart_authority(setup.host(), replaced);
        assert!(
            matches!(paired, Ok(Ok(_))),
            "{name}: the mappings admit the record: {paired:?}"
        );
        (name, words, setup)
    });
    let unsigned = Setup::new();
    std::fs::remove_file(unsigned.state.join("assignment")).unwrap();
    let rekeyed = Setup::new();
    std::fs::write(rekeyed.state.join("host.key"), [0x24; 32]).unwrap();
    [
        attachment,
        incarnation,
        ("no assignment", UNSIGNED.to_owned(), unsigned),
        ("another host key", UNVERIFIED.to_owned(), rekeyed),
    ]
}

/// A local record that the state directory's signed assignment does not own starts no environment and connects
/// nothing. Each setup of [`unsigned_for`] passes the owner lock's restart admission. The helper refuses each in
/// its own words, by the record rule of the attach admission: `Binding` for a record of another attachment,
/// `Key` for one of another key incarnation, and the assignment's own read where the directory holds none
/// (`Assignment(Length)`) or holds one whose tag does not verify under the directory's host key
/// (`Assignment(Tag)`). The
/// stand-in for the environment's start and the stand-in for the attach are not called. A helper that admits
/// on the restart admission alone admits all four. One that compares the attachment alone admits the second,
/// one that compares the key incarnation alone the first, one that takes an absent assignment as nothing to
/// compare the third, and one that decodes the assignment without checking its tag, or without reading
/// `host.key`, the fourth.
#[test]
fn a_local_record_the_signed_assignment_does_not_own_starts_no_environment() {
    let (mut read, mut refused) = (Vec::new(), Vec::new());
    for (name, words, setup) in unsigned_for() {
        read.push((name, begun(&setup), admitted(&setup)));
        refused.push((name, (Err(words.clone()), 0), (Err(words), Vec::new())));
    }
    assert_eq!(
        read, refused,
        "a record the signed assignment does not own: the start and the attach behind each check"
    );
}

/// The own key's case and the restart's case start their environment through their check alone, over the
/// device entry that the check admitted. No device
/// runs either body here, so their text is read: neither file calls `bound`, which starts the environment
/// ahead of any check, or starts one by another name, `bound_to`, `Environment::initialize` or `started`,
/// which starts over a read of the mappings file that is not the check's; each calls
/// `start_behind` once, the check of the recorded pair once and the
/// environment's start over an entry, `started_at`, once; and each file's one call of `start_behind` reads
/// whole, white space apart, as
/// the call held here for it. The own key's call takes the check of the recorded pair and the environment's
/// start over the entry of what that check admitted. The restart's takes a check that hands on the recorded
/// pair's refusal by its `?`, enrolls the admitted record and hands on the admitted entry beside the
/// enrollment, and the environment's start over that entry behind that check. A body that kept `bound` ahead
/// of its
/// check, one that called the start outside `start_behind`, one that started its environment over the
/// mappings it read at its lock, an own key's body whose check wrapped the recorded
/// pair's result so that it refuses nothing, and a `restart` that enrolled below the call, behind the
/// environment's start, would each pass the cases above and are refused here.
///
/// The standing restart case of `hardware_tests.rs` is held as the restart's case is. Its body, read from its
/// signature to the line that closes it, holds none of those four names, calls `start_behind`, `recorded_pair`
/// and `started_at` once each, and its one call of `start_behind` is the restart's call. A body that read and
/// enrolled its record and then started its environment, with the owner lock's restart admission left to the
/// connect behind that start, calls no `start_behind` and is refused here.
#[test]
fn the_cases_under_the_recorded_pair_start_their_environment_through_their_check_alone() {
    let restart = "start_behind(|| { let recorded = recorded_pair(&lock, &host)?; \
                   Ok((enrolled(recorded.record, limits)?, recorded.mapped)) }, \
                   |(_, mapped)| started_at(mapped))";
    let signature =
        "fn the_restart_reaches_the_fencing_boundary_through_the_fencer_on_the_volume() {";
    let standing = include_str!("../../../hardware_tests.rs")
        .split_once(signature)
        .and_then(|(_, behind)| behind.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("the standing restart case, from its signature to the line that closes it");
    let cases = [
        (
            "cases/own_key.rs",
            include_str!("../cases/own_key.rs"),
            "start_behind(|| recorded_pair(&lock, &host), |admitted| started_at(&admitted.mapped))",
        ),
        (
            "cases/restart_form.rs",
            include_str!("../cases/restart_form.rs"),
            restart,
        ),
        (
            "the standing restart case of hardware_tests.rs",
            standing,
            restart,
        ),
    ];
    // A text with its white space out, and with it the comma that rustfmt puts behind the last argument of a
    // call it breaks over lines, so a call reads the same on one line and on several.
    let flat = |text: &str| {
        text.split_whitespace()
            .collect::<String>()
            .replace(",)", ")")
    };
    for (file, text, call) in cases {
        assert_eq!(text.matches("bound(").count(), 0, "{file} calls `bound`");
        for word in ["bound_to(", "Environment::initialize", "started("] {
            assert_eq!(text.matches(word).count(), 0, "{file} names `{word}`");
        }
        for word in ["start_behind(", "recorded_pair(", "started_at("] {
            assert_eq!(text.matches(word).count(), 1, "{file}: {word}");
        }
        assert!(
            flat(text).contains(&flat(call)),
            "{file}: its one call of `start_behind` is not, white space apart, `{call}`"
        );
    }
}
