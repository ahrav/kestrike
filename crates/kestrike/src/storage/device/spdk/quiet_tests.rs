//! The proof's cases, over the tree's double of a function and a scripted double of the registers.
//!
//! The function is the file-backed function of the PCI cases: a `config` file whose command register the cases read behind the proof. The registers are a script on a scripted clock: the proof's `pause` advances the clock, the status answers by the clock, and every call the proof makes is written to one order log. The device file's open does to the function what the kernel does at that open, by the case's script: it leaves the command register the case names.
//!
//! Each refusal case asserts the step and the words of the refusal, that the mark stands with its bytes, each write of the controller's configuration, and the function's command register behind the proof, which the proof must leave as the open left it. The mark is a file the case's `lift` removes by its bytes, as the caller's removal does. The passing cases hold the order log to the module's table.
//!
//! The control runs a refusal's check over a planted proof that certifies with nothing read: the mark is lifted and the check fails.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::time::Duration;

use super::{Certificate, Config, Controller, INTERVAL, READS, Refusal, Registers, Step, admitted};
use crate::native::pci_tests::Dir;
use crate::native::{BUS_MASTER, Command, MEMORY, Unopened};

/// A killed owner's function: memory decoding, bus mastering and interrupt disable.
const LEFT: u16 = 0x0406;
/// The capabilities, the configuration and the status a controller of the kind read with no driver bound: a timeout field of 255, enabled, ready.
const CAPABILITIES: u64 = 0x0000_0020_ff01_003f;
const ENABLED: u32 = 0x0046_4001;
const READY: u32 = 0x0000_0009;
/// The low bit of the configuration is its enable bit and the low bit of the status its ready bit.
const BIT: u32 = 1;
/// The bytes the cases' mark holds: a boot's id.
const BOOT: &str = "0f2c7e9a-5b1d-4c3e-8a6f-9d0b1c2e3f4a";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Register {
    Capabilities,
    Configuration,
    Status,
}

/// What a device file's open answers where it does not return: `Unopened` is not `Clone`, so a scene holds the maker of its answer.
type Answer = fn() -> Unopened;

/// One case's function and controller, and what its doubles answer.
#[derive(Clone)]
struct Scene {
    /// The command register ahead of the proof, and whether the function advertises function-level reset.
    command: u16,
    flr: bool,
    /// What the device file's open answers, where it does not return.
    unopened: Option<Answer>,
    /// The command register the open of the device file leaves.
    behind_open: u16,
    capabilities: u64,
    configuration: u32,
    status: u32,
    /// The scripted time from which ready reads set on an enabled controller whose status starts with it clear.
    ready_at: Option<Duration>,
    /// How long behind the disable's write ready still reads set. `None` is a controller that never drops it.
    drops_ready: Option<Duration>,
    /// The `n`th read of a register, counted from 0, answers this value in place of the controller's.
    planted: Vec<(Register, usize, u64)>,
    /// The command register is set to this ahead of the `n`th read of the configuration, counted from 0.
    recommanded: Option<(usize, u16)>,
    close_fails: bool,
    lift_fails: bool,
}

impl Scene {
    /// A killed owner's controller as the kind reads: enabled and ready, dropping ready 25 ms behind the disable's write, behind an open that cleared bus mastering.
    fn killed() -> Self {
        Self {
            command: LEFT,
            flr: false,
            unopened: None,
            behind_open: LEFT & !BUS_MASTER,
            capabilities: CAPABILITIES,
            configuration: ENABLED,
            status: READY,
            ready_at: None,
            drops_ready: Some(Duration::from_millis(25)),
            planted: Vec::new(),
            recommanded: None,
            close_fails: false,
            lift_fails: false,
        }
    }
}

/// What the doubles saw of one proof.
#[derive(Default)]
struct Seen {
    log: RefCell<Vec<&'static str>>,
    clock: Cell<Duration>,
    writes: RefCell<Vec<u32>>,
    written_at: Cell<Option<Duration>>,
    reads: RefCell<Vec<Register>>,
}

impl Seen {
    fn note(&self, call: &'static str) {
        self.log.borrow_mut().push(call);
    }
}

/// The controller of one case: the file-backed function in `dir` and the scripted registers.
struct Double {
    dir: Dir,
    scene: Scene,
    seen: Rc<Seen>,
}

impl Controller for Double {
    type Config = Opened;
    type Registers = Scripted;

    fn config(&self) -> io::Result<Opened> {
        self.seen.note("config: open");
        let command = Command::file_backed(&self.dir.0)?;
        Ok(Opened(command, Rc::clone(&self.seen)))
    }

    /// The open leaves the command register the scene names, as the kernel's acts at that open leave one of their own. A refused open leaves the function as it stood.
    fn registers(&self) -> Result<Scripted, Unopened> {
        self.seen.note("device file: open");
        if let Some(unopened) = self.scene.unopened {
            return Err(unopened());
        }
        self.dir.set_command(self.scene.behind_open);
        Ok(Scripted {
            scene: self.scene.clone(),
            seen: Rc::clone(&self.seen),
            configuration: Cell::new(self.scene.configuration),
            function: ManuallyDrop::new(Dir(self.dir.0.clone())),
        })
    }
}

/// The file-backed function's `config`, with each call written to the order log.
struct Opened(Command, Rc<Seen>);

impl Config for Opened {
    fn flr(&self) -> io::Result<bool> {
        self.1.note("config: shape");
        self.0.flr()
    }

    fn command(&self) -> io::Result<u16> {
        self.1.note("config: command");
        self.0.command()
    }

    fn close(self) -> io::Result<()> {
        self.1.note("config: close");
        self.0.close()
    }
}

/// The scripted registers of one case.
struct Scripted {
    scene: Scene,
    seen: Rc<Seen>,
    configuration: Cell<u32>,
    /// The function's directory, for the scene's write of the command register. It is never dropped: the case's own `Dir` removes the directory.
    function: ManuallyDrop<Dir>,
}

impl Scripted {
    /// Counts one read of `register` and gives the value planted for it, where the scene plants one.
    fn read(&self, register: Register) -> Option<u64> {
        let mut reads = self.seen.reads.borrow_mut();
        let nth = reads.iter().filter(|read| **read == register).count();
        reads.push(register);
        let planted = self.scene.planted.iter();
        let found = planted
            .clone()
            .find(|(of, at, _)| (*of, *at) == (register, nth));
        found.map(|(_, _, value)| *value)
    }

    /// The ready bit by the scripted clock: behind the disable's write it stays set for the scene's span, and ahead of it an enabled controller whose status started clear sets it at the scene's time.
    fn ready(&self) -> bool {
        let now = self.seen.clock.get();
        match self.seen.written_at.get() {
            Some(written) => (self.scene.drops_ready).is_none_or(|span| now < written + span),
            None if self.scene.status & BIT != 0 => true,
            None => self.scene.ready_at.is_some_and(|at| now >= at),
        }
    }
}

impl Registers for Scripted {
    fn capabilities(&self) -> io::Result<u64> {
        self.seen.note("registers: capabilities");
        let planted = self.read(Register::Capabilities);
        Ok(planted.unwrap_or(self.scene.capabilities))
    }

    fn configuration(&self) -> io::Result<u32> {
        self.seen.note("registers: configuration");
        let nth = (self.seen.reads.borrow().iter())
            .filter(|read| **read == Register::Configuration)
            .count();
        if let Some((_, command)) = self.scene.recommanded.filter(|(at, _)| *at == nth) {
            self.function.set_command(command);
        }
        let planted = self.read(Register::Configuration);
        Ok(planted.map_or(self.configuration.get(), |value| value as u32))
    }

    fn status(&self) -> io::Result<u32> {
        self.seen.note("registers: status");
        let planted = self.read(Register::Status);
        let status = (self.scene.status & !BIT) | u32::from(self.ready());
        Ok(planted.map_or(status, |value| value as u32))
    }

    fn configure(&self, configuration: u32) -> io::Result<()> {
        self.seen.note("registers: configuration written");
        self.seen.writes.borrow_mut().push(configuration);
        self.seen.written_at.set(Some(self.seen.clock.get()));
        self.configuration.set(configuration);
        Ok(())
    }

    fn close(self) -> io::Result<()> {
        self.seen.note("device file: close");
        match self.scene.close_fails {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => Ok(()),
        }
    }
}

/// A proof as a case runs it: over the case's controller, its scripted pause and its removal of the mark.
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
        configuration: 0,
        status: 0,
        command: MEMORY,
    };
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

/// What one proof left, as a value that outlives the fixtures.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    /// The refusal's step and words, or `None` for a proof that returned `Ok`.
    refused: Option<(Step, String)>,
    /// The refusal's line.
    said: Option<String>,
    /// Whether the mark stands with the bytes it was given.
    mark: bool,
    /// Each write of the controller's configuration.
    writes: Vec<u32>,
    /// The function's command register behind the proof.
    command: u16,
    /// The scripted time the proof's pauses took.
    waited: Duration,
    /// Every call the proof made of its controller, in order, with the mark's removal.
    log: Vec<&'static str>,
}

/// Runs `prove` over `scene` with a mark that holds [`BOOT`], and reads what it left.
fn left_by(scene: Scene, prove: Proof) -> Left {
    let capabilities = Some(scene.flr);
    let dir = Dir::new(scene.command, capabilities);
    let mark = dir.0.join("mark");
    fs::write(&mark, BOOT).unwrap();
    let seen = Rc::new(Seen::default());
    let lift_fails = scene.lift_fails;
    let double = Double {
        dir,
        scene,
        seen: Rc::clone(&seen),
    };
    let mut pause = |interval| seen.clock.set(seen.clock.get() + interval);
    let mut lift = |_: Certificate| {
        seen.note("mark: removal");
        if lift_fails {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        match fs::read(&mark)? == BOOT.as_bytes() {
            true => fs::remove_file(&mark),
            false => Err(io::ErrorKind::InvalidData.into()),
        }
    };
    let refused = prove(&double, &mut pause, &mut lift).err();
    Left {
        said: refused.as_ref().map(Refusal::to_string),
        refused: refused.map(|refusal| (refusal.step, refusal.why)),
        mark: fs::read(&mark).is_ok_and(|held| held == BOOT.as_bytes()),
        writes: seen.writes.borrow().clone(),
        command: double.dir.command(),
        waited: seen.clock.get(),
        log: seen.log.borrow().clone(),
    }
}

/// The check of a refusal: `prove` over `scene` ends at `step` with the words `why`, the mark stands, the controller's configuration was written `writes` and nothing else, and the function's command register reads `command`.
fn refuses_by(prove: Proof, scene: Scene, (step, why): (Step, &str), writes: &[u32], command: u16) {
    let left = left_by(scene, prove);
    assert!(left.mark, "the mark was lifted: {:?}", left.refused);
    let refused = left
        .refused
        .as_ref()
        .map(|(step, why)| (*step, why.as_str()));
    assert_eq!(refused, Some((step, why)), "the refusal");
    assert_eq!(left.writes, writes, "the writes of the configuration");
    assert_eq!(
        left.command, command,
        "the command register behind the proof"
    );
    assert_ne!(left.log.last(), Some(&"mark: removal"), "the last call");
}

/// [`refuses_by`] the proof under test, over a function whose open left the scene's command register.
fn refuses(scene: Scene, refusal: (Step, &str), writes: &[u32]) {
    let command = scene.behind_open;
    refuses_by(proved, scene, refusal, writes, command);
}

/// The configuration the disable writes over [`ENABLED`]: the enable bit clear and every other bit as it read.
const DISABLED: u32 = ENABLED & !BIT;

/// The calls of a proof over a killed owner's controller that drops ready 25 ms behind the disable, in the order of the module's table: the steps' numbers stand beside their calls.
const ORDER: [&str; 17] = [
    "config: open",                     // 1
    "config: shape",                    // 2
    "device file: open",                // 3
    "config: command",                  // 4
    "registers: capabilities",          // 5
    "registers: configuration",         // 5
    "registers: status",                // 5
    "registers: configuration written", // 6, the one write
    "registers: status",                // 6, at 10 ms: ready set
    "registers: status",                // 6, at 20 ms: ready set
    "registers: status",                // 6, at 30 ms: ready clear
    "registers: configuration",         // 7
    "registers: status",                // 7
    "config: command",                  // 7
    "device file: close",               // 8
    "config: close",                    // 8
    "mark: removal",                    // 9
];

/// A killed owner's controller, enabled and ready, is disabled by one write and certified by read-backs, in the table's order: the mark is removed last, behind the closes, and the function's command register is left as the open left it.
#[test]
fn the_proof_disables_an_enabled_controller_in_the_table_s_order_and_lifts_the_mark_last() {
    let left = left_by(Scene::killed(), proved);
    println!("the order log of the passing case:");
    for (at, call) in left.log.iter().enumerate() {
        println!("{:>2}  {call}", at + 1);
    }
    let expected = Left {
        refused: None,
        said: None,
        mark: false,
        writes: vec![DISABLED],
        command: LEFT & !BUS_MASTER,
        waited: 3 * INTERVAL,
        log: ORDER.to_vec(),
    };
    assert_eq!(left, expected);
}

/// Where the kernel's reset at the open left the controller disabled, the proof writes nothing and still reads its certificate: every call of [`ORDER`] but the write and its polls.
#[test]
fn a_controller_that_reads_disabled_is_certified_by_read_backs_with_nothing_written() {
    let scene = Scene {
        configuration: DISABLED,
        status: 0,
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    let mut log = ORDER.to_vec();
    log.drain(7..11);
    let expected = Left {
        refused: None,
        said: None,
        mark: false,
        writes: Vec::new(),
        command: LEFT & !BUS_MASTER,
        waited: Duration::ZERO,
        log,
    };
    assert_eq!(left, expected);
}

/// An enabled controller whose ready reads clear is awaited ahead of the disable: ready sets at 30 ms, on the wait's third read, the disable is written behind it, and ready drops on the third read behind the write.
#[test]
fn ready_is_awaited_ahead_of_the_disable_where_an_enabled_controller_reads_it_clear() {
    let scene = Scene {
        status: 0,
        ready_at: Some(Duration::from_millis(30)),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    let mut log = ORDER.to_vec();
    log.splice(7..7, ["registers: status"; 3]);
    let expected = Left {
        refused: None,
        said: None,
        mark: false,
        writes: vec![DISABLED],
        command: LEFT & !BUS_MASTER,
        waited: 6 * INTERVAL,
        log,
    };
    assert_eq!(left, expected);
}

/// Step 2: a function whose function-level-reset bit reads set is refused at its shape, ahead of the device file's open, so the function stands as the dead owner left it.
#[test]
fn a_function_with_function_level_reset_is_refused_at_its_shape() {
    let scene = Scene {
        flr: true,
        ..Scene::killed()
    };
    let refusal = (Step::Shape, "the function-level-reset bit reads set");
    refuses_by(proved, scene.clone(), refusal, &[], LEFT);
    let log = left_by(scene, proved).log;
    assert_eq!(log, ["config: open", "config: shape"]);
}

/// Step 3: a group that another holder has and a request the kernel refuses both end the proof at the device file, with no register read.
#[test]
fn a_busy_group_and_a_refused_request_are_refused_at_the_device_file() {
    let refused = || Unopened::Refused("set-iommu", Some(io::ErrorKind::PermissionDenied.into()));
    let cases: [(Answer, &str); 2] = [
        (|| Unopened::Busy, "the group has another holder"),
        (refused, "set-iommu was refused: permission denied"),
    ];
    for (unopened, why) in cases {
        let scene = Scene {
            unopened: Some(unopened),
            ..Scene::killed()
        };
        refuses_by(proved, scene.clone(), (Step::DeviceFile, why), &[], LEFT);
        let log = left_by(scene, proved).log;
        assert_eq!(log.last(), Some(&"device file: open"), "{why}");
    }
}

/// Step 4: behind an open that returned, a command register of all zeroes, of all ones, with memory decoding clear or with bus mastering still set is refused ahead of every register of the controller, in a line that names the step by its number in the table and by its words.
#[test]
fn a_command_register_that_is_invalid_or_not_quiet_behind_the_open_is_refused() {
    for (behind_open, why) in [
        (0, "the command register reads all zeroes"),
        (u16::MAX, "the command register reads all ones"),
        (LEFT & !BUS_MASTER & !MEMORY, "memory decoding reads clear"),
        (LEFT, "bus mastering reads set"),
    ] {
        let scene = Scene {
            behind_open,
            ..Scene::killed()
        };
        refuses(scene.clone(), (Step::Command, why), &[]);
        let left = left_by(scene, proved);
        assert_eq!(left.log.last(), Some(&"config: command"), "{why}");
        let line = format!("step 4 (the command register): {why}");
        assert_eq!(left.said, Some(line));
    }
}

/// Step 5: the open returned, the kernel's reset behind it, and a register of the controller reads all ones: the open showed nothing, and the proof is refused at the invalid read with nothing written.
#[test]
fn registers_that_read_invalid_behind_an_open_that_returned_are_refused() {
    for (register, value, why) in [
        (
            Register::Capabilities,
            u64::MAX,
            "the capabilities read all ones",
        ),
        (
            Register::Configuration,
            u64::from(u32::MAX),
            "the configuration reads all ones",
        ),
        (
            Register::Status,
            u64::from(u32::MAX),
            "the status reads all ones",
        ),
    ] {
        let scene = Scene {
            planted: vec![(register, 0, value)],
            ..Scene::killed()
        };
        refuses(scene, (Step::Registers, why), &[]);
    }
}

/// Step 6, the first wait: an enabled controller whose ready never sets is refused when the wait has taken its count of reads, [`READS`] reads [`INTERVAL`] apart on the scripted clock, with nothing written.
#[test]
fn a_ready_that_never_sets_is_refused_at_the_wait_s_count_with_nothing_written() {
    let scene = Scene {
        status: 0,
        ..Scene::killed()
    };
    let why = "ready stayed clear through 1000 reads of the status";
    refuses(scene.clone(), (Step::Disable, why), &[]);
    let left = left_by(scene, proved);
    assert_eq!(left.waited, READS * INTERVAL);
    assert_eq!(left.waited, Duration::from_secs(10));
}

/// Step 6, the second wait: a controller that never drops ready behind the disable is refused when the wait has taken its count, with the disable its one write and no write behind the refusal.
#[test]
fn a_ready_that_never_drops_is_refused_at_the_wait_s_count_behind_the_one_write() {
    let scene = Scene {
        drops_ready: None,
        ..Scene::killed()
    };
    let why = "ready stayed set through 1000 reads of the status";
    refuses(scene.clone(), (Step::Disable, why), &[DISABLED]);
    let left = left_by(scene, proved);
    assert_eq!(left.waited, Duration::from_secs(10));
    assert_eq!(left.log.last(), Some(&"registers: status"));
}

/// Step 6: a wait is held to the controller's own timeout where that is shorter than the count. A timeout field of 1 is 500 ms, 50 reads, and a controller that drops ready at 510 ms is refused; a field of 0 leaves no read, and the proof is refused ahead of its write.
#[test]
fn a_wait_is_held_to_the_controller_s_own_timeout_where_that_is_shorter() {
    let timeout = |field: u64| (CAPABILITIES & !(0xff << 24)) | (field << 24);
    let scene = Scene {
        capabilities: timeout(1),
        drops_ready: Some(Duration::from_millis(510)),
        ..Scene::killed()
    };
    let why = "ready stayed set through 50 reads of the status";
    refuses(scene.clone(), (Step::Disable, why), &[DISABLED]);
    assert_eq!(left_by(scene, proved).waited, Duration::from_millis(500));
    let scene = Scene {
        capabilities: timeout(0),
        ..Scene::killed()
    };
    let why = "the controller's timeout leaves a wait no read of the status";
    refuses(scene, (Step::Disable, why), &[]);
}

/// Step 6: an invalid status inside a wait is refused there, and the wait reads no further.
#[test]
fn a_status_that_reads_invalid_inside_a_wait_is_refused() {
    let scene = Scene {
        planted: vec![(Register::Status, 2, u64::from(u32::MAX))],
        drops_ready: None,
        ..Scene::killed()
    };
    refuses(
        scene.clone(),
        (Step::Disable, "the status reads all ones"),
        &[DISABLED],
    );
    assert_eq!(left_by(scene, proved).waited, 2 * INTERVAL);
}

/// Step 7: behind a wait that passed, a configuration that reads enabled again, a status that reads ready again, an invalid read of either, and a command register that shows bus mastering set are each refused at the certificate. The disable is the one write, and the mark stands.
#[test]
fn a_certificate_that_reads_a_mismatch_or_an_invalid_register_is_refused() {
    let ones = u64::from(u32::MAX);
    let mismatch = |configuration: u32, status: u32| {
        format!(
            "configuration {configuration:#010x} and status {status:#010x} do not read disabled"
        )
    };
    let settled = READY & !BIT;
    for (planted, why) in [
        (
            (Register::Configuration, 1, u64::from(ENABLED)),
            mismatch(ENABLED, settled),
        ),
        (
            (Register::Status, 4, u64::from(READY)),
            mismatch(DISABLED, READY),
        ),
        (
            (Register::Configuration, 1, ones),
            "the configuration reads all ones".to_owned(),
        ),
        (
            (Register::Status, 4, ones),
            "the status reads all ones".to_owned(),
        ),
    ] {
        let scene = Scene {
            planted: vec![planted],
            ..Scene::killed()
        };
        refuses(scene, (Step::Certificate, why.as_str()), &[DISABLED]);
    }
    let scene = Scene {
        recommanded: Some((1, LEFT)),
        ..Scene::killed()
    };
    let refusal = (Step::Certificate, "bus mastering reads set");
    refuses_by(proved, scene, refusal, &[DISABLED], LEFT);
}

/// Step 8: a close of the function's descriptors that fails is refused behind a certificate that was read, with both closes made and the mark standing.
#[test]
fn a_close_that_fails_is_refused_with_the_mark_standing() {
    let scene = Scene {
        close_fails: true,
        ..Scene::killed()
    };
    let refusal = (Step::Close, "operation interrupted");
    refuses(scene.clone(), refusal, &[DISABLED]);
    let log = left_by(scene, proved).log;
    assert_eq!(
        log[log.len() - 2..],
        ["device file: close", "config: close"]
    );
}

/// Step 9: a removal of the mark that fails is the proof's refusal, behind every other step, and the mark stands.
#[test]
fn a_removal_that_fails_is_the_proof_s_refusal() {
    let scene = Scene {
        lift_fails: true,
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    let refused = Some((Step::Mark, "permission denied".to_owned()));
    assert_eq!((left.refused, left.mark), (refused, true));
    assert_eq!(left.log, ORDER);
}

/// The control of the refusal cases: the planted proof that certifies with nothing read goes to the mark's removal over a function whose bus mastering reads set, and the check of that refusal fails at its first assertion.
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
