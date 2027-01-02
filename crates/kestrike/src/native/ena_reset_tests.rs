use std::cell::{Cell, RefCell};
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::{
    DEV_RESET, DeviceRegisters, QUEUE_ADDRESSES, RESET_IN_PROGRESS, Register, kernel_reset_behind,
    reset_behind, reset_shown,
};
use crate::native::ReleaseStage;
use crate::native::pci::{Command, Function};
use crate::native::pci_tests::{Dir, MALFORMED, relist, rewritten};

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
    pub(crate) kernel: RefCell<Option<PathBuf>>,
    asked: Cell<bool>,
    ones: Cell<usize>,
    ends: Cell<bool>,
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
            deletes: Cell::new(true),
            acts: RefCell::default(),
            given: RefCell::default(),
            observer: RefCell::default(),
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
}

impl DeviceRegisters for Card {
    fn read(&self, register: Register) -> io::Result<u32> {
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

/// Neither reset of a network function is shown over a function whose list the reading turns away, row by row of [`MALFORMED`]. The reset through the device's registers is made and read back, and its last read, of the function's pending request, fails in the words of what was read, over a Device Status that reads Transactions Pending clear where a walk that took the bad input would read it. The kernel's reset is refused `Unsupported` ahead of any write to `reset`: the function's open kept no reset bit, over Device Capabilities that read bit 28 set where such a walk would read them.
///
/// The case rejects a reset whose read-back takes "no request pending" from a word the register did not give, and a kernel's reset asked of a function that bytes of another register held capable of it.
#[test]
fn a_reset_over_a_function_that_the_reading_turns_away_is_not_shown() {
    let seen = MALFORMED.map(|(what, relisted, _)| {
        let files = rewritten(QUIET, relisted);
        let command = Command::file_backed(files.path()).unwrap();
        let card = Card::default();
        let own = reset_behind(&command, &card).map_err(|e| e.to_string());
        let kernel = Card::default();
        kernel.resets.set(false);
        *kernel.kernel.borrow_mut() = Some(files.path().join("reset"));
        let function = Function::file_backed(files.path()).unwrap();
        let asked = kernel_reset_behind(&function, &kernel).map_err(|e| e.kind());
        let reached = (card.acts(), kernel.acts());
        (what, own, reached, asked, files.reset_written())
    });
    let required = MALFORMED.map(|(what, _, why)| {
        let own = Err(format!("Transactions Pending: {why}"));
        let writes = vec![Act::Control(DEV_RESET), Act::Control(0)];
        let unsupported = Err(io::ErrorKind::Unsupported);
        let reached = (writes, vec![Act::Control(0)]);
        (what, own, reached, unsupported, String::new())
    });
    assert_eq!(seen, required);
}

/// The kernel's own reset over a function whose open read the fixture's list, which advertises the reset, with `config` rewritten ahead of the `from`th read of the command register that the reset makes, counted from 1: the status word comes to read all ones. Where `until` names a later read of that register, the status word is written back ahead of it. It gives what the reset came to, the writes of the card's registers, what was written to `reset`, and the count of the reads of the command register: the clear makes two, and each read-back one.
fn kernel_reset_relisted(
    from: usize,
    until: Option<usize>,
) -> (Result<(), String>, Vec<Act>, String, usize) {
    let files = Dir::new(LIVE, Some(true));
    let dir = files.path().to_owned();
    let card = Card::default();
    card.resets.set(false);
    card.asked.set(true);
    *card.kernel.borrow_mut() = Some(dir.join("reset"));
    let function = Function::file_backed(&dir).unwrap();
    let commands = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&commands);
    function.read_with(move |_, at| {
        if at == 0x04 {
            let read = 1 + counted.fetch_add(1, Ordering::Relaxed);
            if read == from {
                relist(&dir, |config| config[0x06..0x08].fill(0xff));
            }
            if Some(read) == until {
                relist(&dir, |config| {
                    config[0x06..0x08].copy_from_slice(&[0x10, 0])
                });
            }
        }
        Ok(())
    });
    let shown = kernel_reset_behind(&function, &card).map_err(|e| e.to_string());
    let commands = commands.load(Ordering::Relaxed);
    (shown, card.acts(), files.reset_written(), commands)
}

/// A list that turns malformed behind a good open is met by each check of the kernel's reset, and the operations that were reached stand beside each refusal. The open read a list that advertises the reset and kept the bit, so the kernel's `reset` file is written in every row. In the first row the status word reads all ones from the clear on: the clear is written and reads back, its wait refuses in the words of what was read, and no read-back follows. In the second it reads so from the first read-back on: the clear's wait passes, and each of the 21 read-backs refuses. In the third it reads so at the first read-back alone: that one refuses, and the second, on a list that reads whole again, shows the reset.
///
/// The case rejects a reset that takes the answer of its open for the list as it stands at its waits, which is shown in all three rows; one that gives up at the first read-back that refuses, which fails the third; and a table of roads that names these waits as not reached.
#[test]
fn a_list_that_turns_malformed_behind_a_good_open_is_met_by_each_check_of_the_kernel_s_reset() {
    let ones = "the status word reads all ones";
    let reached = |commands| (vec![Act::Control(0)], "1".to_owned(), commands);
    let (shown, acts, written, commands) = kernel_reset_relisted(1, None);
    assert_eq!(shown, Err(ones.to_owned()), "from the clear on");
    assert_eq!((acts, written, commands), reached(2), "from the clear on");
    let (shown, acts, written, commands) = kernel_reset_relisted(3, None);
    let refused = Err(format!("Transactions Pending: {ones}"));
    assert_eq!(shown, refused, "from the first read-back on");
    assert_eq!(
        (acts, written, commands),
        reached(23),
        "from the first read-back on"
    );
    let (shown, acts, written, commands) = kernel_reset_relisted(3, Some(4));
    assert_eq!(shown, Ok(()), "at the first read-back alone");
    assert_eq!(
        (acts, written, commands),
        reached(4),
        "at the first read-back alone"
    );
}
