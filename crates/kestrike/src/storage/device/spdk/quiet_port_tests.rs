use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::time::Duration;

use super::super::quiet::{Config, OnHost, Shown};
use super::{Certificate, Port, Refusal, Registers, Step, admitted};
use crate::bind::{InstanceMark, SysfsKernel};
use crate::native::pci_tests::{
    AGAIN, Dir, History, MALFORMED, PENDING, READING, RESET_BIT, Reads, UNLISTED_AHEAD, WALK,
    lived, offsets, pauses, relist, set_pending,
};
use crate::native::{
    Began, Command, DEV_RESET, DeviceFile, DeviceRegisters, QUEUE_ADDRESSES, RESET_IN_PROGRESS,
    Register, Unopened,
};

pub(crate) const LEFT: u16 = 0x0016;
const OPENED: u16 = 0x0012;
const VERSION: u32 = 0x0000_000a;
const CONTROLLER: u32 = 0x0100_0001;
const CAPS: u32 = 0x0000_3028;
const READY: u32 = 0x0000_0001;
const RESETTING: u32 = 0x0000_0009;
const SERVING: [u32; 6] = [
    0x7f40_0000,
    0x0000_0001,
    0x7f40_1000,
    0x0000_0001,
    0x7f40_2000,
    0x0000_0001,
];
const BOOT: &str = "0f2c7e9a-5b1d-4c3e-8a6f-9d0b1c2e3f4a";
pub(crate) const MARK: u64 = 0x5eed;
pub(crate) const ADDRESS: &str = "0000:00:06.0";
const EXCHANGED: &str =
    "the function behind the open shows another instance mark than its bind recorded";

const _: () = {
    trait AmbiguousIfClone<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfClone<()> for T {}
    impl<T: Clone> AmbiguousIfClone<u8> for T {}
    let _ = <Certificate as AmbiguousIfClone<_>>::item;
};

/// The host's own network function reads its `config` through [`Shown`], held at build time: the function item below exists only for a port whose `Config` is `Shown`, and it is named for the port of a host. A host's port that gave a bare [`Command`] would keep no answer of its shape step, and its waits would read Transactions Pending wherever the list led by then.
const _: () = {
    fn read_through_shown<P: Port<Config = Shown>>() {}
    let _ = read_through_shown::<OnHost<'static, SysfsKernel>>;
};

#[derive(Debug, Clone, Copy)]
enum Planted {
    Reads(u32),
    Fails,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flag {
    Set,
    Clear,
    Fails,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closing {
    DeviceFile,
    Config,
}

pub(crate) type Answer = fn() -> Unopened;

type Relisted = fn(&mut Vec<u8>);

fn failed() -> io::Error {
    io::ErrorKind::BrokenPipe.into()
}

#[derive(Clone)]
pub(crate) struct Scene {
    command: u16,
    pub(crate) flr: bool,
    unconfigured: bool,
    relisted: Option<Relisted>,
    /// Rewrites the bytes of the function's `config` at the device file's open, behind the shape step's read of them.
    relisted_at_open: Option<Relisted>,
    /// Rewrites the bytes of the function's `config` in each pause of a wait for Transactions Pending, between two of that wait's reads of Device Status.
    relisted_in_pause: Option<Relisted>,
    /// Rewrites the bytes of the function's `config` at the write that ends the device's reset, between the wait ahead of the reset and the certificate's.
    relisted_behind_reset: Option<Relisted>,
    /// The history of the function's list that the proof's reads of `config` run under, on the clock of the PCI cases, in the stage it names: the shape step stands ahead of every read of the command register, the wait behind the open behind the first, and the certificate's wait behind the third. A scene with a history names no rewrite for a pause.
    history: Option<History>,
    pub(crate) unopened: Option<Answer>,
    pub(crate) behind_open: u16,
    pub(crate) mark_behind_open: Option<u64>,
    reset_flag: Flag,
    version: u32,
    controller: u32,
    caps: u32,
    status: u32,
    queues: [u32; 6],
    forgets: bool,
    pub(crate) starts: Option<Duration>,
    pub(crate) ends: Option<Duration>,
    planted: Vec<(Register, usize, Planted)>,
    recommanded: Option<(usize, u16)>,
    pending_behind_open: bool,
    pending_from: Option<usize>,
    write_fails: Option<usize>,
    close_fails: Option<Closing>,
    config_fails: Option<usize>,
    lift_fails: bool,
}

impl Scene {
    pub(crate) fn killed() -> Self {
        Self {
            command: LEFT,
            flr: true,
            unconfigured: false,
            relisted: None,
            relisted_at_open: None,
            relisted_in_pause: None,
            relisted_behind_reset: None,
            history: None,
            unopened: None,
            behind_open: OPENED,
            mark_behind_open: Some(MARK),
            reset_flag: Flag::Set,
            version: VERSION,
            controller: CONTROLLER,
            caps: CAPS,
            status: READY,
            queues: SERVING,
            forgets: true,
            starts: Some(Duration::from_millis(5)),
            ends: Some(Duration::from_millis(5)),
            planted: Vec::new(),
            recommanded: None,
            pending_behind_open: false,
            pending_from: None,
            write_fails: None,
            close_fails: None,
            config_fails: None,
            lift_fails: false,
        }
    }
}

#[derive(Default)]
struct Seen {
    log: RefCell<Vec<&'static str>>,
    clock: Cell<Duration>,
    writes: RefCell<Vec<u32>>,
    opened: Cell<bool>,
    reset_at: Cell<Option<Duration>>,
    back_at: Cell<Option<Duration>>,
    reads: RefCell<Vec<Register>>,
    killed_ahead_of: Cell<Option<usize>>,
    /// The reads of `config` that the proof made in the stage of the scene's history.
    config_reads: RefCell<Option<Reads>>,
}

impl Seen {
    fn note(&self, call: &'static str) {
        let mut log = self.log.borrow_mut();
        assert_ne!(self.killed_ahead_of.get(), Some(log.len()), "killed");
        log.push(call);
    }
}

pub(crate) struct Double {
    dir: Rc<Dir>,
    scene: Scene,
    seen: Rc<Seen>,
}

impl Double {
    pub(crate) fn over(scene: Scene) -> Self {
        Self {
            dir: Rc::new(Dir::new(scene.command, Some(scene.flr))),
            scene,
            seen: Rc::default(),
        }
    }

    pub(crate) fn log(&self) -> Vec<&'static str> {
        self.seen.log.borrow().clone()
    }

    pub(crate) fn writes(&self) -> Vec<u32> {
        self.seen.writes.borrow().clone()
    }

    pub(crate) fn paused(&self, interval: Duration) {
        self.seen.clock.set(self.seen.clock.get() + interval);
    }
}

impl Port for Double {
    type Config = Opened;
    type Registers = Scripted;

    fn config(&self) -> io::Result<Opened> {
        self.seen.note("config: open");
        let command = Command::file_backed(self.dir.path())?;
        if let Some(history) = self.scene.history {
            let reads = lived(&command, self.dir.path(), history);
            *self.seen.config_reads.borrow_mut() = Some(reads);
        } else {
            let (dir, relisted) = (self.dir.path().to_owned(), self.scene.relisted_in_pause);
            command.pause_with(move || {
                if let Some(relisted) = relisted {
                    relist(&dir, relisted);
                }
            });
        }
        Ok(Opened {
            command: Shown::over(command, Began::Walk),
            seen: Rc::clone(&self.seen),
            close_fails: self.scene.close_fails == Some(Closing::Config),
            reads: Cell::new(0),
            read_fails: self.scene.config_fails,
        })
    }

    fn registers(&self) -> Result<Scripted, Unopened> {
        self.seen.note("device file: open");
        if let Some(unopened) = self.scene.unopened {
            return Err(unopened());
        }
        self.dir.set_command(self.scene.behind_open);
        self.seen.opened.set(true);
        if self.scene.pending_behind_open {
            set_pending(self.dir.path(), true);
        }
        if let Some(relisted) = self.scene.relisted_at_open {
            relist(self.dir.path(), relisted);
        }
        Ok(Scripted {
            scene: self.scene.clone(),
            seen: Rc::clone(&self.seen),
            function: Rc::clone(&self.dir),
        })
    }

    fn mark(&self) -> Option<InstanceMark> {
        self.seen.note("function: mark");
        let shown = match self.seen.opened.get() {
            true => self.scene.mark_behind_open,
            false => Some(MARK),
        };
        shown.map(InstanceMark::of)
    }

    fn address(&self) -> &str {
        ADDRESS
    }
}

pub(crate) struct Opened {
    command: Shown,
    seen: Rc<Seen>,
    close_fails: bool,
    reads: Cell<usize>,
    read_fails: Option<usize>,
}

impl Opened {
    fn read(&self) -> io::Result<()> {
        let nth = self.reads.replace(self.reads.get() + 1);
        match self.read_fails == Some(nth) {
            true => Err(failed()),
            false => Ok(()),
        }
    }
}

impl Config for Opened {
    fn flr(&self) -> io::Result<bool> {
        self.seen.note("config: shape");
        self.read()?;
        self.command.flr()
    }

    fn command(&self) -> io::Result<u16> {
        self.seen.note("config: command");
        self.read()?;
        self.command.command()
    }

    fn no_request_pending(&self) -> io::Result<()> {
        self.seen.note("config: pending");
        self.read()?;
        self.command.no_request_pending()
    }

    fn close(self) -> io::Result<()> {
        self.seen.note("config: close");
        let closed = self.command.close();
        match self.close_fails {
            true => Err(failed()),
            false => closed,
        }
    }
}

pub(crate) struct Scripted {
    scene: Scene,
    seen: Rc<Seen>,
    function: Rc<Dir>,
}

impl Scripted {
    fn resetting(&self) -> bool {
        let now = self.seen.clock.get();
        match (self.seen.reset_at.get(), self.seen.back_at.get()) {
            (None, None) => self.scene.status & RESET_IN_PROGRESS != 0,
            (Some(reset), None) => self.scene.starts.is_some_and(|span| now >= reset + span),
            (_, Some(back)) => self.scene.ends.is_none_or(|span| now < back + span),
        }
    }

    fn value(&self, register: Register) -> u32 {
        let queue = QUEUE_ADDRESSES.iter().position(|queue| *queue == register);
        match (register, queue) {
            (_, Some(_)) if self.scene.forgets && self.seen.back_at.get().is_some() => 0,
            (_, Some(queue)) => self.scene.queues[queue],
            (Register::Version, _) => self.scene.version,
            (Register::ControllerVersion, _) => self.scene.controller,
            (Register::Caps, _) => self.scene.caps,
            _ => match self.resetting() {
                true => self.scene.status | RESET_IN_PROGRESS,
                false => self.scene.status & !RESET_IN_PROGRESS,
            },
        }
    }
}

fn call(register: Register) -> &'static str {
    match register {
        Register::Version => "registers: VERSION",
        Register::ControllerVersion => "registers: CONTROLLER_VERSION",
        Register::Caps => "registers: CAPS",
        Register::DevSts => "registers: DEV_STS",
        Register::AqBaseLo => "registers: AQ_BASE_LO",
        Register::AqBaseHi => "registers: AQ_BASE_HI",
        Register::AcqBaseLo => "registers: ACQ_BASE_LO",
        Register::AcqBaseHi => "registers: ACQ_BASE_HI",
        Register::AenqBaseLo => "registers: AENQ_BASE_LO",
        Register::AenqBaseHi => "registers: AENQ_BASE_HI",
    }
}

impl DeviceRegisters for Scripted {
    fn read(&self, register: Register) -> io::Result<u32> {
        self.seen.note(call(register));
        let mut reads = self.seen.reads.borrow_mut();
        let nth = reads.iter().filter(|read| **read == register).count();
        reads.push(register);
        if let Some((_, command)) =
            (self.scene.recommanded).filter(|(at, _)| register == Register::DevSts && *at == nth)
        {
            self.function.set_command(command);
        }
        if register == Register::DevSts && self.scene.pending_from == Some(nth) {
            set_pending(self.function.path(), true);
        }
        let mut planted = self.scene.planted.iter();
        match planted.find(|(of, at, _)| (*of, *at) == (register, nth)) {
            Some((_, _, Planted::Reads(value))) => Ok(*value),
            Some((_, _, Planted::Fails)) => Err(failed()),
            None => Ok(self.value(register)),
        }
    }

    fn control(&self, value: u32) -> io::Result<()> {
        self.seen.note(match value {
            DEV_RESET => "registers: DEV_CTL written 1",
            0 => "registers: DEV_CTL written 0",
            _ => "registers: DEV_CTL written another value",
        });
        let nth = self.seen.writes.borrow().len();
        if self.scene.write_fails == Some(nth) {
            return Err(failed());
        }
        self.seen.writes.borrow_mut().push(value);
        let now = Some(self.seen.clock.get());
        match value & DEV_RESET {
            0 => {
                self.seen.back_at.set(now);
                if let Some(relisted) = self.scene.relisted_behind_reset {
                    relist(self.function.path(), relisted);
                }
            }
            _ => {
                self.seen.reset_at.set(now);
                self.seen.back_at.set(None);
            }
        }
        Ok(())
    }
}

impl Registers for Scripted {
    fn reset_flag(&self) -> io::Result<bool> {
        self.seen.note("device file: reset flag");
        match self.scene.reset_flag {
            Flag::Set => Ok(true),
            Flag::Clear => Ok(false),
            Flag::Fails => Err(failed()),
        }
    }

    fn close(self) -> io::Result<()> {
        self.seen.note("device file: close");
        match self.scene.close_fails {
            Some(Closing::DeviceFile) => Err(failed()),
            _ => Ok(()),
        }
    }
}

type Proof = fn(
    &Double,
    &mut dyn FnMut(Duration),
    &mut dyn FnMut(Certificate) -> io::Result<()>,
) -> Result<(), Refusal>;

fn proved(
    double: &Double,
    pause: &mut dyn FnMut(Duration),
    lift: &mut dyn FnMut(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    admitted(double, InstanceMark::of(MARK), pause, lift)
}

fn certified_unread(
    _: &Double,
    _: &mut dyn FnMut(Duration),
    lift: &mut dyn FnMut(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    let certificate = Certificate {
        address: ADDRESS.to_owned(),
        mark: InstanceMark::of(MARK),
    };
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

#[derive(Debug, PartialEq, Eq)]
struct Left {
    refused: Option<(Step, String)>,
    certificate: Option<(String, InstanceMark)>,
    mark: bool,
    writes: Vec<u32>,
    command: Option<u16>,
    waited: Duration,
    log: Vec<&'static str>,
}

fn left_by(scene: Scene, prove: Proof) -> Left {
    read_by(scene, prove).0
}

/// What `prove` left over `scene`, with the offsets of the reads of `config` that it made in the stage of the scene's history and the pauses among them.
fn read_by(scene: Scene, prove: Proof) -> (Left, Vec<u64>, usize) {
    let double = Double::over(scene);
    let (dir, scene, seen) = (&double.dir, &double.scene, &double.seen);
    let mark = dir.path().join("mark");
    fs::write(&mark, BOOT).unwrap();
    if scene.unconfigured {
        fs::remove_file(dir.path().join("config")).unwrap();
    }
    if let Some(relisted) = scene.relisted {
        relist(dir.path(), relisted);
    }
    let mut pause = |interval| seen.clock.set(seen.clock.get() + interval);
    let mut certificate = None;
    let mut lift = |handed: Certificate| {
        seen.note("mark: removal");
        certificate = Some((handed.address, handed.mark));
        if scene.lift_fails {
            return Err(failed());
        }
        match fs::read(&mark)? == BOOT.as_bytes() {
            true => fs::remove_file(&mark),
            false => Err(io::ErrorKind::InvalidData.into()),
        }
    };
    let refused = prove(&double, &mut pause, &mut lift).err();
    let left = Left {
        refused: refused.map(|refusal| (refusal.step, refusal.why)),
        certificate,
        mark: fs::read(&mark).is_ok_and(|held| held == BOOT.as_bytes()),
        writes: seen.writes.borrow().clone(),
        command: dir.command_read(),
        waited: seen.clock.get(),
        log: seen.log.borrow().clone(),
    };
    let reads = seen.config_reads.borrow().clone().unwrap_or_default();
    (left, offsets(&reads), pauses(&reads))
}

fn refuses_by(
    prove: Proof,
    scene: Scene,
    (step, why): (Step, &str),
    writes: &[u32],
    command: u16,
) -> Left {
    let left = left_by(scene, prove);
    assert!(left.mark, "the mark was lifted: {:?}", left.refused);
    let refused = left.refused.as_ref();
    let refused = refused.map(|(step, why)| (*step, why.as_str()));
    assert_eq!(refused, Some((step, why)), "the refusal");
    assert_eq!(left.writes, writes, "the writes of DEV_CTL");
    assert_eq!(left.command, Some(command), "the command register");
    left
}

fn refuses(scene: Scene, refusal: (Step, &str), writes: &[u32]) -> Left {
    let command = scene.behind_open;
    refuses_by(proved, scene, refusal, writes, command)
}

pub(crate) const ORDER: [&str; 29] = [
    "config: open",
    "config: shape",
    "device file: open",
    "function: mark",
    "device file: reset flag",
    "config: command",
    "config: pending",
    "config: command",
    "registers: VERSION",
    "registers: CONTROLLER_VERSION",
    "registers: CAPS",
    "registers: DEV_STS",
    "registers: DEV_CTL written 1",
    "registers: DEV_STS",
    "registers: DEV_STS",
    "registers: DEV_STS",
    "registers: DEV_CTL written 0",
    "registers: DEV_STS",
    "registers: DEV_STS",
    "registers: DEV_STS",
    "registers: DEV_STS",
    "registers: AQ_BASE_LO",
    "registers: AQ_BASE_HI",
    "registers: ACQ_BASE_LO",
    "registers: ACQ_BASE_HI",
    "registers: AENQ_BASE_LO",
    "registers: AENQ_BASE_HI",
    "config: command",
    "config: pending",
];

const CLOSES: [&str; 3] = ["device file: close", "config: close", "mark: removal"];

pub(crate) const WRITES: [u32; 2] = [DEV_RESET, 0];

fn order() -> Vec<&'static str> {
    ORDER.into_iter().chain(CLOSES).collect()
}

pub(crate) fn calls() -> Vec<&'static str> {
    ORDER.into_iter().chain(CLOSES).take(31).collect()
}

fn named() -> Option<(String, InstanceMark)> {
    Some((ADDRESS.to_owned(), InstanceMark::of(MARK)))
}

fn status_reads(left: &Left) -> usize {
    let reads = left
        .log
        .iter()
        .filter(|call| **call == "registers: DEV_STS");
    reads.count()
}

#[test]
fn the_proof_resets_the_device_by_two_writes_in_the_table_s_order_and_lifts_the_mark_last() {
    let left = left_by(Scene::killed(), proved);
    println!("the order log of the passing case:");
    for (at, call) in left.log.iter().enumerate() {
        println!("{:>2}  {call}", at + 1);
    }
    let expected = Left {
        refused: None,
        certificate: named(),
        mark: false,
        writes: WRITES.to_vec(),
        command: Some(OPENED),
        waited: Duration::from_millis(14),
        log: order(),
    };
    assert_eq!(left, expected);
}

#[test]
fn a_device_whose_queue_addresses_read_zero_behind_the_open_is_reset_all_the_same() {
    let scene = Scene {
        queues: [0; 6],
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!(left.refused, None);
    assert_eq!((left.certificate, left.mark), (named(), false));
    assert_eq!(left.writes, WRITES);
    assert_eq!(left.log, order());
}

#[test]
fn each_wait_passes_on_its_last_permitted_read() {
    let scene = Scene {
        starts: Some(Duration::from_secs(2)),
        ends: Some(Duration::from_secs(2)),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!(left.refused, None);
    assert_eq!(status_reads(&left), 408, "1 + 203 + 203 + 1");
    assert_eq!((left.certificate, left.mark), (named(), false));
    assert_eq!(left.writes, WRITES);
    assert_eq!(left.waited, Duration::from_millis(4_010));
}

#[test]
fn a_function_whose_config_cannot_be_opened_is_refused_at_its_open() {
    let scene = Scene {
        unconfigured: true,
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    let why = "No such file or directory (os error 2)".to_owned();
    assert_eq!(left.refused, Some((Step::Function, why)));
    assert_eq!((left.mark, left.certificate), (true, None));
    assert_eq!(left.log, ["config: open"]);
}

#[test]
fn a_function_that_shows_no_function_level_reset_is_refused_at_its_shape() {
    let scene = Scene {
        flr: false,
        ..Scene::killed()
    };
    let refusal = (Step::Shape, "the function-level-reset bit reads clear");
    let left = refuses_by(proved, scene, refusal, &[], LEFT);
    assert_eq!(left.log, ORDER[..2]);
}

#[test]
fn a_function_that_shows_no_pci_express_capability_is_refused_at_its_shape() {
    let why = "the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";
    let cases: [(Relisted, u16); 3] = [
        (|config| config.fill(0), 0),
        (|config| config.fill(0xff), u16::MAX),
        (|config| config[0x50] = 0x01, LEFT),
    ];
    for (relisted, command) in cases {
        let scene = Scene {
            relisted: Some(relisted),
            ..Scene::killed()
        };
        let left = refuses_by(proved, scene, (Step::Shape, why), &[], command);
        assert_eq!(left.log, ORDER[..2]);
    }
}

/// A function whose list the reading turns away is refused at the shape step, in the words that say what was read, with the device file unopened and nothing written. Each row of [`MALFORMED`] holds Device Capabilities that read bit 28 set where a walk that took the bad input would read them, and a Device Status that reads clear where it would read Transactions Pending.
///
/// The case rejects a proof that takes "can be reset" from a word the register did not give: it opens the device file, resets the device and lifts the mark.
#[test]
fn a_function_that_the_reading_turns_away_is_refused_at_its_shape_in_the_words_of_what_was_read() {
    let seen = MALFORMED.map(|(what, relisted, _)| {
        let scene = Scene {
            relisted: Some(relisted),
            ..Scene::killed()
        };
        let left = left_by(scene, proved);
        (
            what,
            left.mark,
            left.refused,
            left.writes,
            left.command,
            left.log,
        )
    });
    let required = MALFORMED.map(|(what, _, why)| {
        let refused = Some((Step::Shape, why.to_owned()));
        (what, true, refused, vec![], Some(LEFT), ORDER[..2].to_vec())
    });
    assert_eq!(seen, required);
}

/// A function whose list shows no PCI Express capability ahead of that entry is refused at the shape step in the words for such a function, with the device file unopened and nothing written. Each list of [`UNLISTED_AHEAD`] leaves the fixture's capability standing at `0x50`, with bit 28 of its Device Capabilities set and its Transactions Pending clear.
///
/// The case rejects a proof whose reading follows a list past a status word that lists none, past a pointer or an id of all ones, into the header, or round a circle, and so reaches the capability behind it.
#[test]
fn a_list_that_shows_no_capability_ahead_of_it_is_refused_at_the_shape() {
    let why = "the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";
    let seen = UNLISTED_AHEAD.map(|(what, relisted)| {
        let scene = Scene {
            relisted: Some(relisted),
            ..Scene::killed()
        };
        let left = left_by(scene, proved);
        (
            what,
            left.mark,
            left.refused,
            left.writes,
            left.command,
            left.log,
        )
    });
    let required = UNLISTED_AHEAD.map(|(what, _)| {
        let refused = Some((Step::Shape, why.to_owned()));
        (what, true, refused, vec![], Some(LEFT), ORDER[..2].to_vec())
    });
    assert_eq!(seen, required);
}

/// Leads the fixture's list from the entry at `0x40` to a PCI Express capability at `0x90` that advertises function-level reset and reads Transactions Pending clear, with the bytes of the capability at `0x50` as they stood but for its Device Status, which reads clear.
const LED_TO_0X90: Relisted = |config| {
    config[0x41] = 0x90;
    config[0x90..0x92].copy_from_slice(&[0x10, 0]);
    config[0x97] = 0x10;
    config[0x5a] = 0;
};

/// Each wait of the proof asks the function's shape for the answer the shape step had, and a list that reads otherwise from the device file's open on ends the proof at the wait behind the command register, with nothing written. The rows: the list leads to a capability at `0x90`, which advertises the reset with nothing pending; the reset bit of the capability at `0x50` reads clear; the status word reads all ones; and the list leads to a capability at `0xf8`, over a word at `0x102` that reads clear.
///
/// In the last row the wait's older walk leads to `0xf8`, and the wait ends ahead of its first poll, in the words that name both places: no word past the 256th byte is read.
///
/// The case rejects a wait that walks the list anew and reads Device Status wherever that walk ends: it reads a clear word at the new place, or at the old one under a shape the step did not judge, and the proof goes on to its reset and lifts the mark.
#[test]
fn a_list_that_reads_otherwise_behind_the_open_is_refused_at_the_wait_behind_the_command_register()
{
    let rows: [(&str, Relisted, &str); 4] = [
        (
            "the list leads to a capability at 0x90",
            LED_TO_0X90,
            "Transactions Pending: the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50",
        ),
        (
            "the reset bit reads clear",
            |config| config[0x57] = 0,
            "Transactions Pending: the function-level-reset bit reads clear",
        ),
        (
            "the status word reads all ones",
            |config| config[0x06..0x08].fill(0xff),
            "Transactions Pending: the status word reads all ones",
        ),
        (
            "the list leads to a capability at 0xf8",
            |config| {
                config[0x41] = 0xf8;
                config[0xf8..0x100].copy_from_slice(&[0x10, 0, 0, 0, 0, 0, 0, 0x10]);
                config.resize(0x104, 0);
            },
            "Transactions Pending: the capability list leads to a PCI Express capability at 0xf8, where the function's shape read it at 0x50",
        ),
    ];
    let seen = rows.map(|(what, relisted, _)| {
        let scene = Scene {
            relisted_at_open: Some(relisted),
            ..Scene::killed()
        };
        let left = left_by(scene, proved);
        (
            what,
            left.mark,
            left.refused,
            left.writes,
            left.command,
            left.log,
        )
    });
    let required = rows.map(|(what, _, why)| {
        let refused = Some((Step::Command, why.to_owned()));
        (
            what,
            true,
            refused,
            vec![],
            Some(OPENED),
            ORDER[..7].to_vec(),
        )
    });
    assert_eq!(seen, required);
}

/// The proof's wait reads the shape once more behind its reads of Device Status. Behind the open the function's Transactions Pending reads set; in the wait's first pause the list comes to lead to a capability at `0x90` and the word at `0x5a` to read clear, so the wait's second read passes on a word that the list no longer leads to. The proof is refused at that wait, with nothing written.
///
/// The case rejects a wait with no reading behind it, which takes that clear word for the function's and goes on to the reset.
#[test]
fn a_list_that_comes_to_lead_elsewhere_inside_the_wait_is_refused_behind_it() {
    let scene = Scene {
        pending_behind_open: true,
        relisted_in_pause: Some(LED_TO_0X90),
        ..Scene::killed()
    };
    let why = "Transactions Pending: the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50";
    let left = refuses(scene, (Step::Command, why), &[]);
    assert_eq!(left.log, ORDER[..7]);
}

/// The certificate's wait asks for the shape step's answer as the first wait does. At the write that ends the device's reset the list comes to lead to a capability at `0x90`, which advertises the reset with nothing pending. The proof is refused at the certificate, behind both writes of the reset, and the mark stands.
///
/// The case rejects a proof that holds its first wait alone to the shape it judged: its certificate reads Transactions Pending wherever the list leads by then.
#[test]
fn a_list_that_leads_elsewhere_behind_the_reset_is_refused_at_the_certificate() {
    let scene = Scene {
        relisted_behind_reset: Some(LED_TO_0X90),
        ..Scene::killed()
    };
    let why = "Transactions Pending: the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50";
    let left = refuses(scene, (Step::Certificate, why), &WRITES);
    assert_eq!(left.log, ORDER);
}

/// The control of the three cases above: the waits ask for the capability's place and its reset bit, and another link of the list that changes is no reason to refuse. From the device file's open on the entry at `0x40` reads another id, and in a second image the capability links on to a new entry at `0xa0`; the capability stands at `0x50` with nothing pending, and the proof passes.
///
/// The case rejects a wait that holds the whole list to what the shape step read.
#[test]
fn another_link_that_changes_behind_the_open_is_no_reason_to_refuse() {
    let rows: [(&str, Relisted); 2] = [
        ("another id at 0x40", |config| config[0x40] = 0x05),
        ("a new entry at 0xa0 behind the capability", |config| {
            config[0x51] = 0xa0;
            config[0xa0..0xa2].copy_from_slice(&[0x05, 0]);
        }),
    ];
    for (what, relisted) in rows {
        let scene = Scene {
            relisted_at_open: Some(relisted),
            ..Scene::killed()
        };
        let left = left_by(scene, proved);
        assert_eq!(left.refused, None, "{what}");
        assert_eq!((left.certificate, left.mark), (named(), false), "{what}");
        assert_eq!(left.log, order(), "{what}");
    }
}

/// What the wait behind the open says where a reading leads to `0x90` and the shape step judged `0x50`.
const LEADS_TO_0X90: &str = "Transactions Pending: the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50";
/// What a wait says where its polls ran out over a bit that read set at each.
const STAYED: &str = "Transactions Pending stayed set through its wait";

/// One move of the list, and two, show the wait behind the open nothing, and the proof ends at the command register with no register of the device read and nothing written. The function's request stays out from the open on: the word at the place the list leads to reads Transactions Pending set, and the word at the place it left reads clear. Each row is a history of the wait's own reads. The older walk takes ticks 0 to 3 and decides its place at tick 2, and its first poll stands at tick 4; behind a clear poll the reading of the whole list takes five ticks, deciding at its third, the wait at the judged place polls behind it, and behind its clear poll stand the reading again and the last read of Device Status.
///
/// The case rejects, row by row: a wait that polls wherever its older walk leads, which reads the orphan's word in the first row, where the row asks that no word is polled at all; a wait that is the older walk and poll alone, which passes each of the other rows; one whose readings and wait stand ahead of the older poll or in its place, which passes the fifth row, a move that lies behind the older poll and around the poll of such a wait; and one with no read of Device Status behind its last reading, which passes the last row.
#[test]
fn one_move_of_the_list_and_two_show_the_wait_behind_the_open_nothing() {
    /// A row's name, its moves, the words of the refusal, the offsets of the wait's reads where the row holds them, and its pauses.
    type Row = (
        &'static str,
        &'static [(u32, u32)],
        &'static str,
        Option<&'static [u64]>,
        usize,
    );
    let rows: [Row; 6] = [
        (
            "around the deciding read of the older walk",
            &[(2, 3)],
            LEADS_TO_0X90,
            Some(&[0x06, 0x34, 0x40, 0x90]),
            0,
        ),
        (
            "from the header read of the older walk on",
            &[(3, u32::MAX)],
            LEADS_TO_0X90,
            Some(&[0x06, 0x34, 0x40, 0x50, 0x5a, 0x06, 0x34, 0x40, 0x90, 0x94]),
            0,
        ),
        (
            "around the older poll and back",
            &[(4, 5)],
            STAYED,
            None,
            99,
        ),
        (
            "from the older poll into the reading behind it",
            &[(4, 8)],
            LEADS_TO_0X90,
            None,
            0,
        ),
        (
            "behind the older poll, around the poll of a wait that reads the list first",
            &[(5, 6)],
            STAYED,
            None,
            99,
        ),
        (
            "around the older poll, and around the poll of the wait at the judged place",
            &[(4, 5), (10, 11)],
            "Transactions Pending: set again at the last read, behind a wait that read it clear",
            None,
            0,
        ),
    ];
    assert!(rows[5].2.ends_with(AGAIN));
    let seen = rows.map(|(what, moves, _, kept, _)| {
        let scene = Scene {
            pending_behind_open: true,
            history: Some(History::of(PENDING, moves).behind(1)),
            ..Scene::killed()
        };
        let (left, reads, pauses) = read_by(scene, proved);
        let held = (left.mark, left.writes.clone(), left.command, left.log.len());
        (what, left.refused, held, kept.map(|_| reads), pauses)
    });
    let required = rows.map(|(what, _, why, reads, pauses)| {
        let refused = Some((Step::Command, why.to_owned()));
        let held = (true, Vec::new(), Some(OPENED), 7);
        (what, refused, held, reads.map(<[u64]>::to_vec), pauses)
    });
    assert_eq!(seen, required);
}

/// Each wait of the proof makes the older walk and its poll first, then the reading of the whole list, the wait at the judged place, the reading again and one read of Device Status more, and the shape step makes the older reading of the reset bit and then the whole reading twice. Over a function with nothing pending the proof passes, and its reads of `config` stand in that order with no pause: fifteen at the shape step, and seventeen in the wait behind the open and in the certificate's.
///
/// The case rejects a proof whose waits read the list ahead of the older poll, one that leaves the last read out or makes it ahead of the reading behind the wait, and a shape step that takes the reset bit from one reading.
#[test]
fn each_wait_of_the_proof_and_its_shape_step_make_the_older_reads_first_and_in_one_order() {
    let shape: Vec<u64> = [READING, READING, READING].concat();
    let wait: Vec<u64> = [
        &WALK[..],
        &[0x5a][..],
        &READING[..],
        &[0x5a][..],
        &READING[..],
        &[0x5a][..],
    ]
    .concat();
    for (stage, reads) in [(0, &shape), (1, &wait), (3, &wait)] {
        let scene = Scene {
            history: Some(History::of(PENDING, &[]).behind(stage)),
            ..Scene::killed()
        };
        let (left, read, pauses) = read_by(scene, proved);
        assert_eq!(left.refused, None, "stage {stage}");
        assert_eq!((&read, pauses), (reads, 0), "stage {stage}");
    }
}

/// The shape step takes the reset bit only where the older reading and two readings of the whole list give one place and one bit, and it opens no device file on a bit that the list did not lead to. The function has no function-level reset: the dword of the capability its list leads to reads bit 28 clear, and the dword at the place the list left reads it set. The older reading takes ticks 0 to 4 and decides its place at tick 2. In the first row the list leaves ahead of the older dword and stays; in the second it leaves around that dword and leads back. Each ends at the shape step with the device file unopened.
///
/// The case rejects a shape step that takes the bit from the older reading alone, or from one whole reading made in its place: it reads the orphan's bit set, opens the device file, at which the kernel can act on the function, and goes on to the reset.
#[test]
fn a_reset_bit_that_the_list_did_not_lead_to_is_refused_at_the_shape_with_the_device_file_unopened()
{
    type Row = (&'static str, &'static [(u32, u32)], &'static str);
    let rows: [Row; 2] = [
        (
            "from the older dword on",
            &[(4, u32::MAX)],
            "the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50",
        ),
        (
            "around the older dword and back",
            &[(4, 5)],
            "the function-level-reset bit reads clear",
        ),
    ];
    for (what, moves, why) in rows {
        let scene = Scene {
            flr: false,
            relisted: Some(RESET_BIT.1),
            history: Some(History::of(RESET_BIT, moves).behind(0)),
            ..Scene::killed()
        };
        let left = refuses_by(proved, scene, (Step::Shape, why), &[], LEFT);
        assert_eq!(left.log, ORDER[..2], "{what}");
    }
}

#[test]
fn a_failed_read_of_the_configuration_space_is_refused_at_its_step() {
    let scene = |nth| Scene {
        config_fails: Some(nth),
        ..Scene::killed()
    };
    let left = refuses_by(proved, scene(0), (Step::Shape, "broken pipe"), &[], LEFT);
    assert_eq!(left.log, ORDER[..2]);
    let why = "the command register: broken pipe";
    let left = refuses(scene(1), (Step::Command, why), &[]);
    assert_eq!(left.log, ORDER[..6]);
    let pending = "Transactions Pending: broken pipe";
    let left = refuses(scene(2), (Step::Command, pending), &[]);
    assert_eq!(left.log, ORDER[..7]);
    let left = refuses(scene(3), (Step::Command, why), &[]);
    assert_eq!(left.log, ORDER[..8]);
    let left = refuses(scene(4), (Step::Certificate, why), &WRITES);
    assert_eq!(left.log, ORDER[..28]);
    let left = refuses(scene(5), (Step::Certificate, pending), &WRITES);
    assert_eq!(left.log, ORDER);
}

#[test]
fn a_busy_group_and_a_refused_request_are_refused_at_the_device_file() {
    let refused = || Unopened::Refused("set-iommu", Some(failed()));
    let cases: [(Answer, &str); 2] = [
        (|| Unopened::Busy, "the group has another holder"),
        (refused, "set-iommu was refused: broken pipe"),
    ];
    for (unopened, why) in cases {
        let scene = Scene {
            unopened: Some(unopened),
            ..Scene::killed()
        };
        let left = refuses_by(proved, scene, (Step::DeviceFile, why), &[], LEFT);
        assert_eq!(left.log, ORDER[..3], "{why}");
    }
}

#[test]
fn a_function_exchanged_between_its_claim_and_the_open_is_refused_behind_the_open_with_nothing_written()
 {
    for (mark_behind_open, what) in [
        (Some(MARK + 1), "another function at the address"),
        (None, "a function whose mark does not read"),
    ] {
        let scene = Scene {
            mark_behind_open,
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::DeviceFile, EXCHANGED), &[]);
        assert_eq!(left.log, ORDER[..4], "{what}");
    }
}

#[test]
fn an_open_whose_reset_flag_reads_clear_or_does_not_read_is_refused_at_the_device_file() {
    for (reset_flag, why) in [
        (Flag::Clear, "the device file's reset flag reads clear"),
        (Flag::Fails, "the device file's reset flag: broken pipe"),
    ] {
        let scene = Scene {
            reset_flag,
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::DeviceFile, why), &[]);
        assert_eq!(left.log, ORDER[..5], "{why}");
    }
}

#[test]
fn a_command_register_that_is_invalid_or_not_quiet_behind_the_open_is_refused() {
    for (behind_open, why) in [
        (0, "the command register reads all zeroes"),
        (u16::MAX, "the command register reads all ones"),
        (0x0010, "memory decoding reads clear"),
        (LEFT, "bus mastering reads set"),
    ] {
        let scene = Scene {
            behind_open,
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Command, why), &[]);
        assert_eq!(left.log, ORDER[..6], "{why}");
    }
}

#[test]
fn a_request_that_stays_pending_behind_the_open_is_refused_ahead_of_every_register() {
    let scene = Scene {
        pending_behind_open: true,
        ..Scene::killed()
    };
    let why = "Transactions Pending stayed set through its wait";
    let left = refuses(scene, (Step::Command, why), &[]);
    assert_eq!(left.log, ORDER[..7]);
}

#[test]
fn registers_that_read_all_ones_or_do_not_read_behind_the_open_are_refused() {
    let registers = [
        (Register::Version, "VERSION", 9),
        (Register::ControllerVersion, "CONTROLLER_VERSION", 10),
        (Register::Caps, "CAPS", 11),
        (Register::DevSts, "DEV_STS", 12),
    ];
    for (register, name, calls) in registers {
        for (planted, read) in [
            (Planted::Reads(u32::MAX), "reads all ones"),
            (Planted::Fails, "broken pipe"),
        ] {
            let scene = Scene {
                planted: vec![(register, 0, planted)],
                ..Scene::killed()
            };
            let colon = if read == "broken pipe" { ":" } else { "" };
            let why = format!("{name}{colon} {read}");
            let left = refuses(scene, (Step::Registers, &why), &[]);
            assert_eq!(left.log, ORDER[..calls], "{why}");
        }
    }
}

#[test]
fn registers_that_read_a_value_the_driver_refuses_are_refused_with_nothing_written() {
    let caps = |timeout: u32, width: u32| (timeout << 1) | (width << 8);
    let cases = [
        (
            Register::ControllerVersion,
            0x0100_0000,
            "CONTROLLER_VERSION 0x01000000 is below the driver's least",
        ),
        (
            Register::Caps,
            caps(20, 31),
            "CAPS 0x00001f28 states an address width of 31 bits",
        ),
        (
            Register::Caps,
            caps(20, 49),
            "CAPS 0x00003128 states an address width of 49 bits",
        ),
        (
            Register::Caps,
            caps(0, 48),
            "CAPS 0x00003000 states no reset timeout",
        ),
        (
            Register::DevSts,
            0x0000_0020,
            "DEV_STS 0x00000020 reads ready clear",
        ),
    ];
    for (register, value, why) in cases {
        let scene = Scene {
            planted: vec![(register, 0, Planted::Reads(value))],
            ..Scene::killed()
        };
        refuses(scene, (Step::Registers, why), &[]);
    }
    for width in [32, 48] {
        let scene = Scene {
            caps: caps(20, width),
            ..Scene::killed()
        };
        assert_eq!(left_by(scene, proved).refused, None, "{width} bits");
    }
}

#[test]
fn registers_that_read_all_zeroes_are_refused_with_nothing_written() {
    let scene = Scene {
        version: 0,
        controller: 0,
        caps: 0,
        status: 0,
        queues: [0; 6],
        ..Scene::killed()
    };
    let why = "CONTROLLER_VERSION 0x00000000 is below the driver's least";
    let left = refuses(scene, (Step::Registers, why), &[]);
    assert_eq!(left.log, ORDER[..10]);
}

/// The five places are behind the write of 1, ahead of each of the three reads that see the reset on, and ahead of
/// the write of 0.
#[test]
fn a_start_behind_one_killed_between_the_reset_s_two_writes_ends_that_reset_and_makes_a_whole_one()
{
    for place in 0..5 {
        let double = Double::over(Scene::killed());
        let seen = &double.seen;
        let killed = catch_unwind(AssertUnwindSafe(|| {
            let ahead = |_| panic!("a killed start lifts no mark");
            let pause = |interval| match place {
                0 => panic!("killed"),
                _ => double.paused(interval),
            };
            seen.killed_ahead_of.set((place > 0).then_some(12 + place));
            admitted(&double, InstanceMark::of(MARK), pause, ahead)
        }));
        assert!(killed.is_err(), "premise: place {place}");
        assert_eq!(double.writes(), [DEV_RESET], "premise: place {place}");
        seen.killed_ahead_of.set(None);
        double.paused(Duration::from_secs(1));

        let (behind, mut lifted) = (double.log().len(), false);
        let lift = |_| {
            lifted = true;
            Ok(())
        };
        let pause = |interval| double.paused(interval);
        let next = admitted(&double, InstanceMark::of(MARK), pause, lift);
        let next = next.map_err(|refusal| refusal.to_string());
        assert_eq!((next, lifted), (Ok(()), true), "place {place}");
        assert_eq!(double.writes(), [DEV_RESET, 0, DEV_RESET, 0], "{place}");
        let ended = [
            "registers: DEV_CTL written 0",
            "registers: DEV_STS",
            "registers: DEV_STS",
            "registers: DEV_STS",
        ];
        let order = [&ORDER[..12], &ended, &ORDER[7..], &CLOSES[..2]].concat();
        assert_eq!(double.log()[behind..], order, "place {place}");
    }
}

#[test]
fn a_device_that_ignores_the_end_of_an_earlier_reset_is_refused_with_no_reset_begun() {
    let scene = Scene {
        status: RESETTING,
        ends: None,
        ..Scene::killed()
    };
    let why = "the reset that stood on entry: reset in progress stayed set in DEV_STS for 2s";
    let left = refuses(scene.clone(), (Step::Reset, why), &[0]);
    assert_eq!(left.waited, Duration::from_millis(2_005));
    assert_eq!(status_reads(&left), 204, "step 5's and the wait's 203");
    let scene = Scene {
        write_fails: Some(0),
        ..scene
    };
    let why = "the reset that stood on entry: the write of DEV_CTL 0: broken pipe";
    refuses(scene, (Step::Reset, why), &[]);
}

#[test]
fn a_reset_that_reads_in_progress_again_behind_its_end_is_refused_with_no_second_end() {
    let scene = Scene {
        status: RESETTING,
        planted: vec![(Register::DevSts, 4, Planted::Reads(RESETTING))],
        ..Scene::killed()
    };
    let why = "DEV_STS 0x00000009 reads a reset in progress ahead of the write";
    let left = refuses(scene, (Step::Registers, why), &[0]);
    assert_eq!(status_reads(&left), 5, "1 + the end's 3 + 1");
}

#[test]
fn a_reset_that_never_reads_in_progress_is_refused_behind_one_write() {
    let scene = Scene {
        starts: None,
        ..Scene::killed()
    };
    let why = "reset in progress stayed clear in DEV_STS for 2s";
    let left = refuses(scene, (Step::Reset, why), &[DEV_RESET]);
    assert_eq!(left.waited, Duration::from_millis(2_005));
    assert_eq!(status_reads(&left), 204, "step 5's and the wait's 203");
    assert_eq!(left.log.last(), Some(&"registers: DEV_STS"));
}

#[test]
fn a_reset_that_never_ends_is_refused_behind_both_writes() {
    let scene = Scene {
        ends: None,
        ..Scene::killed()
    };
    let why = "reset in progress stayed set in DEV_STS for 2s";
    let left = refuses(scene, (Step::Reset, why), &WRITES);
    assert_eq!(left.waited, Duration::from_millis(2_012));
    assert_eq!(status_reads(&left), 207, "1 + 3 + the wait's 203");
    assert_eq!(left.log.last(), Some(&"registers: DEV_STS"));
}

#[test]
fn a_wait_is_held_to_the_device_s_own_reset_timeout() {
    let timeout = |field: u32| (CAPS & !0x3e) | (field << 1);
    let scene = Scene {
        caps: timeout(1),
        starts: Some(Duration::from_millis(110)),
        ..Scene::killed()
    };
    let why = "reset in progress stayed clear in DEV_STS for 100ms";
    let left = refuses(scene, (Step::Reset, why), &[DEV_RESET]);
    assert_eq!(left.waited, Duration::from_millis(105));
    let scene = Scene {
        caps: timeout(31),
        starts: Some(Duration::from_millis(3_110)),
        ..Scene::killed()
    };
    let why = "reset in progress stayed clear in DEV_STS for 3.1s";
    let left = refuses(scene, (Step::Reset, why), &[DEV_RESET]);
    assert_eq!(left.waited, Duration::from_millis(3_105));
}

#[test]
fn an_invalid_or_failed_access_inside_the_reset_is_refused_where_it_is_made() {
    for (planted, why) in [
        (Planted::Reads(u32::MAX), "DEV_STS reads all ones"),
        (Planted::Fails, "DEV_STS: broken pipe"),
    ] {
        let scene = Scene {
            planted: vec![(Register::DevSts, 2, planted)],
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Reset, why), &[DEV_RESET]);
        assert_eq!(left.waited, Duration::from_millis(3), "{why}");
        let scene = Scene {
            planted: vec![(Register::DevSts, 5, planted)],
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Reset, why), &WRITES);
        assert_eq!(left.waited, Duration::from_millis(10), "{why}");
    }
    let scene = Scene {
        write_fails: Some(0),
        ..Scene::killed()
    };
    let why = "the reset's write: broken pipe";
    let left = refuses(scene, (Step::Reset, why), &[]);
    assert_eq!(left.log, ORDER[..13]);
    let scene = Scene {
        write_fails: Some(1),
        ..Scene::killed()
    };
    let why = "the write of DEV_CTL 0: broken pipe";
    let left = refuses(scene, (Step::Reset, why), &[DEV_RESET]);
    assert_eq!(left.log, ORDER[..17]);
}

#[test]
fn a_status_that_does_not_read_ready_with_no_reset_in_progress_is_refused_at_the_certificate() {
    let mismatch = |status: u32| {
        format!("DEV_STS {status:#010x} does not read ready with no reset in progress")
    };
    for (planted, why) in [
        (Planted::Reads(RESETTING), mismatch(RESETTING)),
        (Planted::Reads(0), mismatch(0)),
        (Planted::Reads(0x0000_0020), mismatch(0x0000_0020)),
        (
            Planted::Reads(u32::MAX),
            "DEV_STS reads all ones".to_owned(),
        ),
        (Planted::Fails, "DEV_STS: broken pipe".to_owned()),
    ] {
        let scene = Scene {
            planted: vec![(Register::DevSts, 7, planted)],
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Certificate, &why), &WRITES);
        assert_eq!(left.log, ORDER[..21], "{why}");
    }
}

#[test]
fn a_queue_address_that_does_not_read_zero_behind_the_reset_is_refused_at_the_certificate() {
    for (at, register) in QUEUE_ADDRESSES.into_iter().enumerate() {
        let name = register.name();
        for (planted, why) in [
            (
                Planted::Reads(0x7f40_0000),
                format!("{name} reads 0x7f400000"),
            ),
            (Planted::Reads(u32::MAX), format!("{name} reads all ones")),
            (Planted::Fails, format!("{name}: broken pipe")),
        ] {
            let scene = Scene {
                planted: vec![(register, 0, planted)],
                ..Scene::killed()
            };
            let left = refuses(scene, (Step::Certificate, &why), &WRITES);
            assert_eq!(left.log, ORDER[..22 + at], "{why}");
        }
    }
    let scene = Scene {
        forgets: false,
        ..Scene::killed()
    };
    let why = "AQ_BASE_LO reads 0x7f400000";
    refuses(scene, (Step::Certificate, why), &WRITES);
}

#[test]
fn a_command_register_or_a_pending_request_behind_the_reset_is_refused_at_the_certificate() {
    let scene = Scene {
        recommanded: Some((7, LEFT)),
        ..Scene::killed()
    };
    let refusal = (Step::Certificate, "bus mastering reads set");
    let left = refuses_by(proved, scene, refusal, &WRITES, LEFT);
    assert_eq!(left.log, ORDER[..28]);
    let scene = Scene {
        pending_from: Some(7),
        ..Scene::killed()
    };
    let why = "Transactions Pending stayed set through its wait";
    let left = refuses(scene, (Step::Certificate, why), &WRITES);
    assert_eq!(left.log, ORDER);
}

#[test]
fn a_close_that_fails_is_refused_with_both_closes_made_and_the_mark_standing() {
    for closing in [Closing::DeviceFile, Closing::Config] {
        let scene = Scene {
            close_fails: Some(closing),
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Close, "broken pipe"), &WRITES);
        let closes = &left.log[left.log.len() - 2..];
        assert_eq!(closes, &CLOSES[..2], "{closing:?}");
    }
}

#[test]
fn a_removal_that_fails_is_the_proof_s_refusal() {
    let scene = Scene {
        lift_fails: true,
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    let refused = Some((Step::Mark, "broken pipe".to_owned()));
    assert_eq!((left.refused, left.mark), (refused, true));
    assert_eq!(left.certificate, named());
    assert_eq!(left.log, order());
}

#[test]
fn a_refusal_s_line_names_each_step_by_its_number_in_the_table_and_its_words() {
    let lines = [
        (
            Step::Function,
            "step 1 (the function's open by its config): x",
        ),
        (Step::Shape, "step 2 (the function's shape): x"),
        (Step::DeviceFile, "step 3 (the function's device file): x"),
        (Step::Command, "step 4 (the command register): x"),
        (Step::Registers, "step 5 (the device's registers): x"),
        (Step::Reset, "step 6 (the device's reset): x"),
        (Step::Certificate, "step 7 (the certificate): x"),
        (
            Step::Close,
            "step 8 (the close of the function's descriptors): x",
        ),
        (Step::Mark, "step 9 (the mark's removal): x"),
    ];
    for (step, line) in lines {
        assert_eq!(Refusal::at(step, "x").to_string(), line);
    }
}

#[test]
fn the_device_file_s_registers_lie_at_the_device_s_offsets_and_its_write_is_dev_ctl_s() {
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "quiet-port-registers", 0o700);
    let path = dir.join("region");
    let region: Vec<u8> = (0..0x60).collect();
    fs::write(&path, &region).unwrap();
    let registers = DeviceFile::file_backed(&path).unwrap();
    let word = |at: u32| u32::from_le_bytes([at, at + 1, at + 2, at + 3].map(|byte| byte as u8));
    let read: Vec<_> = [
        (Register::Version, 0x00),
        (Register::ControllerVersion, 0x04),
        (Register::Caps, 0x08),
        (Register::AqBaseLo, 0x10),
        (Register::AqBaseHi, 0x14),
        (Register::AcqBaseLo, 0x20),
        (Register::AcqBaseHi, 0x24),
        (Register::AenqBaseLo, 0x38),
        (Register::AenqBaseHi, 0x3c),
        (Register::DevSts, 0x58),
    ]
    .into_iter()
    .map(|(register, at)| {
        (
            DeviceRegisters::read(&registers, register).unwrap(),
            word(at),
        )
    })
    .collect();
    let flag = Registers::reset_flag(&registers).map_err(|error| error.raw_os_error());
    registers.control(0xa1b2_c3d4).unwrap();
    let closed = Registers::close(registers);
    let written = fs::read(&path).unwrap();
    fs::remove_dir_all(dir).unwrap();
    for (read, expected) in read {
        assert_eq!(read, expected);
    }
    assert_eq!(
        flag,
        Err(Some(libc::ENOTTY)),
        "an ordinary file answers no device request"
    );
    let mut expected = region;
    expected[0x54..0x58].copy_from_slice(&[0xd4, 0xc3, 0xb2, 0xa1]);
    assert_eq!(written, expected);
    closed.unwrap();
}

#[test]
#[should_panic(expected = "the mark was lifted: None")]
fn negative_control_a_proof_that_certifies_unread_lifts_the_mark_over_bus_mastering_set() {
    let scene = Scene {
        behind_open: LEFT,
        ..Scene::killed()
    };
    let refusal = (Step::Command, "bus mastering reads set");
    refuses_by(certified_unread, scene, refusal, &[], LEFT);
}
