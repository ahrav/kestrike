use std::cell::{Cell, RefCell};
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::{
    At, DEV_RESET, DeviceRegisters, QUEUE_ADDRESSES, RESET_IN_PROGRESS, Register,
    kernel_reset_behind, reset_behind, reset_shown,
};
use crate::native::ReleaseStage;
use crate::native::pci::{Command, Function};
use crate::native::pci_tests::Dir;

const VERSION: u32 = 0x0000_000a;
const CONTROLLER: u32 = 0x0100_0001;
const CAPS: u32 = 0x0000_3002;
const READY: u32 = 0x1;

type Observer = Box<dyn FnMut(Act)>;

/// One thing the card did or was told, as its observer gets it inside the call in which it happens. The card's own record ([`Card::acts`]) holds the driver's stop, the control writes and the release stages alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    DriverStop,
    Control(u32),
    Release(ReleaseStage),
    /// A read the card answered: the register and the value.
    Read(Register, u32),
    /// The environment's probe activated the card: its event queue writes.
    Probed,
    /// The port's start activated the card's receive queue.
    Started,
}

/// A device that ignores the bus-master enable: its event queue writes until its own reset, and its receive queue until that reset or an answered delete.
pub(crate) struct Card {
    events: Cell<bool>,
    receives: Cell<bool>,
    resetting: Cell<bool>,
    pub(crate) resets: Cell<bool>,
    pub(crate) kernel: RefCell<Option<PathBuf>>,
    asked: Cell<bool>,
    ones: Cell<usize>,
    pub(crate) ends: Cell<bool>,
    /// Whether the card ends its reset late: the zero write leaves the reset in progress, each queue writing and each queue address as it stood, and the reset ends behind the card's next answer for its status, which still reads the reset in progress.
    pub(crate) late: Cell<bool>,
    ending: Cell<bool>,
    /// Whether the card reads ready behind a reset that ended: a card that does not reads its status clear once the reset has ended its queues.
    pub(crate) readies: Cell<bool>,
    /// A queue address register that the reset leaves: it reads an address behind the reset's end as ahead of it, while the card's other queue addresses read 0 there.
    pub(crate) left: Cell<Option<Register>>,
    pub(crate) deletes: Cell<bool>,
    acts: RefCell<Vec<Act>>,
    given: RefCell<Vec<ReleaseStage>>,
    pub(crate) observer: RefCell<Option<Observer>>,
}

impl Default for Card {
    fn default() -> Self {
        Self {
            events: Cell::new(true),
            receives: Cell::new(false),
            resetting: Cell::new(false),
            resets: Cell::new(true),
            kernel: RefCell::default(),
            asked: Cell::new(false),
            ones: Cell::new(0),
            ends: Cell::new(true),
            late: Cell::new(false),
            ending: Cell::new(false),
            readies: Cell::new(true),
            left: Cell::new(None),
            deletes: Cell::new(true),
            acts: RefCell::default(),
            given: RefCell::default(),
            observer: RefCell::default(),
        }
    }
}

impl Card {
    /// Records `act` and hands it to the observer.
    fn act(&self, act: Act) {
        self.acts.borrow_mut().push(act);
        self.tell(act);
    }

    /// Hands `act` to the observer, where a case set one.
    fn tell(&self, act: Act) {
        if let Some(observer) = self.observer.borrow_mut().as_mut() {
            observer(act);
        }
    }

    pub(crate) fn probed(&self) {
        self.events.set(true);
        self.acts.borrow_mut().clear();
        self.given.borrow_mut().clear();
        self.tell(Act::Probed);
    }

    pub(crate) fn started(&self) {
        self.receives.set(true);
        self.tell(Act::Started);
    }

    pub(crate) fn driver_stopped(&self) {
        self.act(Act::DriverStop);
        if self.deletes.get() {
            self.receives.set(false);
        }
    }

    fn kernel_reset(&self) -> bool {
        let written = |path: &PathBuf| std::fs::metadata(path).is_ok_and(|file| file.len() == 1);
        self.kernel.borrow().as_ref().is_some_and(written)
    }

    /// Ends the reset that a zero write asked to end: the card's queues write no more.
    fn ended(&self) {
        if self.ending.replace(false) {
            self.resetting.set(false);
            self.events.set(false);
            self.receives.set(false);
        }
    }

    pub(crate) fn writes(&self) -> bool {
        if self.kernel_reset() {
            self.events.set(false);
            self.receives.set(false);
        }
        self.events.get() || self.receives.get()
    }

    pub(crate) fn released(&self, stage: ReleaseStage) {
        self.act(Act::Release(stage));
        let kept = matches!(
            stage,
            ReleaseStage::PortBack | ReleaseStage::CallerStop | ReleaseStage::PortStop
        );
        if self.writes() && !kept {
            self.given.borrow_mut().push(stage);
        }
    }

    pub(crate) fn acts(&self) -> Vec<Act> {
        self.acts.borrow().clone()
    }

    /// The release stages that gave memory back while the device could write.
    pub(crate) fn given(&self) -> Vec<ReleaseStage> {
        self.given.borrow().clone()
    }

    fn answer(&self, register: Register) -> u32 {
        let kernel = self.kernel_reset();
        if kernel && self.ones.get() > 0 {
            self.ones.set(self.ones.get() - 1);
            return u32::MAX;
        }
        match register {
            Register::Version => VERSION,
            Register::ControllerVersion => CONTROLLER,
            Register::Caps => CAPS,
            Register::DevSts if self.resetting.get() || kernel && self.asked.get() => {
                READY | RESET_IN_PROGRESS
            }
            // The card writes from its probe to its reset's end, so a status that reads clear where it writes no more stands behind that end.
            Register::DevSts if !self.readies.get() && !self.writes() => 0,
            Register::DevSts => READY,
            address if self.left.get() == Some(address) => 0x7f40_1000,
            address if QUEUE_ADDRESSES.contains(&address) && self.writes() => 0x7f40_1000,
            _ => 0,
        }
    }
}

impl DeviceRegisters for Card {
    fn read(&self, register: Register) -> io::Result<u32> {
        let value = self.answer(register);
        self.tell(Act::Read(register, value));
        if register == Register::DevSts {
            self.ended();
        }
        Ok(value)
    }

    fn control(&self, value: u32) -> io::Result<()> {
        self.act(Act::Control(value));
        self.asked.set(value == DEV_RESET);
        if !self.resets.get() {
            return Ok(());
        }
        if value == DEV_RESET {
            self.resetting.set(true);
        } else if self.ends.get() && self.resetting.get() {
            self.ending.set(true);
            if !self.late.get() {
                self.ended();
            }
        }
        Ok(())
    }
}

impl DeviceRegisters for Rc<Card> {
    fn read(&self, register: Register) -> io::Result<u32> {
        (**self).read(register)
    }

    fn control(&self, value: u32) -> io::Result<()> {
        (**self).control(value)
    }
}

const LIVE: u16 = 0x0006;
const QUIET: u16 = 0x0002;

/// The six queue address registers of the card, by name: the admin queue's, the admin completion queue's and the event queue's, each by its low and its high half. The cases hold a read-back to these names, and not to the list the walk reads.
pub(crate) const QUEUES: [Register; 6] = [
    Register::AqBaseLo,
    Register::AqBaseHi,
    Register::AcqBaseLo,
    Register::AcqBaseHi,
    Register::AenqBaseLo,
    Register::AenqBaseHi,
];

/// One look of a reset's walk at its function, as a case lists the looks in the order in which the walk made them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// What the card's observer took: a write, or a read with its value.
    Card(Act),
    /// A read of the function's command register.
    Command,
    /// The ask whether a request of the function is pending.
    Pending,
}

/// Holds `looks`, the looks of one walk in the walk's order, to the phases of a reset's read-back, and names the first thing that stands out of its phase. Behind the walk's last zero write the card says that its reset is over: the first status that reads no reset in progress. From that word on each status reads ready alone, and each of [`QUEUES`] is read and reads zero at each read; a read ahead of the word counts for nothing. The looks that the case claims behind them, `last`, end the walk in their order, so no look stands behind them.
///
/// The premise is a card that ends its reset late ([`Card::late`]): a status ahead of the word, behind the zero write, reads the reset in progress, where each queue address still reads as it stood, so a value that a walk took ahead of the word is one the card had then. Over a card that ends its reset inside the zero write the premise fails.
pub(crate) fn read_back(looks: &[Look], last: &[Look]) -> Result<(), String> {
    let zero = looks
        .iter()
        .rposition(|look| *look == Look::Card(Act::Control(0)));
    let behind = &looks[zero.ok_or("no zero write")? + 1..];
    let status = |look: &Look| match look {
        Look::Card(Act::Read(Register::DevSts, value)) => Some(*value),
        _ => None,
    };
    let over = |look: &Look| status(look).is_some_and(|value| value & RESET_IN_PROGRESS == 0);
    let word = behind.iter().position(over);
    let word = word.ok_or("the card does not say that its reset is over")?;
    let (ahead, read) = behind.split_at(word);
    let resetting = Some(READY | RESET_IN_PROGRESS);
    if !ahead.iter().any(|look| status(look) == resetting) {
        let why = "premise: no status behind the zero write reads the reset in progress";
        return Err(why.to_owned());
    }
    let unready = read.iter().filter_map(status).find(|value| *value != READY);
    if let Some(value) = unready {
        return Err(format!("DEV_STS reads {value:#x} behind the card's word"));
    }
    for queue in QUEUES {
        let values = read.iter().filter_map(|look| match look {
            Look::Card(Act::Read(register, value)) if *register == queue => Some(*value),
            _ => None,
        });
        let values: Vec<u32> = values.collect();
        if values.is_empty() || values.iter().any(|value| *value != 0) {
            let name = queue.name();
            return Err(format!("{name} reads {values:x?} behind the card's word"));
        }
    }
    match read.ends_with(last) {
        true => Ok(()),
        false => Err(format!("the walk does not end with {last:?}")),
    }
}

#[derive(Default)]
struct Planted {
    card: Card,
    plant: Option<(Register, usize, io::Result<u32>)>,
    reads: RefCell<Vec<Register>>,
}

impl DeviceRegisters for Planted {
    fn read(&self, register: Register) -> io::Result<u32> {
        let mut reads = self.reads.borrow_mut();
        let nth = reads.iter().filter(|read| **read == register).count();
        reads.push(register);
        match &self.plant {
            Some((at, on, value)) if (*at, *on) == (register, nth) => match value {
                Ok(value) => Ok(*value),
                Err(error) => Err(error.kind().into()),
            },
            _ => self.card.read(register),
        }
    }

    fn control(&self, value: u32) -> io::Result<()> {
        self.card.control(value)
    }
}

/// `commands[0]` supplies the pre-reset command register value; `commands[1]` supplies the post-reset value.
fn walked(planted: &Planted, commands: [u16; 2]) -> (Result<(), String>, Vec<Act>, usize) {
    let mut pauses = 0;
    let asked = Cell::new(0);
    let command = || Ok(commands[asked.replace(1)]);
    let shown = reset_shown(command, || Ok(()), planted, |_| pauses += 1);
    (shown.map_err(|(_, why)| why), planted.card.acts(), pauses)
}

#[test]
fn a_reset_seen_on_and_off_with_its_queue_addresses_gone_is_shown() {
    let planted = Planted::default();
    let writes = vec![Act::Control(DEV_RESET), Act::Control(0)];
    assert_eq!(walked(&planted, [QUIET; 2]), (Ok(()), writes, 2));
    assert!(!planted.card.writes());
}

#[test]
fn a_function_that_reads_unfit_takes_no_write() {
    let broken = || Err(io::ErrorKind::BrokenPipe.into());
    let rows = [
        (Register::Version, Ok(u32::MAX), "VERSION reads all ones"),
        (Register::Version, broken(), "VERSION: broken pipe"),
        (
            Register::ControllerVersion,
            Ok(0),
            "below the driver's least",
        ),
        (Register::Caps, Ok(0x3100), "an address width of 49 bits"),
        (Register::Caps, Ok(0x1f02), "an address width of 31 bits"),
        (Register::Caps, Ok(0x3000), "states no reset timeout"),
        (Register::DevSts, Ok(0), "reads ready clear"),
        (
            Register::DevSts,
            Ok(9),
            "a reset in progress ahead of the write",
        ),
    ];
    for (register, value, words) in rows {
        let planted = Planted {
            plant: Some((register, 0, value)),
            ..Planted::default()
        };
        let (shown, writes, _) = walked(&planted, [QUIET; 2]);
        let why = shown.expect_err(words);
        assert!(why.contains(words), "{why}");
        assert_eq!(writes, [], "{words}");
    }
    for command in [LIVE, 0x0400, u16::MAX] {
        let (shown, writes, _) = walked(&Planted::default(), [command, QUIET]);
        assert!(shown.is_err(), "{command:#06x}");
        assert_eq!(writes, [], "{command:#06x}");
    }
}

#[test]
fn a_reset_that_does_not_read_back_is_refused() {
    let queue = QUEUE_ADDRESSES.map(|register| (register, 0, Ok(0x1000)));
    let rows = [
        (Register::DevSts, 1, Ok(u32::MAX)),
        (Register::DevSts, 2, Ok(u32::MAX)),
        (Register::DevSts, 3, Ok(0)),
        (Register::DevSts, 3, Ok(9)),
    ];
    for plant in rows.into_iter().chain(queue) {
        let row = format!("{plant:?}");
        let planted = Planted {
            plant: Some(plant),
            ..Planted::default()
        };
        let (shown, ..) = walked(&planted, [QUIET; 2]);
        assert!(shown.is_err(), "{row}");
    }
    let (shown, ..) = walked(&Planted::default(), [QUIET, LIVE]);
    assert_eq!(shown, Err("bus mastering reads set".to_owned()));
}

/// A reset whose every register reads back whole is refused where the function still shows a request of its own pending: the walk asks the function once, as its last look, and returns that answer's refusal. The card ends its reset late. The case's pending answer is a refusal only where the read-back is whole at the ask, as [`read_back`] holds it: behind the zero write the card's word that the reset is over, behind that word a status of ready alone and each of the six queue addresses of [`QUEUES`] read zero, and the command register as the last look ahead of the ask. Ahead of that moment the answer is that no request is pending, so a walk that asks early and keeps its answer is shown, and the case fails. The six registers are held as a set, since no contract gives the read-back an order. The premise stands in the case: both writes, and a card that writes no more.
///
/// The case rejects a read-back that does not ask whether a request is pending, one that asks and drops the answer, one that takes a queue address ahead of the card's word, one that asks ahead of its last read of the status, of a queue address or of the command register, and one that reads the card or the command register once more behind the ask.
#[test]
fn a_request_still_pending_behind_a_reset_that_reads_back_is_refused() {
    let planted = Planted::default();
    planted.card.late.set(true);
    let looks = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&looks);
    let observer = move |act| seen.borrow_mut().push(Look::Card(act));
    *planted.card.observer.borrow_mut() = Some(Box::new(observer));
    let command = || {
        looks.borrow_mut().push(Look::Command);
        Ok(QUIET)
    };
    let asked = RefCell::new(Vec::new());
    let pending = || {
        let whole = read_back(&looks.borrow(), &[Look::Command]);
        looks.borrow_mut().push(Look::Pending);
        asked.borrow_mut().push(whole.clone());
        match whole {
            Ok(()) => Err(io::ErrorKind::TimedOut.into()),
            Err(_) => Ok(()),
        }
    };
    let shown = reset_shown(command, pending, &planted, |_| {});
    assert_eq!(
        *asked.borrow(),
        [Ok(())],
        "the function is asked once whether a request is pending, behind the card's word, the six queue addresses read back and the command register"
    );
    assert_eq!(
        read_back(&looks.borrow(), &[Look::Command, Look::Pending]),
        Ok(()),
        "the ask is the walk's last look"
    );
    let stayed = "Transactions Pending stayed set through its wait".to_owned();
    assert_eq!(shown, Err((At::ReadBack, stayed)));
    let writes = [Act::Control(DEV_RESET), Act::Control(0)];
    assert_eq!(planted.card.acts(), writes, "premise: the reset is written");
    assert!(!planted.card.writes(), "premise: the card writes no more");
}

/// The control of [`read_back`]: the looks of one walk over a card that ends its reset late, written out by hand, pass. The helper turns away each list that leaves one look out, from the zero write on; each that exchanges a look behind the zero write with the look ahead of it, so that one of the two stands a place early and the other a place late; each that moves one queue address ahead of the card's word or behind the command register; and each that reads the status, a queue address or the command register once more behind the ask for a pending request. Two queue addresses exchanged pass as the walk does, since the six are held as a set.
#[test]
fn negative_control_a_look_out_of_its_phase_fails_the_read_back() {
    let read = |register, value| Look::Card(Act::Read(register, value));
    let resetting = read(Register::DevSts, READY | RESET_IN_PROGRESS);
    let zero = Look::Card(Act::Control(0));
    let mut walk = vec![Look::Command, Look::Card(Act::Control(DEV_RESET))];
    walk.extend([resetting, zero, resetting, read(Register::DevSts, READY)]);
    walk.extend(QUEUES.map(|queue| read(queue, 0)));
    let last = [Look::Command, Look::Pending];
    walk.extend(last);
    assert_eq!(read_back(&walk, &last), Ok(()), "premise: the walk");
    let address = |look: &Look| matches!(look, Look::Card(Act::Read(register, _)) if QUEUES.contains(register));
    let written = walk.iter().position(|look| *look == zero);
    let written = written.expect("the zero write");
    for at in written..walk.len() {
        let mut out = walk.clone();
        let look = out.remove(at);
        let refused = read_back(&out, &last);
        assert!(
            refused.is_err(),
            "a look out of its phase: {look:?} left out"
        );
        if at > written {
            let mut early = walk.clone();
            early.swap(at - 1, at);
            let set = address(&walk[at - 1]) && address(&walk[at]);
            let passed = read_back(&early, &last).is_ok();
            assert_eq!(
                passed, set,
                "a look out of its phase: {look:?} a place early"
            );
        }
    }
    let word = written + 2;
    for queue in QUEUES {
        let at = walk.iter().position(|look| *look == read(queue, 0));
        let at = at.expect("the address is read");
        let mut early = walk.clone();
        let look = early.remove(at);
        early.insert(word, look);
        let refused = read_back(&early, &last);
        assert!(
            refused.is_err(),
            "a look out of its phase: {look:?} ahead of the card's word"
        );
        let mut late = walk.clone();
        late.remove(at);
        late.insert(late.len() - 1, look);
        let refused = read_back(&late, &last);
        assert!(
            refused.is_err(),
            "a look out of its phase: {look:?} behind the command register"
        );
    }
    let more = QUEUES.map(|queue| read(queue, 0)).into_iter();
    for look in more.chain([read(Register::DevSts, READY), Look::Command]) {
        let mut late = walk.clone();
        late.push(look);
        let refused = read_back(&late, &last);
        assert!(
            refused.is_err(),
            "a look out of its phase: {look:?} behind the ask"
        );
    }
}

#[test]
fn each_wait_ends_behind_the_timeout_the_device_states() {
    let silent = Planted::default();
    silent.card.resets.set(false);
    let (shown, writes, pauses) = walked(&silent, [QUIET; 2]);
    assert!(shown.is_err_and(|why| why.contains("stayed clear in DEV_STS for 100ms")));
    // 1, 2, 4 and 8 ms and then nine of 10 ms: the first sum at or above the 100 ms that CAPS states.
    assert_eq!((writes, pauses), (vec![Act::Control(DEV_RESET)], 13));
    let stuck = Planted::default();
    stuck.card.ends.set(false);
    let (shown, writes, pauses) = walked(&stuck, [QUIET; 2]);
    assert!(shown.is_err_and(|why| why.contains("stayed set in DEV_STS for 100ms")));
    let both = vec![Act::Control(DEV_RESET), Act::Control(0)];
    assert_eq!((writes, pauses), (both, 14));
}

/// A device that states a reset timeout of 100 ms has each wait last at least that long. The case reads the host's
/// clock around the walk of a stop, over a device that never shows its reset and over one that never ends it.
#[test]
fn each_wait_lasts_the_reset_timeout_the_device_states() {
    let dir = Dir::new(QUIET, Some(false));
    let command = Command::file_backed(&dir.0).unwrap();
    for (shows, waits) in [(false, 1), (true, 2)] {
        let card = Card::default();
        card.resets.set(shows);
        card.ends.set(false);
        let began = Instant::now();
        let shown = reset_behind(&command, &card);
        let took = began.elapsed();
        assert!(shown.is_err(), "premise: the reset is not shown");
        let stated = Duration::from_millis(100);
        assert!(took >= stated, "{waits} waits took {took:?}");
    }
}

#[test]
fn a_port_s_stop_that_meets_a_standing_reset_is_refused_with_nothing_written() {
    let dir = Dir::new(QUIET, Some(false));
    let command = Command::file_backed(&dir.0).unwrap();
    let card = Card::default();
    card.resetting.set(true);
    let refused = reset_behind(&command, &card).expect_err("a reset stands");
    let why = "DEV_STS 0x00000009 reads a reset in progress ahead of the write";
    assert_eq!(refused.to_string(), why);
    assert_eq!(card.acts(), []);
}

/// The kernel's own reset over a function file whose bus-master bit reads `command`, on a card that reads all ones `ones` times behind it.
fn kernel_reset(command: u16, ones: usize) -> (io::Result<()>, bool) {
    let files = Dir::new(command, Some(true));
    let dir = files.path();
    let card = Card::default();
    card.resets.set(false);
    card.asked.set(true);
    card.ones.set(ones);
    *card.kernel.borrow_mut() = Some(dir.join("reset"));
    let function = Function::file_backed(dir).unwrap();
    let shown = kernel_reset_behind(&function, &card);
    (shown, function.register().command().unwrap() == QUIET)
}

#[test]
fn the_kernel_s_reset_is_shown_by_values_alone_and_leaves_bus_mastering_clear() {
    for command in [QUIET, LIVE] {
        for ones in [0, 1, 5] {
            let (shown, clear) = kernel_reset(command, ones);
            assert!(shown.is_ok(), "{command:#x} {ones}: {shown:?}");
            assert!(clear, "{command:#x} {ones}");
        }
        let (shown, _) = kernel_reset(command, usize::MAX);
        let refused = shown.expect_err("all ones is no answer").to_string();
        assert!(refused.contains("DEV_STS reads all ones"), "{refused}");
    }
}
