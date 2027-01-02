use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::{
    DEV_RESET, DeviceRegisters, QUEUE_ADDRESSES, RESET_IN_PROGRESS, Register, kernel_reset_behind,
    reset_behind, reset_shown,
};
use crate::native::ReleaseStage;
use crate::native::pci::{Command, Function, Why};
use crate::native::pci_tests::Dir;

const VERSION: u32 = 0x0000_000a;
const CONTROLLER: u32 = 0x0100_0001;
const CAPS: u32 = 0x0000_3002;
const READY: u32 = 0x1;

type Observer = Box<dyn FnMut(Act)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    DriverStop,
    Control(u32),
    Release(ReleaseStage),
}

/// A device that ignores the bus-master enable: its event queue writes until its own reset, and its receive queue until that reset or an answered delete.
pub(crate) struct Card {
    events: Cell<bool>,
    receives: Cell<bool>,
    resetting: Cell<bool>,
    pub(crate) resets: Cell<bool>,
    /// The `reset` of the function whose reset by the kernel quiets the card, where a case names one: a descriptor opened ahead of the reset, so a read of it asks the allocator for nothing.
    kernel: RefCell<Option<File>>,
    asked: Cell<bool>,
    /// The reads that answer all ones behind the kernel's reset, each of which takes one from the count.
    pub(crate) ones: Cell<usize>,
    ends: Cell<bool>,
    pub(crate) deletes: Cell<bool>,
    acts: RefCell<Vec<Act>>,
    given: RefCell<Vec<ReleaseStage>>,
    pub(crate) observer: RefCell<Option<Observer>>,
    /// What every read of a register fails with, where a case sets it.
    pub(crate) unread: Cell<Option<fn() -> io::Error>>,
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
            deletes: Cell::new(true),
            acts: RefCell::default(),
            given: RefCell::default(),
            observer: RefCell::default(),
            unread: Cell::new(None),
        }
    }
}

impl Card {
    fn act(&self, act: Act) {
        self.acts.borrow_mut().push(act);
        if let Some(observer) = self.observer.borrow_mut().as_mut() {
            observer(act);
        }
    }

    pub(crate) fn probed(&self) {
        self.events.set(true);
        self.acts.borrow_mut().clear();
        self.given.borrow_mut().clear();
    }

    pub(crate) fn started(&self) {
        self.receives.set(true);
    }

    pub(crate) fn driver_stopped(&self) {
        self.act(Act::DriverStop);
        if self.deletes.get() {
            self.receives.set(false);
        }
    }

    /// Makes the card one that the kernel's reset of the function in `dir` quiets. The card reads that function's `reset` through a descriptor it opens here.
    pub(crate) fn reset_by_kernel(&self, dir: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let reset = dir.join("reset");
        // The kernel's file takes writes alone. The card is the case's own reader of it.
        let readable = std::fs::set_permissions(&reset, std::fs::Permissions::from_mode(0o600));
        let reset = readable.and_then(|()| File::open(reset));
        *self.kernel.borrow_mut() = Some(reset.expect("the function's reset file opens"));
    }

    /// Whether the kernel reset the function: its `reset` holds the byte `1` of the kernel's write, and nothing else. A file that cannot be read, or that holds other bytes, is no reset.
    pub(crate) fn kernel_reset(&self) -> bool {
        use std::os::unix::fs::FileExt;
        let written = |reset: &File| {
            let mut read = [0; 2];
            matches!(reset.read_at(&mut read, 0), Ok(1) if read[0] == b'1')
        };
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
}

impl DeviceRegisters for Card {
    fn read(&self, register: Register) -> io::Result<u32> {
        if let Some(error) = self.unread.get() {
            return Err(error());
        }
        let kernel = self.kernel_reset();
        if kernel && self.ones.get() > 0 {
            self.ones.set(self.ones.get() - 1);
            return Ok(u32::MAX);
        }
        Ok(match register {
            Register::Version => VERSION,
            Register::ControllerVersion => CONTROLLER,
            Register::Caps => CAPS,
            Register::DevSts if self.resetting.get() || kernel && self.asked.get() => {
                READY | RESET_IN_PROGRESS
            }
            Register::DevSts => READY,
            address if QUEUE_ADDRESSES.contains(&address) && self.writes() => 0x7f40_1000,
            _ => 0,
        })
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
    let pause = |_| {
        pauses += 1;
        Ok(())
    };
    let shown = reset_shown(command, || Ok(()), planted, pause);
    let shown = shown.map_err(|(_, why)| why.to_string());
    (shown, planted.card.acts(), pauses)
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

/// A pause that answers an error ends the walk at the reset, not shown, with that error, at the first pause
/// of the wait for the reset's begin and at the first pause of the wait for its end, and `DEV_STS` is not read
/// behind a pause that was not made. The error is the one a host's system call policy gives a wait it turns
/// down.
///
/// The case rejects a wait that goes on reading behind a pause it could not make, and a walk that takes the
/// end of a wait by an error for the reset's begin or its end.
#[test]
fn a_pause_that_answers_an_error_ends_the_walk_not_shown_at_either_wait() {
    let begun = vec![Act::Control(DEV_RESET)];
    let ended = vec![Act::Control(DEV_RESET), Act::Control(0)];
    // The pauses that are made ahead of the one that is turned down, the writes of the walk, and its reads
    // of `DEV_STS`: one ahead of the write, and one behind each pause that was made.
    for (made, writes, reads) in [(0, begun, 1), (1, ended, 2)] {
        let planted = Planted::default();
        let mut pauses = 0;
        let pause = |_| {
            pauses += 1;
            match pauses > made {
                true => Err(io::Error::from_raw_os_error(libc::EPERM)),
                false => Ok(()),
            }
        };
        let walked = reset_shown(|| Ok(QUIET), || Ok(()), &planted, pause);
        let (at, why) = walked.expect_err("a pause was turned down");
        assert_eq!(at, super::At::Reset, "{made}");
        let why = crate::native::pci::Unallocated(&why).to_string();
        assert_eq!(
            why, "the reset's wait: permission denied (os error 1)",
            "{made}"
        );
        assert_eq!(planted.card.acts(), writes, "{made}");
        let status = |read: &&Register| **read == Register::DevSts;
        assert_eq!(
            planted.reads.borrow().iter().filter(status).count(),
            reads,
            "{made}"
        );
    }
}

/// A look for a pending request that answers an error, behind a reset that began and ended, ends the walk at
/// its read-back, not shown, with that error: the pause of that look's wait comes back so where the host turns
/// it down. Both writes of the reset were made.
///
/// The case rejects a read-back that takes a look it could not make for a function with no request pending.
#[test]
fn a_look_for_a_pending_request_that_answers_an_error_ends_the_read_back_not_shown() {
    let planted = Planted::default();
    let unmade = || Err(io::Error::from_raw_os_error(libc::EPERM));
    let walked = reset_shown(|| Ok(QUIET), unmade, &planted, |_| Ok(()));
    let (at, why) = walked.expect_err("the look was turned down");
    assert_eq!(at, super::At::ReadBack);
    assert_eq!(
        crate::native::pci::Unallocated(&why).to_string(),
        "Transactions Pending: permission denied (os error 1)"
    );
    let both = vec![Act::Control(DEV_RESET), Act::Control(0)];
    assert_eq!(planted.card.acts(), both);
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
fn kernel_reset(command: u16, ones: usize) -> (Result<(), Why>, bool) {
    let files = Dir::new(command, Some(true));
    let dir = files.path();
    let card = Card::default();
    card.resets.set(false);
    card.asked.set(true);
    card.ones.set(ones);
    card.reset_by_kernel(dir);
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
