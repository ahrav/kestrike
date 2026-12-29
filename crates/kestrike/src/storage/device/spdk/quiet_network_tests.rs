//! The cases of the network function's table, over the controller cases' double of a function and a scripted double of the device's registers.
//!
//! The function's half of each double is the controller's: its `config` file, the device file's open with the command register it leaves, both closes, the order log and the scripted clock, which the proof's `pause` alone advances. The device is a script of its own on that clock: its status reads a reset in progress from a span behind the first write until a span behind the second, and its six addresses read a dead owner's values until the first write and zero behind it.
//!
//! Each refusal case asserts the step and the words of the refusal, that the mark stands with its bytes, each write of the device's control register, and the function's command register behind the proof. The mark is a file the case's `lift` removes by its bytes. The control runs a refusal's check over a planted proof that certifies with nothing read: the mark is lifted and the check fails.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use super::super::quiet::tests::{
    self as controller, BOOT, Closing, LEFT, OPENED, Planted, Seen, failed, function,
};
use super::super::quiet::{Controller, Refusal, Registers, Step};
use super::{ADDRESSES, Certificate, Device, Interface, admitted};
use crate::native::pci_tests::{Dir, set_pending};
use crate::native::{DeviceFile, Unopened};

/// Capabilities with an address width of 48 bits and a reset timeout field of 3: 300 ms, 30 reads.
const CAPABILITIES: u32 = 0x0000_3006;
const READY: u32 = 0x0000_0001;
const RESETTING: u32 = 0x0000_0009;
/// The six addresses a dead owner's driver left.
const SERVING: [u32; 6] = [0x1234_5000, 0x1, 0x1234_6000, 0x1, 0x1234_7000, 0x1];

/// CERTIFICATE, held at build time: if [`Certificate`] implements `Clone`, two `AmbiguousIfClone` implementations apply and the lookup becomes ambiguous. `Copy` needs `Clone`, so it is implemented neither.
const _: () = {
    trait AmbiguousIfClone<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfClone<()> for T {}
    impl<T: Clone> AmbiguousIfClone<u8> for T {}
    let _ = <Certificate as AmbiguousIfClone<_>>::item;
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Register {
    Capabilities,
    Status,
    Address(u64),
}

/// One case's function and device, and what its doubles answer.
#[derive(Clone)]
struct Scene {
    /// The function's half, whose fields of the controller's registers no case here reads.
    function: controller::Scene,
    capabilities: u32,
    /// The status with no reset in progress.
    status: u32,
    addresses: [u32; 6],
    /// How long behind the first write the status comes to read the reset in progress. `None` is a device that never begins it.
    begins: Option<Duration>,
    /// How long behind the second write the status still reads it. `None` is a device that never ends it.
    ends: Option<Duration>,
    /// The `n`th read of a register, counted from 0, answers this in place of the device's value.
    planted: Vec<(Register, usize, Planted)>,
    /// The function's command register is set to this at the second write.
    recommanded: Option<u16>,
    /// Whether the function's Transactions Pending comes to read set at the second write.
    pends: bool,
    /// The `n`th write of the control register, counted from 0, fails.
    write_fails: Option<usize>,
}

impl Scene {
    /// A killed owner's function behind an open that cleared bus mastering: function-level reset shown, ready, a reset that reads in progress 15 ms behind the first write and drops 25 ms behind the second.
    fn killed() -> Self {
        let mut function = controller::Scene::killed();
        function.flr = true;
        Self {
            function,
            capabilities: CAPABILITIES,
            status: READY,
            addresses: SERVING,
            begins: Some(Duration::from_millis(15)),
            ends: Some(Duration::from_millis(25)),
            planted: Vec::new(),
            recommanded: None,
            pends: false,
            write_fails: None,
        }
    }

    /// [`Scene::killed`] with `change` made to its function's half.
    fn over(change: impl FnOnce(&mut controller::Scene)) -> Self {
        let mut scene = Self::killed();
        change(&mut scene.function);
        scene
    }

    fn planting(register: Register, nth: usize, planted: Planted) -> Self {
        Self {
            planted: vec![(register, nth, planted)],
            ..Self::killed()
        }
    }
}

struct Double {
    function: controller::Double,
    scene: Scene,
}

impl Interface for Double {
    type Config = controller::Opened;
    type Device = Scripted;

    fn config(&self) -> io::Result<controller::Opened> {
        self.function.config()
    }

    fn device(&self) -> Result<Scripted, Unopened> {
        Ok(Scripted {
            file: self.function.registers()?,
            function: Rc::clone(&self.function.dir),
            seen: Rc::clone(&self.function.seen),
            scene: self.scene.clone(),
            reads: RefCell::default(),
            written: RefCell::default(),
            tried: Cell::new(0),
        })
    }
}

/// The scripted registers of one case behind the controller cases' double of the device file, whose close is this one's.
struct Scripted {
    file: controller::Scripted,
    function: Rc<Dir>,
    seen: Rc<Seen>,
    scene: Scene,
    reads: RefCell<Vec<Register>>,
    /// The scripted time of each write that was made.
    written: RefCell<Vec<Duration>>,
    tried: Cell<usize>,
}

impl Scripted {
    fn read(&self, call: &'static str, register: Register, value: u32) -> io::Result<u32> {
        self.seen.note(call);
        let mut reads = self.reads.borrow_mut();
        let nth = reads.iter().filter(|read| **read == register).count();
        reads.push(register);
        let mut planted = self.scene.planted.iter();
        match planted.find(|(of, at, _)| (*of, *at) == (register, nth)) {
            Some((_, _, Planted::Reads(value))) => Ok(*value),
            Some((_, _, Planted::Fails)) => Err(failed()),
            None => Ok(value),
        }
    }

    fn resetting(&self) -> bool {
        let now = self.seen.clock.get();
        match self.written.borrow()[..] {
            [] => false,
            [first] => (self.scene.begins).is_some_and(|span| now >= first + span),
            [_, second, ..] => (self.scene.ends).is_none_or(|span| now < second + span),
        }
    }
}

impl Device for Scripted {
    fn capabilities(&self) -> io::Result<u32> {
        let value = self.scene.capabilities;
        self.read("device: capabilities", Register::Capabilities, value)
    }

    fn status(&self) -> io::Result<u32> {
        let resetting = if self.resetting() { 0x8 } else { 0 };
        let value = self.scene.status | resetting;
        self.read("device: status", Register::Status, value)
    }

    fn address(&self, offset: u64) -> io::Result<u32> {
        let at = ADDRESSES.iter().position(|(of, _)| *of == offset).unwrap();
        let value = match self.written.borrow().is_empty() {
            true => self.scene.addresses[at],
            false => 0,
        };
        self.read("device: address", Register::Address(offset), value)
    }

    fn control(&self, value: u32) -> io::Result<()> {
        self.seen.note("device: control written");
        let nth = self.tried.replace(self.tried.get() + 1);
        if self.scene.write_fails == Some(nth) {
            return Err(failed());
        }
        self.seen.writes.borrow_mut().push(value);
        self.written.borrow_mut().push(self.seen.clock.get());
        if let Some(command) = self.scene.recommanded.filter(|_| nth == 1) {
            self.function.set_command(command);
        }
        if self.scene.pends && nth == 1 {
            set_pending(self.function.path(), true);
        }
        Ok(())
    }

    fn close(self) -> io::Result<()> {
        self.file.close()
    }
}

/// A proof as a case runs it: over the case's function, its scripted pause and its removal of the mark.
type Proof = fn(
    &Double,
    &mut dyn FnMut(Duration),
    &mut dyn FnMut(Certificate) -> io::Result<()>,
) -> Result<(), Refusal>;

/// The proof under test.
fn proved(
    double: &Double,
    pause: &mut dyn FnMut(Duration),
    lift: &mut dyn FnMut(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    admitted(double, pause, lift)
}

/// The planted proof of the control: it certifies with nothing opened and nothing read, and goes straight to the mark's removal.
fn certified_unread(
    _: &Double,
    _: &mut dyn FnMut(Duration),
    lift: &mut dyn FnMut(Certificate) -> io::Result<()>,
) -> Result<(), Refusal> {
    let certificate = Certificate {
        reset: 0,
        status: 0,
        command: OPENED,
    };
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

/// What one proof left, as a value that outlives the fixtures.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    /// The refusal's line, or `None` for a proof that returned `Ok`.
    refused: Option<String>,
    /// The certificate `lift` was handed, by its three fields: the status in the reset, the status behind it and the command register.
    certificate: Option<(u32, u32, u16)>,
    /// Whether the mark stands with the bytes it was given.
    mark: bool,
    /// Each write of the device's control register.
    writes: Vec<u32>,
    /// The function's command register behind the proof, or `None` where its `config` is gone.
    command: Option<u16>,
    /// The scripted time the proof's pauses took.
    waited: Duration,
    /// Every call the proof made, in order, with the mark's removal.
    log: Vec<&'static str>,
}

/// Runs `prove` over `scene` with a mark that holds [`BOOT`], and reads what it left.
fn left_by(scene: Scene, prove: Proof) -> Left {
    let dir = function(&scene.function);
    let (mark, config) = (dir.path().join("mark"), dir.path().join("config"));
    fs::write(&mark, BOOT).unwrap();
    if scene.function.unconfigured {
        fs::remove_file(&config).unwrap();
    }
    if let Some(relisted) = scene.function.relisted {
        let mut bytes = fs::read(&config).unwrap();
        relisted(&mut bytes);
        fs::write(&config, bytes).unwrap();
    }
    let seen = Rc::new(Seen::default());
    let lift_fails = scene.function.lift_fails;
    let double = Double {
        function: controller::Double {
            dir: Rc::clone(&dir),
            scene: scene.function.clone(),
            seen: Rc::clone(&seen),
        },
        scene,
    };
    let mut pause = |interval| seen.clock.set(seen.clock.get() + interval);
    let mut certificate = None;
    let mut lift = |handed: Certificate| {
        seen.note("mark: removal");
        certificate = Some((handed.reset, handed.status, handed.command));
        if lift_fails {
            return Err(failed());
        }
        match fs::read(&mark)? == BOOT.as_bytes() {
            true => fs::remove_file(&mark),
            false => Err(io::ErrorKind::InvalidData.into()),
        }
    };
    let refused = prove(&double, &mut pause, &mut lift).err();
    Left {
        refused: refused.map(|refusal| refusal.to_string()),
        certificate,
        mark: fs::read(&mark).is_ok_and(|held| held == BOOT.as_bytes()),
        writes: seen.writes.borrow().clone(),
        command: dir.command_read(),
        waited: seen.clock.get(),
        log: seen.log.borrow().clone(),
    }
}

/// The check of a refusal: `prove` over `scene` ends at `step` with the words `why`, the mark stands, the control register was written `writes` and nothing else, and the function's command register reads `command`. It returns what the proof left, for what a case holds beside these.
fn refuses_by(
    prove: Proof,
    scene: Scene,
    (step, why): (Step, &str),
    writes: &[u32],
    command: u16,
) -> Left {
    let left = left_by(scene, prove);
    assert!(left.mark, "the mark was lifted: {:?}", left.refused);
    let refusal = Refusal::at(step, why).to_string();
    assert_eq!(left.refused, Some(refusal), "the refusal");
    assert_eq!(left.writes, writes, "the writes of the control register");
    assert_eq!(left.command, Some(command), "the command register");
    left
}

/// [`refuses_by`] the proof under test, over a function whose open left the scene's command register.
fn refuses(scene: Scene, refusal: (Step, &str), writes: &[u32]) -> Left {
    let command = scene.function.behind_open;
    refuses_by(proved, scene, refusal, writes, command)
}

/// The two writes of the reset.
const BOTH: [u32; 2] = [0x0000_0001, 0x0000_0000];
const FIRST: [u32; 1] = [0x0000_0001];

/// The calls of a proof over [`Scene::killed`], in the order of the module's table: the steps' numbers stand beside their calls.
const ORDER: [&str; 26] = [
    "config: open",            // 1
    "config: shape",           // 2
    "device file: open",       // 3
    "config: command",         // 4
    "config: pending",         // 4
    "device: capabilities",    // 5
    "device: status",          // 5
    "device: control written", // 6, the first write
    "device: status",          // 6, at 10 ms: no reset in progress
    "device: status",          // 6, at 20 ms: in progress
    "device: control written", // 6, the second write
    "device: status",          // 6, at 30 ms: in progress
    "device: status",          // 6, at 40 ms: in progress
    "device: status",          // 6, at 50 ms: over
    "device: status",          // 7
    "device: address",         // 7
    "device: address",         // 7
    "device: address",         // 7
    "device: address",         // 7
    "device: address",         // 7
    "device: address",         // 7
    "config: command",         // 7
    "config: pending",         // 7
    "device file: close",      // 8
    "config: close",           // 8
    "mark: removal",           // 9
];
/// The number of the status read that is step 7's in a proof over [`Scene::killed`], counted from 0.
const LAST: usize = 6;

/// What a proof over [`Scene::killed`] leaves.
fn passed() -> Left {
    Left {
        refused: None,
        certificate: Some((RESETTING, READY, OPENED)),
        mark: false,
        writes: BOTH.to_vec(),
        command: Some(OPENED),
        waited: Duration::from_millis(50),
        log: ORDER.to_vec(),
    }
}

/// A killed owner's network function is reset by two writes of its control register, the reset bit and then zero, and certified by read-backs, in the table's order: `lift` runs last, behind the closes.
#[test]
fn the_proof_resets_the_device_by_two_writes_in_the_table_s_order_and_hands_its_certificate_last() {
    assert_eq!(left_by(Scene::killed(), proved), passed());
}

/// Step 6: a device whose addresses read zero behind the open, as behind a reset the kernel made, is reset as any other. A proof that reset only where the addresses read set would write nothing here.
#[test]
fn a_device_whose_addresses_read_zero_behind_the_open_is_reset_all_the_same() {
    let scene = Scene {
        addresses: [0; 6],
        ..Scene::killed()
    };
    assert_eq!(left_by(scene, proved), passed());
}

/// The certificate holds the status that ended the first wait and step 7's own reads of the status and the command register, each scripted to differ from every read ahead of it.
#[test]
fn the_certificate_holds_the_status_read_in_the_reset_and_step_7_s_reads() {
    let scene = Scene {
        planted: vec![
            (Register::Status, 2, Planted::Reads(0x0000_000d)),
            (Register::Status, LAST, Planted::Reads(0x0000_0005)),
        ],
        recommanded: Some(0x0002),
        ..Scene::killed()
    };
    let expected = Left {
        certificate: Some((0x0000_000d, 0x0000_0005, 0x0002)),
        command: Some(0x0002),
        ..passed()
    };
    assert_eq!(left_by(scene, proved), expected);
}

/// Each wait passes on its last permitted read, the 30th of a timeout of 300 ms. A wait that made one read fewer would refuse this device.
#[test]
fn each_wait_passes_on_its_last_permitted_read() {
    let scene = Scene {
        begins: Some(Duration::from_millis(300)),
        ends: Some(Duration::from_millis(300)),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!((left.refused, left.mark), (None, false));
    assert_eq!(left.waited, Duration::from_millis(600));
    let reads = left.log.iter().filter(|call| **call == "device: status");
    assert_eq!(reads.count(), 62, "1 + 30 + 30 + 1");
}

/// Step 1: a function whose `config` cannot be opened is refused at its open, with no other call made.
#[test]
fn a_function_whose_config_cannot_be_opened_is_refused_at_its_open() {
    let left = left_by(Scene::over(|function| function.unconfigured = true), proved);
    let why = "No such file or directory (os error 2)";
    assert_eq!(
        left.refused,
        Some(Refusal::at(Step::Function, why).to_string())
    );
    assert_eq!((left.mark, left.certificate), (true, None));
    assert_eq!(left.log, ["config: open"]);
}

/// Step 2: a function whose function-level-reset bit reads clear is refused at its shape, ahead of the device file's open. The controller's table refuses the other shape.
#[test]
fn a_function_that_shows_no_function_level_reset_is_refused_at_its_shape() {
    let scene = Scene::over(|function| function.flr = false);
    let refusal = (Step::Shape, "the function-level-reset bit reads clear");
    let left = refuses_by(proved, scene, refusal, &[], LEFT);
    assert_eq!(left.log, ORDER[..2]);
}

/// Step 2: a function that shows no PCI Express capability has shown neither answer. It lists no capabilities, its list ends without one, it reads all ones, its list loops, or its first pointer leads into the header.
#[test]
fn a_function_that_shows_no_pci_express_capability_is_refused_at_its_shape() {
    type Relisted = fn(&mut [u8]);
    let unread: [(Relisted, u16); 5] = [
        (|config| config.fill(0), 0),
        (|config| config[0x50] = 0x01, LEFT),
        (|config| config.fill(0xff), u16::MAX),
        (
            |config| config[0x40..0x42].copy_from_slice(&[0x01, 0x40]),
            LEFT,
        ),
        (|config| config[0x34] = 0x20, LEFT),
    ];
    let why = "the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";
    for (relisted, command) in unread {
        let scene = Scene::over(|function| function.relisted = Some(relisted));
        let left = refuses_by(proved, scene, (Step::Shape, why), &[], command);
        assert_eq!(left.log, ORDER[..2]);
    }
}

/// Steps 2, 4 and 7: a read of the function's configuration space that fails is refused at the step that made it and is taken for no value.
#[test]
fn a_failed_read_of_the_configuration_space_is_refused_at_its_step() {
    let scene = |nth| Scene::over(|function| function.config_fails = Some(nth));
    refuses_by(proved, scene(0), (Step::Shape, "broken pipe"), &[], LEFT);
    let (command, pending) = (
        "the command register: broken pipe",
        "Transactions Pending: broken pipe",
    );
    refuses(scene(1), (Step::Command, command), &[]);
    refuses(scene(2), (Step::Command, pending), &[]);
    refuses(scene(3), (Step::Certificate, command), &BOTH);
    refuses(scene(4), (Step::Certificate, pending), &BOTH);
}

/// Step 3: a group that another holder has and a request the kernel refuses both end the proof at the device file, with no register read.
#[test]
fn a_busy_group_and_a_refused_request_are_refused_at_the_device_file() {
    let cases: [(controller::Answer, &str); 2] = [
        (|| Unopened::Busy, "the group has another holder"),
        (
            || Unopened::Refused("set-iommu", Some(failed())),
            "set-iommu was refused: broken pipe",
        ),
    ];
    for (unopened, why) in cases {
        let scene = Scene::over(|function| function.unopened = Some(unopened));
        let left = refuses_by(proved, scene, (Step::DeviceFile, why), &[], LEFT);
        assert_eq!(left.log, ORDER[..3], "{why}");
    }
}

/// Step 4: a command register that is invalid or shows bus mastering set behind the open is refused ahead of every register of the device, so no reset is made while the function can write memory.
#[test]
fn a_command_register_that_is_invalid_or_not_quiet_behind_the_open_is_refused() {
    for (behind_open, why) in [
        (0, "the command register reads all zeroes"),
        (u16::MAX, "the command register reads all ones"),
        (0x0400, "memory decoding reads clear"),
        (LEFT, "bus mastering reads set"),
    ] {
        let scene = Scene::over(|function| function.behind_open = behind_open);
        let left = refuses(scene, (Step::Command, why), &[]);
        assert_eq!(left.log, ORDER[..4], "{why}");
    }
}

/// Step 4: a request of the function's own that stays unanswered through the wait is refused ahead of every register of the device. A table that read Transactions Pending behind the reset alone would reset this function.
#[test]
fn a_request_that_stays_pending_ahead_of_the_reset_is_refused_with_nothing_written() {
    let scene = Scene::over(|function| function.pending = true);
    let why = "Transactions Pending stayed set through its wait";
    let left = refuses(scene, (Step::Command, why), &[]);
    assert_eq!(left.log, ORDER[..5]);
}

/// Step 5: the capabilities or the status reads all ones or cannot be read behind an open that returned, and the proof is refused at that read with nothing written.
#[test]
fn registers_that_read_all_ones_or_do_not_read_are_refused_with_nothing_written() {
    let ones = Planted::Reads(u32::MAX);
    for (register, planted, why) in [
        (
            Register::Capabilities,
            ones,
            "the capabilities reads all ones",
        ),
        (
            Register::Capabilities,
            Planted::Fails,
            "the capabilities: broken pipe",
        ),
        (Register::Status, ones, "the status reads all ones"),
        (Register::Status, Planted::Fails, "the status: broken pipe"),
    ] {
        let scene = Scene::planting(register, 0, planted);
        refuses(scene, (Step::Device, why), &[]);
    }
}

/// Step 5: registers that read all zeroes are no device's. Their addresses read zero and their status reads no reset in progress, so a proof that judged them by those alone would certify them.
#[test]
fn registers_that_read_all_zeroes_are_refused_with_nothing_written() {
    let scene = Scene {
        capabilities: 0,
        status: 0,
        addresses: [0; 6],
        ..Scene::killed()
    };
    let why = "the capabilities read no reset timeout";
    let left = refuses(scene, (Step::Device, why), &[]);
    assert_eq!(left.log, ORDER[..6]);
}

/// Step 5: a device that reads ready clear, which its driver would not reset, and one that already reads a reset in progress, on which the first wait would pass with no reset of the proof's own.
#[test]
fn a_device_that_reads_unready_or_already_in_reset_is_refused_with_nothing_written() {
    for (status, why) in [
        (0, "the status 0x00000000 reads ready clear"),
        (RESETTING, "the status 0x00000009 reads a reset in progress"),
    ] {
        let scene = Scene {
            status,
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Device, why), &[]);
        assert_eq!(left.log, ORDER[..7]);
    }
}

/// Step 5: a reset timeout of zero, beside a status that reads ready, leaves a wait no read and is refused ahead of the write.
#[test]
fn a_reset_timeout_of_zero_is_refused_ahead_of_the_write() {
    let scene = Scene {
        capabilities: CAPABILITIES & !0x3e,
        ..Scene::killed()
    };
    let why = "the capabilities read no reset timeout";
    refuses(scene, (Step::Device, why), &[]);
}

/// Step 6, the first wait: a reset that never reads in progress is refused at the wait's count, and the refusal says that the first write alone was made. A proof that ended the reset without having seen it begin would write zero here.
#[test]
fn a_reset_that_never_reads_in_progress_is_refused_behind_its_first_write() {
    let scene = Scene {
        begins: None,
        ..Scene::killed()
    };
    let why = "reset in progress stayed clear through 30 reads of the status, behind the reset's first write alone";
    let left = refuses(scene, (Step::Reset, why), &FIRST);
    assert_eq!(left.waited, Duration::from_millis(300));
    assert_eq!(left.log.last(), Some(&"device: status"));
}

/// Step 6, the second wait: a reset that never ends is refused at the wait's count, and the refusal says that both writes were made.
#[test]
fn a_reset_that_never_ends_is_refused_behind_both_writes() {
    let scene = Scene {
        ends: None,
        ..Scene::killed()
    };
    let why = "reset in progress stayed set through 30 reads of the status, behind both of the reset's writes";
    let left = refuses(scene, (Step::Reset, why), &BOTH);
    assert_eq!(left.waited, Duration::from_millis(320));
    assert_eq!(left.log.last(), Some(&"device: status"));
}

/// Step 6: a wait is held to the device's own reset timeout and to no other count. A field of 1 is 100 ms, 10 reads, and a reset that begins at 110 ms is refused; a field of 31 is 3.1 s, and a reset that ends on the 310th read passes.
#[test]
fn a_wait_is_held_to_the_device_s_own_reset_timeout() {
    let timeout = |field: u32| (CAPABILITIES & !0x3e) | (field << 1);
    let scene = Scene {
        capabilities: timeout(1),
        begins: Some(Duration::from_millis(110)),
        ..Scene::killed()
    };
    let why = "reset in progress stayed clear through 10 reads of the status, behind the reset's first write alone";
    let left = refuses(scene, (Step::Reset, why), &FIRST);
    assert_eq!(left.waited, Duration::from_millis(100));
    let scene = Scene {
        capabilities: timeout(31),
        ends: Some(Duration::from_millis(3_100)),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!((left.refused, left.mark), (None, false));
    assert_eq!(left.waited, Duration::from_millis(3_120));
}

/// Step 6: a status that reads all ones or cannot be read inside either wait is refused there, with the writes made by then named, and a write that fails is refused with no poll behind it.
#[test]
fn an_invalid_or_failed_access_inside_the_reset_is_refused_where_it_is_made() {
    let waits: [(usize, &str, &[u32]); 2] = [
        (1, "behind the reset's first write alone", &FIRST),
        (3, "behind both of the reset's writes", &BOTH),
    ];
    for (nth, written, writes) in waits {
        for (planted, read) in [
            (Planted::Reads(u32::MAX), "the status reads all ones"),
            (Planted::Fails, "the status: broken pipe"),
        ] {
            let scene = Scene::planting(Register::Status, nth, planted);
            let why = format!("{read}, {written}");
            refuses(scene, (Step::Reset, &why), writes);
        }
    }
    let scene = |nth| Scene {
        write_fails: Some(nth),
        ..Scene::killed()
    };
    let why = "the reset's first write, 0x00000001: broken pipe";
    let left = refuses(scene(0), (Step::Reset, why), &[]);
    assert_eq!(left.log, ORDER[..8]);
    let why =
        "the reset's second write, 0x00000000: broken pipe, behind the reset's first write alone";
    let left = refuses(scene(1), (Step::Reset, why), &FIRST);
    assert_eq!(left.log, ORDER[..11]);
}

/// Step 7: behind a second wait that passed, a status that reads unready, in reset again, all ones or not at all is refused at the certificate. A certificate made from the wait's last read would pass it.
#[test]
fn a_status_that_reads_unready_or_in_reset_at_the_certificate_is_refused() {
    for (planted, why) in [
        (Planted::Reads(0), "the status 0x00000000 reads ready clear"),
        (
            Planted::Reads(RESETTING),
            "the status 0x00000009 reads a reset in progress",
        ),
        (Planted::Reads(u32::MAX), "the status reads all ones"),
        (Planted::Fails, "the status: broken pipe"),
    ] {
        let scene = Scene::planting(Register::Status, LAST, planted);
        let left = refuses(scene, (Step::Certificate, why), &BOTH);
        assert_eq!(left.log, ORDER[..15]);
    }
}

/// Step 7: each of the six address registers is read, and one that stands, reads all ones or cannot be read is refused by its name.
#[test]
fn an_address_that_stands_behind_the_reset_is_refused_at_the_certificate() {
    for (at, (offset, name)) in [
        (0x10, "admin submission queue's low address"),
        (0x14, "admin submission queue's high address"),
        (0x20, "admin completion queue's low address"),
        (0x24, "admin completion queue's high address"),
        (0x38, "event queue's low address"),
        (0x3c, "event queue's high address"),
    ]
    .into_iter()
    .enumerate()
    {
        for (planted, read) in [
            (Planted::Reads(0x1234_5000), " reads 0x12345000"),
            (Planted::Reads(u32::MAX), " reads all ones"),
            (Planted::Fails, ": broken pipe"),
        ] {
            let scene = Scene::planting(Register::Address(offset), 0, planted);
            let why = format!("the {name}{read}");
            let left = refuses(scene, (Step::Certificate, &why), &BOTH);
            assert_eq!(left.log, ORDER[..16 + at]);
        }
    }
}

/// Step 7: a command register that shows bus mastering set behind the reset, and a Transactions Pending that stays set through its wait, are each refused at the certificate.
#[test]
fn a_command_register_or_a_pending_request_behind_the_reset_is_refused_at_the_certificate() {
    let scene = Scene {
        recommanded: Some(LEFT),
        ..Scene::killed()
    };
    let refusal = (Step::Certificate, "bus mastering reads set");
    let left = refuses_by(proved, scene, refusal, &BOTH, LEFT);
    assert_eq!(left.log, ORDER[..22]);
    let scene = Scene {
        pends: true,
        ..Scene::killed()
    };
    let why = "Transactions Pending stayed set through its wait";
    let left = refuses(scene, (Step::Certificate, why), &BOTH);
    assert_eq!(left.log, ORDER[..23]);
}

/// Step 8: a close that fails, the device file's or `config`'s, is refused behind a certificate that was read, with both closes made and the mark standing.
#[test]
fn a_close_that_fails_is_refused_with_both_closes_made_and_the_mark_standing() {
    for closing in [Closing::DeviceFile, Closing::Config] {
        let scene = Scene::over(|function| function.close_fails = Some(closing));
        let left = refuses(scene, (Step::Close, "broken pipe"), &BOTH);
        assert_eq!(left.log, ORDER[..25], "{closing:?}");
    }
}

/// Step 9: a `lift` that fails is the proof's refusal, behind every other step, with the certificate handed over.
#[test]
fn a_removal_that_fails_is_the_proof_s_refusal() {
    let scene = Scene::over(|function| function.lift_fails = true);
    let expected = Left {
        refused: Some(Refusal::at(Step::Mark, "broken pipe").to_string()),
        mark: true,
        ..passed()
    };
    assert_eq!(left_by(scene, proved), expected);
}

/// A refusal's line names its step by its number in the module's table and by its words: the nine lines, each written out. The seven steps this table shares with the controller's read as they do there.
#[test]
fn a_refusal_s_line_names_each_step_of_the_function_s_table_by_its_number_and_its_words() {
    for (step, line) in [
        (
            Step::Function,
            "step 1 (the function's open by its config): x",
        ),
        (Step::Shape, "step 2 (the function's shape): x"),
        (Step::DeviceFile, "step 3 (the function's device file): x"),
        (Step::Command, "step 4 (the command register): x"),
        (Step::Device, "step 5 (the device's registers): x"),
        (Step::Reset, "step 6 (the device's reset): x"),
        (Step::Certificate, "step 7 (the certificate): x"),
        (
            Step::Close,
            "step 8 (the close of the function's descriptors): x",
        ),
        (Step::Mark, "step 9 (the mark's removal): x"),
    ] {
        assert_eq!(Refusal::at(step, "x").to_string(), line);
    }
}

/// The device file's own registers lie at the device's offsets, each read little-endian over an ordinary file of 96 distinct bytes, so that neither another offset nor another byte order reads the same, and a write lands in the four bytes at 0x54 and no other.
#[test]
fn the_device_file_s_registers_lie_at_the_function_s_offsets_and_its_writes_are_the_control_register_s()
 {
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "quiet-network", 0o700);
    let path = dir.join("region");
    let region: Vec<u8> = (0..96).collect();
    fs::write(&path, &region).unwrap();
    let device = DeviceFile::file_backed(&path).unwrap();
    let read = (
        Device::capabilities(&device).unwrap(),
        Device::status(&device).unwrap(),
        ADDRESSES.map(|(offset, _)| device.address(offset).unwrap()),
    );
    device.control(0x0000_0001).unwrap();
    let begun = fs::read(&path).unwrap();
    device.control(0).unwrap();
    let ended = fs::read(&path).unwrap();
    let closed = Device::close(device);
    fs::remove_dir_all(dir).unwrap();
    let addresses = [
        0x1312_1110,
        0x1716_1514,
        0x2322_2120,
        0x2726_2524,
        0x3b3a_3938,
        0x3f3e_3d3c,
    ];
    assert_eq!(read, (0x0b0a_0908, 0x5b5a_5958, addresses));
    let mut expected = region;
    expected[0x54..0x58].copy_from_slice(&[0x01, 0x00, 0x00, 0x00]);
    assert_eq!(begun, expected);
    expected[0x54] = 0x00;
    assert_eq!(ended, expected);
    closed.unwrap();
}

/// The control of the refusal cases: the planted proof that certifies with nothing read goes to the mark's removal over a function whose bus mastering reads set, and the check of that refusal fails at its first assertion.
#[test]
#[should_panic(expected = "the mark was lifted: None")]
fn negative_control_a_proof_that_certifies_unread_hands_its_certificate_over_bus_mastering_set() {
    let scene = Scene::over(|function| function.behind_open = LEFT);
    let refusal = (Step::Command, "bus mastering reads set");
    refuses_by(certified_unread, scene, refusal, &[], LEFT);
}
