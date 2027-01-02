//! A successor that wakes behind two cut recoveries of a later tenure: C, the named standby, takes the retained
//! volume over from A and sleeps behind its Register or at its preempt, and while it sleeps the reconciler marks C
//! and attaches, enrolls and designates the fresh host D, D's takeover is cut at its first Report, D's restart is cut
//! at its second Report or at its lineage preempt, and D's second restart completes. The cases hold that a takeover
//! sends its preempt only directly behind a read of the shard record that names its own tenure and returns no
//! capability once the record names a later one (SUPERSEDED-TENURE-PREEMPT and KEY-REUSE-EXPOSURE in
//! `failover::takeover`), and that a preempt sent late names the key of the superseded holder A and moves no
//! registration of the later owner D. Every record and registration behind the start scene
//! comes from the product's own steps over one store and one reservation table: the reconciler's through
//! `takeover::tests::fence_owner` and `takeover::tests::designate_fresh_host`, and `Takeover::run` and
//! `Restart::run`. The start scene is a fixture: A's shard record naming C, the volume record with A and C attached
//! and enrolled, C's local record, the fence of coverage page 0 and A's holding. The doubles are the store (`Shared`
//! behind one [`Recorder`]), the controller ([`Reservation`] behind [`Card`] and [`Seat`]), the local record sources
//! and the qualified standby gate, and D's nomination is not played. The cases play no lost volume, no payload, no
//! process that dies and no race of real threads: a cut is a command that fails, and a sleep is a step that runs
//! inside a command.
//!
//! One case lays C's registration into the start scene by hand. No writer of the product registers a named standby
//! ahead of its takeover: the takeover sends its Register behind its own compare-and-swap (CAS-BEFORE-DEVICE), and
//! the fresh path and the restart's lineage arm send theirs behind their own bump, each under a tenure of the
//! registering host. The case is there for a takeover that reads the shard record only where it has just
//! registered, which passes every case in which C registers itself.
//!
//! C's late preempt names A's key, which no registrant carries any more, and the cases end that command in two
//! ways. By NVMe Base Specification 2.1, section 8.1.22.7, as `ReservationCommand::PreemptEnded` cites it, a preempt
//! whose PRKEY is another key than the holder's ends the registrations under that key and leaves the holder and the
//! type; the section names no error where no registrant carries the key, so the specification's end reads as
//! success with nothing changed. The neighbours' double gives that end: `Card`'s preempt removes nothing and returns
//! `Ok`, and `Registry::execute` of `storage::gate_fixture` states status 0 as its default. The Linux NVMe target
//! answers Reservation Conflict there, as `Registry::execute` states, and [`AbsentKey::Conflict`] plays that answer.
//! Neither end is evidence of what the volume's device gives.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::evidence::{Pair, RESERVATION_CONFLICT};
use crate::failover::identity::{Exhid, Key as ReservationKey};
use crate::failover::records::{Host, Record, ShardRecord, VolumeRecord};
use crate::failover::restart::tests::{
    self as restart_tests, Stored, host as owner_host, own as owner_pair, shard_now, volume_id,
};
use crate::failover::restart::{self, Driver, Failed, Lineage, Local};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::{
    Card, Reservation, c_host, c_pair, d_host, designate_fresh_host, fence_owner, fence_page_zero,
    holder_of, holds_registered, shard_record, stored_c, takeover_of, volume_now, with_c,
};
use crate::failover::takeover::{self, Check, Refused};
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Key, Write};
use crate::storage::store_tests::shard;
use crate::storage::{DeviceStatus, LineagePreempt, SelfPreempt};

/// NVMe status `0x83`, Reservation Conflict.
const CONFLICT: DeviceStatus = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);

/// A device command of one sequence: its name in the card's log, and its occurrence among the commands of that name,
/// counted from one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Command(&'static str, usize);

/// How the controller ends a Preempt-and-Abort whose PRKEY no registrant holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AbsentKey {
    /// The command ends with success and changes nothing, as [`Card`] ends it.
    Success,
    /// The command ends with status `0x83` and changes nothing.
    Conflict,
}

/// Where C's takeover sleeps while the later tenure runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sleep {
    /// Behind its Register, ahead of the read of the shard record that precedes the preempt.
    BehindRegister,
    /// At its preempt, behind that read: the command reaches the controller when C wakes.
    AtPreempt,
}

/// One host's seat at the shared controller: a [`Card`] that receives every command, in front of which the seat
/// cuts one command, runs one step at a sleep, reads the PRKEY of each lineage preempt and ends a preempt of an
/// absent key as `absent` says.
struct Seat {
    card: Card,
    reservation: Rc<RefCell<Reservation>>,
    /// The command that fails: the card logs and traces it, and it changes nothing.
    cut: Option<Command>,
    /// The step that runs once where the takeover sleeps.
    sleep: Option<(Sleep, Box<dyn FnOnce()>)>,
    absent: AbsentKey,
    /// The PRKEY of each lineage preempt, read at the command.
    preempted: Vec<ReservationKey>,
}

impl Seat {
    fn new(own: Pair, reservation: &Rc<RefCell<Reservation>>, trace: &Recorder) -> Self {
        let mut card = Card::new(own, reservation);
        card.trace = Some(trace.clone());
        Self {
            card,
            reservation: reservation.clone(),
            cut: None,
            sleep: None,
            absent: AbsentKey::Success,
            preempted: Vec::new(),
        }
    }

    /// Stops the card at the command `name` about to be handed on when it is the cut.
    fn arm(&mut self, name: &'static str) {
        let occurrence = self.card.log.iter().filter(|sent| **sent == name).count() + 1;
        if self.cut == Some(Command(name, occurrence)) {
            self.card.stop_at = Some(self.card.log.len());
        }
    }

    /// Runs the sleep's step when the takeover is at `place`.
    fn sleep(&mut self, place: Sleep) {
        if let Some((_, later)) = self.sleep.take_if(|(at, _)| *at == place) {
            later();
        }
    }

    /// A lineage preempt at the controller: the seat reads its PRKEY, and the card receives the command, stopped
    /// where the key is absent and the controller ends such a preempt with a conflict.
    fn lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        let key = preempt.preempted();
        self.preempted.push(key);
        let table = self.reservation.borrow();
        let absent = !table.entries.iter().any(|entry| entry.pair.key == key);
        drop(table);
        if absent && self.absent == AbsentKey::Conflict {
            self.card.stop_at = Some(self.card.log.len());
            let stopped = takeover::Device::preempt(&mut self.card, preempt);
            assert_eq!(
                stopped,
                Err(Failed(None)),
                "the stopped card ends the command"
            );
            return Err(Failed(Some(CONFLICT)));
        }
        self.arm("preempt");
        takeover::Device::preempt(&mut self.card, preempt)
    }
}

impl takeover::Device for Seat {
    fn start(&mut self) -> Result<(), Driver> {
        self.arm("start");
        takeover::Device::start(&mut self.card)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.arm("ready");
        takeover::Device::ready(&mut self.card)
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.arm("host");
        takeover::Device::set_host_id(&mut self.card, exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.arm("report");
        takeover::Device::report(&mut self.card)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.arm("register");
        takeover::Device::register(&mut self.card, own)?;
        self.sleep(Sleep::BehindRegister);
        Ok(())
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.sleep(Sleep::AtPreempt);
        self.lineage(preempt)
    }
}

impl restart::Device for Seat {
    fn start(&mut self) -> Result<(), Driver> {
        self.arm("start");
        restart::Device::start(&mut self.card)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.arm("ready");
        restart::Device::ready(&mut self.card)
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.arm("host");
        restart::Device::set_host_id(&mut self.card, exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.arm("report");
        restart::Device::report(&mut self.card)
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        self.arm("preempt");
        restart::Device::preempt(&mut self.card, preempt)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.arm("register");
        restart::Device::register(&mut self.card, own)
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.lineage(preempt)
    }
}

/// The cut of D's first restart. Each row names the command that fails by its name and occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// The restart's second Report fails: its write of the shard record stands, and its lineage preempt has removed
    /// A's registration, so D holds.
    AtSecondReport,
    /// The restart's lineage preempt fails: its write of the shard record stands, D is registered, and A holds.
    AtLineagePreempt,
}

const CUTS: [Cut; 2] = [Cut::AtSecondReport, Cut::AtLineagePreempt];

impl Cut {
    fn command(self) -> Command {
        match self {
            Self::AtSecondReport => Command("report", 2),
            Self::AtLineagePreempt => Command("preempt", 1),
        }
    }
}

/// The shard record, the volume record, and each registrant's pair with whether it holds, in the table's order.
type State = (ShardRecord, VolumeRecord, Vec<(Pair, bool)>);

/// The store, the one recorder that C's and D's requests and device commands pass, and the controller's table.
#[derive(Clone)]
struct Scene {
    store: Shared,
    trace: Recorder,
    reservation: Rc<RefCell<Reservation>>,
}

impl Scene {
    /// The start scene: A owns the volume at `E = 4` and holds the reservation, C is the named standby, attached
    /// and enrolled, coverage page 0 carries A's fence, and `registered` lists the registrants beside A.
    fn start(registered: &[Pair]) -> Self {
        let store = restart_tests::store(shard_record(), with_c());
        fence_page_zero(&store);
        Self {
            trace: Recorder::new(&store),
            store,
            reservation: holds_registered(owner_pair(), registered),
        }
    }

    fn client(&self) -> Client<Recorder, MemLog> {
        Client::open(self.trace.clone(), MemLog::default()).unwrap()
    }

    fn seat(&self, own: Pair) -> Seat {
        Seat::new(own, &self.reservation, &self.trace)
    }

    fn table(&self) -> Vec<(Pair, bool)> {
        let table = self.reservation.borrow();
        (table.entries.iter())
            .map(|entry| (entry.pair, entry.holder))
            .collect()
    }

    fn state(&self) -> State {
        (
            shard_now(&self.store),
            volume_now(&self.store),
            self.table(),
        )
    }
}

/// The tenure of `owner` at `attempts` in the start scene's generation.
fn tenure(owner: Host, attempts: u32) -> Target {
    Target {
        owner,
        attempts,
        ..Target::of(&shard_record())
    }
}

/// The start scene's shard record under `tenure` and `standby`: a takeover and a restart change the owner, `E` and
/// the standby alone.
fn record_under(tenure: Target, standby: Option<Host>) -> ShardRecord {
    ShardRecord {
        owner: tenure.owner,
        attempts: tenure.attempts,
        standby,
        ..shard_record()
    }
}

/// The place in `part` of its one write of the shard record, which names `tenure`.
fn written(part: &[Request], tenure: Target) -> usize {
    let writes: Vec<(usize, Target)> = (part.iter().enumerate())
        .filter_map(|(at, request)| match request {
            Request::Write(Key::Shard(_), Write::Exact { value, .. }) => {
                Some((at, Target::of(&ShardRecord::decode(value).unwrap())))
            }
            _ => None,
        })
        .collect();
    let named: Vec<Target> = writes.iter().map(|(_, named)| *named).collect();
    assert_eq!(named, [tenure], "one write of the shard record");
    writes[0].0
}

/// The places in `part` of the device command `name`.
fn sent(part: &[Request], name: &'static str) -> Vec<usize> {
    (part.iter().enumerate())
        .filter(|(_, request)| **request == Request::Device(name))
        .map(|(at, _)| at)
        .collect()
}

/// What ran while C slept.
struct Later {
    /// C's requests and commands ahead of its sleep.
    ahead: Vec<Request>,
    /// D's pair, which its enrollment returned.
    d: Pair,
    /// The state D's whole restart left.
    left: State,
}

/// The later tenure, which runs while C sleeps under its own tenure at `E = 5`: the reconciler's steps for the fresh
/// host D and C's mark, D's takeover cut at its first Report, D's restart cut at `cut`, and D's whole restart. Each
/// step asserts the command that was cut, the shard record's owner and `E`, and who holds.
fn later_tenure(scene: &Scene, cut: Cut) -> Later {
    let ahead = scene.trace.take();
    let (a, c) = (owner_pair(), c_pair());
    let under_c = tenure(c_host(), 5);
    assert_eq!(shard_now(&scene.store), record_under(under_c, None));
    let local = designate_fresh_host(&scene.store);
    fence_owner(&scene.store);
    let d = local.pair();
    let local = Stored(Ok(local));
    assert_eq!(
        shard_now(&scene.store),
        record_under(under_c, Some(d_host()))
    );
    let volume = volume_now(&scene.store);
    assert!(volume.fenced(owner_host()), "A's mark stands");
    assert!(volume.fenced(c_host()), "C's mark stands");
    assert!(volume.live(d_host()).is_some(), "D's attach is live");
    assert_eq!(volume.enrolled(d_host()), Some(d));
    assert_eq!(scene.table(), [(a, true), (c, false)]);

    let mut seat = scene.seat(d);
    seat.cut = Some(Command("report", 1));
    let refused = takeover_of(&scene.store, d_host())
        .run(&mut scene.client(), &local, &mut seat)
        .expect_err("D's takeover is cut");
    let under_d = tenure(d_host(), 6);
    assert_eq!(
        refused,
        Refused {
            check: Check::FirstReport(Failed(None)),
            recovery: Some(under_d)
        }
    );
    assert_eq!(seat.card.log, ["start", "ready", "host", "report"]);
    assert_eq!(shard_now(&scene.store), record_under(under_d, None));
    assert_eq!(
        scene.table(),
        [(a, true), (c, false)],
        "A holds, and D's takeover sent no Register"
    );
    let part = scene.trace.take();
    written(&part, under_d);
    assert!(sent(&part, "preempt").is_empty());

    let restart = restart_tests::restart_of(shard(), holder_of(d_host()));
    let mut seat = scene.seat(d);
    seat.cut = Some(cut.command());
    let refused = restart
        .run(&mut scene.client(), &local, &mut seat)
        .expect_err("D's restart is cut");
    let under_d = tenure(d_host(), 7);
    let to_preempt = ["start", "ready", "host", "report", "register", "preempt"];
    let (check, log, table) = match cut {
        Cut::AtSecondReport => (
            Lineage::Confirm(Box::new(restart::Check::SecondReport(Failed(None)))),
            [&to_preempt[..], &["report"]].concat(),
            vec![(c, false), (d, true)],
        ),
        Cut::AtLineagePreempt => (
            Lineage::Preempt(Failed(None)),
            to_preempt.to_vec(),
            vec![(a, true), (c, false), (d, false)],
        ),
    };
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (restart::Check::Lineage(check), None, Some(under_d)),
        "{cut:?}"
    );
    assert_eq!(seat.card.log, log, "{cut:?}: the cut command is the last");
    assert_eq!(seat.preempted, [a.key], "{cut:?}");
    assert_eq!(
        shard_now(&scene.store),
        record_under(under_d, None),
        "{cut:?}"
    );
    assert_eq!(scene.table(), table, "{cut:?}");
    let part = scene.trace.take();
    let preempt = sent(&part, "preempt");
    assert_eq!(preempt.len(), 1, "{cut:?}");
    assert!(written(&part, under_d) < preempt[0], "{cut:?}");
    assert_eq!(
        part[preempt[0] - 1],
        Request::Read(Key::Shard(shard())),
        "{cut:?}"
    );

    let mut seat = scene.seat(d);
    let restarted = restart
        .run(&mut scene.client(), &local, &mut seat)
        .unwrap_or_else(|refused| panic!("{cut:?}: D's second restart refused {refused:?}"));
    let under_d = tenure(d_host(), 8);
    let lineage = cut == Cut::AtLineagePreempt;
    assert_eq!(restarted.session().target(), under_d, "{cut:?}");
    assert_eq!(restarted.lineage(), lineage, "{cut:?}");
    assert_eq!(
        seat.card.log,
        ["start", "ready", "host", "report", "preempt", "report"],
        "{cut:?}"
    );
    assert_eq!(seat.preempted, [a.key][..usize::from(lineage)], "{cut:?}");
    let left = scene.state();
    assert_eq!(left.0, record_under(under_d, None), "{cut:?}");
    assert_eq!(left.2, [(c, false), (d, true)], "{cut:?}");
    let part = scene.trace.take();
    let preempt = sent(&part, "preempt");
    assert_eq!(preempt.len(), 1, "{cut:?}");
    assert!(written(&part, under_d) < preempt[0], "{cut:?}");
    if lineage {
        assert_eq!(
            part[preempt[0] - 1],
            Request::Read(Key::Shard(shard())),
            "{cut:?}"
        );
    }
    Later { ahead, d, left }
}

/// C's takeover after its wake.
struct Woken {
    refused: Refused,
    /// C's device commands, and the PRKEY of each preempt among them.
    log: Vec<&'static str>,
    preempted: Vec<ReservationKey>,
    later: Later,
    /// C's requests and commands behind its wake.
    behind: Vec<Request>,
    now: State,
}

/// Runs C's takeover over the start scene behind A's mark, with the later tenure of `cut` inside its `sleep`.
/// `registered` puts C's registration into the start scene, and `absent` ends a preempt of an absent key.
fn wake(cut: Cut, sleep: Sleep, registered: bool, absent: AbsentKey) -> Woken {
    let scene = Scene::start(&[c_pair()][..usize::from(registered)]);
    fence_owner(&scene.store);
    let mut seat = scene.seat(c_pair());
    seat.absent = absent;
    let later = Rc::new(RefCell::new(None));
    let (during, ran) = (scene.clone(), later.clone());
    let step = move || *ran.borrow_mut() = Some(later_tenure(&during, cut));
    seat.sleep = Some((sleep, Box::new(step)));
    let refused = takeover_of(&scene.store, c_host())
        .run(&mut scene.client(), &stored_c(), &mut seat)
        .expect_err("C gets no capability");
    Woken {
        refused,
        log: seat.card.log,
        preempted: seat.preempted,
        later: later.take().expect("C slept"),
        behind: scene.trace.take(),
        now: scene.state(),
    }
}

impl Woken {
    /// C's takeover refused `check` with its own tenure as the recovery hint, and the shard record, the volume
    /// record and the registrations stand as D's whole restart left them: D owns at `E = 8` and holds.
    fn changed_nothing(&self, check: Check, row: &str) {
        let recovery = Some(tenure(c_host(), 5));
        assert_eq!(self.refused, Refused { check, recovery }, "{row}");
        assert_eq!(self.now, self.later.left, "{row}");
        assert_eq!(self.now.0, record_under(tenure(d_host(), 8), None), "{row}");
        assert_eq!(
            self.now.2,
            [(c_pair(), false), (self.later.d, true)],
            "{row}"
        );
    }

    /// C's one preempt named A's key as PRKEY, and in the joint trace C's read of the shard record is its last
    /// request ahead of the later tenure and the preempt its first command behind it.
    fn preempted_late(&self, row: &str) {
        assert_eq!(self.preempted, [owner_pair().key], "{row}");
        assert_eq!(
            self.later.ahead.last(),
            Some(&Request::Read(Key::Shard(shard()))),
            "{row}"
        );
        assert_eq!(
            self.behind.first(),
            Some(&Request::Device("preempt")),
            "{row}"
        );
    }
}

/// C sleeps behind its Register. Its read of the shard record behind its wake shows D's tenure, so C refuses
/// `Superseded` and sends no preempt.
#[test]
fn a_takeover_that_wakes_behind_its_register_refuses_superseded_and_sends_no_preempt() {
    for cut in CUTS {
        let row = format!("{cut:?}");
        let woken = wake(cut, Sleep::BehindRegister, false, AbsentKey::Success);
        woken.changed_nothing(Check::Superseded, &row);
        assert_eq!(
            woken.later.ahead.last(),
            Some(&Request::Device("register")),
            "{row}"
        );
        assert_eq!(woken.behind, [Request::Read(Key::Shard(shard()))], "{row}");
        assert_eq!(
            woken.log,
            ["start", "ready", "host", "report", "register"],
            "{row}"
        );
        assert!(woken.preempted.is_empty(), "{row}");
    }
}

/// C sleeps at its preempt, and the controller ends the late preempt of A's absent key with success. C's second
/// Report shows D holding, and the volume record C reads behind it shows C's own entry ended, so C refuses there.
#[test]
fn a_late_preempt_that_ends_with_success_names_the_superseded_holder_and_changes_nothing() {
    for cut in CUTS {
        let row = format!("{cut:?}");
        let woken = wake(cut, Sleep::AtPreempt, false, AbsentKey::Success);
        woken.preempted_late(&row);
        woken.changed_nothing(Check::Local(Local::Ended), &row);
        assert_eq!(
            woken.behind,
            [
                Request::Device("preempt"),
                Request::Device("report"),
                Request::Read(Key::Volume(volume_id()))
            ],
            "{row}"
        );
        assert_eq!(
            woken.log,
            [
                "start", "ready", "host", "report", "register", "preempt", "report"
            ],
            "{row}"
        );
    }
}

/// C sleeps at its preempt, and the controller ends the late preempt of A's absent key with a reservation conflict,
/// so C refuses at its preempt. Which of the two ends a controller gives is a premise about devices and no finding
/// of these cases.
#[test]
fn a_late_preempt_that_ends_with_a_conflict_names_the_superseded_holder_and_changes_nothing() {
    for cut in CUTS {
        let row = format!("{cut:?}");
        let woken = wake(cut, Sleep::AtPreempt, false, AbsentKey::Conflict);
        woken.preempted_late(&row);
        woken.changed_nothing(Check::Preempt(Failed(Some(CONFLICT))), &row);
        assert_eq!(woken.behind, [Request::Device("preempt")], "{row}");
        assert_eq!(
            woken.log,
            ["start", "ready", "host", "report", "register", "preempt"],
            "{row}"
        );
    }
}

/// C's registration stands in the start scene, laid by hand, so Report #1 lists C and its takeover sends no
/// Register. It reads the shard record directly ahead of its preempt all the same.
#[test]
fn a_takeover_that_report_1_lists_reads_the_shard_record_directly_ahead_of_its_late_preempt() {
    for cut in CUTS {
        let row = format!("{cut:?}");
        let woken = wake(cut, Sleep::AtPreempt, true, AbsentKey::Success);
        woken.preempted_late(&row);
        woken.changed_nothing(Check::Local(Local::Ended), &row);
        assert_eq!(
            woken.log,
            ["start", "ready", "host", "report", "preempt", "report"],
            "{row}"
        );
    }
}
