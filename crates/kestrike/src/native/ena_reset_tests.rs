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
        } else if self.ends.get() && self.resetting.replace(false) {
            self.events.set(false);
            self.receives.set(false);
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

/// A reset whose every register reads back whole is refused where the function still shows a request of its own pending: the walk asks the function once, behind its read-back, and returns that answer's refusal. The case's pending answer is a refusal only from the moment at which, behind the zero write, the last status read shows ready alone and each of the six queue addresses was read zero; ahead of that moment it answers that no request is pending, so a walk that asks early and keeps its answer is shown, and the case fails. The six registers are held as a set, since no contract gives the read-back an order. The premise stands in the case: both writes, and a card that writes no more.
///
/// The case rejects a read-back that does not ask whether a request is pending, one that asks and drops the answer, and one that asks ahead of its last read of the status or of a queue address.
#[test]
fn a_request_still_pending_behind_a_reset_that_reads_back_is_refused() {
    let planted = Planted::default();
    let acts = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&acts);
    let observer = move |act| seen.borrow_mut().push(act);
    *planted.card.observer.borrow_mut() = Some(Box::new(observer));
    // Whether the read-back is whole now: behind the zero write, the last value read of the status is ready alone and of each queue address zero.
    let whole = || {
        let acts = acts.borrow();
        let zero = acts.iter().rposition(|act| *act == Act::Control(0));
        let behind = zero.map_or(&[][..], |zero| &acts[zero..]);
        let last = |register: Register| {
            behind.iter().rev().find_map(|act| match act {
                Act::Read(read, value) if *read == register => Some(*value),
                _ => None,
            })
        };
        let quiet = QUEUE_ADDRESSES
            .into_iter()
            .all(|queue| last(queue) == Some(0));
        last(Register::DevSts) == Some(READY) && quiet
    };
    let asked = RefCell::new(Vec::new());
    let pending = || {
        let whole = whole();
        asked.borrow_mut().push(whole);
        match whole {
            true => Err(io::ErrorKind::TimedOut.into()),
            false => Ok(()),
        }
    };
    let shown = reset_shown(|| Ok(QUIET), pending, &planted, |_| {});
    assert_eq!(
        *asked.borrow(),
        [true],
        "the function is asked once whether a request is pending, behind the status and the six queue addresses read back"
    );
    let stayed = "Transactions Pending stayed set through its wait".to_owned();
    assert_eq!(shown, Err((At::ReadBack, stayed)));
    let writes = [Act::Control(DEV_RESET), Act::Control(0)];
    assert_eq!(planted.card.acts(), writes, "premise: the reset is written");
    assert!(!planted.card.writes(), "premise: the card writes no more");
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
