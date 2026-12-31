use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};

use super::*;
use crate::failover::identity::Split;
use crate::failover::report::Ended;
use crate::host::link::Incarnation;
use crate::host::owner_body::{self, Entry, Held, Kept, Step, Tenure};
use crate::host::owners::{Pulse, Start};
use crate::host::several::{Custody, Ground as Contained};
use crate::native::Watchdog;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{BufferArena, Storage};

const GROUND: Contained = Contained::Iommu;

const LANDED: u64 = 8;
const OPENED: u64 = 100;
const TENURE_UNITS: u64 = 1000;
const BESIDE: u64 = 32;

fn byte(unit: u64) -> u8 {
    (unit % 199) as u8 + 1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Plan(u64),
    Panic(u64),
    FailedFill,
}

type Lease<'l> = SpdkDisk<'l, Scripted, Lent>;

fn status(done: &Completion) -> u16 {
    match done.status {
        crate::storage::DeviceStatus::Nvme(raw) => raw,
        other => panic!("the driver reports NVMe status words: {other:?}"),
    }
}

fn picks(disk: &mut Lease<'_>, want: usize, tries: usize) -> Vec<(u64, u16)> {
    let mut got = Vec::new();
    for _ in 0..tries {
        if got.len() >= want {
            break;
        }
        let room = want - got.len();
        let mut out: Vec<Completion> = Vec::with_capacity(room);
        disk.pick_completions(&mut CompletionSink::new(&mut out, room));
        got.extend(out.iter().map(|done| (done.token.raw(), status(done))));
    }
    got
}

fn page(pages: &mut [u8], token: u64) -> &mut [u8] {
    &mut pages[token as usize * PAGE..][..PAGE]
}

struct Rig {
    at: String,
    setup: crate::bind::authority_tests::Setup,
    dir: std::path::PathBuf,
    drive: RefCell<Lender>,
    load: RefCell<Load>,
    now: Cell<u64>,
    how: Cell<How>,
    landed: RefCell<Vec<u64>>,
    beside: RefCell<VecDeque<u64>>,
    read: Cell<(usize, usize)>,
    proofs: RefCell<Option<Sender<DeviceStopped>>>,
    waits: Cell<u32>,
    pending: Cell<u32>,
    ends: RefCell<Vec<owner_body::End>>,
    refused: RefCell<Vec<Step>>,
}

// SAFETY: Each case confines all access to `Rig`, including calls to `body`, to the thread that constructed it.
unsafe impl Sync for Rig {}

impl Drop for Rig {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.dir);
    }
}

impl Rig {
    fn new(case: &str) -> Self {
        let mut drive = local_drive(case);
        let load = Load::start(&mut drive);
        let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "drive-body", 0o700);
        let mut made = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
        made.create(dir.join("owner.0"))
            .expect("the owner's state directory");
        Self {
            at: case.to_owned(),
            setup: crate::bind::authority_tests::Setup::new(),
            dir,
            drive: RefCell::new(drive),
            load: RefCell::new(load),
            now: Cell::new(0),
            how: Cell::new(How::Plan(0)),
            landed: RefCell::default(),
            beside: RefCell::default(),
            read: Cell::new((0, 0)),
            proofs: RefCell::new(None),
            waits: Cell::new(0),
            pending: Cell::new(0),
            ends: RefCell::default(),
            refused: RefCell::default(),
        }
    }

    fn holder(&self) -> (Turn, Vec<usize>) {
        self.now.set(self.now.get() + 1);
        polled_by(|| self.drive.borrow_mut().turn(self.now.get()))
    }

    fn beside(&self) {
        let mut load = self.load.borrow_mut();
        load.turn(&self.at);
        let unit = BESIDE + self.beside.borrow().len() as u64;
        page(&mut load.owner.pages, BESIDE).fill(byte(unit));
        let taken = load.owner.submit(true, BESIDE, unit);
        assert_eq!(taken, Ok(()), "{}: the neighbour's fill is taken", self.at);
        let landed = load.owner.pick(1);
        assert_eq!(
            landed,
            [(BESIDE, 0)],
            "{}: the neighbour's fill lands",
            self.at
        );
        self.beside.borrow_mut().push_back(unit);
    }

    fn neighbour_reads_its_fills(&self) -> usize {
        let mut load = self.load.borrow_mut();
        let units: Vec<u64> = self.beside.borrow().iter().copied().collect();
        for &unit in &units {
            page(&mut load.owner.pages, BESIDE).fill(UNREAD);
            assert_eq!(load.owner.submit(false, BESIDE, unit), Ok(()));
            assert_eq!(load.owner.pick(1), [(BESIDE, 0)]);
            let read = page(&mut load.owner.pages, BESIDE);
            assert!(
                read.iter().all(|&got| got == byte(unit)),
                "{}: unit {unit} of the neighbour reads the fill that landed",
                self.at
            );
        }
        units.len()
    }

    fn run(
        &self,
        number: u64,
        entry: Option<Entry>,
        how: How,
    ) -> crate::host::owners::Ending<Entry> {
        self.how.set(how);
        let seat = self.drive.borrow_mut().lend(0).expect("the range is free");
        let (send, proof) = mpsc::channel();
        *self.proofs.borrow_mut() = Some(send);
        let (stop, pulse) = (AtomicBool::new(false), Pulse::default());
        let start = Start {
            owner: 0,
            incarnation: Incarnation::new(number).unwrap(),
            ended: None,
            unsettled: false,
            seat,
            entry,
            stop: &stop,
            pulse: &pulse,
            proof,
        };
        let ending = owner_body::body(self, start, &|| false);
        if how == How::FailedFill {
            return ending;
        }
        let (turned, polled) = self.holder();
        let phase = self.drive.borrow().shared.phase(0);
        assert_eq!(
            (turned, polled, phase),
            (Turn::Lending, vec![], SeatPhase::Free),
            "{} {how:?}: the range is free in the holder's first turn behind the body's return",
            self.at
        );
        assert_eq!(held_by_device(PAIRS_OF_RANGE_0), 0, "{} {how:?}", self.at);
        assert_eq!(controller_calls(), 0, "{} {how:?}: {:?}", self.at, calls());
        ending
    }

    fn serve(&self, number: u64, disk: &mut Lease<'_>, pages: &mut [u8], open: u64) -> Vec<u64> {
        let at = &self.at;
        let landed = self.landed.borrow().clone();
        for (token, &unit) in landed.iter().enumerate() {
            page(pages, token as u64).fill(UNREAD);
            assert_eq!(submit(disk, pages, false, token as u64, unit), Ok(()));
        }
        let back = picks(disk, landed.len(), 8);
        assert_eq!(
            back.len(),
            landed.len(),
            "{at}: tenure {number} reads each landed fill back"
        );
        for (token, &unit) in landed.iter().enumerate() {
            let read = page(pages, token as u64);
            assert!(
                back.contains(&(token as u64, 0)) && read.iter().all(|&got| got == byte(unit)),
                "{at}: tenure {number} opens with unit {unit} as an earlier tenure's fill left it"
            );
        }
        let first = number * TENURE_UNITS;
        for token in 0..LANDED {
            page(pages, token).fill(byte(first + token));
            assert_eq!(submit(disk, pages, true, token, first + token), Ok(()));
        }
        let acknowledged = picks(disk, LANDED as usize, 8);
        let whole = (0..LANDED).all(|token| acknowledged.contains(&(token, 0)));
        assert!(
            whole,
            "{at}: tenure {number} lands its fills: {acknowledged:?}"
        );
        (self.landed.borrow_mut()).extend((0..LANDED).map(|token| first + token));
        let earlier = self.landed.borrow().clone();
        for token in 0..open {
            let (write, unit) = match token % 2 {
                0 => (true, first + OPENED + token),
                _ => (false, earlier[token as usize % earlier.len()]),
            };
            page(pages, token).fill(if write { byte(unit) } else { UNREAD });
            assert_eq!(submit(disk, pages, write, token, unit), Ok(()));
        }
        assert!(unanswered(|| picks(disk, open as usize, 1)).is_empty());
        assert_eq!(
            (disk.witness().accepted, held_by_device(PAIRS_OF_RANGE_0)),
            (open as usize, open as usize),
            "{at}: premise: {open} fills and hits of tenure {number} are open at the device"
        );
        self.beside();
        let (read, hits) = self.read.get();
        self.read.set((read + landed.len(), hits));
        earlier
    }

    fn stopped<'l>(
        &self,
        (number, earlier): (u64, &[u64]),
        mut disk: Lease<'l>,
        pages: &mut [u8],
        open: u64,
    ) -> Tenure<(), Lease<'l>> {
        let at = &self.at;
        let early = picks(&mut disk, open.div_ceil(2) as usize, 1);
        assert!(
            early.iter().all(|&(_, raw)| raw == 0) && (open == 0 || !early.is_empty()),
            "{at}: the commands that ended ahead of the stop are picked: {early:?}"
        );
        let first = number * TENURE_UNITS;
        for &(token, _) in &early {
            match token % 2 {
                0 => self.landed.borrow_mut().push(first + OPENED + token),
                _ => {
                    let unit = earlier[token as usize % earlier.len()];
                    let hit = page(pages, token).iter().all(|&got| got == byte(unit));
                    assert!(hit, "{at}: the hit of unit {unit} carries its fill");
                    let (read, hits) = self.read.get();
                    self.read.set((read, hits + 1));
                }
            }
        }
        let proof = (1..).find_map(|call| {
            let (status, polled) = polled_by(|| match call {
                1 if open > 1 => unanswered(|| disk.quiesce()),
                _ => disk.quiesce(),
            });
            assert!(
                only(&polled, PAIRS_OF_RANGE_0),
                "{at}: the stop polls the pairs of the ending range alone: {polled:?}"
            );
            let (turned, polled) = self.holder();
            assert_eq!(
                (turned, polled),
                (Turn::Lending, vec![]),
                "{at}: the holder polls no pair of a range that stops"
            );
            self.beside();
            assert!(call < 8, "{at}: the stop ends once the device answered");
            match status {
                QuiesceStatus::Stopped => Some(disk.stop_proof()),
                QuiesceStatus::Pending => {
                    self.pending.set(self.pending.get() + 1);
                    None
                }
                other => panic!("{at}: call {call} of the stop reads {other:?}"),
            }
        });
        Tenure {
            label: Some(Ended::Stopped),
            planned: true,
            done: false,
            unpublished: None,
            client: Some(()),
            returned: Some(disk),
            proof: proof.flatten(),
            stuck: Vec::new(),
            cause: None,
        }
    }

    fn failed<'l>(&self, mut disk: Lease<'l>, pages: &mut [u8]) -> Tenure<(), Lease<'l>> {
        let at = &self.at;
        let unit = self.landed.borrow()[0];
        SCRIPT.with_borrow_mut(|script| script.status.push_back(WRITE_FAULT));
        page(pages, 0).fill(0x5a);
        assert_eq!(submit(&mut disk, pages, true, 0, unit + OPENED), Ok(()));
        let refused = picks(&mut disk, 1, 8);
        assert_eq!(
            refused,
            [(0, WRITE_FAULT)],
            "{at}: the fill's status passes through"
        );
        page(pages, 1).fill(UNREAD);
        assert_eq!(submit(&mut disk, pages, false, 1, unit), Ok(()));
        let hit = picks(&mut disk, 1, 8) == [(1, 0)]
            && page(pages, 1).iter().all(|&got| got == byte(unit));
        assert!(hit, "{at}: the range serves on behind its failed fill");
        assert_eq!(self.holder().0, Turn::Lending, "{at}");
        assert_eq!(disk.quiesce(), QuiesceStatus::Failed(None), "{at}");
        assert!(
            disk.stop_proof().is_none(),
            "{at}: a failed write gives no proof"
        );
        assert_eq!(
            self.holder().0,
            Turn::Closing,
            "{at}: the drive closes for both owners"
        );
        let closed = self.drive.borrow_mut().lend(0).err();
        assert_eq!(closed, Some(LendRefusal::Closed), "{at}");
        self.load.borrow_mut().turn(at);
        assert_eq!(
            controller_calls(),
            0,
            "{at}: no disable ahead of the last seat: {:?}",
            calls()
        );
        {
            let mut load = self.load.borrow_mut();
            assert_eq!(load.owner.disk.quiesce(), QuiesceStatus::Stopped, "{at}");
            let proof = load.owner.disk.stop_proof();
            let proof = proof.expect("the neighbour drained its own pairs");
            load.owner.registration.device_stopped(proof).unwrap();
        }
        let stopped = (1..8).any(|_| self.holder().0 == Turn::Stopped);
        assert!(
            stopped,
            "{at}: the one disable is proven within eight turns"
        );
        assert_eq!(disk.quiesce(), QuiesceStatus::Stopped, "{at}");
        Tenure {
            label: Some(Ended::Fault),
            planned: false,
            done: false,
            unpublished: None,
            client: Some(()),
            proof: disk.stop_proof(),
            returned: Some(disk),
            stuck: Vec::new(),
            cause: None,
        }
    }

    fn drained_behind_the_unwind(&self) {
        let at = &self.at;
        let phase = |rig: &Self| rig.drive.borrow().shared.phase(0);
        assert_eq!(
            phase(self),
            SeatPhase::Ended,
            "{at}: the unwind dropped the driver"
        );
        self.beside();
        self.now.set(self.now.get() + 1);
        let (turned, polled) =
            polled_by(|| unanswered(|| self.drive.borrow_mut().turn(self.now.get())));
        assert_eq!(turned, Turn::Lending, "{at}");
        assert!(
            !polled.is_empty() && only(&polled, PAIRS_OF_RANGE_0),
            "{at}: the holder polls the pairs of the ended range alone: {polled:?}"
        );
        let refused = self.drive.borrow_mut().lend(0).err();
        assert_eq!(
            refused,
            Some(LendRefusal::Taken),
            "{at}: no pair is lent with a command open"
        );
        let early = self.drive.borrow_mut().ended_proof(0);
        assert!(early.is_none(), "{at}: no proof with a command open");
        for turn in 1.. {
            if phase(self) == SeatPhase::Free {
                break;
            }
            let (turned, polled) = self.holder();
            assert_eq!(turned, Turn::Lending, "{at}: turn {turn}");
            assert!(only(&polled, PAIRS_OF_RANGE_0), "{at}: {polled:?}");
            self.beside();
            assert!(turn < 8, "{at}: the drain ends once the device answered");
        }
        let proof = self.drive.borrow_mut().ended_proof(0);
        let proof = proof.expect("the holder's drain proves the ended tenure's stop");
        let proofs = self.proofs.borrow();
        let sent = proofs.as_ref().expect("a start").send(proof);
        assert!(sent.is_ok(), "{at}: the body waits for the holder's proof");
    }
}

impl owner_body::Owner for Rig {
    type Platform = TestPlatform;
    type Seat = Seat<Scripted>;
    type Place = ();
    type Env = Environment;
    type Client = ();
    type Returned<'l>
        = Lease<'l>
    where
        Self: 'l;
    type Serial<'g>
        = ()
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, _: usize, kept: Kept) -> Result<(), String> {
        assert!(
            kept.is_none(),
            "{}: each end of the range kept nothing",
            self.at
        );
        Ok(())
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        let state = self.dir.join(format!("owner.{owner}"));
        OwnerLock::acquire(&state).map_err(|error| error.to_string())
    }

    fn storage(&self, _: usize) -> Result<Storage<TestPlatform>, String> {
        Ok(crate::storage::warm_sim::storage(1))
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn arena(&self, _: usize) -> Result<BufferArena<TestPlatform>, String> {
        Ok(registration_tests::new_arena())
    }

    fn serial(&self) {}

    fn register<'a>(
        &self,
        _: usize,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(registration_tests::ready(env, arena))
    }

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> Tenure<(), Lease<'l>> {
        let sample = crate::failover::assignment_tests::record();
        let binding = Binding {
            volume: NAMES[held.owner].to_owned(),
            ..sample.binding().clone()
        };
        let record = LocalRecord::fresh(binding, sample.pair().key, || Some([7; 16])).unwrap();
        let places = (self.setup.host(), held.lock);
        let lent =
            SpdkDisk::<'_, Scripted, Lent>::lent(held.seat, places, held.registration, record);
        let mut disk = lent.expect("the range's record is this instance's");
        let facts = disk.facts.clone();
        disk.set_facts_as(DeviceKind::Nvme, facts);
        let pages: &'static mut [u8] = Box::leak(vec![0; TABLE as usize * PAGE].into_boxed_slice());
        let base = pages.as_mut_ptr().addr();
        disk.registered = Some((base, usize::MAX - base));
        disk.medium_withheld = false;
        let number = held.incarnation.get();
        match self.how.get() {
            How::Plan(open) => {
                let earlier = self.serve(number, &mut disk, pages, open);
                held.stop.store(true, Ordering::Release);
                self.stopped((number, &earlier), disk, pages, open)
            }
            How::FailedFill => {
                self.serve(number, &mut disk, pages, 0);
                self.failed(disk, pages)
            }
            How::Panic(open) => {
                self.serve(number, &mut disk, pages, open);
                SCRIPT.with_borrow_mut(|script| script.poll_unwinds = true);
                let picked = picks(&mut disk, 1, 1);
                unreachable!("the poll unwinds out of the owner's turn: {picked:?}")
            }
        }
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        Ok(registration_tests::watchdog())
    }

    fn patience(&self) -> Duration {
        self.waits.set(self.waits.get() + 1);
        self.drained_behind_the_unwind();
        Duration::from_secs(1)
    }

    fn room(&self, _: &mut (), _: Kept) -> bool {
        true
    }

    fn refused(&self, _: usize, step: Step, _: String) {
        self.refused.borrow_mut().push(step);
    }

    fn ended(&self, _: usize, end: owner_body::End) {
        self.ends.borrow_mut().push(end);
    }
}

#[test]
fn under_its_body_an_owner_stops_by_plan_and_ends_by_a_panic_with_fills_and_hits_open_and_its_neighbour_loses_none()
 {
    let rig = Rig::new("body-ends");
    let tenures = [
        (1, How::Plan(96)),
        (2, How::Panic(32)),
        (3, How::Plan(1)),
        (4, How::Plan(0)),
    ];
    let mut entry = None;
    for (number, how) in tenures {
        let ending = rig.run(number, entry, how);
        let end = rig
            .ends
            .borrow_mut()
            .pop()
            .expect("the body tells each end");
        assert!(
            end.kept.is_none() && end.undo.is_none() && !end.unproven,
            "{how:?}: the end undoes its registration on the range's proof and keeps nothing: {end:?}"
        );
        let struck = matches!(how, How::Panic(_));
        assert_eq!(
            (end.unwound, end.note.is_some()),
            (struck, struck),
            "{how:?}: {end:?}"
        );
        let label = if struck { Ended::Rerun } else { Ended::Stopped };
        assert_eq!(
            (ending.label, ending.planned, ending.entry, ending.last),
            (Some(label), !struck, Some(Entry::default()), false),
            "{how:?}"
        );
        if number == 1 {
            assert!(
                rig.pending.get() > 0,
                "premise: the first stop found commands that its pick had left open"
            );
        }
        entry = ending.entry;
    }
    assert_eq!(
        rig.waits.get(),
        1,
        "the body waits for the holder's proof behind the unwound tenure alone"
    );
    assert!(
        rig.refused.borrow().is_empty(),
        "{:?}",
        rig.refused.borrow()
    );
    let (read, hits) = rig.read.get();
    let landed = rig.landed.borrow().len();
    assert!(
        landed > 3 * LANDED as usize && read >= 3 * landed - 6 * LANDED as usize - 2 && hits > 0,
        "each later tenure read back the fills that landed ahead of it: {landed} landed, {read} read, {hits} hits"
    );
    let fills = rig.neighbour_reads_its_fills();
    let load = rig.load.borrow();
    assert!(
        fills >= 8 && load.hits == load.sent && load.hits >= 8 * NEIGHBOUR_BURST,
        "the neighbour lost no hit and no landed fill: {} of {} hits, {fills} fills",
        load.hits,
        load.sent
    );
}

thread_local! {
    static LIFE: RefCell<Option<Arc<()>>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct Lives([Arc<()>; 2]);

impl Lives {
    /// The calling thread counts as one of `owner` until the thread ends.
    fn enter(&self, owner: usize) {
        LIFE.set(Some(Arc::clone(&self.0[owner])));
    }

    fn live(&self, owner: usize) -> bool {
        Arc::strong_count(&self.0[owner]) > 1
    }
}

struct Quiet {
    dir: std::path::PathBuf,
    asks: bool,
    leaks: bool,
    unwinds: bool,
    falls: bool,
    deaf: bool,
    unmapped: bool,
    bare: bool,
    released: AtomicBool,
    places: [AtomicU64; 2],
    began: [AtomicU64; 2],
    lives: Lives,
    ends: std::sync::Mutex<Vec<(usize, bool)>>,
    said: std::sync::Mutex<Vec<String>>,
}

impl Quiet {
    fn new(asks: bool, leaks: bool) -> Self {
        let dir =
            crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "drive-several", 0o700);
        for owner in 0..2 {
            let mut made = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
            made.create(dir.join(format!("owner.{owner}")))
                .expect("the owner's state directory");
        }
        Self {
            dir,
            asks,
            leaks,
            unwinds: false,
            falls: false,
            deaf: false,
            unmapped: false,
            bare: false,
            released: AtomicBool::new(false),
            places: [AtomicU64::new(0), AtomicU64::new(0)],
            began: [AtomicU64::new(0), AtomicU64::new(0)],
            lives: Lives::default(),
            ends: std::sync::Mutex::default(),
            said: std::sync::Mutex::default(),
        }
    }
    fn unwinding(mut self) -> Self {
        self.unwinds = true;
        self
    }

    fn falling(mut self) -> Self {
        self.falls = true;
        self
    }

    fn deaf(mut self) -> Self {
        self.deaf = true;
        self
    }

    fn unmapped(mut self) -> Self {
        self.unmapped = true;
        self
    }

    fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    fn works(&self, asked: bool) -> bool {
        let ends = |owner: usize| !(self.deaf && owner == 1) && self.lives.live(owner);
        self.begun().contains(&0) || (asked && [0, 1].into_iter().any(ends))
    }

    fn begun(&self) -> [u64; 2] {
        [0, 1].map(|owner| self.began[owner].load(Ordering::Acquire))
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.dir);
    }
}

impl owner_body::Owner for Quiet {
    type Platform = TestPlatform;
    type Seat = Seat<Scripted>;
    type Place = ();
    type Env = Environment;
    type Client = ();
    type Returned<'l>
        = ()
    where
        Self: 'l;
    type Serial<'g>
        = ()
    where
        Self: 'g;
    type Refusal = String;

    fn place(&self, owner: usize, _: Kept) -> Result<(), String> {
        let earlier = self.places[owner].fetch_add(1, Ordering::AcqRel);
        assert!(
            !(self.falls && owner == 0),
            "planted in the first part of owner 0's first start"
        );
        let planted = self.unwinds && owner == 1 && earlier == 1;
        assert!(
            !planted,
            "planted in the first part of owner 1's second start"
        );
        Ok(())
    }

    fn lock(&self, owner: usize) -> Result<OwnerLock, String> {
        let state = self.dir.join(format!("owner.{owner}"));
        OwnerLock::acquire(&state).map_err(|error| error.to_string())
    }

    fn storage(&self, _: usize) -> Result<Storage<TestPlatform>, String> {
        Ok(crate::storage::warm_sim::storage(1))
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn arena(&self, owner: usize) -> Result<BufferArena<TestPlatform>, String> {
        while self.unmapped && owner == 0 && !self.released.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        Ok(registration_tests::new_arena())
    }

    fn serial(&self) {}

    fn port_stopped(&self, _: usize) -> bool {
        !self.bare
    }

    fn register<'a>(
        &self,
        _: usize,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(registration_tests::ready(env, arena))
    }

    fn tenure<'l>(&self, held: Held<'l, '_, '_, Self>) -> Tenure<(), ()> {
        self.lives.enter(held.owner);
        let earlier = self.began[held.owner].fetch_add(1, Ordering::AcqRel);
        let asked = self.asks && held.owner == 1 && earlier == 0;
        while self.deaf && held.owner == 1 && !self.released.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        if self.leaks && asked {
            std::mem::forget(held.registration.device_attached());
        }
        let mut requested = false;
        while !held.stop.load(Ordering::Acquire) && !requested {
            requested = asked && self.began[0].load(Ordering::Acquire) > 0;
            std::thread::yield_now();
        }
        drop(held.seat);
        Tenure {
            label: Some(if requested {
                Ended::Rerun
            } else {
                Ended::Stopped
            }),
            planned: true,
            done: false,
            unpublished: None,
            client: None,
            returned: None,
            proof: None,
            stuck: Vec::new(),
            cause: None,
        }
    }

    fn watchdog(&self) -> Result<Watchdog, String> {
        Ok(registration_tests::watchdog())
    }

    fn patience(&self) -> Duration {
        Duration::from_millis(50)
    }

    fn room(&self, _: &mut (), _: Kept) -> bool {
        true
    }

    fn refused(&self, owner: usize, step: Step, refusal: String) {
        panic!("owner {owner} is refused at {step:?}: {refusal}");
    }

    fn ended(&self, owner: usize, end: owner_body::End) {
        let whole = end.kept.is_none() && end.undo.is_none() && !end.unproven && !end.unwound;
        self.ends.lock().unwrap().push((owner, whole));
    }
}

fn leased_drive(case: &str) -> (Lender, ArenaRegistration<'static>) {
    let (drive, registration, _) = leased_entry_drive(case);
    (drive, registration)
}

fn leased_entry_drive(case: &str) -> (Lender, ArenaRegistration<'static>, NvmeBinding) {
    let (mut disk, entry) = held(case, 4);
    let env = Box::leak(Box::new(Environment::detached()));
    let arena = &*Box::leak(Box::new(registration_tests::new_arena()));
    let mut registration = registration_tests::ready(env, arena);
    disk.lease = Some(registration.device_attached());
    (disk.registration, disk.ready) = (registration.id(), registration.readiness());
    rooted(FORMAT, Slot::A);
    rooted(FORMAT, Slot::B);
    let head = HeadRead {
        registration: &registration,
        buffer: arena.acquire(PoolKind::ReadResponse).unwrap(),
        units: PREFIX,
        bound: Duration::from_secs(5),
    };
    let drive = Drive::over(disk, CONFIG, &entry, 2, head);
    let drive = drive.map_err(|(refusal, _)| refusal).unwrap();
    SCRIPT.with_borrow_mut(|script| {
        script.medium = false;
        script.media.clear();
    });
    (sectored(drive), registration, entry)
}

struct Losing<'c>(Lender, &'c AtomicBool);

impl crate::host::owners::Holding for Losing<'_> {
    type Seat = Seat<Scripted>;

    fn lend(&mut self, range: usize) -> Option<Seat<Scripted>> {
        self.0.lend(range).ok()
    }

    fn waits(&self, range: usize) -> bool {
        self.0.waits(range)
    }

    fn turn(&mut self, now_us: u64) -> Turn {
        if self.1.load(Ordering::Acquire) {
            self.0.shared.lost.store(true, Ordering::Release);
        }
        self.0.turn(now_us)
    }

    fn turn_beside(&mut self, now_us: u64) -> Turn {
        self.0.turn_beside(now_us)
    }

    fn close(&mut self, now_us: u64) {
        self.0.close(now_us);
    }

    fn ended_proof(&mut self, range: usize) -> Option<DeviceStopped> {
        self.0.ended_proof(range)
    }
}

/// The bound of a wait for an owner's line, in the host's time.
const SAID: Duration = Duration::from_secs(5);

/// `since` carries the wait's start across polls; the first empty poll sets it if absent. An empty poll sleeps
/// 50 microseconds and returns `None` while less than [`SAID`] has elapsed since that start, and panics
/// otherwise.
fn said_within(quiet: &Quiet, since: &mut Option<std::time::Instant>) -> Option<Vec<String>> {
    let said = quiet.said.lock().unwrap().clone();
    if !said.is_empty() {
        return Some(said);
    }
    let waited = since.get_or_insert_with(std::time::Instant::now).elapsed();
    assert!(
        waited < SAID,
        "an owner's thread says its line within {SAID:?} of its end"
    );
    std::thread::sleep(Duration::from_micros(50));
    None
}

fn looped<H>(holder: H, quiet: &Quiet, turn: impl FnMut(&AtomicBool)) -> crate::host::owners::Ran<H>
where
    H: crate::host::owners::Holding<Seat = Seat<Scripted>>,
{
    let said = |line: String| quiet.said.lock().unwrap().push(line);
    looped_by(
        holder,
        turn,
        |asked| quiet.works(asked),
        |owners| {
            crate::host::several::bodies(owners, quiet, GROUND, &said)
                .expect("the initial time namespace is admitted")
        },
    )
}

fn looped_by<H>(
    holder: H,
    mut turn: impl FnMut(&AtomicBool),
    works: impl Fn(bool) -> bool,
    run: impl FnOnce(crate::host::owners::Owners<'_, H>) -> crate::host::owners::Ran<H>,
) -> crate::host::owners::Ran<H>
where
    H: crate::host::owners::Holding<Seat = Seat<Scripted>>,
{
    use crate::host::owners::{Owned, Owners};
    use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, Terms};

    let (clock, turns, stop) = (Cell::new(0_u64), Cell::new(0_u32), AtomicBool::new(false));
    let words = [AtomicBool::new(false), AtomicBool::new(false)];
    let cells = [0, 1].map(|_| crate::host::link::StatusCell::default());
    let ranges = [0, 1].map(|owner| Owned {
        stop: &words[owner],
        cell: &cells[owner],
    });
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42_000_000,
        start_us: 10_000_000,
        tries: PUBLISH_TRIES,
    };
    let mut now_us = || {
        let asked = stop.load(Ordering::Acquire);
        clock.set(clock.get() + if works(asked) { 1 } else { 100_000 });
        clock.get()
    };
    let mut park = || {
        turns.set(turns.get() + 1);
        assert!(turns.get() < 4_000_000, "the loop ends");
        turn(&stop);
        match stop.load(Ordering::Acquire) {
            true => std::thread::sleep(Duration::from_micros(200)),
            false => std::thread::yield_now(),
        }
    };
    run(Owners {
        holder,
        ranges: &ranges,
        policy: Policy::new(terms, None).unwrap(),
        ended: None,
        time: &crate::host::time_namespace::Source::INITIAL,
        stop: &stop,
        now_us: &mut now_us,
        park: &mut park,
    })
}

#[test]
fn a_planned_stop_of_all_behind_one_owner_s_own_end_closes_the_drive_and_hands_back_the_boot_s_mark()
 {
    use crate::host::several::{Closed, Held as Kept, close};

    for shown in [true, false] {
        let setup = crate::bind::authority_tests::Setup::new();
        let laid = setup.lock.lay_boot_mark(BOOT).unwrap();
        let (drive, registration) = leased_drive(&format!("several-stop-{shown}"));
        let quiet = Quiet::new(true, false);
        let ran = looped(drive.marked(laid), &quiet, |stop| {
            stop.store(quiet.begun() == [1, 2], Ordering::Release);
        });
        assert_eq!(
            (ran.over, &ran.held[..]),
            (crate::host::owners::Over::Requested, &[][..])
        );
        assert_eq!(
            quiet.begun(),
            [1, 2],
            "the owner that ended by its own request started again"
        );
        let mut ends = quiet.ends.lock().unwrap().clone();
        ends.sort_unstable();
        assert_eq!(ends, [(0, true), (1, true), (1, true)], "each end is whole");
        assert!(
            quiet.said.lock().unwrap().is_empty(),
            "no end asks the process to stay"
        );
        assert_eq!(count(Call::Free), 4, "the stop frees every pair");
        let stands = || {
            matches!(
                setup.lock.lay_boot_mark(BOOT),
                Err(crate::bind::BootMarkRefusal::Taken)
            )
        };
        assert!(
            stands(),
            "premise: the boot's mark stands until the detach hands it back"
        );
        let functions = || match shown {
            true => Ok(()),
            false => Err("0000:00:06.0 reads bus mastering on".to_owned()),
        };
        match close(
            ran,
            functions,
            registration,
            &registration_tests::watchdog(),
            None,
        ) {
            Closed::Released { mark, .. } if shown => {
                assert_eq!(count(Call::Detach), 1);
                let mark = mark.expect("the detach hands back the mark");
                setup.lock.lift_boot_mark(mark).unwrap();
                assert!(
                    setup.lock.lay_boot_mark(BOOT).is_ok(),
                    "the next start of the boot lays its mark"
                );
            }
            Closed::Kept {
                held: Kept::Function(named),
                ..
            } if !shown => {
                assert_eq!(named, "0000:00:06.0 reads bus mastering on");
                assert_eq!(count(Call::Detach), 0, "the drive stays attached");
                assert!(
                    stands(),
                    "the mark stands behind a function that is not shown stopped"
                );
            }
            other => panic!(
                "shown {shown}: released {}",
                matches!(other, Closed::Released { .. })
            ),
        }
    }
}

#[test]
fn a_drive_that_closes_while_an_owner_holds_the_lock_is_disabled_and_frees_its_queue_pairs_under_the_lock_alone()
 {
    use crate::host::owners::Holding;
    use crate::host::several::{PASSED_US, Serial, guarded};
    use crate::storage::Turn;

    let (mut drive, registration) = leased_drive("several-heap");
    let mut ended = super::owner(&mut drive, 0);
    stall();
    assert_eq!(ended.submit(true, 0, 0), Ok(()));
    let Owner {
        disk,
        pages: _pages,
        registration: own,
    } = ended;
    drop(disk);
    let serial = Serial::default();
    let mut holder = guarded(drive, &serial, &|_| {});
    let held = serial.hold(Some(1));
    holder.close(1);
    assert_eq!(holder.turn(1), Turn::Lending, "the turn is passed over");
    let turns: Vec<Turn> = (1..200)
        .map(|at| holder.turn(PASSED_US + at * 100_000))
        .collect();
    assert_eq!(count(Call::Disconnect), 1, "the disable began: {turns:?}");
    let proof = holder.ended_proof(0);
    let proof = proof.expect("the shown disable proves the ended owner's stop at once");
    own.device_stopped(proof).unwrap();
    assert_eq!(own.devices(), 0, "the ended owner's memory can be undone");
    assert_eq!(
        count(Call::Free),
        0,
        "the freed pairs would change the libraries' heap beside the owner that holds the lock: {turns:?}"
    );
    assert_eq!(turns.last(), Some(&Turn::Closing), "{turns:?}");
    SCRIPT.with_borrow_mut(|script| {
        script.registers.clear();
        script.registers.extend([(u32::MAX, u32::MAX); 8]);
    });
    assert_eq!(
        holder.turn(PASSED_US + 19_950_000),
        Turn::Closing,
        "a disable that was shown stays shown behind a reading of a removed controller"
    );
    drop(held);
    assert_eq!(holder.turn(PASSED_US + 20_000_000), Turn::Stopped);
    assert_eq!(
        count(Call::Free),
        4,
        "the turn under the lock frees each pair"
    );
    let mut drive = holder.into_inner();
    assert!(drive.stop_proof().is_some(), "the disable is proven");
    std::mem::forget((drive, registration));
}
#[test]
fn a_controller_s_loss_ends_every_owner_and_the_mark_is_handed_back_behind_a_proven_disable_alone()
{
    use crate::host::owners::Over;
    use crate::host::several::{Closed, Held as Kept, close};

    for proven in [true, false] {
        let setup = crate::bind::authority_tests::Setup::new();
        let laid = setup.lock.lay_boot_mark(BOOT).unwrap();
        let (drive, registration) = leased_drive(&format!("several-loss-{proven}"));
        let (quiet, lost) = (Quiet::new(false, false), AtomicBool::new(false));
        let ran = looped(Losing(drive.marked(laid), &lost), &quiet, |_| {
            if !proven {
                SCRIPT.with_borrow_mut(|script| script.registers.push_back((1, 1)));
            }
            lost.store(quiet.begun() == [1, 1], Ordering::Release);
        });
        let crate::host::owners::Ran { over, holder, held } = ran;
        let expected = if proven { Over::Closed } else { Over::Kept };
        assert_eq!((over, &held[..]), (expected, &[][..]), "proven {proven}");
        assert_eq!(
            quiet.begun(),
            [1, 1],
            "proven {proven}: a closing drive lends no range again"
        );
        let mut ends = quiet.ends.lock().unwrap().clone();
        ends.sort_unstable();
        assert_eq!(
            ends,
            [(0, true), (1, true)],
            "proven {proven}: each owner ended whole"
        );
        let ran = crate::host::owners::Ran {
            over,
            holder: holder.0,
            held,
        };
        let asked = Cell::new(false);
        let functions = || {
            asked.set(true);
            Ok(())
        };
        let closed = close(
            ran,
            functions,
            registration,
            &registration_tests::watchdog(),
            None,
        );
        assert_eq!(
            asked.get(),
            proven,
            "a kept loop asks nothing of the functions"
        );
        let stands = matches!(
            setup.lock.lay_boot_mark(BOOT),
            Err(crate::bind::BootMarkRefusal::Taken)
        );
        match (proven, closed) {
            (true, Closed::Released { mark, .. }) => {
                assert!(
                    stands && count(Call::Detach) == 1,
                    "the detach hands the mark back"
                );
                setup
                    .lock
                    .lift_boot_mark(mark.expect("the drive kept the mark"))
                    .unwrap();
            }
            (
                false,
                Closed::Kept {
                    held: Kept::Loop, ..
                },
            ) => {
                assert!(stands, "the mark of a kept drive stands");
                assert_eq!((count(Call::Free), count(Call::Detach)), (0, 0));
            }
            (_, other) => panic!(
                "proven {proven}: released {}",
                matches!(other, Closed::Released { .. })
            ),
        }
    }
}

#[test]
fn an_owner_whose_ending_is_held_starts_no_more_and_the_stop_of_all_keeps_the_drive_and_the_boot_s_mark()
 {
    use crate::host::several::{Closed, Held as Kept, close, stays, unstarted};

    let setup = crate::bind::authority_tests::Setup::new();
    let laid = setup.lock.lay_boot_mark(BOOT).unwrap();
    let (drive, registration) = leased_drive("several-held");
    let quiet = Quiet::new(true, true);
    let (mut since, mut behind) = (None, 0);
    let ran = looped(drive.marked(laid), &quiet, |stop| {
        if quiet.ends.lock().unwrap().is_empty() {
            return;
        }
        let Some(said) = said_within(&quiet, &mut since) else {
            return;
        };
        behind += 1;
        if behind == 1 {
            assert_eq!(
                said,
                [stays(1, 2, true, GROUND)],
                "the line is said at the held end, ahead of the stop of all"
            );
        }
        stop.store(behind > 200, Ordering::Release);
    });
    assert_eq!(
        (ran.over, &ran.held[..]),
        (crate::host::owners::Over::Requested, &[1][..]),
        "the loop names the owner whose registration kept a device"
    );
    assert_eq!(
        quiet.begun(),
        [1, 1],
        "the held owner starts no more in 200 turns, twenty seconds of the loop's clock"
    );
    let mut ends = quiet.ends.lock().unwrap().clone();
    ends.sort_unstable();
    assert_eq!(ends, [(0, true), (1, false)]);
    assert_eq!(
        *quiet.said.lock().unwrap(),
        [
            stays(1, 2, true, GROUND),
            unstarted(0, 1),
            crate::host::several::still(1, 2, None, GROUND)
        ],
        "the held end said its one line, the neighbour's end by the stop of all names the port, and the last line says who still holds what"
    );
    let asked = Cell::new(false);
    let functions = || {
        asked.set(true);
        Ok(())
    };
    let closed = close(
        ran,
        functions,
        registration,
        &registration_tests::watchdog(),
        None,
    );
    assert!(
        matches!(closed, Closed::Kept { held: Kept::Owners(named), custody: Custody::Parks, .. } if named == [1])
            && !asked.get(),
        "the close keeps the drive for the held owner, asks nothing of the functions and parks the process of a host with an IOMMU"
    );
    assert_eq!(
        count(Call::Detach),
        0,
        "a drive with a held owner stays attached"
    );
    assert!(
        matches!(
            setup.lock.lay_boot_mark(BOOT),
            Err(crate::bind::BootMarkRefusal::Taken)
        ),
        "the mark stands"
    );
}

#[test]
fn under_its_body_an_owner_whose_fill_failed_ends_the_drive_for_both_owners_and_undoes_behind_the_one_disable()
 {
    let rig = Rig::new("body-failed-fill");
    let ending = rig.run(1, None, How::FailedFill);
    let end = rig.ends.borrow_mut().pop().expect("the body tells the end");
    assert!(
        end.kept.is_none() && end.undo.is_none() && !end.unproven && !end.unwound,
        "the end undoes its registration on the proof behind the disable: {end:?}"
    );
    assert_eq!(
        (ending.label, ending.planned, ending.held, ending.last),
        (Some(Ended::Fault), false, false, false)
    );
    assert_eq!(
        rig.waits.get(),
        0,
        "the tenure held its driver to the proof"
    );
    let turned = rig.drive.borrow_mut().turn(rig.now.get() + 1);
    assert_eq!(
        (turned, count(Call::Free)),
        (Turn::Stopped, 4),
        "the drive ended for both owners"
    );
    assert!(controller_calls() > 0, "the controller was disabled once");
    let load = rig.load.borrow();
    assert!(
        load.hits == load.sent && load.owner.registration.devices() == 0,
        "the neighbour got each hit it sent ahead of its stop and returned its lease"
    );
}

#[derive(Default)]
struct Heap {
    overdue: Option<usize>,
    inside: AtomicBool,
    turned: AtomicBool,
    asked: std::sync::Arc<crate::native::Asked>,
}

impl crate::host::several::Frames for Heap {
    type Platform = TestPlatform;
    type Env = Environment;

    fn platform(&self) -> TestPlatform {
        TestPlatform::heap(4096)
    }

    fn env(&self) -> Environment {
        Environment::detached()
    }

    fn arena(
        &self,
        config: &crate::storage::ValidatedBufferConfig,
        held: Option<&crate::bind::HeldStart>,
        budget: &mut crate::storage::EngineBudget,
    ) -> Result<BufferArena<TestPlatform>, String> {
        if let Some(held) = held {
            let directory = held.directory().map_err(|error| error.to_string())?;
            let laid = directory.mapped("arena", 4096, |_| Ok(()));
            laid.map_err(|code| format!("the range's file: errno {code}"))?;
        }
        let arena = BufferArena::initialize(config, TestPlatform::heap(4096), budget);
        arena.map_err(|failure| format!("{failure:?}"))
    }

    fn register<'a>(
        &self,
        env: &'a Environment,
        arena: &'a BufferArena<TestPlatform>,
        _: crate::native::DmaPolicy,
        _: Duration,
    ) -> Result<ArenaRegistration<'a>, String> {
        Ok(registration_tests::ready(env, arena))
    }

    fn watchdog(&self, _: Duration) -> Result<Watchdog, String> {
        let thread = std::thread::current();
        let own = self
            .overdue
            .map(|owner| format!("{}{owner}", crate::net::body_check::OWNER_THREAD));
        if own.is_none() || thread.name() != own.as_deref() {
            return Ok(registration_tests::watchdog());
        }
        self.inside.store(true, Ordering::Release);
        while !self.turned.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        let asked: std::sync::Arc<dyn crate::native::Supervisor> = self.asked.clone();
        let overdue = Watchdog::arm(Duration::ZERO, asked);
        overdue.map_err(|error| error.to_string())
    }
}

#[derive(Default)]
struct Leased {
    lost: Option<usize>,
    ups: AtomicU64,
    downs: AtomicU64,
    calls: std::sync::Mutex<Vec<(usize, bool)>>,
}

impl crate::host::several::Ports<TestPlatform> for Leased {
    type Up<'t> = crate::native::DeviceLease;
    type Refusal = String;

    fn up<'t>(
        &self,
        owner: usize,
        _: &'t BufferArena<TestPlatform>,
        registration: &mut ArenaRegistration<'t>,
        _: &mut crate::storage::EngineBudget,
    ) -> Result<crate::native::DeviceLease, String> {
        self.ups.fetch_add(1, Ordering::AcqRel);
        self.calls.lock().unwrap().push((owner, true));
        Ok(registration.device_attached())
    }

    fn down<'t>(
        &self,
        owner: usize,
        up: crate::native::DeviceLease,
        registration: &mut ArenaRegistration<'t>,
    ) -> bool {
        self.downs.fetch_add(1, Ordering::AcqRel);
        self.calls.lock().unwrap().push((owner, false));
        if self.lost == Some(owner) {
            std::mem::forget(up);
            return false;
        }
        registration.device_stopped(up.stopped()).is_ok()
    }
}

type Seen = (
    usize,
    std::path::PathBuf,
    Option<Split>,
    usize,
    String,
    Option<String>,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Silent {
    Drops,
    Stops,
}

#[derive(Default)]
struct Waits {
    silent: Option<Silent>,
    clock: AtomicU64,
    gave: AtomicU64,
    given: AtomicBool,
    ended: AtomicBool,
    asks: bool,
    quits: Option<usize>,
    carried: std::sync::Mutex<Vec<(usize, Option<usize>)>>,
    began: [AtomicU64; 2],
    lives: Lives,
    seen: std::sync::Mutex<Vec<Seen>>,
}

impl Waits {
    fn silent(
        &self,
        frame: crate::host::several::Frame<
            '_,
            '_,
            '_,
            TestPlatform,
            Scripted,
            crate::native::DeviceLease,
        >,
        how: Silent,
    ) -> Tenure<(), ()> {
        use crate::host::range_tenure::{Devices, Place, Stuck};
        use crate::host::several::Lending;
        use crate::native::{Burst, EnaPort};

        while self.began[1].load(Ordering::Acquire) == 0 {
            std::thread::yield_now();
        }
        let binding = Binding {
            instance: "i-0123456789abcdef0".to_owned(),
            volume: frame.seat.entry().volume.clone(),
            attachment: "attachment".to_owned(),
        };
        let key = Key::decode((1 << 32) | 1).unwrap();
        let record = LocalRecord::fresh(binding, key, || Some([7; 16])).unwrap();
        let now_us = || self.clock.load(Ordering::Acquire);
        let pause = || {
            self.given.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_micros(200));
        };
        let leased =
            crate::storage::device::Leased::new(frame.seat, frame.lock, frame.registration);
        let lending = Lending::new(leased, (frame.owner, frame.serial), &now_us, &pause);
        let mut disk = lending.take().expect("the leased driver").into_disk();
        disk.install_authority(record);
        let pages: &'static mut [u8] = Box::leak(vec![0; TABLE as usize * PAGE].into_boxed_slice());
        let base = pages.as_mut_ptr().addr();
        disk.registered = Some((base, usize::MAX - base));
        disk.medium_withheld = false;
        SCRIPT.with_borrow_mut(|script| {
            script.finished.clear();
            script.finished.extend(std::iter::repeat_n(0, 1 << 20));
        });
        assert_eq!(submit(&mut disk, pages, false, 0, 0), Ok(()));
        self.gave.store(now_us(), Ordering::Release);
        let (proof, stuck) = match how {
            Silent::Drops => {
                drop(disk);
                self.ended.store(true, Ordering::SeqCst);
                self.given.store(true, Ordering::SeqCst);
                let cause = Some("its last close: Draining { outstanding: 1 }".to_owned());
                let place = Place::Volume;
                (None, vec![Stuck { place, cause }])
            }
            Silent::Stops => {
                let stopped = Devices::<Lease<'_>, Burst<'_, EnaPort<'_>>>::driver(&lending, disk);
                self.ended.store(true, Ordering::SeqCst);
                self.given.store(true, Ordering::SeqCst);
                (
                    Some(stopped.expect("the disable proves the stop")),
                    Vec::new(),
                )
            }
        };
        Tenure {
            label: Some(Ended::Fault),
            planned: false,
            done: false,
            unpublished: None,
            client: None,
            returned: None,
            proof,
            stuck,
            cause: None,
        }
    }
}

impl crate::host::several::Serves<TestPlatform, Scripted, Leased> for Waits {
    type Client = ();
    type Returned<'l> = ();

    fn serve<'l, 't>(
        &self,
        _: &Leased,
        frame: crate::host::several::Frame<
            'l,
            '_,
            't,
            TestPlatform,
            Scripted,
            crate::native::DeviceLease,
        >,
    ) -> Tenure<(), ()> {
        let seen = (
            frame.owner,
            frame.config.state.clone(),
            frame.plan.range(),
            frame.budget.limit(),
            frame.seat.entry().volume.clone(),
            (frame.lock.entered().ok())
                .and_then(|record| record.nvme)
                .map(|lent| lent.volume),
        );
        self.seen.lock().unwrap().push(seen);
        let carried = (frame.owner, crate::host::panic_note::owner());
        self.carried.lock().unwrap().push(carried);
        self.lives.enter(frame.owner);
        self.began[frame.owner].fetch_add(1, Ordering::AcqRel);
        if let Some(how) = self.silent.filter(|_| frame.owner == 0) {
            return self.silent(frame, how);
        }
        let asks = self.asks && frame.owner == 1 && self.began[1].load(Ordering::Acquire) == 1;
        let began = self.began[frame.owner].load(Ordering::Acquire);
        let mut asked = self.quits == Some(frame.owner) && began == 1;
        while !frame.stop.load(Ordering::Acquire) && !asked {
            asked = asks && self.began[0].load(Ordering::Acquire) > 0;
            std::thread::yield_now();
        }
        drop(frame.seat);
        Tenure {
            label: Some(if asked { Ended::Rerun } else { Ended::Stopped }),
            planned: true,
            done: false,
            unpublished: None,
            client: None,
            returned: None,
            proof: None,
            stuck: Vec::new(),
            cause: None,
        }
    }
}

const AT_ARENA: &str = "its start is refused at Arena: ";

struct Ground<'g> {
    no_iommu: bool,
    held: Option<&'g crate::bind::HeldRanges>,
    lost: Option<usize>,
    mark: Option<crate::bind::BootMark>,
    again: bool,
    overdue: Option<usize>,
    silent: Option<Silent>,
    /// The turns that the loop goes on behind the first refusal at an arena.
    behind: u32,
}

struct Served {
    ran: crate::host::owners::Ran<Lender>,
    registration: ArenaRegistration<'static>,
    dir: std::path::PathBuf,
    told: Vec<String>,
    allowance: usize,
    seen: Vec<Seen>,
    ports: [u64; 2],
    bound: Vec<(String, u32)>,
    entries: Vec<(String, String)>,
    up: bool,
    stopped: [bool; 2],
    calls: Vec<(usize, bool)>,
    asked: u32,
    under: bool,
    carried: Vec<(usize, Option<usize>)>,
    behind: [Option<u64>; 2],
}

/// Lays the state directories of two owners below `dir`, each with its record of an interface alone.
fn owned(dir: &std::path::Path) {
    for owner in 0..2 {
        let mut made = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut made, 0o700);
        made.create(dir.join(format!("owner.{owner}")))
            .expect("the owner's state directory");
        let sample = crate::bind::mappings_tests::sample(None);
        let alone = crate::bind::Mappings {
            nvme: None,
            eni: Some(crate::bind::mappings_tests::eni(0)),
            ..sample
        };
        let record = dir.join(format!("owner.{owner}")).join("mappings");
        alone
            .write(&record)
            .expect("the owner's record of an interface alone");
    }
}

fn planned(dir: &std::path::Path) -> crate::host::several::Several {
    use crate::host::several::{Road, road};

    let config = crate::host::config::Config {
        state: dir.to_owned(),
        ..crate::host::plan::shared_by(2)
    };
    let entry = NvmeBinding {
        volume: DRIVE.to_owned(),
        capacity: 5_625_000_000_000,
        ..crate::host::recover_reach_tests::mapped_at(crate::failover::records::Reach::Instance)
    };
    match road(&config, crate::host::plan::cpus(), &entry) {
        Ok(Road::Ranges(several)) => several,
        other => panic!("two owners plan the ranges of the drive: {other:?}"),
    }
}

fn carded(
    several: &crate::host::several::Several,
    dir: &std::path::Path,
) -> crate::host::several_start::Cards {
    let root = crate::bind::OwnerLock::acquire(dir).unwrap();
    let record = crate::bind::mappings_tests::sample(None);
    let shown = Some((&*record.instance, &*record.boot));
    crate::host::several_start::Cards::read(several, &root, shown).unwrap()
}

fn served(case: &str, ground: Ground<'_>) -> Served {
    use crate::host::several::{Parts, Places, Ranged, Road, road};

    let setup = crate::bind::authority_tests::Setup::new();
    let host = setup.host();
    std::fs::write(host.proc.join("meminfo"), "MemTotal: 64000000 kB\n").unwrap();
    let pool = host
        .sys
        .join("devices/system/node/node0/hugepages/hugepages-2048kB");
    std::fs::create_dir_all(&pool).unwrap();
    std::fs::write(pool.join("free_hugepages"), "1000").unwrap();
    let locks = host.under_root(std::path::Path::new(crate::bind::DEVICE_LOCKS));
    let (drive, registration, entry) = leased_entry_drive(case);
    let drive = match ground.mark {
        Some(laid) => drive.marked(laid),
        None => drive,
    };
    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "drive-ranged", 0o700);
    owned(&dir);
    let config = crate::host::config::Config {
        state: dir.clone(),
        no_iommu: ground.no_iommu,
        ..crate::host::plan::shared_by(2)
    };
    let several = match road(&config, crate::host::plan::cpus(), &entry) {
        Ok(Road::Ranges(several)) => several,
        other => panic!("two owners plan the ranges of the scripted drive: {other:?}"),
    };
    let bound: std::sync::Mutex<Vec<(String, u32)>> = std::sync::Mutex::default();
    let bind = |processor: u32| -> std::io::Result<Option<std::io::Error>> {
        let thread = std::thread::current().name().unwrap_or("").to_owned();
        bound.lock().unwrap().push((thread, processor));
        Ok(None)
    };
    let permitted: Vec<u32> = (0..12).collect();
    let seating = crate::bind::Seating {
        permitted: &permitted,
        standing: 64,
        controller: None,
        arena: 0,
        checks: 0,
        bind: &bind,
    };
    let admitted = several.admitted(
        host,
        &locks,
        &seating,
        Ok(()),
        crate::host::several::tests::UNCONTAINED,
    );
    let admitted = admitted.unwrap_or_else(|unfit| panic!("the host holds two owners: {unfit}"));
    let cards = carded(&several, &dir);
    let places = Places::new(host, &locks, 2);
    let ports = Leased {
        lost: ground.lost,
        ..Leased::default()
    };
    let serves = Waits {
        asks: ground.again,
        quits: ground.overdue,
        silent: ground.silent,
        ..Waits::default()
    };
    let frames = Heap {
        overdue: ground.overdue,
        ..Heap::default()
    };
    let lines: std::sync::Mutex<Vec<String>> = std::sync::Mutex::default();
    let said = |line: String| lines.lock().unwrap().push(line);
    let ranged: Ranged<'_, Heap, Scripted, Leased, Waits> = Ranged::new(Parts {
        several: &several,
        cards: &cards,
        places: &places,
        permitted: &permitted,
        standing: 64,
        controller: None,
        bind: &bind,
        frames: &frames,
        ground: Contained::of(ground.no_iommu),
        held: ground.held,
        ports: &ports,
        serves: &serves,
        said: &said,
    });
    let begun = || [0, 1].map(|owner| serves.began[owner].load(Ordering::Acquire));
    let stopped = || [0, 1].map(|owner| owner_body::Owner::port_stopped(&ranged, owner));
    let (up, under, passed) = (Cell::new(false), Cell::new(false), Cell::new(0));
    let behind = [Cell::new(None::<u64>), Cell::new(None)];
    let works = |asked: bool| {
        let gives = ground.silent.is_some() && !serves.given.load(Ordering::Acquire);
        let ends = |owner: usize| serves.lives.live(owner);
        gives || begun().contains(&0) || (asked && [0, 1].into_iter().any(ends))
    };
    let ran = looped_by(
        crate::host::several::guarded(drive, ranged.serial(), &said),
        |stop| {
            let inside = frames.inside.load(Ordering::Acquire);
            let held = ground.overdue.is_some() && ranged.serial().holder() == ground.overdue;
            under.set(under.get() || (inside && held));
            frames.turned.store(inside, Ordering::Release);
            let serving = begun().iter().all(|began| *began > 0);
            let step = match (works(false), behind[0].get()) {
                (true, _) => 1,
                (false, None) => {
                    serves.given.store(false, Ordering::SeqCst);
                    if serves.ended.load(Ordering::SeqCst) {
                        serves.given.store(true, Ordering::SeqCst);
                    }
                    100_000
                }
                (false, Some(_)) => 0,
            };
            let now = match serving {
                true => step + serves.clock.fetch_add(step, Ordering::AcqRel),
                false => 0,
            };
            let gave = serves.gave.load(Ordering::Acquire);
            let mut said = ["the drive did not answer", "owner 0: incarnation 1 on"].iter();
            for at in &behind {
                let start = said.next().expect("a line for each reading");
                let stands = || {
                    lines
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|line| line.starts_with(start))
                };
                if at.get().is_none() && ground.silent.is_some() && stands() {
                    at.set(Some(now - gave));
                }
            }
            let refused = || {
                lines
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|line| line.contains(AT_ARENA))
            };
            passed.set(passed.get() + u32::from(refused()));
            let again = begun()[1] == 2 || passed.get() > ground.behind;
            up.set(up.get() || (serving && stopped() == [false, false]));
            let asks = serving && (again || !ground.again) && ground.silent.is_none();
            stop.store(asks, Ordering::Release);
        },
        works,
        |owners| {
            let ran = several.run(&admitted, owners, &ranged, &said);
            ran.unwrap_or_else(|unstarted| panic!("the counts agree: {unstarted:?}"))
        },
    );
    let ran = crate::host::owners::Ran {
        over: ran.over,
        held: ran.held,
        holder: ran.holder.into_inner(),
    };
    let mut entries: Vec<(String, String)> = std::fs::read_dir(&locks)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let text = std::fs::read_to_string(entry.path()).unwrap();
            (entry.file_name().into_string().unwrap(), text)
        })
        .collect();
    entries.sort();
    Served {
        ran,
        registration,
        dir,
        told: lines.lock().unwrap().clone(),
        allowance: several.owners()[0].plan.allowance(),
        seen: serves.seen.lock().unwrap().clone(),
        ports: [&ports.ups, &ports.downs].map(|count| count.load(Ordering::Acquire)),
        bound: bound.lock().unwrap().clone(),
        entries,
        up: up.get(),
        stopped: stopped(),
        calls: ports.calls.lock().unwrap().clone(),
        asked: frames.asked.requests(),
        under: under.get(),
        carried: serves.carried.lock().unwrap().clone(),
        behind: behind.map(Cell::into_inner),
    }
}

#[test]
fn the_owners_of_a_planned_process_each_serve_over_their_own_plan_directory_processors_and_port() {
    use crate::host::several::close;

    let ground = Ground {
        no_iommu: false,
        held: None,
        lost: None,
        mark: None,
        again: false,
        overdue: None,
        silent: None,
        behind: 0,
    };
    let Served {
        ran,
        registration,
        dir,
        mut told,
        allowance,
        mut seen,
        ports,
        mut bound,
        entries,
        up,
        stopped,
        mut carried,
        ..
    } = served("several-ranged", ground);
    carried.sort();
    assert_eq!(
        carried,
        [(0, Some(0)), (1, Some(1))],
        "each incarnation's thread carries its owner for the panic counts"
    );
    assert_eq!(
        (ran.over, &ran.held[..]),
        (crate::host::owners::Over::Requested, &[][..]),
        "each owner ended whole"
    );
    assert!(
        up && stopped == [true, true],
        "each owner's port reads not stopped while it serves and stopped behind its proven end"
    );
    told.sort();
    let own = |owner: usize| {
        let range = NAMES[owner];
        let number = |line: &String| {
            let behind = line.strip_prefix(&format!("owner {owner}: incarnation "))?;
            behind.split_once(' ').map(|(number, _)| number.to_owned())
        };
        let number = told.iter().find_map(number).unwrap_or_default();
        let checks = [[4, 6, 8], [5, 7, 9]][owner];
        [
            format!(
                "owner {owner}: body checks: 3 of 3 threads on processors of their own, {checks:?}"
            ),
            format!(
                "owner {owner}: incarnation {number} on range {range} ended Stopped, as planned"
            ),
            format!("owner {owner}: incarnation {number} starts on range {range}"),
            format!("owner {owner}: the owner takes processor {},", 10 + owner),
        ]
    };
    let said = [own(0), own(1)].concat();
    assert!(
        told.len() == said.len()
            && told
                .iter()
                .zip(&said)
                .all(|(line, said)| line.starts_with(said)),
        "each owner says its seat, its start and its end once, by its index and its range: {told:?}"
    );
    seen.sort_by_key(|seen| seen.0);
    let own = |owner: u8| {
        (
            usize::from(owner),
            dir.join(format!("owner.{owner}")),
            Split::new(2, owner),
            allowance,
            NAMES[usize::from(owner)].to_owned(),
            Some(NAMES[usize::from(owner)].to_owned()),
        )
    };
    assert_eq!(
        seen,
        [own(0), own(1)],
        "each owner serves under its own plan and directory"
    );
    assert_eq!(
        ports,
        [2, 2],
        "each owner's port came up once and went down once"
    );
    bound.sort();
    let [(first, even), (second, odd)] = &bound[..] else {
        panic!("each owner's thread is bound once: {bound:?}");
    };
    assert_eq!((first.as_str(), second.as_str()), ("owner-0", "owner-1"));
    assert!(
        even % 2 == 0 && odd % 2 == 1 && *even < 12 && *odd < 12,
        "each owner's processor lies in its own share of the process's: {bound:?}"
    );
    let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    let table = [
        "budgets.0",
        "budgets.0.checks",
        "budgets.1",
        "budgets.1.checks",
        "budgets.lock",
    ];
    assert_eq!(names, table);
    let mut held = [0, 2].map(|at| {
        let (_, owner) = (entries[at].1.trim_end())
            .rsplit_once("/owner.")
            .expect("the owner's name");
        (owner.to_owned(), entries[at + 1].1.clone())
    });
    held.sort();
    let own = |owner: &str, checks: &str| (owner.to_owned(), checks.to_owned());
    assert_eq!(held, [own("0", "4 6 8\n"), own("1", "5 7 9\n")]);
    let closed = close(
        ran,
        || Ok(()),
        registration,
        &registration_tests::watchdog(),
        None,
    );
    assert!(closed.released());
    let _removed = std::fs::remove_dir_all(&dir);
}

/// Owner 0 has ten processors: one to poll on, three for its checks and the rest for its recovery, one of them beyond the
/// affinity mask of 1,024 processors, so its first plan is refused behind the entry it made.
#[test]
fn an_owner_whose_first_plan_is_refused_behind_its_entry_leaves_the_host_s_table() {
    use crate::host::owner_body::{Kept, Owner};
    use crate::host::several::{Parts, Places, Ranged};

    let setup = crate::bind::authority_tests::Setup::new();
    let host = setup.host();
    let locks = crate::host::several::tests::stated(host, 64 << 30, 4_096);
    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "drive-unplanned", 0o700);
    owned(&dir);
    let several = planned(&dir);
    let cards = carded(&several, &dir);
    let permitted: Vec<u32> = (0..12).chain(2_000..2_008).collect();
    let places = Places::new(host, &locks, 2);
    let (frames, ports, serves) = (Heap::default(), Leased::default(), Waits::default());
    let bind = |_: u32| -> std::io::Result<Option<std::io::Error>> { Ok(None) };
    let ranged: Ranged<'_, Heap, Scripted, Leased, Waits> = Ranged::new(Parts {
        several: &several,
        cards: &cards,
        places: &places,
        permitted: &permitted,
        standing: 64,
        controller: None,
        bind: &bind,
        frames: &frames,
        ground: crate::host::several::Ground::Iommu,
        held: None,
        ports: &ports,
        serves: &serves,
        said: &|_| {},
    });
    let none = Kept::default();
    let refused = "a recovery CPU is beyond the affinity mask";
    assert_eq!(ranged.place(0, none), Err(refused.to_owned()));
    let counted = crate::bind::OwnerBudgets::counted(&locks).unwrap();
    assert_eq!(counted.len(), 0, "{counted:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

fn listed(case: &str, lost: Option<usize>) {
    use crate::host::several::{Closed, Held as Kept, close};

    let scratch = crate::bind::ScratchStart::new(case);
    let laid = scratch.lock.lay_boot_mark(BOOT).unwrap();
    let two = std::num::NonZeroU32::new(2).unwrap();
    let held = scratch.lock.held_ranges(scratch.pool(), two).unwrap();
    let ground = Ground {
        no_iommu: true,
        held: Some(&held),
        lost,
        mark: Some(laid),
        again: false,
        overdue: None,
        silent: None,
        behind: 0,
    };
    let Served {
        ran,
        registration,
        dir,
        told,
        ..
    } = served(case, ground);
    let range = |k: u32| {
        let made = held.range(k).and_then(|range| range.made());
        made.expect("the range's directory").path().to_owned()
    };
    let files = || [0, 1].map(|k| range(k).join("arena").is_file());
    let start = range(0).parent().unwrap().to_owned();
    assert_eq!(
        (files(), range(1).parent()),
        ([true, true], Some(&*start)),
        "each owner's arena lies in its own range's directory of the one start"
    );
    let closed = close(
        ran,
        || Ok(()),
        registration,
        &registration_tests::watchdog(),
        Some(&held),
    );
    match (lost, closed) {
        (None, Closed::Released { mark, files, .. }) => {
            assert_eq!(files.unwrap().map(|held| held.files), Some(2));
            assert!(
                !start.exists(),
                "a proven close gives back both ranges' files and directories and the start's"
            );
            let mark = mark.expect("the drive kept the mark");
            scratch.lock.lift_boot_mark(mark).unwrap();
            assert!(
                scratch.lock.lay_boot_mark(BOOT).is_ok(),
                "the mark is lifted"
            );
        }
        (
            Some(owner),
            Closed::Kept {
                held: Kept::Owners(named),
                custody,
                ..
            },
        ) => {
            assert_eq!(named, [owner]);
            let line = crate::host::several::stays(owner, 2, true, Contained::Files);
            assert!(
                told.contains(&line),
                "the held end says that the neighbour serves, which range is out and the act of a listed host: {told:?}"
            );
            assert_eq!(
                custody,
                Custody::Leaves,
                "behind every owner's end the process of a listed host leaves with its files and its mark in place"
            );
            assert!(
                files() == [true, true],
                "behind a lost owner the file of every range stays, its neighbour's among them"
            );
            assert!(
                matches!(
                    scratch.lock.lay_boot_mark(BOOT),
                    Err(crate::bind::BootMarkRefusal::Taken)
                ),
                "the mark stands"
            );
        }
        _ => panic!("the close answers by the owners' ends"),
    }
    let _removed = std::fs::remove_dir_all(&dir);
}

#[test]
fn on_a_host_with_no_iommu_two_owners_map_their_ranges_files_and_a_proven_close_gives_them_back_with_the_mark()
 {
    listed("several-listed", None);
}

#[test]
fn on_a_host_with_no_iommu_one_lost_owner_keeps_the_files_of_every_range_and_the_boot_s_mark() {
    listed("several-listed-lost", Some(1));
}

/// Owner 1 asks for its rerun once. The owners held, the tenures served and the refusals at an arena.
fn again(
    case: &str,
    held: Option<&crate::bind::HeldRanges>,
    behind: u32,
) -> (Vec<usize>, usize, Vec<String>) {
    let ground = Ground {
        no_iommu: held.is_some(),
        held,
        lost: None,
        mark: None,
        again: true,
        overdue: None,
        silent: None,
        behind,
    };
    let Served {
        ran,
        dir,
        told,
        seen,
        ..
    } = served(case, ground);
    let _removed = std::fs::remove_dir_all(&dir);
    let refused: Vec<String> = (told.into_iter())
        .filter(|line| line.contains(AT_ARENA))
        .collect();
    (ran.held, seen.len(), refused)
}

#[test]
fn beside_an_owner_held_by_its_teardown_s_deadline_under_the_lock_its_neighbour_stops_and_starts_again_over_its_own_port_alone()
 {
    use crate::host::several::{Closed, Held as Kept, close, stays};

    let ground = Ground {
        no_iommu: false,
        held: None,
        lost: None,
        mark: None,
        again: true,
        overdue: Some(0),
        silent: None,
        behind: 0,
    };
    let Served {
        ran,
        registration,
        dir,
        told,
        calls,
        asked,
        under,
        ..
    } = served("several-overdue", ground);
    assert_eq!(
        (ran.over, &ran.held[..]),
        (crate::host::owners::Over::Requested, &[0][..]),
        "the owner whose teardown passed its deadline starts no more, and the loop joined every thread: {told:?}"
    );
    assert!(
        under,
        "the deadline passed while owner 0 held the lock of the process"
    );
    assert_eq!(asked, 1, "the supervisor was asked once, and it returned");
    let of = |owner: usize| -> Vec<bool> {
        let own = calls.iter().filter(|(by, _)| *by == owner);
        own.map(|(_, up)| *up).collect()
    };
    assert_eq!(
        of(0),
        [true, false],
        "no later start touches the port of the held owner"
    );
    assert_eq!(
        of(1),
        [true, false, true, false],
        "behind the lock its neighbour stops its port, undoes and starts again over its own port"
    );
    assert!(
        told.contains(&stays(0, 2, false, GROUND)),
        "the held end says its line: {told:?}"
    );
    let closed = close(
        ran,
        || Ok(()),
        registration,
        &registration_tests::watchdog(),
        None,
    );
    assert!(
        matches!(closed, Closed::Kept { held: Kept::Owners(named), custody: Custody::Parks, .. } if named == [0]),
        "behind the last join the close keeps the drive and parks the process"
    );
    let _removed = std::fs::remove_dir_all(&dir);
}

#[test]
fn on_a_host_with_no_iommu_an_owner_s_second_start_in_the_process_is_refused_by_name_at_its_arena()
{
    let scratch = crate::bind::ScratchStart::new("several-listed-again");
    let two = std::num::NonZeroU32::new(2).unwrap();
    let held = scratch.lock.held_ranges(scratch.pool(), two).unwrap();
    let (held_owners, served_tenures, refused) = again("several-again", None, 0);
    assert_eq!(
        (held_owners, served_tenures, refused),
        (vec![], 3, vec![]),
        "control: with an IOMMU the owner that asked for its rerun serves a second tenure"
    );
    let (held_owners, served_tenures, refused) = again("several-listed-again", Some(&held), 0);
    assert!(held_owners.is_empty() && served_tenures == 2);
    let named = "owner 1: its start is refused at Arena: owner 1 mapped its range's arena in this process: ";
    assert!(
        !refused.is_empty() && refused.iter().all(|line| line.starts_with(named)),
        "the second start names the file that stands: {refused:?}"
    );
}

#[test]
fn on_a_host_with_no_iommu_an_owner_that_starts_no_more_in_the_process_is_told_so_once() {
    let scratch = crate::bind::ScratchStart::new("several-listed-once");
    let two = std::num::NonZeroU32::new(2).unwrap();
    let held = scratch.lock.held_ranges(scratch.pool(), two).unwrap();
    let (_, served_tenures, refused) = again("several-listed-once", Some(&held), 1_200);
    assert_eq!(served_tenures, 2, "premise: each owner served one tenure");
    assert_eq!(
        refused.len(),
        1,
        "two minutes behind a refusal that holds for the life of the process the loop asked no second start"
    );
}

#[test]
fn a_panic_of_an_owner_outside_its_tenure_is_contained_the_owner_starts_no_more_and_its_neighbour_serves_on()
 {
    use crate::host::several::{Closed, Held as Kept, close, unwound};

    let setup = crate::bind::authority_tests::Setup::new();
    let laid = setup.lock.lay_boot_mark(BOOT).unwrap();
    let (drive, registration) = leased_drive("several-unwinds");
    let quiet = Quiet::new(true, false).unwinding();
    let placed = || quiet.places[1].load(Ordering::Acquire);
    let (mut since, mut behind) = (None, 0);
    let ran = looped(drive.marked(laid), &quiet, |stop| {
        if placed() < 2 {
            return;
        }
        let Some(said) = said_within(&quiet, &mut since) else {
            return;
        };
        behind += 1;
        if behind == 1 {
            assert_eq!(
                said,
                [unwound(1, 2, false, GROUND)],
                "the line is said where the owner unwound"
            );
            let ended: Vec<usize> = (quiet.ends.lock().unwrap().iter())
                .map(|(owner, _)| *owner)
                .collect();
            assert_eq!(
                ended,
                [1],
                "the neighbour serves on behind the contained panic"
            );
        }
        stop.store(behind > 200, Ordering::Release);
    });
    assert_eq!(
        (ran.over, &ran.held[..]),
        (crate::host::owners::Over::Requested, &[1][..]),
        "the loop returns its drive and names the owner that unwound"
    );
    assert_eq!(
        (quiet.begun(), placed()),
        ([1, 1], 2),
        "the owner that unwound in its second start begins no third"
    );
    assert_eq!(
        (count(Call::Disconnect), count(Call::Free)),
        (1, 4),
        "the one disable is proven and every pair is freed ahead of the loop's end"
    );
    let closed = close(
        ran,
        || Ok(()),
        registration,
        &registration_tests::watchdog(),
        None,
    );
    assert!(
        matches!(closed, Closed::Kept { held: Kept::Owners(named), .. } if named == [1]),
        "the close keeps the drive behind an owner whose frame's end is not known"
    );
    assert_eq!(count(Call::Detach), 0);
    assert!(
        matches!(
            setup.lock.lay_boot_mark(BOOT),
            Err(crate::bind::BootMarkRefusal::Taken)
        ),
        "the mark stands"
    );
}

#[test]
fn a_contained_panic_of_an_owner_whose_port_is_not_known_stopped_reads_a_lost_port_at_its_neighbour_s_end()
 {
    use crate::host::several::{unstarted, unwound};

    let (drive, _registration) = leased_drive("several-unwinds-bare");
    let quiet = Quiet::new(true, false).unwinding().bare();
    let lines = || quiet.said.lock().unwrap().len();
    let said = |line: String| {
        quiet.said.lock().unwrap().push(line);
        let bound = std::time::Instant::now() + Duration::from_secs(5);
        while lines() < 2 && std::time::Instant::now() < bound {
            std::thread::yield_now();
        }
    };
    let turn = |stop: &AtomicBool| stop.store(lines() > 0, Ordering::Release);
    let ran = looped_by(
        drive,
        turn,
        |asked| quiet.works(asked),
        |owners| {
            crate::host::several::bodies(owners, &quiet, GROUND, &said)
                .expect("the initial time namespace is admitted")
        },
    );
    assert_eq!(ran.held, [1]);
    assert_eq!(
        *quiet.said.lock().unwrap(),
        [
            unwound(1, 2, true, GROUND),
            unstarted(0, 1),
            crate::host::several::still(1, 2, None, GROUND)
        ],
        "the neighbour ends while the owner that unwound still says its line, and names that owner's port"
    );
}

#[test]
fn an_owner_that_never_started_is_said_to_start_no_more_behind_a_port_that_is_not_proven_stopped() {
    let (drive, _registration) = leased_drive("several-never-started");
    let quiet = Quiet::new(false, false).falling().bare();
    let ran = looped(drive, &quiet, |_| {});
    let places = [0, 1].map(|owner: usize| quiet.places[owner].load(Ordering::Acquire));
    assert_eq!(
        (&ran.held[..], places),
        (&[0][..], [1, 0]),
        "premise: owner 0 unwound in its first start, and owner 1 never started"
    );
    let said = quiet.said.lock().unwrap().clone();
    let own: Vec<&String> = said
        .iter()
        .filter(|line| line.starts_with("owner 1 "))
        .collect();
    assert!(
        own.len() == 1
            && own[0]
                .starts_with("owner 1 starts no more: the port of owner 0 is not proven stopped, "),
        "{said:?}"
    );
}

#[test]
fn an_owner_whose_thread_does_not_end_is_named_four_drain_bounds_behind_the_stop_of_all() {
    use crate::host::several::waited;

    let (drive, _registration) = leased_drive("several-deaf");
    let quiet = Quiet::new(false, false).deaf();
    let (mut since, mut reads, mut ended) = (0_u32, Vec::new(), Vec::new());
    let ran = looped(drive, &quiet, |stop| {
        stop.store(quiet.begun() == [1, 1], Ordering::Release);
        if quiet.works(true) {
            return;
        }
        since += 1;
        if [1_100, 1_300].contains(&since) {
            reads.push(quiet.said.lock().unwrap().clone());
        }
        if since == 1_300 {
            ended = quiet.ends.lock().unwrap().clone();
            quiet.released.store(true, Ordering::Release);
        }
    });
    assert_eq!(
        reads,
        [vec![], vec![waited(1, 120)]],
        "110 s behind the stop nothing is said, and 130 s behind it the owner whose thread still runs is named once"
    );
    assert_eq!(ended, [(0, true)], "premise: the other owner ended whole");
    assert_eq!(ran.over, crate::host::owners::Over::Requested);
    assert_eq!(*quiet.said.lock().unwrap(), [waited(1, 120)]);
}

#[test]
fn a_first_start_that_maps_no_arena_is_named_120_s_behind_its_turn_and_its_neighbour_then_starts() {
    use crate::host::several::unmapped;

    let (drive, _registration) = leased_drive("several-unmapped");
    let quiet = Quiet::new(false, false).unmapped();
    let (counts, reads) = (Cell::new((0, 0)), RefCell::new(Vec::new()));
    let said = |line: String| quiet.said.lock().unwrap().push(line);
    let mut turns = 0_u32;
    let turn = |stop: &AtomicBool| {
        turns += 1;
        if [1_200, 1_201].contains(&turns) {
            let said = quiet.said.lock().unwrap().clone();
            reads.borrow_mut().push((counts.get().1, said));
        }
        quiet.released.store(turns > 1_201, Ordering::Release);
        stop.store(quiet.begun() == [1, 1], Ordering::Release);
    };
    let works = |asked| counts.get().1 > 0 && quiet.works(asked);
    let ran = looped_by(Counted(drive, &counts), turn, works, |owners| {
        crate::host::several::bodies(owners, &quiet, GROUND, &said)
            .expect("the initial time namespace is admitted")
    });
    assert_eq!(
        (ran.over, &ran.held[..]),
        (crate::host::owners::Over::Requested, &[][..])
    );
    assert_eq!(
        reads.take(),
        [(0, vec![]), (1, vec![unmapped(0, 120)])],
        "119.9 s behind the turn of owner 0 the range of owner 1 is not lent and nothing is said, and 120 s \
         behind it owner 0 is named and that range is lent"
    );
    assert_eq!(
        *quiet.said.lock().unwrap(),
        [unmapped(0, 120)],
        "the line is said once, and owner 0 serves once its arena is mapped"
    );
}

#[test]
fn a_lent_driver_s_stop_gives_its_proof_once_the_device_answered_and_none_past_four_drain_bounds() {
    use crate::host::several::{STOP_BOUND_US, stopped};

    let mut drive = local_drive("several-stopped");
    let mut ending = owner(&mut drive, 0);
    opened(&mut ending, 32);
    let (clock, parks) = (Cell::new(0_u64), Cell::new(0_u32));
    let now_us = || {
        clock.set(clock.get() + 1);
        clock.get()
    };
    let proof = stopped(&mut ending.disk, now_us, || {
        parks.set(parks.get() + 1);
        assert_eq!(drive.turn(clock.get()), Turn::Lending);
    });
    let proof = proof.expect("the device answered each of the 32 commands inside the bound");
    ending.registration.device_stopped(proof).unwrap();
    assert_eq!(
        (
            ending.registration.devices(),
            held_by_device(PAIRS_OF_RANGE_0)
        ),
        (0, 0),
        "the stopped driver's lease is returned behind its last terminal: {} parks",
        parks.get()
    );
    assert_eq!(drive.turn(clock.get() + 1), Turn::Lending);
    let mut stuck = owner(&mut drive, 0);
    stall();
    assert_eq!(stuck.submit(true, 0, 0), Ok(()));
    let (clock, calls) = (Cell::new(0_u64), Cell::new(0_u32));
    let now_us = || {
        calls.set(calls.get() + 1);
        clock.set(clock.get() + DRAIN_BOUND_US);
        clock.get()
    };
    let unproven = unanswered(|| stopped(&mut stuck.disk, now_us, || {}));
    assert!(
        unproven.is_none() && stuck.disk.stop_proof().is_none(),
        "a device that answers nothing gives no proof"
    );
    assert_eq!(
        (calls.get(), STOP_BOUND_US),
        (5, 4 * DRAIN_BOUND_US),
        "the stop reads its clock at its start and ahead of each of four polls, one drain bound apart"
    );
    finish();
}

#[test]
fn an_owner_that_stands_past_its_bound_between_two_looks_finds_its_answered_driver_proven() {
    use crate::host::several::{STOP_BOUND_US, stopped};

    let mut drive = local_drive("several-stood");
    let mut ending = owner(&mut drive, 0);
    opened(&mut ending, 1);
    finish();
    stall();
    let (clock, looked) = (Cell::new(0_u64), count(Call::Poll));
    let now_us = || {
        if clock.get() == 0 && count(Call::Poll) > looked {
            answering();
            clock.set(STOP_BOUND_US);
        }
        clock.get()
    };
    let proof = stopped(&mut ending.disk, now_us, || {});
    assert_eq!(clock.get(), STOP_BOUND_US, "premise: the owner stood");
    let proof = proof.expect("the device answered while the owner stood");
    ending.registration.device_stopped(proof).unwrap();
    assert_eq!(ending.registration.devices(), 0);
    finish();
}

/// An owner that served through a link would leave its record where the root's mark bars no bind and no release.
#[test]
fn an_owner_s_directory_that_became_a_link_refuses_the_owner_s_next_start_by_name() {
    use crate::host::several::{Parts, Places, Ranged};

    let setup = crate::bind::authority_tests::Setup::new();
    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "drive-linked", 0o700);
    owned(&dir);
    let several = planned(&dir);
    let locks = setup
        .host()
        .under_root(std::path::Path::new(crate::bind::DEVICE_LOCKS));
    let cards = carded(&several, &dir);
    let places = Places::new(setup.host(), &locks, 2);
    let (ports, serves, frames) = (Leased::default(), Waits::default(), Heap::default());
    let ranged: Ranged<'_, Heap, Scripted, Leased, Waits> = Ranged::new(Parts {
        several: &several,
        cards: &cards,
        places: &places,
        permitted: &[],
        standing: 64,
        controller: None,
        bind: &|_| Ok(None),
        frames: &frames,
        ground: crate::host::several::Ground::Iommu,
        held: None,
        ports: &ports,
        serves: &serves,
        said: &|_| {},
    });
    let locked = |owner| owner_body::Owner::lock(&ranged, owner).map(drop);
    for owner in [0, 1, 0, 1] {
        assert_eq!(
            locked(owner),
            Ok(()),
            "control: a directory of its own is locked"
        );
    }
    let own = dir.join("owner.1");
    std::fs::rename(&own, dir.join("one")).unwrap();
    std::os::unix::fs::symlink("one", &own).unwrap();
    let refused = locked(1).expect_err("a link is no owner's directory");
    let named = format!("the lock of {}: a link ", dir.join("owner.1").display());
    assert!(refused.starts_with(&named), "{refused}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_owner_s_unanswered_command_closes_the_drive_at_30_s_ahead_of_its_body_s_150_s_and_each_owner_s_operator_reads_it()
 {
    let id = "storage::device::spdk::disk::drive::tests::body::an_owner_s_unanswered_command_closes_the_drive_at_30_s_ahead_of_its_body_s_150_s_and_each_owner_s_operator_reads_it";
    crate::exact_child::run(id, Duration::from_secs(120), silent_commands);
}

fn silent_commands() {
    use crate::host::owners::Over;
    use crate::host::several::{close, unanswered};

    for silent in [Silent::Drops, Silent::Stops] {
        let ground = Ground {
            no_iommu: false,
            held: None,
            lost: None,
            mark: None,
            again: false,
            overdue: None,
            silent: Some(silent),
            behind: 0,
        };
        let Served {
            ran,
            registration,
            dir,
            told,
            behind,
            ..
        } = served(&format!("several-silent-{silent:?}"), ground);
        assert_eq!(
            (ran.over, &ran.held[..]),
            (Over::Closed, &[][..]),
            "{told:?}"
        );
        let [Some(closed), Some(_)] = behind else {
            panic!("the drive closes, and owner 0 ends behind it: {behind:?} {told:?}");
        };
        let patience = crate::host::owner_body::PATIENCE_US;
        assert!(
            (DRAIN_BOUND_US..patience).contains(&closed),
            "{silent:?}: the holder's bound ends first: {closed}"
        );
        let at = |line: &str| {
            let mut found = told
                .iter()
                .enumerate()
                .filter(|(_, told)| told.starts_with(line));
            let (at, _) = found.next().unwrap_or_else(|| panic!("{line}: {told:?}"));
            assert!(found.next().is_none(), "once: {line}: {told:?}");
            at
        };
        let beside = |line: &&String| line.starts_with("owner 1: ") && line.contains(" ended ");
        let beside = told.iter().filter(beside).map(String::as_str);
        let beside: Vec<&str> = beside.collect();
        assert_eq!(beside.len(), 1, "{told:?}");
        let ends = [at("owner 0: incarnation 1 on range"), at(beside[0])];
        let closes = at(&unanswered(0));
        assert!(closes < ends[0] && closes < ends[1], "{told:?}");
        let own = &told[ends[0]];
        match silent {
            Silent::Drops => assert!(
                own.contains("ended Fault; its volume did not quiesce (its last close: Draining { outstanding: 1 }); its end kept 0 bytes of its storage and 0 bytes of its arena mapped; its undo: None"),
                "{own}"
            ),
            Silent::Stops => assert!(own.ends_with("ended Fault"), "{own}"),
        }
        assert!(
            told[ends[1]].ends_with("ended Stopped, as planned"),
            "{told:?}"
        );
        let watchdog = registration_tests::watchdog();
        let closed = close(ran, || Ok(()), registration, &watchdog, None);
        assert!(closed.released(), "{silent:?}: nothing is held");
        let _removed = std::fs::remove_dir_all(&dir);
    }
}
