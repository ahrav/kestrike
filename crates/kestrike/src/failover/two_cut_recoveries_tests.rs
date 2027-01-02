//! A successor that wakes behind a later tenure: C, the named standby, takes the retained volume over from A and
//! sleeps behind its Register, behind the read of the volume record that follows its first or its second Report, or at
//! its preempt, and while it sleeps either the reconciler reserves, attaches, enrolls and designates the fresh host D
//! and marks C, and D's takeover is cut at its first Report or runs whole, and behind a cut D's restart is cut at its
//! second Report or at its lineage preempt and its second restart completes, or C's own restart bumps the record,
//! whole or cut ahead of its fence. In two rows D's takeover is itself superseded by D's own restart: while it sleeps
//! behind its Register, and, with that restart cut ahead of its fence, while it sleeps ahead of its last read. The
//! cases hold the two reads of the shard record that guard a takeover
//! (SUPERSEDED-TENURE-PREEMPT and KEY-REUSE-EXPOSURE in `failover::takeover`): it sends its preempt only directly
//! behind a read that names its own tenure, by owner and by `E`, and refuses `Superseded` with no preempt where that
//! read names a later one; its last read refuses `Superseded` and fences no page where a later tenure committed ahead
//! of it; a preempt sent late names the key of the superseded holder A; and in these schedules C gets no capability
//! and, behind its wake, sends no write to the shared store and leaves the records, the page fences and the
//! registrations as the later tenure left them. Every record and registration behind the start scene comes from the
//! product's own steps over one store and one reservation table: `Takeover::run`, `Restart::run`, and the reconciler's
//! through `takeover::tests::fence_owner` and `takeover::tests::designate_fresh_host`. The fixtures are the start
//! scene (A's shard record naming C, the volume record with A and C attached and enrolled, C's local record, A's
//! holding, the fence of coverage page 0, the second coverage page as the seed lays it with no fence of A's, and C's
//! census slot, which the reconciler's `reserve` writes over them), D's local record, which the helper builds under
//! the key the enrollment derives, and the inputs of the reconciler's admission and of each sequence: the qualified
//! gate, a census cap of one in zone 1, the candidates' host reports, the loss evidence, the instance bindings, the
//! empty listings of the fence, and the limits and bounds of the neighbours' helpers. The doubles are the store
//! (`Shared` behind one [`Recorder`], and behind [`Waking`] for C), the controller ([`Reservation`] behind [`Card`]
//! and [`Seat`]) and the local record sources, and D's nomination is not played. The cases play no lost volume, no
//! payload, no process that dies and no race of real threads: a cut is a command that fails, and a sleep is a step
//! that runs inside a command or a read.
//!
//! Two things stand in these schedules that the product's surroundings rule out. The controller answers C's late
//! preempt and its second Report behind C's mark, a host whose detach was marked, which the fence's premise
//! FENCE-EXCLUSION of `docs/storage-assumptions.md` rules out. In the rows with C's own restart, and in the two
//! rows in which D's restart runs beside D's takeover, two processes of one host stand at once, the sleeping
//! takeover and the restart, which the host's supervisor forbids.
//!
//! Two cases, and two rows of the case at the last read, lay C's registration into the start scene by hand, ahead of
//! A's row in the controller's table. No writer of the product registers a named standby ahead of its takeover: the
//! takeover sends its Register behind its own compare-and-swap (CAS-BEFORE-DEVICE), and the fresh path and the
//! restart's lineage arm send theirs behind their own bump, each under a tenure of the registering host. The rows are
//! there for a takeover that makes a read of the shard record, or uses what it read, only where it has just
//! registered, which passes every row in which C registers itself.
//!
//! C's late preempt names A's key while no registrant carries it: D's lineage preempt has removed A's registration,
//! and D holds. The cases end that command in two ways, each a double's: [`Card`] ends it with success and changes
//! nothing, and [`Seat`] under [`AbsentKey::Conflict`] ends it with status `0x83` and changes nothing, behind the
//! checks of the host ID, the own pair and the own registration that `Card` makes ahead of its own end. Which of the
//! two a controller gives is a premise about devices, and these runs settle neither.
//!
//! D's side is held to three things beside. Its takeover writes the shard record ahead of its first device command,
//! as C's does, and its first restart bumps, registers and preempts in that order. Each lineage preempt, D's and
//! that of C's own restart, stands directly behind a read of the shard record. The key it names is the holder's: A's
//! where D's takeover or restart inherits A's holding from two tenures back, and C's where C holds, though D's own
//! row then stands ahead of C's in the Report its second restart parses.
//!
//! The cases leave these things untold. The takeover's last read holds a tenure that committed ahead of it, and a
//! tenure that commits behind it is not held by that read. The same-owner bump is not played at the preempt. A check
//! of `E` with no look at the owner is told apart by no case and by no schedule: every write of a tenure raises `E`,
//! so no record names another owner at this `E` in this generation. The product reads a Report's rows in the order of
//! their keys, whatever order the controller gives them, and no takeover here parses a Report in which a registrant
//! that does not hold carries a key below the holder's. This module does not tell a holder taken as the first
//! registrant that is not the issuer's own from the holder that the Report marks: no Report of these schedules lists a
//! registrant that holds nothing, is not the issuer and carries a key below the holder's. A takeover over a holder
//! from further back than the owner its target names is D's alone, and only D's own restart follows D's tenure: no row
//! supersedes such a takeover by another owner's tenure, at either read, and none lists it in its Report #1, since no
//! writer of the product registers D ahead of its takeover. No row supersedes a restart: the restarts' own reads of
//! the shard record meet no later tenure here. The caller of a refused takeover is not played. The reconciler's
//! requests go to the store direct and stand outside the recorded trace, and the cases assert their results from the
//! records.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::failover::evidence::{Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::fresh::tests::registrant;
use crate::failover::identity::{Exhid, Key as ReservationKey};
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{Host, Namespace, Record, ShardRecord, VolumeRecord};
use crate::failover::restart::tests::{
    self as restart_tests, Stored, host as owner_host, own as owner_pair, shard_now, volume_id,
    writes,
};
use crate::failover::restart::{self, Driver, Failed, Lineage, Local};
use crate::failover::retire::Target;
use crate::failover::standbys::{Census, Entry, Population, Zone, tests::roomy};
use crate::failover::takeover::tests::{
    Card, Reservation, c_host, c_pair, d_host, designate_fresh_host, fence_owner, fence_page_zero,
    holder_of, holds_registered, shard_record, stored_c, takeover_of, volume_now, with_c,
};
use crate::failover::takeover::{self, Check, Refused};
use crate::storage::gate_fixture::{bounds_of, limits};
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, Unavailable, Version, Write};
use crate::storage::store_tests::{client, shard};
use crate::storage::{DeviceStatus, LineagePreempt, SelfPreempt};

/// NVMe status `0x83`, Reservation Conflict.
const CONFLICT: DeviceStatus = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);

/// The zone whose census `takeover::tests::designate_fresh_host` reserves D's slot in.
const ZONE: Zone = Zone(1);

/// A device command of one sequence: its name in the card's log, and its occurrence among the commands of that name,
/// counted from one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Command(&'static str, usize);

/// How the controller ends a Preempt-and-Abort whose PRKEY no registrant carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AbsentKey {
    /// The command ends with success and changes nothing, as [`Card`] ends it.
    Success,
    /// The command ends with status `0x83` and changes nothing, as [`Seat`] ends it.
    Conflict,
}

/// Where C's takeover sleeps while the later tenure runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sleep {
    /// Behind its Register, ahead of the read of the shard record that precedes the preempt.
    BehindRegister,
    /// Behind the read of the volume record that follows its Report of this occurrence, ahead of the read of the
    /// shard record that follows: behind Report #1 that is the place of a takeover that sends no Register, and
    /// behind Report #2 it is ahead of the takeover's last read of the shard record.
    BehindReport(usize),
    /// At its preempt, behind the read of the shard record that precedes it: the command reaches the controller
    /// when C wakes.
    AtPreempt,
}

/// The step that runs while C sleeps.
type Step = Box<dyn FnOnce()>;

/// One host's seat at the shared controller: a [`Card`] that receives every command, in front of which the seat
/// cuts one command, runs one step at a sleep, reads the PRKEY of each lineage preempt and ends a preempt of an
/// absent key as `absent` says.
struct Seat {
    card: Card,
    own: Pair,
    reservation: Rc<RefCell<Reservation>>,
    /// The host ID the sequence set, which the card keeps to itself.
    host_id: Option<Exhid>,
    /// The command that fails: the card logs and traces it, and it changes nothing.
    cut: Option<Command>,
    /// The step that runs once where the takeover sleeps.
    sleep: Option<(Sleep, Step)>,
    /// The occurrence of the takeover's Report at which the seat arms [`Waking`], and the mark it sets.
    reread: Option<(usize, Rc<Cell<bool>>)>,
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
            own,
            reservation: reservation.clone(),
            host_id: None,
            cut: None,
            sleep: None,
            reread: None,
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

    /// A lineage preempt at the controller: the seat reads its PRKEY, and the card receives the command. Where the
    /// key is absent and the controller ends such a preempt with a conflict, the seat makes the card's three checks
    /// of the command itself, stops the card at it and answers status `0x83`.
    fn lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        let key = preempt.preempted();
        self.preempted.push(key);
        let table = self.reservation.borrow();
        let absent = !table.entries.iter().any(|entry| entry.pair.key == key);
        let registered = table.entries.iter().any(|entry| entry.pair == self.own);
        drop(table);
        if absent && self.absent == AbsentKey::Conflict {
            assert_eq!(preempt.pair(), self.own, "the preempt names the own pair");
            assert_eq!(
                self.host_id,
                Some(self.own.exhid),
                "the host ID precedes the preempt"
            );
            assert!(registered, "the own pair is registered before its preempt");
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
        takeover::Device::set_host_id(&mut self.card, exhid)?;
        self.host_id = Some(exhid);
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.arm("report");
        let report = takeover::Device::report(&mut self.card)?;
        let occurrence = self
            .card
            .log
            .iter()
            .filter(|sent| **sent == "report")
            .count();
        if let Some((_, armed)) = self.reread.as_ref().filter(|(at, _)| *at == occurrence) {
            armed.set(true);
        }
        Ok(report)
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
        restart::Device::set_host_id(&mut self.card, exhid)?;
        self.host_id = Some(exhid);
        Ok(())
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

/// C's store: the recorder, with the sleep's step behind the first read of the volume record after the seat armed
/// it at a Report of C's.
struct Waking {
    inner: Recorder,
    armed: Rc<Cell<bool>>,
    later: Option<Step>,
}

impl Store for Waking {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let read = self.inner.read(key);
        if matches!(key, Key::Volume(_))
            && self.armed.replace(false)
            && let Some(later) = self.later.take()
        {
            later();
        }
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// The cut of a restart. Each row names the command that fails by its name and occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// The restart's second Report fails: its write of the shard record stands and its preempt has gone out, of the
    /// holder it found or, where it held already, of its own key, so the restarting host holds.
    AtSecondReport,
    /// The restart's lineage preempt fails: its write of the shard record stands, the restarting host is registered,
    /// and the holder it found holds still.
    AtLineagePreempt,
}

impl Cut {
    fn command(self) -> Command {
        match self {
            Self::AtSecondReport => Command("report", 2),
            Self::AtLineagePreempt => Command("preempt", 1),
        }
    }
}

/// The controller's table less the order of its rows: the reservation type, and each registrant's row with its
/// controller, in the order of the keys.
type Table = (u8, Vec<Registrant>);

/// The shard record, the volume record, the controller's table, the fence of each coverage page, and the write
/// requests the shared store has received.
type State = (ShardRecord, VolumeRecord, Table, Vec<u64>, u64);

/// The reservation type, the pairs that hold and the pairs that are registered without holding, each in the order
/// of the keys.
fn standing((rtype, rows): &Table) -> (u8, Vec<Pair>, Vec<Pair>) {
    let of = |holds: bool| {
        let rows = rows.iter().filter(move |row| row.holder == holds);
        rows.map(|row| row.pair).collect()
    };
    (*rtype, of(true), of(false))
}

/// `pairs` in the order of their keys.
fn keyed(pairs: impl IntoIterator<Item = Pair>) -> Vec<Pair> {
    let mut pairs: Vec<Pair> = pairs.into_iter().collect();
    pairs.sort_by_key(|pair| pair.key.encode());
    pairs
}

/// The store, the one recorder that C's and D's requests and device commands pass, and the controller's table.
#[derive(Clone)]
struct Scene {
    store: Shared,
    trace: Recorder,
    reservation: Rc<RefCell<Reservation>>,
}

impl Scene {
    /// The start scene: A owns the volume at `E = 4` and holds the reservation, C is the named standby, attached
    /// and enrolled, coverage page 0 carries A's fence, and the census lists C's slot at A's tenure, which the
    /// reconciler's `reserve` creates here. With `laid`, C's registration stands ahead of A's row.
    fn start(laid: bool) -> Self {
        let store = restart_tests::store(shard_record(), with_c());
        fence_page_zero(&store);
        let gate = StandbyGate::qualified();
        let (cap, bounds) = (Population { cap: 1 }, bounds_of(limits()));
        let under_a = Target::of(&shard_record());
        let never = |_: &ShardRecord, _: &VolumeRecord, _: Host| false;
        let candidate = roomy(c_host());
        Reconciler::new(client(&store))
            .reserve(
                &gate,
                &cap,
                &bounds,
                ZONE,
                shard(),
                under_a,
                &candidate,
                |_| None,
                never,
            )
            .expect("C's census slot");
        let slot = Entry {
            target: under_a,
            host: c_host(),
        };
        assert_eq!(census_slot(&store), (Version::FIRST, Some(slot)));
        let reservation = if laid {
            let rows = vec![
                registrant(c_pair(), 2, false),
                registrant(owner_pair(), 1, true),
            ];
            Rc::new(RefCell::new(Reservation {
                entries: rows,
                rtype: 2,
                ..Reservation::default()
            }))
        } else {
            holds_registered(owner_pair(), &[])
        };
        Self {
            trace: Recorder::new(&store),
            store,
            reservation,
        }
    }

    fn client(&self) -> Client<Recorder, MemLog> {
        Client::open(self.trace.clone(), MemLog::default()).unwrap()
    }

    fn seat(&self, own: Pair) -> Seat {
        Seat::new(own, &self.reservation, &self.trace)
    }

    fn table(&self) -> Table {
        let table = self.reservation.borrow();
        let mut rows = table.entries.clone();
        rows.sort_by_key(|row| row.pair.key.encode());
        (table.rtype, rows)
    }

    fn state(&self) -> State {
        (
            shard_now(&self.store),
            volume_now(&self.store),
            self.table(),
            restart_tests::fences(&self.store),
            writes(&self.store),
        )
    }
}

/// The version of the census of [`ZONE`] and the slot it lists for the shard.
fn census_slot(store: &Shared) -> (Version, Option<Entry>) {
    let held = store.0.borrow();
    let item = held.current(&Key::Standbys(ZONE)).expect("the census");
    let census = Census::decode_owned(item.value.clone()).unwrap();
    (item.version, census.slot(shard()))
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
    let found: Vec<(usize, Target)> = (part.iter().enumerate())
        .filter_map(|(at, request)| match request {
            Request::Write(Key::Shard(_), Write::Exact { value, .. }) => {
                Some((at, Target::of(&ShardRecord::decode(value).unwrap())))
            }
            _ => None,
        })
        .collect();
    let named: Vec<Target> = found.iter().map(|(_, named)| *named).collect();
    assert_eq!(named, [tenure], "one write of the shard record");
    found[0].0
}

/// The places in `part` of the device command `name`.
fn sent(part: &[Request], name: &'static str) -> Vec<usize> {
    (part.iter().enumerate())
        .filter(|(_, request)| **request == Request::Device(name))
        .map(|(at, _)| at)
        .collect()
}

/// Who holds as the later tenure starts, and who else is registered.
struct Held {
    holder: Pair,
    others: Vec<Pair>,
}

impl Held {
    /// The standing in which `holder` holds and `more` are registered beside the others.
    fn with(&self, holder: Pair, more: &[Pair]) -> (u8, Vec<Pair>, Vec<Pair>) {
        let others = self.others.iter().chain(more).copied();
        (2, vec![holder], keyed(others))
    }
}

/// The reconciler's steps for the fresh host D over C's tenure at `E = 5`, in their order: it reserves D's census
/// slot, records D's attach, enrolls D and designates D, and then it marks C. Returns D's local record and pair.
fn designated(scene: &Scene, held: &Held) -> (Stored, Pair) {
    let under_c = tenure(c_host(), 5);
    assert_eq!(shard_now(&scene.store), record_under(under_c, None));
    let local = designate_fresh_host(&scene.store);
    let d = local.pair();
    assert_eq!(
        shard_now(&scene.store),
        record_under(under_c, Some(d_host()))
    );
    let slot = Entry {
        target: under_c,
        host: d_host(),
    };
    assert_eq!(
        census_slot(&scene.store),
        (Version::FIRST.next().unwrap(), Some(slot)),
        "D's reservation replaces C's slot in the census it found"
    );
    let volume = volume_now(&scene.store);
    assert!(volume.live(d_host()).is_some(), "D's attach is live");
    assert_eq!(volume.enrolled(d_host()), Some(d));
    assert!(!volume.fenced(c_host()), "C's mark follows D's designation");
    fence_owner(&scene.store);
    let volume = volume_now(&scene.store);
    assert!(volume.fenced(owner_host()), "A's mark stands");
    assert!(volume.fenced(c_host()), "C's mark stands");
    assert_eq!(standing(&scene.table()), held.with(held.holder, &[]));
    (Stored(Ok(local)), d)
}

/// D's takeover, cut at its first Report: its write of the shard record stands, ahead of its first device command,
/// and it has sent no Register and no preempt.
fn cut_takeover(scene: &Scene, held: &Held, local: &Stored, d: Pair) {
    let mut seat = scene.seat(d);
    seat.cut = Some(Command("report", 1));
    let refused = takeover_of(&scene.store, d_host())
        .run(&mut scene.client(), local, &mut seat)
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
        standing(&scene.table()),
        held.with(held.holder, &[]),
        "the holder stands, and D's takeover sent no Register"
    );
    let part = scene.trace.take();
    let first = part
        .iter()
        .position(|sent| matches!(sent, Request::Device(_)));
    assert!(Some(written(&part, under_d)) < first);
    assert!(sent(&part, "preempt").is_empty());
}

/// D's takeover, whole, over a holder it inherits: the holder's tenure lies two takeovers back where A holds. It
/// writes its tenure ahead of its first device command, registers, reads the shard record directly ahead of its
/// preempt, names the holder's key and holds. Where `bumped` names a sleep, D's own restart runs while that takeover
/// sleeps there, and the takeover, itself superseded, refuses `Superseded` with its own tenure as the hint. Behind
/// its Register the restart runs whole, bumps D's tenure and preempts the inherited holder, and the takeover sends
/// no preempt. Behind the volume read of its Report #2 the takeover has preempted that holder itself; the restart
/// bumps, is cut at its second Report ahead of its fence, and the takeover fences no page.
fn whole_takeover(scene: &Scene, held: &Held, local: &Stored, d: Pair, bumped: Option<Sleep>) {
    let mut seat = scene.seat(d);
    if let Some(sleep) = bumped {
        let whole = sleep == Sleep::BehindRegister;
        let fences = restart_tests::fences(&scene.store);
        let left = Rc::new(RefCell::new(None));
        let (during, again, holder) = (scene.clone(), Stored(local.0.clone()), held.holder.key);
        let slot = left.clone();
        let restart: Step = Box::new(move || {
            let mut seat = during.seat(d);
            seat.cut = (!whole).then(|| Cut::AtSecondReport.command());
            let run = restart_tests::restart_of(shard(), holder_of(d_host()));
            let run = run.run(&mut during.client(), &again, &mut seat);
            let under_d = tenure(d_host(), 7);
            match run {
                Ok(restarted) => {
                    assert!(whole, "D's cut restart completed");
                    assert_eq!(restarted.session().target(), under_d);
                    assert_eq!((restarted.lineage(), seat.preempted), (true, vec![holder]));
                }
                Err(refused) => {
                    assert!(!whole, "D's restart refused {refused:?}");
                    let check = restart::Check::SecondReport(Failed(None));
                    let refused = (refused.check, refused.flip, refused.recovery);
                    assert_eq!(refused, (check, None, Some(under_d)));
                }
            }
            during.trace.take();
            *slot.borrow_mut() = Some(during.state());
        });
        let armed = Rc::new(Cell::new(false));
        let mut store = Waking {
            inner: scene.trace.clone(),
            armed: armed.clone(),
            later: None,
        };
        if whole {
            seat.sleep = Some((sleep, restart));
        } else {
            seat.reread = Some((2, armed));
            store.later = Some(restart);
        }
        let mut client = Client::open(store, MemLog::default()).unwrap();
        let refused = takeover_of(&scene.store, d_host())
            .run(&mut client, local, &mut seat)
            .expect_err("D's takeover is superseded");
        let recovery = Some(tenure(d_host(), 6));
        let check = Check::Superseded;
        assert_eq!(refused, Refused { check, recovery });
        // As for C: the read of the shard record is the one request behind the wake, and nothing changed.
        assert_eq!(scene.trace.take(), [Request::Read(Key::Shard(shard()))]);
        assert_eq!(Some(scene.state()), left.take());
        let sent = [
            "start", "ready", "host", "report", "register", "preempt", "report",
        ];
        assert_eq!(seat.card.log, sent[..if whole { 5 } else { 7 }]);
        assert_eq!(seat.preempted, [holder][..usize::from(!whole)]);
        let under_d = tenure(d_host(), 7);
        assert_eq!(shard_now(&scene.store), record_under(under_d, None));
        assert_eq!(standing(&scene.table()), held.with(d, &[]));
        assert!(whole || restart_tests::fences(&scene.store) == fences);
        return;
    }
    let taken = takeover_of(&scene.store, d_host())
        .run(&mut scene.client(), local, &mut seat)
        .unwrap_or_else(|refused| panic!("D's takeover refused {refused:?}"));
    let under_d = tenure(d_host(), 6);
    assert_eq!(taken.session().target(), under_d);
    assert_eq!(
        seat.card.log,
        [
            "start", "ready", "host", "report", "register", "preempt", "report"
        ]
    );
    assert_eq!(seat.preempted, [held.holder.key]);
    assert_eq!(shard_now(&scene.store), record_under(under_d, None));
    assert_eq!(standing(&scene.table()), held.with(d, &[]));
    let part = scene.trace.take();
    let first = part
        .iter()
        .position(|sent| matches!(sent, Request::Device(_)));
    assert!(Some(written(&part, under_d)) < first);
    let preempt = sent(&part, "preempt");
    assert_eq!(preempt.len(), 1);
    assert_eq!(part[preempt[0] - 1], Request::Read(Key::Shard(shard())));
}

/// D's two restarts behind its cut takeover: the first cut at `cut`, the second whole. Each asserts the command
/// that was cut, the shard record's owner and `E`, and who holds.
fn restarts(scene: &Scene, held: &Held, local: &Stored, d: Pair, cut: Cut) {
    // A restart parses a Report's rows in the order of their keys: D's own row stands ahead of the holder's where
    // C holds, and behind it where A holds.
    let own_first = d.key.encode() < held.holder.key.encode();
    assert_eq!(own_first, held.holder == c_pair());
    let restart = restart_tests::restart_of(shard(), holder_of(d_host()));
    let mut seat = scene.seat(d);
    seat.cut = Some(cut.command());
    let refused = restart
        .run(&mut scene.client(), local, &mut seat)
        .expect_err("D's restart is cut");
    let under_d = tenure(d_host(), 7);
    let to_preempt = ["start", "ready", "host", "report", "register", "preempt"];
    let (check, log, table) = match cut {
        Cut::AtSecondReport => (
            Lineage::Confirm(Box::new(restart::Check::SecondReport(Failed(None)))),
            [&to_preempt[..], &["report"]].concat(),
            held.with(d, &[]),
        ),
        Cut::AtLineagePreempt => (
            Lineage::Preempt(Failed(None)),
            to_preempt.to_vec(),
            held.with(held.holder, &[d]),
        ),
    };
    assert_eq!(
        (refused.check, refused.flip, refused.recovery),
        (restart::Check::Lineage(check), None, Some(under_d)),
        "{cut:?}"
    );
    assert_eq!(seat.card.log, log, "{cut:?}: the cut command is the last");
    assert_eq!(seat.preempted, [held.holder.key], "{cut:?}");
    assert_eq!(
        shard_now(&scene.store),
        record_under(under_d, None),
        "{cut:?}"
    );
    assert_eq!(standing(&scene.table()), table, "{cut:?}");
    let part = scene.trace.take();
    let (register, preempt) = (sent(&part, "register"), sent(&part, "preempt"));
    assert_eq!((register.len(), preempt.len()), (1, 1), "{cut:?}");
    assert!(written(&part, under_d) < register[0], "{cut:?}");
    assert!(register[0] < preempt[0], "{cut:?}");
    assert_eq!(
        part[preempt[0] - 1],
        Request::Read(Key::Shard(shard())),
        "{cut:?}"
    );

    let mut seat = scene.seat(d);
    let restarted = restart
        .run(&mut scene.client(), local, &mut seat)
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
    assert_eq!(
        seat.preempted,
        [held.holder.key][..usize::from(lineage)],
        "{cut:?}"
    );
    assert_eq!(
        shard_now(&scene.store),
        record_under(under_d, None),
        "{cut:?}"
    );
    assert_eq!(standing(&scene.table()), held.with(d, &[]), "{cut:?}");
    let fenced = restart_tests::fences(&scene.store);
    assert!(
        fenced
            .iter()
            .all(|fence| *fence == restarted.session().get()),
        "{cut:?}"
    );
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
}

/// A later tenure of C's own: while its takeover sleeps, C's same-host restart bumps the record from `E = 5` to
/// `E = 6` and completes, so the record names the same owner at a later `E`, and the coverage pages carry the fence
/// of the restart's session. Where A holds the restart preempts A through its lineage arm, behind a read of the
/// shard record; where C holds it preempts its own key. Where `cut`, the restart fails at its second Report, ahead
/// of its fence: the bump stands, and no page carries a fence of its session.
fn own_restart(scene: &Scene, held: &Held, cut: bool) {
    let c = c_pair();
    assert_eq!(
        shard_now(&scene.store),
        record_under(tenure(c_host(), 5), None)
    );
    let mut seat = scene.seat(c);
    let under_c = tenure(c_host(), 6);
    if cut {
        seat.cut = Some(Cut::AtSecondReport.command());
        let fenced = restart_tests::fences(&scene.store);
        let refused = restart_tests::restart_of(shard(), holder_of(c_host()))
            .run(&mut scene.client(), &stored_c(), &mut seat)
            .expect_err("C's restart is cut");
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (
                restart::Check::SecondReport(Failed(None)),
                None,
                Some(under_c)
            )
        );
        assert_eq!(shard_now(&scene.store), record_under(under_c, None));
        assert_eq!(restart_tests::fences(&scene.store), fenced);
        scene.trace.take();
        return;
    }
    let restarted = restart_tests::restart_of(shard(), holder_of(c_host()))
        .run(&mut scene.client(), &stored_c(), &mut seat)
        .unwrap_or_else(|refused| panic!("C's restart refused {refused:?}"));
    let lineage = held.holder != c;
    assert_eq!(restarted.session().target(), under_c);
    assert_eq!(restarted.lineage(), lineage);
    assert_eq!(
        seat.card.log,
        ["start", "ready", "host", "report", "preempt", "report"]
    );
    assert_eq!(seat.preempted, [held.holder.key][..usize::from(lineage)]);
    assert_eq!(shard_now(&scene.store), record_under(under_c, None));
    assert_eq!(standing(&scene.table()), (2, vec![c], vec![]));
    let fenced = restart_tests::fences(&scene.store);
    assert!(
        fenced
            .iter()
            .all(|fence| *fence == restarted.session().get())
    );
    let part = scene.trace.take();
    let preempt = sent(&part, "preempt");
    assert_eq!(preempt.len(), 1);
    assert!(written(&part, under_c) < preempt[0]);
    if lineage {
        assert_eq!(part[preempt[0] - 1], Request::Read(Key::Shard(shard())));
    }
}

/// The later tenure that runs while C sleeps. Its name is the row's in each assertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tenure {
    /// D's: its takeover cut at its first Report, its restart cut at the row's command, its second restart whole.
    FreshHost(Cut),
    /// D's, begun and no more: its takeover commits and is cut at its first Report.
    CutTakeover,
    /// D's, by its takeover run whole, or, where `bumped` names a sleep of that takeover, by D's own restart there.
    WholeTakeover { bumped: Option<Sleep> },
    /// C's own at a later `E` ([`own_restart`]), whole or cut ahead of its fence.
    OwnRestart { cut: bool },
}

const FRESH_HOST: [Tenure; 2] = [
    Tenure::FreshHost(Cut::AtSecondReport),
    Tenure::FreshHost(Cut::AtLineagePreempt),
];

impl Tenure {
    /// Runs the tenure over `scene`, where `held` stands at its start.
    fn run(self, scene: &Scene, held: &Held) {
        if let Self::OwnRestart { cut } = self {
            return own_restart(scene, held, cut);
        }
        let (local, d) = designated(scene, held);
        if let Self::WholeTakeover { bumped } = self {
            return whole_takeover(scene, held, &local, d, bumped);
        }
        cut_takeover(scene, held, &local, d);
        if let Self::FreshHost(cut) = self {
            restarts(scene, held, &local, d, cut);
        }
    }
}

/// What ran while C slept.
struct Later {
    /// C's requests and commands ahead of its sleep.
    ahead: Vec<Request>,
    /// The state the later tenure left.
    left: State,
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

/// Runs C's takeover over the start scene behind A's mark, with `later` inside its `sleep`. `laid` puts C's
/// registration into the start scene, and `absent` ends a preempt of an absent key.
fn wake(later: Tenure, sleep: Sleep, laid: bool, absent: AbsentKey) -> Woken {
    let scene = Scene::start(laid);
    fence_owner(&scene.store);
    let mut seat = scene.seat(c_pair());
    seat.absent = absent;
    // Behind its second Report C has preempted A and holds alone. At every earlier place A holds, and C is
    // registered by the scene or by its own Register, which stands ahead of every such place but the read behind
    // Report #1.
    let held = match sleep {
        Sleep::BehindReport(2) => Held {
            holder: c_pair(),
            others: Vec::new(),
        },
        place => Held {
            holder: owner_pair(),
            others: [c_pair()][..usize::from(laid || place != Sleep::BehindReport(1))].to_vec(),
        },
    };
    let ran = Rc::new(RefCell::new(None));
    let (during, slot) = (scene.clone(), ran.clone());
    let step: Step = Box::new(move || {
        let ahead = during.trace.take();
        later.run(&during, &held);
        let left = during.state();
        *slot.borrow_mut() = Some(Later { ahead, left });
    });
    let armed = Rc::new(Cell::new(false));
    let mut store = Waking {
        inner: scene.trace.clone(),
        armed: armed.clone(),
        later: None,
    };
    match sleep {
        Sleep::BehindReport(at) => {
            seat.reread = Some((at, armed));
            store.later = Some(step);
        }
        place => seat.sleep = Some((place, step)),
    }
    let mut client = Client::open(store, MemLog::default()).unwrap();
    let run = takeover_of(&scene.store, c_host()).run(&mut client, &stored_c(), &mut seat);
    let refused = run
        .err()
        .unwrap_or_else(|| panic!("{later:?}: C got a capability"));
    let later = ran
        .take()
        .unwrap_or_else(|| panic!("{later:?}: C refused {refused:?} ahead of its sleep"));
    Woken {
        refused,
        log: seat.card.log,
        preempted: seat.preempted,
        later,
        behind: scene.trace.take(),
        now: scene.state(),
    }
}

impl Woken {
    /// C's takeover refused `check` with its own tenure as the recovery hint, and the shard record, the volume
    /// record, the controller's table, the fences of the coverage pages and the count of the shared store's write
    /// requests stand as the later tenure left them. Ahead of its sleep C wrote the shard record once, for its own
    /// tenure, ahead of its first device command.
    fn changed_nothing(&self, check: Check, row: &str) {
        let under_c = tenure(c_host(), 5);
        let recovery = Some(under_c);
        assert_eq!(self.refused, Refused { check, recovery }, "{row}");
        assert_eq!(self.now, self.later.left, "{row}");
        let ahead = &self.later.ahead;
        let first = ahead
            .iter()
            .position(|sent| matches!(sent, Request::Device(_)));
        assert!(Some(written(ahead, under_c)) < first, "{row}");
    }

    /// C refused `Superseded` at a read of the shard record, the one request it sent behind its wake.
    fn stopped_superseded(&self, row: &str) {
        self.changed_nothing(Check::Superseded, row);
        assert_eq!(self.behind, [Request::Read(Key::Shard(shard()))], "{row}");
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

    /// The late preempt ended with success: behind its wake C sent the preempt, its second Report and the read of
    /// the volume record behind that Report, and nothing else, and it refused at that read, which shows C's own
    /// entry ended.
    fn ended_with_success(&self, row: &str) {
        self.preempted_late(row);
        self.changed_nothing(Check::Local(Local::Ended), row);
        assert_eq!(
            self.behind,
            [
                Request::Device("preempt"),
                Request::Device("report"),
                Request::Read(Key::Volume(volume_id()))
            ],
            "{row}"
        );
    }
}

/// C sleeps behind its Register. Its read of the shard record behind its wake names D's tenure, by D's restarts or
/// by D's whole takeover, or C's own at a later `E`, so C refuses `Superseded` and sends no preempt. In the last
/// two rows D's takeover, over the holder it inherits, is itself superseded by D's own restart and refuses the same
/// way with D's tenure as the hint: asleep behind its own Register it sends no preempt, and asleep ahead of its
/// last read, behind a restart that is cut ahead of its fence, it fences no page.
#[test]
fn a_takeover_that_wakes_behind_its_register_refuses_superseded_and_sends_no_preempt() {
    let bumped = [Sleep::BehindRegister, Sleep::BehindReport(2)].map(Some);
    let rows = [None].into_iter().chain(bumped);
    let rows = rows.map(|bumped| Tenure::WholeTakeover { bumped });
    let rows = [Tenure::OwnRestart { cut: false }].into_iter().chain(rows);
    for later in FRESH_HOST.into_iter().chain(rows) {
        let row = format!("{later:?}");
        let woken = wake(later, Sleep::BehindRegister, false, AbsentKey::Success);
        woken.stopped_superseded(&row);
        assert!(woken.preempted.is_empty(), "{row}");
        assert_eq!(
            woken.later.ahead.last(),
            Some(&Request::Device("register")),
            "{row}"
        );
        assert_eq!(
            woken.log,
            ["start", "ready", "host", "report", "register"],
            "{row}"
        );
    }
}

/// C's registration stands in the start scene, laid by hand, so its takeover sends no Register, and C sleeps behind
/// the read of the volume record that follows Report #1. Its read of the shard record behind its wake names D's
/// tenure, or C's own at a later `E`, and C uses what it read: it refuses `Superseded` and sends no preempt.
#[test]
fn a_takeover_that_report_1_lists_refuses_superseded_where_its_shard_read_names_a_later_tenure() {
    for later in FRESH_HOST
        .into_iter()
        .chain([Tenure::OwnRestart { cut: false }])
    {
        let row = format!("{later:?}");
        let woken = wake(later, Sleep::BehindReport(1), true, AbsentKey::Success);
        woken.stopped_superseded(&row);
        assert!(woken.preempted.is_empty(), "{row}");
        assert_eq!(
            woken.later.ahead.last(),
            Some(&Request::Read(Key::Volume(volume_id()))),
            "{row}"
        );
        assert_eq!(woken.log, ["start", "ready", "host", "report"], "{row}");
    }
}

/// C sleeps at its preempt, and the controller ends the late preempt of A's absent key with success.
#[test]
fn a_late_preempt_that_ends_with_success_names_the_superseded_holder_and_changes_nothing() {
    for later in FRESH_HOST {
        let row = format!("{later:?}");
        let woken = wake(later, Sleep::AtPreempt, false, AbsentKey::Success);
        woken.ended_with_success(&row);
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
    for later in FRESH_HOST {
        let row = format!("{later:?}");
        let woken = wake(later, Sleep::AtPreempt, false, AbsentKey::Conflict);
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

/// C's registration stands in the start scene, laid by hand, so its takeover sends no Register, and C sleeps at its
/// preempt. It read the shard record directly ahead of that preempt all the same, and the late preempt ends with
/// success.
#[test]
fn a_takeover_that_report_1_lists_reads_the_shard_record_directly_ahead_of_its_late_preempt() {
    for later in FRESH_HOST {
        let row = format!("{later:?}");
        let woken = wake(later, Sleep::AtPreempt, true, AbsentKey::Success);
        woken.ended_with_success(&row);
        assert_eq!(
            woken.log,
            ["start", "ready", "host", "report", "preempt", "report"],
            "{row}"
        );
    }
}

/// C preempts A in time, holds, reads its good volume record behind its second Report and sleeps ahead of its last
/// read of the shard record. Behind its wake that read names D's tenure, by D's takeover cut at its first Report or
/// by D's restarts, or C's own at a later `E`, so C refuses `Superseded` with its own tenure as the hint and fences
/// no coverage page. The read holds a tenure that committed ahead of it and none that commits behind it. Behind C's
/// own restart and behind D's whole restart the pages carry the later session's fence, which would refuse C's
/// fencing too: the answer the case reads is the guard's `Superseded`, which stands ahead of the fencing, and not
/// the fence's `Coverage`. Behind C's own restart cut ahead of its fence no page's fence stands behind the guard,
/// and the last three rows play it where C sent its Register and where Report #1 listed C already, so that the read
/// is made on both roads.
#[test]
fn a_takeover_that_wakes_ahead_of_its_last_shard_read_refuses_superseded_and_fences_no_page() {
    let own = |cut| Tenure::OwnRestart { cut };
    let rows = [Tenure::CutTakeover, own(false)].into_iter();
    let registered = rows.chain(FRESH_HOST).chain([own(true)]);
    let listed = [Tenure::CutTakeover, own(true)].map(|later| (later, true));
    for (later, laid) in registered.map(|later| (later, false)).chain(listed) {
        let row = format!("{later:?}, laid {laid}");
        let woken = wake(later, Sleep::BehindReport(2), laid, AbsentKey::Success);
        woken.stopped_superseded(&row);
        assert_eq!(woken.preempted, [owner_pair().key], "{row}");
        assert_eq!(
            woken.later.ahead.last(),
            Some(&Request::Read(Key::Volume(volume_id()))),
            "{row}"
        );
        let register = (!laid).then_some("register");
        let log = ["start", "ready", "host", "report"].into_iter();
        let log: Vec<_> = log.chain(register).chain(["preempt", "report"]).collect();
        assert_eq!(woken.log, log, "{row}");
    }
}
