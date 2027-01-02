//! The proof's cases, over the tree's double of a function and a scripted double of the registers.
//!
//! The function is the file-backed function of the PCI cases: a `config` file whose command register the cases read behind the proof. The registers are a script on a scripted clock: the proof's `pause` advances the clock, the status answers by the clock, and every call the proof makes is written to one order log. The device file's open does to the function what the kernel does at that open, by the case's script: it leaves the command register the case names and, where the case names a rewrite, a `config` whose capability list reads otherwise than step 2 read it. A case can name further rewrites, one for each pause of step 7's waits for Transactions Pending in their order: a list that changes between two polls of a wait. Or it names a history of the function's list on the clock of the PCI cases: each read of `config` is one tick, a move of the list begins and ends ahead of a read, and the reads of the step the history stands in are kept in their order.
//!
//! Each refusal case asserts the step and the words of the refusal, that the mark stands with its bytes, each write of the controller's configuration, and the function's command register behind the proof. The proof writes nothing to the function's configuration space, so behind a case that register reads what the scripted open and the case's own script left of it. On a host what it reads behind a refusal is the kernel's, by its acts at the device file's open and at each close, which the doubles script at an open that returns and nowhere else. The mark is a file the case's `lift` removes by its bytes, as the caller's removal does. The passing cases hold the order log to the module's table and the certificate to its read-backs.
//!
//! The control runs a refusal's check over a planted proof that certifies with nothing read: the mark is lifted and the check fails. One case holds the device file's own registers to the controller's offsets, over an ordinary file.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::rc::Rc;
use std::time::Duration;

use super::{Certificate, Config, Controller, OnHost, Refusal, Registers, Shown, Step, admitted};
use crate::bind::SysfsKernel;
use crate::native::pci_tests::{
    AGAIN, Dir, History, Images, Moves, PENDING, READING, Reads, WALK, lived, offsets, pauses,
    relist, set_pending,
};
use crate::native::{Began, Command, DeviceFile, Unopened};

/// A killed owner's function: memory decoding, bus mastering and interrupt disable.
pub(crate) const LEFT: u16 = 0x0406;
/// The function behind an open that cleared bus mastering.
const OPENED: u16 = 0x0402;
/// The low word of the capabilities, the configuration and the status a controller of the kind read with no driver bound: a timeout field of 255, enabled, ready.
const CAPABILITIES: u32 = 0xff01_003f;
const ENABLED: u32 = 0x0046_4001;
const READY: u32 = 0x0000_0009;
/// The low bit of the configuration is its enable bit and the low bit of the status its ready bit.
const BIT: u32 = 1;
/// The configuration the disable writes over [`ENABLED`]: the enable bit clear and every other bit as it read.
pub(crate) const DISABLED: u32 = 0x0046_4000;
/// The bytes the cases' mark holds: a boot's id.
const BOOT: &str = "0f2c7e9a-5b1d-4c3e-8a6f-9d0b1c2e3f4a";

/// CERTIFICATE, held at build time: if [`Certificate`] implements `Clone`, two `AmbiguousIfClone` implementations apply and the lookup becomes ambiguous, so a certificate cannot be copied to stand behind a second removal. `Copy` needs `Clone`, so it is implemented neither. That its fields are its module's alone and that the removal takes it by value are held by the module's privacy and by the signature of `admitted`.
const _: () = {
    trait AmbiguousIfClone<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfClone<()> for T {}
    impl<T: Clone> AmbiguousIfClone<u8> for T {}
    let _ = <Certificate as AmbiguousIfClone<_>>::item;
};

/// The host's own controller reads its function's `config` through [`Shown`], held at build time: the function item below exists only for a controller whose `Config` is `Shown`, and it is named for the controller of a host. A host's controller that gave a bare [`Command`] would keep no answer of step 2, and step 7 would read Transactions Pending wherever the list led by then; the cases here, which bind `Shown` in their own double, would pass over it.
const _: () = {
    fn read_through_shown<C: Controller<Config = Shown>>() {}
    let _ = read_through_shown::<OnHost<'static, SysfsKernel>>;
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Register {
    Capabilities,
    Configuration,
    Status,
}

/// What a planted read answers in place of the controller's value.
#[derive(Debug, Clone, Copy)]
enum Planted {
    Reads(u32),
    Fails,
}

/// One of the two closes of step 8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closing {
    DeviceFile,
    Config,
}

/// What a device file's open answers where it does not return: `Unopened` is not `Clone`, so a scene holds the maker of its answer.
pub(crate) type Answer = fn() -> Unopened;

/// The error of a planted failure.
fn failed() -> io::Error {
    io::ErrorKind::BrokenPipe.into()
}

/// One case's function and controller, and what its doubles answer.
#[derive(Clone)]
pub(crate) struct Scene {
    /// The command register ahead of the proof, and whether the function advertises function-level reset.
    command: u16,
    flr: bool,
    /// Whether the function's `config` is gone ahead of the proof.
    unconfigured: bool,
    /// Rewrites the bytes of the function's `config` ahead of the proof, and lengthens them where a case reads past their end, for a capability list the fixture does not write.
    relisted: Option<fn(&mut Vec<u8>)>,
    /// Rewrites the bytes of the function's `config` at the device file's open, behind step 2's read of them: a list that reads otherwise from the open on, at which the kernel may attempt a reset of the function.
    relisted_at_open: Option<fn(&mut Vec<u8>)>,
    /// Rewrites of the bytes of the function's `config` for the pauses of step 7's waits for Transactions Pending, one for each pause in their order, each between two reads of Device Status of one wait. A pause past the last rewrite changes nothing.
    relisted_in_pauses: Vec<fn(&mut Vec<u8>)>,
    /// The history of the function's list that the proof's reads of `config` run under, on the clock of the PCI cases, in the stage it names: step 2 stands ahead of every read of the command register, and step 7's wait behind the second. A scene with a history names no rewrite for a pause.
    history: Option<History>,
    /// What the device file's open answers, where it does not return.
    pub(crate) unopened: Option<Answer>,
    /// The command register the open of the device file leaves.
    pub(crate) behind_open: u16,
    /// Whether the function's Transactions Pending reads set.
    pending: bool,
    capabilities: u32,
    configuration: u32,
    status: u32,
    /// The scripted time from which ready reads set on an enabled controller whose status starts with it clear.
    ready_at: Option<Duration>,
    /// How long behind the disable's write ready still reads set. `None` is a controller that never drops it.
    pub(crate) drops_ready: Option<Duration>,
    /// The `n`th read of a register, counted from 0, answers this in place of the controller's value.
    planted: Vec<(Register, usize, Planted)>,
    /// The command register is set to this ahead of the `n`th read of the configuration, counted from 0.
    recommanded: Option<(usize, u16)>,
    /// Whether the write of the configuration fails.
    write_fails: bool,
    /// The close that fails.
    close_fails: Option<Closing>,
    /// The `n`th read of the function's configuration space, counted from 0, fails: its shape is read 0, its command register is reads 1 and 2, and its Transactions Pending is read 3.
    config_fails: Option<usize>,
    lift_fails: bool,
}

impl Scene {
    /// A killed owner's controller as the kind reads: enabled and ready, dropping ready 25 ms behind the disable's write, behind an open that cleared bus mastering.
    pub(crate) fn killed() -> Self {
        Self {
            command: LEFT,
            flr: false,
            unconfigured: false,
            relisted: None,
            relisted_at_open: None,
            relisted_in_pauses: Vec::new(),
            history: None,
            unopened: None,
            behind_open: OPENED,
            pending: false,
            capabilities: CAPABILITIES,
            configuration: ENABLED,
            status: READY,
            ready_at: None,
            drops_ready: Some(Duration::from_millis(25)),
            planted: Vec::new(),
            recommanded: None,
            write_fails: false,
            close_fails: None,
            config_fails: None,
            lift_fails: false,
        }
    }
}

fn function(scene: &Scene) -> Rc<Dir> {
    let dir = Dir::new(scene.command, Some(scene.flr));
    if scene.pending {
        set_pending(dir.path(), true);
    }
    Rc::new(dir)
}

/// What the doubles saw of one proof.
#[derive(Default)]
struct Seen {
    log: RefCell<Vec<&'static str>>,
    clock: Cell<Duration>,
    writes: RefCell<Vec<u32>>,
    written_at: Cell<Option<Duration>>,
    reads: RefCell<Vec<Register>>,
    /// The reads of `config` that the proof made in the stage of the scene's history.
    config_reads: RefCell<Option<Reads>>,
}

impl Seen {
    fn note(&self, call: &'static str) {
        self.log.borrow_mut().push(call);
    }
}

/// The controller of one case: the file-backed function in `dir`, which its scripted registers share, and the scripted registers.
pub(crate) struct Double {
    dir: Rc<Dir>,
    scene: Scene,
    seen: Rc<Seen>,
}

impl Double {
    /// The controller of `scene`, over a function of its own. The cell's cases of the start path walk the proof over it.
    pub(crate) fn over(scene: Scene) -> Self {
        Self {
            dir: function(&scene),
            scene,
            seen: Rc::default(),
        }
    }

    /// Every call the proof made of this controller, in order.
    pub(crate) fn log(&self) -> Vec<&'static str> {
        self.seen.log.borrow().clone()
    }

    /// Each write of the controller's configuration.
    pub(crate) fn writes(&self) -> Vec<u32> {
        self.seen.writes.borrow().clone()
    }

    /// Advances the scripted clock by `interval`, as the proof's pause over this controller does.
    pub(crate) fn paused(&self, interval: Duration) {
        self.seen.clock.set(self.seen.clock.get() + interval);
    }
}

impl Controller for Double {
    type Config = Opened;
    type Registers = Scripted;

    fn config(&self) -> io::Result<Opened> {
        self.seen.note("config: open");
        let command = Command::file_backed(self.dir.path())?;
        if let Some(history) = self.scene.history {
            let reads = lived(&command, self.dir.path(), history);
            *self.seen.config_reads.borrow_mut() = Some(reads);
        } else {
            let dir = self.dir.path().to_owned();
            let mut rewrites = self.scene.relisted_in_pauses.clone().into_iter();
            command.pause_with(move || {
                if let Some(relisted) = rewrites.next() {
                    relist(&dir, relisted);
                }
            });
        }
        Ok(Opened {
            command: Shown::over(command, Began::Reading),
            seen: Rc::clone(&self.seen),
            close_fails: self.scene.close_fails == Some(Closing::Config),
            reads: Cell::new(0),
            read_fails: self.scene.config_fails,
        })
    }

    /// The open leaves the command register the scene names, as the kernel's acts at that open leave one of their own, and rewrites `config` where the scene names a rewrite. A refused open is scripted to leave the function as it stood; on a host the kernel can act on the function ahead of a refusal at a later request of the open, and it acts again at each close.
    fn registers(&self) -> Result<Scripted, Unopened> {
        self.seen.note("device file: open");
        if let Some(unopened) = self.scene.unopened {
            return Err(unopened());
        }
        self.dir.set_command(self.scene.behind_open);
        if let Some(relisted) = self.scene.relisted_at_open {
            relist(self.dir.path(), relisted);
        }
        Ok(Scripted {
            scene: self.scene.clone(),
            seen: Rc::clone(&self.seen),
            configuration: Cell::new(self.scene.configuration),
            function: Rc::clone(&self.dir),
        })
    }
}

/// The file-backed function's `config` as the proof's own [`Shown`] reads it, with each call written to the order log.
pub(crate) struct Opened {
    command: Shown,
    seen: Rc<Seen>,
    close_fails: bool,
    reads: Cell<usize>,
    read_fails: Option<usize>,
}

impl Opened {
    /// Counts one read of the configuration space and fails it where the scene plants a failure for it.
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

/// The scripted registers of one case.
pub(crate) struct Scripted {
    scene: Scene,
    seen: Rc<Seen>,
    configuration: Cell<u32>,
    /// The function's directory, for the scene's write of the command register: the case's one fixture, shared with its controller.
    function: Rc<Dir>,
}

impl Scripted {
    /// Counts one read of `register` and answers it: the scene's plant for this read where it holds one, and the controller's `value` where not.
    fn read(&self, register: Register, value: u32) -> io::Result<u32> {
        let mut reads = self.seen.reads.borrow_mut();
        let nth = reads.iter().filter(|read| **read == register).count();
        reads.push(register);
        let mut planted = self.scene.planted.iter();
        match planted.find(|(of, at, _)| (*of, *at) == (register, nth)) {
            Some((_, _, Planted::Reads(value))) => Ok(*value),
            Some((_, _, Planted::Fails)) => Err(failed()),
            None => Ok(value),
        }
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
    fn capabilities(&self) -> io::Result<u32> {
        self.seen.note("registers: capabilities");
        self.read(Register::Capabilities, self.scene.capabilities)
    }

    fn configuration(&self) -> io::Result<u32> {
        self.seen.note("registers: configuration");
        let nth = (self.seen.reads.borrow().iter())
            .filter(|read| **read == Register::Configuration)
            .count();
        if let Some((_, command)) = self.scene.recommanded.filter(|(at, _)| *at == nth) {
            self.function.set_command(command);
        }
        self.read(Register::Configuration, self.configuration.get())
    }

    fn status(&self) -> io::Result<u32> {
        self.seen.note("registers: status");
        let status = (self.scene.status & !BIT) | u32::from(self.ready());
        self.read(Register::Status, status)
    }

    fn configure(&self, configuration: u32) -> io::Result<()> {
        self.seen.note("registers: configuration written");
        if self.scene.write_fails {
            return Err(failed());
        }
        self.seen.writes.borrow_mut().push(configuration);
        self.seen.written_at.set(Some(self.seen.clock.get()));
        self.configuration.set(configuration);
        Ok(())
    }

    fn close(self) -> io::Result<()> {
        self.seen.note("device file: close");
        match self.scene.close_fails {
            Some(Closing::DeviceFile) => Err(failed()),
            _ => Ok(()),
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
        command: OPENED,
    };
    lift(certificate).map_err(|error| Refusal::at(Step::Mark, error))
}

/// What one proof left, as a value that outlives the fixtures.
#[derive(Debug, PartialEq, Eq)]
struct Left {
    /// The refusal's step and words, or `None` for a proof that returned `Ok`.
    refused: Option<(Step, String)>,
    /// The certificate the removal was handed, by its three fields: the configuration, the status and the command register.
    certificate: Option<(u32, u32, u16)>,
    /// Whether the mark stands with the bytes it was given.
    mark: bool,
    /// Each write of the controller's configuration.
    writes: Vec<u32>,
    /// The function's command register behind the proof, or `None` where its `config` is gone.
    command: Option<u16>,
    /// The scripted time the proof's pauses took.
    waited: Duration,
    /// Every call the proof made of its controller, in order, with the mark's removal.
    log: Vec<&'static str>,
}

/// Runs `prove` over `scene` with a mark that holds [`BOOT`], and reads what it left.
fn left_by(scene: Scene, prove: Proof) -> Left {
    read_by(scene, prove).0
}

/// What `prove` left over `scene`, with the offsets of the reads of `config` that it made in the stage of the scene's history and the pauses among them.
fn read_by(scene: Scene, prove: Proof) -> (Left, Vec<u64>, usize) {
    let dir = function(&scene);
    let mark = dir.path().join("mark");
    fs::write(&mark, BOOT).unwrap();
    if scene.unconfigured {
        fs::remove_file(dir.path().join("config")).unwrap();
    }
    if let Some(relisted) = scene.relisted {
        relist(dir.path(), relisted);
    }
    let seen = Rc::new(Seen::default());
    let lift_fails = scene.lift_fails;
    let double = Double {
        dir,
        scene,
        seen: Rc::clone(&seen),
    };
    let mut pause = |interval| seen.clock.set(seen.clock.get() + interval);
    let mut certificate = None;
    let mut lift = |handed: Certificate| {
        seen.note("mark: removal");
        certificate = Some((handed.configuration, handed.status, handed.command));
        if lift_fails {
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
        command: double.dir.command_read(),
        waited: seen.clock.get(),
        log: seen.log.borrow().clone(),
    };
    let reads = seen.config_reads.borrow().clone().unwrap_or_default();
    (left, offsets(&reads), pauses(&reads))
}

/// The check of a refusal: `prove` over `scene` ends at `step` with the words `why`, the mark stands, the controller's configuration was written `writes` and nothing else, and the function's command register reads `command`. It returns what the proof left, for what a case holds beside these.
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
    assert_eq!(left.writes, writes, "the writes of the configuration");
    assert_eq!(left.command, Some(command), "the command register");
    left
}

/// [`refuses_by`] the proof under test, over a function whose open left the scene's command register.
fn refuses(scene: Scene, refusal: (Step, &str), writes: &[u32]) -> Left {
    let command = scene.behind_open;
    refuses_by(proved, scene, refusal, writes, command)
}

/// The calls of a proof over a killed owner's controller that drops ready 25 ms behind the disable, in the order of the module's table: the steps' numbers stand beside their calls.
pub(crate) const ORDER: [&str; 18] = [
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
    "config: pending",                  // 7
    "device file: close",               // 8
    "config: close",                    // 8
    "mark: removal",                    // 9
];

/// A proof over [`Scene::killed`] makes this many calls of its controller before the mark's removal.
pub(crate) const CALLS: usize = ORDER.len() - 1;

/// The certificate of a proof over [`Scene::killed`], by its fields: the configuration with its enable bit clear, the status with its ready bit clear, and the command register the open left.
fn read_backs() -> Option<(u32, u32, u16)> {
    Some((DISABLED, READY & !BIT, OPENED))
}

/// The reads of the status a proof made, counted in its order log.
fn status_reads(left: &Left) -> usize {
    let reads = left.log.iter().filter(|call| **call == "registers: status");
    reads.count()
}

/// A killed owner's controller, enabled and ready, is disabled by one write and certified by read-backs, in the table's order: the mark is removed last, behind the closes, with a certificate that holds the read-backs, and the function's command register is left as the open left it.
#[test]
fn the_proof_disables_an_enabled_controller_in_the_table_s_order_and_lifts_the_mark_last() {
    let left = left_by(Scene::killed(), proved);
    println!("the order log of the passing case:");
    for (at, call) in left.log.iter().enumerate() {
        println!("{:>2}  {call}", at + 1);
    }
    let expected = Left {
        refused: None,
        certificate: read_backs(),
        mark: false,
        writes: vec![DISABLED],
        command: Some(OPENED),
        waited: Duration::from_millis(30),
        log: ORDER.to_vec(),
    };
    assert_eq!(left, expected);
}

/// Where the kernel's reset at the open left the controller disabled, the proof writes nothing and still reads its certificate: every call of [`ORDER`] but the write and its polls.
#[test]
fn a_controller_that_reads_disabled_is_certified_by_read_backs_with_nothing_written() {
    let scene = Scene {
        configuration: DISABLED,
        status: READY & !BIT,
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    let mut log = ORDER.to_vec();
    log.drain(7..11);
    let expected = Left {
        refused: None,
        certificate: read_backs(),
        mark: false,
        writes: Vec::new(),
        command: Some(OPENED),
        waited: Duration::ZERO,
        log,
    };
    assert_eq!(left, expected);
}

/// Step 7 on the branch that writes nothing: a controller that reads enable clear and ready still set, a disable in progress, is waited for by nothing and refused at the certificate, behind its two reads. A proof that judged step 7's reads only behind its own write would lift the mark over it.
#[test]
fn a_disable_that_reads_pending_behind_no_write_is_refused_at_the_certificate() {
    let scene = Scene {
        configuration: DISABLED,
        ..Scene::killed()
    };
    let why = "configuration 0x00464000 and status 0x00000009 do not read disabled";
    let left = refuses(scene, (Step::Certificate, why), &[]);
    assert_eq!(left.waited, Duration::ZERO);
    let mut log = ORDER[..7].to_vec();
    log.extend(["registers: configuration", "registers: status"]);
    assert_eq!(left.log, log);
}

/// The certificate holds what step 7 read, and the one write is the configuration as step 5 read it with its enable bit clear. The controller reads a second configuration, and step 7's three reads are scripted to differ from every read ahead of them: a configuration that lost a further bit, a status of zero, and a command register without interrupt disable. A proof that kept an earlier value for the certificate, or wrote a constant, shows in one of them.
#[test]
fn the_certificate_holds_step_7_s_reads_and_the_write_is_the_configuration_read_with_enable_clear()
{
    let scene = Scene {
        configuration: 0x0052_8001,
        planted: vec![
            (Register::Configuration, 1, Planted::Reads(0x0052_0000)),
            (Register::Status, 4, Planted::Reads(0)),
        ],
        recommanded: Some((1, 0x0002)),
        ..Scene::killed()
    };
    let expected = Left {
        refused: None,
        certificate: Some((0x0052_0000, 0, 0x0002)),
        mark: false,
        writes: vec![0x0052_8000],
        command: Some(0x0002),
        waited: Duration::from_millis(30),
        log: ORDER.to_vec(),
    };
    assert_eq!(left_by(scene, proved), expected);
}

/// Each wait passes on its last permitted read: ready sets on the first wait's 1,000th read, at 10 s, and drops on the second wait's 1,000th, 10 s behind the write. A wait that made one read fewer than its count would refuse this controller.
#[test]
fn each_wait_passes_on_its_last_permitted_read() {
    let scene = Scene {
        status: READY & !BIT,
        ready_at: Some(Duration::from_secs(10)),
        drops_ready: Some(Duration::from_secs(10)),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!(left.refused, None);
    assert_eq!((left.certificate, left.mark), (read_backs(), false));
    assert_eq!(left.writes, [DISABLED]);
    assert_eq!(left.waited, Duration::from_secs(20));
    assert_eq!(status_reads(&left), 2_002, "1 + 1,000 + 1,000 + 1");
}

/// An enabled controller whose ready reads clear is awaited ahead of the disable: ready sets at 30 ms, on the wait's third read, the disable is written behind it, and ready drops on the third read behind the write.
#[test]
fn ready_is_awaited_ahead_of_the_disable_where_an_enabled_controller_reads_it_clear() {
    let scene = Scene {
        status: READY & !BIT,
        ready_at: Some(Duration::from_millis(30)),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    let mut log = ORDER.to_vec();
    log.splice(7..7, ["registers: status"; 3]);
    let expected = Left {
        refused: None,
        certificate: read_backs(),
        mark: false,
        writes: vec![DISABLED],
        command: Some(OPENED),
        waited: Duration::from_millis(60),
        log,
    };
    assert_eq!(left, expected);
}

/// Step 1: a function whose `config` cannot be opened is refused at its open, with no other call made.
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

/// Step 2: a function whose function-level-reset bit reads set is refused at its shape, ahead of the device file's open, so the function stands as the dead owner left it.
#[test]
fn a_function_with_function_level_reset_is_refused_at_its_shape() {
    let scene = Scene {
        flr: true,
        ..Scene::killed()
    };
    let refusal = (Step::Shape, "the function-level-reset bit reads set");
    let left = refuses_by(proved, scene, refusal, &[], LEFT);
    assert_eq!(left.log, ["config: open", "config: shape"]);
}

/// The check of a shape that step 2 refuses: the proof is refused at the function's shape with the words `why`, with the device file unopened and the function's command register as `relisted` wrote it.
fn refuses_at_the_shape(relisted: fn(&mut Vec<u8>), why: &str, command: u16) {
    let scene = Scene {
        relisted: Some(relisted),
        ..Scene::killed()
    };
    let left = refuses_by(proved, scene, (Step::Shape, why), &[], command);
    assert_eq!(left.log, ["config: open", "config: shape"]);
}

/// [`refuses_at_the_shape`] with the words for a function that shows no PCI Express capability, one whose capability list does not read to its end among them.
fn refuses_at_an_unread_shape(relisted: fn(&mut Vec<u8>), command: u16) {
    let why = "the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";
    refuses_at_the_shape(relisted, why, command);
}

/// Step 2: a function that lists no PCI Express capability has not shown its function-level-reset bit, which stands in that capability alone. A `config` that reads all zeroes lists no capabilities. A status word whose capabilities bit reads clear lists none either, over the fixture's list, which leads on to its PCI Express capability with the function-level-reset bit clear: once as a word of zero, and once as `0x02a0`, a word with other bits set. A walk that did not read the bit would follow that list on either word and read "no function-level reset", where the all-zero image still ends it on a first pointer of zero; a walk that held the word against zero would follow it on the second. A list whose last entry is a second power-management capability ends without one. A walk that took any of these for "no function-level reset" would go on to the device file's open, where the kernel may attempt a reset of the function.
#[test]
fn a_function_that_lists_no_pci_express_capability_is_refused_at_its_shape() {
    refuses_at_an_unread_shape(|config| config.fill(0), 0);
    refuses_at_an_unread_shape(|config| config[0x06] &= !0x10, LEFT);
    let other_bits: fn(&mut Vec<u8>) = |config| config[0x06..0x08].copy_from_slice(&[0xa0, 0x02]);
    refuses_at_an_unread_shape(other_bits, LEFT);
    refuses_at_an_unread_shape(|config| config[0x50] = 0x01, LEFT);
}

/// Step 2: a `config` that reads all ones, as a failed read of the function's configuration space reaches its reader, shows no shape. Its status word reads all ones, the step follows no list behind that word, and the refusal says what the word read. A walk that took the list's end for "no function-level reset" would go on to the device file's open, where the kernel may attempt a reset of the function.
#[test]
fn a_config_that_reads_all_ones_is_refused_at_its_shape() {
    let ones: fn(&mut Vec<u8>) = |config| config.fill(0xff);
    refuses_at_the_shape(ones, "the status word reads all ones", u16::MAX);
}

/// Step 2: a status word that reads all ones is the value a read returns that did not reach the function, and the step follows no list behind it. The status word alone reads all ones here, over the fixture's list, which leads on to its PCI Express capability with the function-level-reset bit clear: a walk that judged the word by its list bit, which all ones sets, would follow that list, read "no function-level reset" and go on to the device file's open. The refusal says that the status word reads all ones: the function lists a capability, so the words for one that lists none would be untrue of it.
#[test]
fn a_status_word_that_reads_all_ones_is_refused_at_its_shape_over_a_list_that_reads_on() {
    let ones: fn(&mut Vec<u8>) = |config| config[0x06..0x08].fill(0xff);
    refuses_at_the_shape(ones, "the status word reads all ones", LEFT);
}

/// Step 2: a first pointer that reads all ones is no pointer, as in a `config` that reads all ones. The pointer alone reads all ones here, and the entry at `0xfc`, where the pointer would lead with its low two bits masked off, links on to the fixture's PCI Express capability with the function-level-reset bit clear: a walk that followed the pointer would read "no function-level reset" and go on to the device file's open, where the all-ones image still ends it on the id at `0xfc`.
#[test]
fn a_first_pointer_that_reads_all_ones_is_refused_at_its_shape_over_an_entry_that_links_on() {
    let unpointed: fn(&mut Vec<u8>) = |config| {
        config[0x34] = 0xff;
        config[0xfc..0xfe].copy_from_slice(&[0x01, 0x50]);
    };
    refuses_at_an_unread_shape(unpointed, LEFT);
}

/// Step 2: a next pointer of the PCI Express entry itself that reads all ones is no pointer, as a first pointer that reads so is none: the list does not read to its end. The capability stands at `0x50` in the first image and at `0xf4` in the second, with bit 28 clear in both. A walk that ended at the PCI Express entry would never read the pointer and would take the function for "no function-level reset"; one that cleared the pointer's low two bits ahead of judging it would take `0xfc` for the place of an entry, apart from the registers of the one capability and inside those of the other.
#[test]
fn a_next_pointer_of_the_pci_express_entry_that_reads_all_ones_is_refused_at_its_shape() {
    let at_0x50: fn(&mut Vec<u8>) = |config| config[0x51] = 0xff;
    refuses_at_an_unread_shape(at_0x50, LEFT);
    let at_0xf4: fn(&mut Vec<u8>) = |config| {
        config[0x41] = 0xf4;
        config[0x50] = 0x00;
        config[0xf4..0xf6].copy_from_slice(&[0x10, 0xff]);
    };
    refuses_at_an_unread_shape(at_0xf4, LEFT);
}

/// Step 2: a PCI Express capability whose Device Capabilities or whose Device Status would not lie whole below `0x100`, the end of the 256 bytes a capability list spans, is refused at the shape, in words that name the capability's place: the list of such a function reads to its end, so the words for one whose list does not would be untrue of it. A capability at `0xfc` leaves its Device Capabilities no place there: the dword at `0x100` is no field of the capability. A capability at `0xf8` holds its Device Capabilities at `0xfc` to `0xff` and leaves its Device Status no place: the word at `0x102`, where step 7 would read Transactions Pending, is no field of it either. The list leads to each such capability here, and the image is lengthened with zeroes so that every read past `0x100` succeeds, with bit 28 and Transactions Pending clear: a step that bounded neither register would take either function for "no function-level reset", one that bounded Device Capabilities alone would take the one at `0xf8`, and the proof would go on to the device file's open and lift the mark. A capability at `0xf4` is the last whose two registers lie whole below `0x100`, its Device Status at `0xfe` to `0xff`, the last word of the fixture's 256 bytes: with bit 28 and Transactions Pending clear there the proof goes on as for any clear bit, to the mark's removal, and a bound one place tighter would refuse it. That image leaves no id of PCI Express at `0x50`, where the fixture's own capability stood, so a step that read at that place would find none.
#[test]
fn a_pci_express_capability_whose_device_capabilities_or_device_status_pass_the_first_256_bytes_is_refused_at_its_shape()
 {
    let displaced: fn(&mut Vec<u8>) = |config| {
        config[0x41] = 0xfc;
        config[0xfc..0xfe].copy_from_slice(&[0x10, 0x00]);
        config.resize(0x108, 0);
    };
    let why = "the PCI Express capability at 0xfc does not hold Device Capabilities and Device Status whole below 0x100";
    refuses_at_the_shape(displaced, why, LEFT);
    let straddling: fn(&mut Vec<u8>) = |config| {
        config[0x41] = 0xf8;
        config[0xf8..0xfa].copy_from_slice(&[0x10, 0x00]);
        config.resize(0x104, 0);
    };
    let why = "the PCI Express capability at 0xf8 does not hold Device Capabilities and Device Status whole below 0x100";
    refuses_at_the_shape(straddling, why, LEFT);
    let last: fn(&mut Vec<u8>) = |config| {
        assert_eq!(config.len(), 0x100, "the fixture's image");
        config[0x41] = 0xf4;
        config[0x50] = 0x00;
        config[0xf4..0xf6].copy_from_slice(&[0x10, 0x00]);
    };
    let scene = Scene {
        relisted: Some(last),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!(left.refused, None, "a capability at 0xf4");
    assert_eq!(left.log, ORDER);
}

/// Step 2: a capability list that runs in a circle does not read to its end, so it shows no shape. A first entry that points at itself never reaches a PCI Express capability. The two other circles stand behind the capability: its entry at `0x50` points back to the entry at `0x40`, which the list read on its way and which links to `0x50` again, and in a second image its pointer reads `0x53`, which names the entry at `0x50` itself once its low two bits are clear. A walk that ended at the PCI Express entry would see neither circle, take bit 28 of the dword at `0x54` for clear and go on to the device file's open.
#[test]
fn a_capability_list_that_loops_is_refused_at_its_shape() {
    let looping: fn(&mut Vec<u8>) = |config| config[0x40..0x42].copy_from_slice(&[0x01, 0x40]);
    refuses_at_an_unread_shape(looping, LEFT);
    let back_to_the_first: fn(&mut Vec<u8>) = |config| config[0x51] = 0x40;
    refuses_at_an_unread_shape(back_to_the_first, LEFT);
    let to_itself: fn(&mut Vec<u8>) = |config| config[0x51] = 0x53;
    refuses_at_an_unread_shape(to_itself, LEFT);
}

/// Step 2: the walk's two other ends short of the list's end. A first pointer into the header, once where the header's bytes at that place read zero and once where the entry it points at links on to the fixture's PCI Express capability, and a first entry whose id reads all ones while its next pointer leads to that capability, whose function-level-reset bit reads clear. A walk that followed the pointer into the header, or the entry's pointer, would read "no function-level reset" and go on to the device file's open.
#[test]
fn a_pointer_into_the_header_and_an_entry_that_reads_all_ones_are_refused_at_the_shape() {
    let into_the_header: fn(&mut Vec<u8>) = |config| {
        config[0x34] = 0x20;
        config[0x20..0x22].copy_from_slice(&[0x01, 0x50]);
    };
    refuses_at_an_unread_shape(into_the_header, LEFT);
    let into_a_header_of_zeroes: fn(&mut Vec<u8>) = |config| config[0x34] = 0x20;
    refuses_at_an_unread_shape(into_a_header_of_zeroes, LEFT);
    let unread: fn(&mut Vec<u8>) = |config| config[0x40..0x42].copy_from_slice(&[0xff, 0x50]);
    refuses_at_an_unread_shape(unread, LEFT);
}

/// Step 2: the next pointer of the PCI Express entry itself leads into the capability's own registers. The entry at `0x50` points on to `0x54`, where its Device Capabilities begin, and to `0x58`, the dword that ends in its Device Status; bit 28 of the dword at `0x54` reads clear in both images. An entry of the list that began there would lie over the register the bit is read in, or over the word step 7 reads, so neither is shown as a field of this capability. A step that held the two registers below `0x100` and asked nothing of the list around them would take the function for "no function-level reset", and the proof would go on to the device file's open and lift the mark.
#[test]
fn a_next_pointer_of_the_pci_express_entry_into_its_own_registers_is_refused_at_its_shape() {
    let into_capabilities: fn(&mut Vec<u8>) = |config| config[0x51] = 0x54;
    let why = "another entry of the capability list begins at 0x54, inside the registers of the PCI Express capability at 0x50";
    refuses_at_the_shape(into_capabilities, why, LEFT);
    let into_status: fn(&mut Vec<u8>) = |config| config[0x51] = 0x58;
    let why = "another entry of the capability list begins at 0x58, inside the registers of the PCI Express capability at 0x50";
    refuses_at_the_shape(into_status, why, LEFT);
}

/// Step 2: an entry that the walk passed on its way begins inside the PCI Express capability's registers. The first pointer leads to an entry at `0x58`, and in a second image at `0x54`, which links back to the PCI Express capability at `0x50`: the entry's two header bytes lie in the dword that ends in Device Status, or are the low bytes of Device Capabilities, whose bit 28 reads clear either way. A step that judged the capability's place alone, and kept no entry that the walk read ahead of it, would take the function for "no function-level reset".
#[test]
fn an_earlier_entry_inside_the_pci_express_capability_s_registers_is_refused_at_its_shape() {
    let in_status: fn(&mut Vec<u8>) = |config| {
        config[0x34] = 0x58;
        config[0x58..0x5a].copy_from_slice(&[0x01, 0x50]);
    };
    let why = "another entry of the capability list begins at 0x58, inside the registers of the PCI Express capability at 0x50";
    refuses_at_the_shape(in_status, why, LEFT);
    let in_capabilities: fn(&mut Vec<u8>) = |config| {
        config[0x34] = 0x54;
        config[0x54..0x56].copy_from_slice(&[0x01, 0x50]);
    };
    let why = "another entry of the capability list begins at 0x54, inside the registers of the PCI Express capability at 0x50";
    refuses_at_the_shape(in_capabilities, why, LEFT);
}

/// Step 2: an entry that stands behind the PCI Express capability in the list, two links on, begins inside the capability's registers. The entry at `0x50` links to one at `0xa0`, which links to `0x54`, where Device Capabilities begin, and in a second image to `0x58`, the dword that ends in Device Status; the list ends there, and bit 28 of the dword at `0x54` reads clear in both. A walk that ended at the PCI Express entry, and one that judged that entry's own next pointer and no link behind it, would never read the entry that lies over the register.
#[test]
fn an_entry_two_links_behind_the_pci_express_capability_inside_its_registers_is_refused_at_its_shape()
 {
    let over_capabilities: fn(&mut Vec<u8>) = |config| {
        config[0x51] = 0xa0;
        config[0xa0..0xa2].copy_from_slice(&[0x05, 0x54]);
        config[0x54..0x56].copy_from_slice(&[0x01, 0x00]);
    };
    let why = "another entry of the capability list begins at 0x54, inside the registers of the PCI Express capability at 0x50";
    refuses_at_the_shape(over_capabilities, why, LEFT);
    let over_status: fn(&mut Vec<u8>) = |config| {
        config[0x51] = 0xa0;
        config[0xa0..0xa2].copy_from_slice(&[0x05, 0x58]);
        config[0x58..0x5a].copy_from_slice(&[0x01, 0x00]);
    };
    let why = "another entry of the capability list begins at 0x58, inside the registers of the PCI Express capability at 0x50";
    refuses_at_the_shape(over_status, why, LEFT);
}

/// Step 2: a list that holds a second entry with the id of PCI Express does not say which of the two is the function's capability. The entry at `0x50` links on to a second at `0x60`, and bit 28 reads clear in both. A walk that took the first and read no further would judge the one at `0x50` and go on, and nothing would show that the function answers for its requests in that one.
#[test]
fn a_second_pci_express_capability_in_the_list_is_refused_at_its_shape() {
    let doubled: fn(&mut Vec<u8>) = |config| {
        config[0x51] = 0x60;
        config[0x60..0x62].copy_from_slice(&[0x10, 0x00]);
    };
    let why =
        "the capability list holds a second PCI Express capability at 0x60, beside the one at 0x50";
    refuses_at_the_shape(doubled, why, LEFT);
}

/// The control of the cases above: an entry apart from the capability's registers is no reason to refuse, and neither is a link that leads backwards where the list ends behind it. The first pointer leads to the PCI Express capability at `0x50`, which links back to the entry at `0x40`, whose pointer of zero ends the list; in a second image the capability links on to `0x5c`, the first byte behind Device Status; and in a third the list passes an entry at `0x5c` on its way to the capability. The proof goes on as for any clear bit, to the mark's removal. A step that refused every link that leads backwards, and a span one dword wider than the one the registers lie in, would each refuse a function whose list reads to its end.
#[test]
fn an_entry_apart_from_the_pci_express_capability_s_registers_is_no_reason_to_refuse() {
    let backwards: fn(&mut Vec<u8>) = |config| {
        config[0x34] = 0x50;
        config[0x50..0x52].copy_from_slice(&[0x10, 0x40]);
        config[0x40..0x42].copy_from_slice(&[0x01, 0x00]);
    };
    let behind: fn(&mut Vec<u8>) = |config| config[0x51] = 0x5c;
    let passed_behind: fn(&mut Vec<u8>) = |config| {
        config[0x34] = 0x5c;
        config[0x5c..0x5e].copy_from_slice(&[0x01, 0x50]);
    };
    for (relisted, what) in [
        (backwards, "a link back to 0x40, where the list ends"),
        (behind, "a next pointer to 0x5c"),
        (passed_behind, "an earlier entry at 0x5c"),
    ] {
        let scene = Scene {
            relisted: Some(relisted),
            ..Scene::killed()
        };
        let left = left_by(scene, proved);
        assert_eq!(left.refused, None, "{what}");
        assert_eq!(left.log, ORDER, "{what}");
    }
}

/// Step 2: Device Capabilities that read all ones are the value a read returns that did not reach the function, and the step takes no bit from them. The dword at `0x54` alone reads all ones here, over the fixture's list. The refusal says what the dword read: bit 28 is set in that value, so words for a function that advertises the reset would say of the function what the register did not.
#[test]
fn device_capabilities_that_read_all_ones_are_refused_at_the_shape_in_words_of_their_own() {
    let ones: fn(&mut Vec<u8>) = |config| config[0x54..0x58].fill(0xff);
    let why = "Device Capabilities of the PCI Express capability at 0x50 read all ones";
    refuses_at_the_shape(ones, why, LEFT);
}

/// Step 2: an entry that begins ahead of the PCI Express capability may reach none of the capability's bytes, from its first on, and a length the list declares has to hold the three bytes that declare it. The entry at `0x40` holds the id of a vendor-specific capability with 32 declared bytes, which run through `0x5f`; the id of Advanced Features with 19, which run through `0x52`, the first byte behind the capability's header; a vendor-specific capability with 18 and with 17, which reach the capability's header, the id and the pointer that lead a reader to its registers, and no register; and one that declares two bytes, fewer than hold its id, its pointer and that length. Bit 28 of the dword at `0x54` reads clear in each. A reading that judged where an entry begins and nothing of how far it runs would take the bit from bytes the list gives to another entry and go on to the device file's open, and one that held a length against the registers alone would take the capability's header from an entry that owns it. Each is refused at step 2 with the device file unopened and the command register as it stood. The control: 16 declared bytes end at `0x4f`, where the capability begins, and the proof passes.
#[test]
fn an_entry_whose_declared_length_runs_into_the_pci_express_capability_s_registers_is_refused_at_its_shape()
 {
    type Row = (fn(&mut Vec<u8>), &'static str);
    let rows: [Row; 5] = [
        (
            |config| config[0x40..0x43].copy_from_slice(&[0x09, 0x50, 0x20]),
            "the entry at 0x40 of the capability list declares a length of 32 bytes, which reaches into the PCI Express capability at 0x50",
        ),
        (
            |config| config[0x40..0x43].copy_from_slice(&[0x13, 0x50, 0x13]),
            "the entry at 0x40 of the capability list declares a length of 19 bytes, which reaches into the PCI Express capability at 0x50",
        ),
        (
            |config| config[0x40..0x43].copy_from_slice(&[0x09, 0x50, 0x12]),
            "the entry at 0x40 of the capability list declares a length of 18 bytes, which reaches into the PCI Express capability at 0x50",
        ),
        (
            |config| config[0x40..0x43].copy_from_slice(&[0x09, 0x50, 0x11]),
            "the entry at 0x40 of the capability list declares a length of 17 bytes, which reaches into the PCI Express capability at 0x50",
        ),
        (
            |config| config[0x40..0x43].copy_from_slice(&[0x09, 0x50, 0x02]),
            "the entry at 0x40 of the capability list declares a length of 2 bytes, fewer than the three that hold its id, its pointer and that length",
        ),
    ];
    for (relisted, why) in rows {
        refuses_at_the_shape(relisted, why, LEFT);
    }
    let apart: fn(&mut Vec<u8>) = |config| config[0x40..0x43].copy_from_slice(&[0x09, 0x50, 0x10]);
    let scene = Scene {
        relisted: Some(apart),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!(left.refused, None, "16 declared bytes");
    assert_eq!(left.log, ORDER, "16 declared bytes");
}

/// Every step reads the capability where the list leads, and no place is written into one. The list leads to a PCI Express capability at `0x60` from the start, and no id of PCI Express stands at `0x50`, the place of the fixture's own. In the first image the words at the fixture's place give the opposite answers, bit 28 of the dword at `0x54` set and bit 5 of the word at `0x5a` set, over a capability that reads both clear: the proof passes. In the second the capability's own Device Status at `0x6a` reads Transactions Pending set over a word at `0x5a` that reads clear: the proof ends at the certificate. A step with the fixture's place written into it would refuse the first and lift the mark over the second.
#[test]
fn a_capability_that_stands_elsewhere_from_the_start_is_read_where_the_list_leads() {
    fn elsewhere(config: &mut [u8]) {
        config[0x41] = 0x60;
        config[0x50] = 0x00;
        config[0x60..0x62].copy_from_slice(&[0x10, 0x00]);
    }
    let quiet: fn(&mut Vec<u8>) = |config| {
        elsewhere(config);
        config[0x57] = 0x10;
        config[0x5a] = 0x20;
    };
    let scene = Scene {
        relisted: Some(quiet),
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!(left.refused, None, "nothing pending at 0x6a");
    assert_eq!(left.log, ORDER);
    let pending: fn(&mut Vec<u8>) = |config| {
        elsewhere(config);
        config[0x6a] = 0x20;
    };
    let scene = Scene {
        relisted: Some(pending),
        ..Scene::killed()
    };
    let why = "Transactions Pending stayed set through its wait";
    let left = refuses(scene, (Step::Certificate, why), &[DISABLED]);
    assert_eq!(left.log, ORDER[..15]);
}

/// Steps 2, 4 and 7: a read of the function's configuration space that fails is refused at the step that made it and is taken for no value. A shape that cannot be read is no shape without function-level reset, so the device file is not opened behind it, and a command register that cannot be read is no quiet one.
#[test]
fn a_failed_read_of_the_configuration_space_is_refused_at_its_step() {
    let scene = |nth| Scene {
        config_fails: Some(nth),
        ..Scene::killed()
    };
    let left = refuses_by(proved, scene(0), (Step::Shape, "broken pipe"), &[], LEFT);
    assert_eq!(left.log, ["config: open", "config: shape"]);
    let why = "the command register: broken pipe";
    let left = refuses(scene(1), (Step::Command, why), &[]);
    assert_eq!(left.log.last(), Some(&"config: command"));
    refuses(scene(2), (Step::Certificate, why), &[DISABLED]);
    let why = "Transactions Pending: broken pipe";
    refuses(scene(3), (Step::Certificate, why), &[DISABLED]);
}

/// Step 7: after the controller and command-register reads, the certificate requires Transactions Pending to read clear. If the bit stays set through the bounded wait, the proof refuses the start at the certificate and preserves the mark, with the disable already written.
#[test]
fn a_request_that_stays_pending_behind_the_command_register_is_refused_at_the_certificate() {
    let scene = Scene {
        pending: true,
        ..Scene::killed()
    };
    let why = "Transactions Pending stayed set through its wait";
    let left = refuses(scene, (Step::Certificate, why), &[DISABLED]);
    assert_eq!(left.log, ORDER[..15]);
}

/// A list that reads otherwise from the device file's open on, at which the kernel may attempt a reset of the function: the power-management entry now links to an id of PCI Express at `0xf8`, and the image is lengthened with zeroes so that the word at `0x102` reads.
fn led_to_0xf8(config: &mut Vec<u8>) {
    config[0x41] = 0xf8;
    config[0xf8..0xfa].copy_from_slice(&[0x10, 0x00]);
    config.resize(0x104, 0);
}

/// A list that leads to another capability from the device file's open on: the power-management entry now links to an id of PCI Express at `0x90`, and the id at `0x50`, where step 2 judged the capability, still stands.
fn led_to_0x90(config: &mut [u8]) {
    config[0x41] = 0x90;
    config[0x90..0x92].copy_from_slice(&[0x10, 0x00]);
}

/// Step 7 reads the function's shape again ahead of its wait, and a reading that step 2 would refuse ends the proof at the certificate, in the words of what was read, whatever a word reads that the reading never reaches. From the device file's open on the list leads to `0xf8`, where a capability's Device Status would lie at `0x102`. In the first image Device Status of the capability at `0x50`, the one step 2 judged, reads Transactions Pending set over a word at `0x102` that reads clear; in the two others the word at `0x5a` reads clear, over a word at `0x102` that reads clear and one whose bit 5 reads set. A step 7 that walked the list by the looser rule would read the word at `0x102`, which is a field of no capability, and lift the mark over the first two; one that read at the kept place with no reading of the list would lift it over the last two. Each ends at the certificate with the mark standing, behind the calls of the table's order.
#[test]
fn a_list_that_leads_to_a_capability_past_0x100_behind_the_open_is_refused_at_the_certificate() {
    let pending: fn(&mut Vec<u8>) = |config| {
        led_to_0xf8(config);
        config[0x5a] = 0x20;
    };
    let set_there: fn(&mut Vec<u8>) = |config| {
        led_to_0xf8(config);
        config[0x102] = 0x20;
    };
    let why = "Transactions Pending: the PCI Express capability at 0xf8 does not hold Device Capabilities and Device Status whole below 0x100";
    for relisted in [pending, led_to_0xf8, set_there] {
        let scene = Scene {
            relisted_at_open: Some(relisted),
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Certificate, why), &[DISABLED]);
        assert_eq!(left.log, ORDER[..15]);
    }
}

/// Step 7 goes on only where the function's list still leads to the capability that step 2 judged, and never at another place. From the device file's open on the list leads to a PCI Express capability at `0x90`, while the id at `0x50` still stands. In the first image the word at `0x9a`, Device Status of the capability the list now leads to, reads Transactions Pending set over a word at `0x5a` that reads clear; in the second both words read clear; in the third the word at `0x5a` reads set. A step 7 that kept the place and read the id there alone would read the word at `0x5a` and lift the mark in the first two, in the first over a request that the function shows pending where its list leads; one that went on at the new place would lift it in the last two, in a capability that step 2 never judged. Each ends at the certificate with the mark standing, in words that name both places: the third is told by the place as well, and not as a bit that stayed set, since no wait is made behind a reading that leads elsewhere.
#[test]
fn a_list_that_leads_to_another_capability_behind_the_open_is_refused_whatever_either_word_reads() {
    let pending_there: fn(&mut Vec<u8>) = |config| {
        led_to_0x90(config);
        config[0x9a] = 0x20;
    };
    let both_clear: fn(&mut Vec<u8>) = |config| led_to_0x90(config);
    let pending_here: fn(&mut Vec<u8>) = |config| {
        led_to_0x90(config);
        config[0x5a] = 0x20;
    };
    let why = "Transactions Pending: the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50";
    for relisted in [pending_there, both_clear, pending_here] {
        let scene = Scene {
            relisted_at_open: Some(relisted),
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Certificate, why), &[DISABLED]);
        assert_eq!(left.log, ORDER[..15]);
    }
}

/// Step 7: a place whose id reads otherwise from the device file's open on is no longer where the list leads. The entry at `0x50` reads the id `0x01` and links on to a PCI Express capability at `0x60` whose Device Status reads clear; the word at `0x5a` reads clear as well, and the command register reads quiet. A step 7 that read Device Status at the kept place with no reading of the list would take a word of another capability for it, and one that went on where the list leads now would read the capability at `0x60`, which step 2 never judged: each would lift the mark. The refusal names both places.
#[test]
fn a_judged_place_whose_id_reads_otherwise_behind_the_open_is_refused_at_the_certificate() {
    let exchanged: fn(&mut Vec<u8>) = |config| {
        config[0x50..0x52].copy_from_slice(&[0x01, 0x60]);
        config[0x60..0x62].copy_from_slice(&[0x10, 0x00]);
    };
    let scene = Scene {
        relisted_at_open: Some(exchanged),
        ..Scene::killed()
    };
    let why = "Transactions Pending: the capability list leads to a PCI Express capability at 0x60, where the function's shape read it at 0x50";
    let left = refuses(scene, (Step::Certificate, why), &[DISABLED]);
    assert_eq!(left.log, ORDER[..15]);
}

/// Step 7: a status word whose capabilities bit reads clear from the device file's open on lists no capability, whatever the bytes of the list still hold. The id at `0x50` stands and the word at `0x5a` reads clear, so a step 7 that read at the kept place alone would lift the mark over a function that shows no capability any more.
#[test]
fn a_status_word_that_lists_no_capability_behind_the_open_is_refused_at_the_certificate() {
    let unlisted: fn(&mut Vec<u8>) = |config| config[0x06] &= !0x10;
    let scene = Scene {
        relisted_at_open: Some(unlisted),
        ..Scene::killed()
    };
    let why = "Transactions Pending: the function shows no PCI Express capability: it lists none, or its capability list does not read to its end";
    let left = refuses(scene, (Step::Certificate, why), &[DISABLED]);
    assert_eq!(left.log, ORDER[..15]);
}

/// Step 7 asks the shape for the answer that step 2 had, the reset bit among it. From the device file's open on bit 28 of Device Capabilities reads set, in the capability at the same place, with nothing pending. A step 7 that asked for the place alone would lift the mark over a function of the shape that step 2 refuses.
#[test]
fn a_reset_bit_that_reads_set_behind_the_open_is_refused_at_the_certificate() {
    let resettable: fn(&mut Vec<u8>) = |config| config[0x57] |= 0x10;
    let scene = Scene {
        relisted_at_open: Some(resettable),
        ..Scene::killed()
    };
    let why = "Transactions Pending: the function-level-reset bit reads set";
    let left = refuses(scene, (Step::Certificate, why), &[DISABLED]);
    assert_eq!(left.log, ORDER[..15]);
}

/// Step 7 reads the shape once more behind its wait. The wait's first read of Device Status at `0x5a` shows Transactions Pending set; in the wait's pause the list comes to lead to `0x90` and the word at `0x5a` to read clear, so the wait's second read passes on a word that the list no longer leads to. A step 7 with no reading behind the wait would make a certificate from that read and lift the mark.
#[test]
fn a_list_that_comes_to_lead_elsewhere_inside_the_wait_is_refused_behind_it() {
    let moved: fn(&mut Vec<u8>) = |config| {
        led_to_0x90(config);
        config[0x5a] = 0x00;
    };
    let scene = Scene {
        pending: true,
        relisted_in_pauses: vec![moved],
        ..Scene::killed()
    };
    let why = "Transactions Pending: the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50";
    let left = refuses(scene, (Step::Certificate, why), &[DISABLED]);
    assert_eq!(left.log, ORDER[..15]);
}

/// The control of the three cases above: a request that is answered inside the wait passes, also where another link of the list changes behind it. The wait's first read shows Transactions Pending set; in the wait's pause the word at `0x5a` comes to read clear, as a function's does whose request was answered, and in the pause behind the wait the entry at `0x40` reads another id. Both readings find the capability at `0x50`, the last read of Device Status is clear, and the proof goes on to the mark's removal. A step 7 that refused wherever its wait had to pause, or wherever a pause changed a link of the list, would refuse a function that came quiet inside the wait.
#[test]
fn a_request_answered_inside_the_wait_passes_over_another_link_that_changes_behind_it() {
    let answered: fn(&mut Vec<u8>) = |config| config[0x5a] = 0x00;
    let another_id: fn(&mut Vec<u8>) = |config| config[0x40] = 0x05;
    let scene = Scene {
        pending: true,
        relisted_in_pauses: vec![answered, another_id],
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    assert_eq!(left.refused, None);
    assert_eq!((left.certificate, left.mark), (read_backs(), false));
    assert_eq!(left.log, ORDER);
}

/// What step 7 says where a reading leads to `0x90` and step 2 judged `0x50`.
const LEADS_TO_0X90: &str = "Transactions Pending: the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50";
/// What step 7 says where the polls of a wait ran out over a bit that read set at each.
const STAYED: &str = "Transactions Pending stayed set through its wait";

/// Moves of the list inside step 7 end the proof at the certificate, with the mark standing. The function's request stays out throughout: the word at the place the list leads to reads Transactions Pending set, and the word at the place it left reads clear. Each row is a history of step 7's own reads of `config`, behind its read of the command register. The reading of the whole list takes ticks 0 to 4 and decides its place at tick 2; the wait at the judged place polls at tick 5 and each 41 ticks on; behind its clear poll stand the reading again, five ticks, then the older walk, four ticks, which decides its place at its third, the older poll, the reading once more and the last read of Device Status.
///
/// The case rejects, row by row: a step 7 that ends at the reading behind its wait, which makes a certificate in the first, the third, the fourth and the fifth row, in each over a request that never read clear where the list led; one that pauses behind its wait and reads the list and the bit once more, with no older walk and poll, which makes one in the second, a history of two moves that such a step passes and that the walk and poll of the step's first form refused; one that polls wherever its older walk leads, which reads a word in the fifth row, where the row asks that none is read behind that walk; and one with no last read, which makes one in the third.
#[test]
fn moves_of_the_list_inside_step_7_end_the_proof_at_the_certificate() {
    /// A row's name, its moves, the words of the refusal, the offsets of step 7's reads where the row holds them, and its pauses.
    type Row = (
        &'static str,
        Moves,
        &'static str,
        Option<&'static [u64]>,
        usize,
    );
    let rows: [Row; 6] = [
        (
            "around the wait's first poll and back",
            &[(5, 6)],
            STAYED,
            None,
            99,
        ),
        (
            "around the wait's first poll and the deciding read behind it, and around the tick of a last read one pause on",
            &[(5, 9), (49, 52)],
            LEADS_TO_0X90,
            None,
            0,
        ),
        (
            "around the wait's first poll, and around the older poll",
            &[(5, 6), (15, 16)],
            "Transactions Pending: set again at the last read, behind a wait that read it clear",
            None,
            0,
        ),
        (
            "around the wait's first poll, and from the header read of the older walk on",
            &[(5, 6), (14, u32::MAX)],
            LEADS_TO_0X90,
            None,
            0,
        ),
        (
            "around the wait's first poll, and around the deciding read of the older walk",
            &[(5, 6), (13, 14)],
            LEADS_TO_0X90,
            Some(&[
                0x06, 0x34, 0x40, 0x50, 0x54, 0x5a, 0x06, 0x34, 0x40, 0x50, 0x54, 0x06, 0x34, 0x40,
                0x90,
            ]),
            0,
        ),
        (
            "from the wait's first poll on",
            &[(5, u32::MAX)],
            LEADS_TO_0X90,
            None,
            0,
        ),
    ];
    assert!(rows[2].2.ends_with(AGAIN));
    let seen = rows.map(|(what, moves, _, kept, _)| {
        let scene = Scene {
            pending: true,
            history: Some(History::of(PENDING, moves).behind(2)),
            ..Scene::killed()
        };
        let (left, reads, pauses) = read_by(scene, proved);
        let held = (left.mark, left.writes.clone(), left.command);
        let calls = left.log.len();
        (what, left.refused, held, calls, kept.map(|_| reads), pauses)
    });
    let required = rows.map(|(what, _, why, reads, pauses)| {
        let refused = Some((Step::Certificate, why.to_owned()));
        let held = (true, vec![DISABLED], Some(OPENED));
        (what, refused, held, 15, reads.map(<[u64]>::to_vec), pauses)
    });
    assert_eq!(seen, required);
}

/// A reset bit that comes to read set at the judged place is refused by the reading that meets it, and no read of Device Status stands behind that reading. Nothing is pending, so each wait passes on its first poll. In the first row the capability's reset bit and its Transactions Pending both read set from the reading behind the wait on; in the second from the reading behind the older poll on. The place is the judged one throughout. The proof ends at the certificate in the words of the reset bit, and step 7's reads end at that reading's read of Device Capabilities.
///
/// The case rejects a step 7 whose readings behind a wait ask the place alone, which goes on over a shape that step 2 would refuse; and one that reads Device Status a last time ahead of its last reading, which ends in the words of a bit set again, and on a live function would hold a clear read of that bit for read behind the reading.
#[test]
fn a_reset_bit_that_reads_set_at_the_judged_place_behind_a_wait_is_refused_with_no_read_of_device_status_behind_it()
 {
    const SET_THERE: Images = (
        |config| {
            config[0x57] = 0x10;
            config[0x5a] = 0x20;
        },
        |config| {
            config[0x57] = 0;
            config[0x5a] = 0;
        },
    );
    let behind_the_wait: Vec<u64> = [&READING[..], &[0x5a][..], &READING[..]].concat();
    let behind_the_older_poll: Vec<u64> =
        [&behind_the_wait[..], &WALK[..], &[0x5a][..], &READING[..]].concat();
    let why = "Transactions Pending: the function-level-reset bit reads set";
    let rows: [(u32, Moves, Vec<u64>); 2] = [
        (6, &[(6, u32::MAX)], behind_the_wait),
        (16, &[(16, u32::MAX)], behind_the_older_poll),
    ];
    for (from, moves, reads) in rows {
        let scene = Scene {
            history: Some(History::of(SET_THERE, moves).behind(2)),
            ..Scene::killed()
        };
        let (left, read, pauses) = read_by(scene, proved);
        assert!(left.mark, "the mark was lifted, from tick {from}");
        let refused = Some((Step::Certificate, why.to_owned()));
        assert_eq!(left.refused, refused, "from tick {from}");
        assert_eq!((read, pauses), (reads, 0), "from tick {from}");
        assert_eq!(left.log, ORDER[..15], "from tick {from}");
    }
}

/// Step 7 makes the reading of the whole list, the wait at the judged place and the reading again first, then the older walk and its poll, the reading once more and one read of Device Status, and step 2 makes the reading twice. Over a controller with nothing pending the proof passes, and its reads of `config` stand in that order with no pause: ten at step 2 and 22 at step 7.
///
/// The case rejects a step 7 whose older walk and poll stand ahead of the three that `main` makes there, which shifts them; one that leaves the older poll or the last read out; and a step 2 that takes the reset bit from one reading.
#[test]
fn step_7_and_step_2_make_their_reads_of_the_configuration_space_in_one_order() {
    let shape: Vec<u64> = [READING, READING].concat();
    let certificate: Vec<u64> = [
        &READING[..],
        &[0x5a][..],
        &READING[..],
        &WALK[..],
        &[0x5a][..],
        &READING[..],
        &[0x5a][..],
    ]
    .concat();
    for (stage, reads) in [(0, &shape), (2, &certificate)] {
        let scene = Scene {
            history: Some(History::of(PENDING, &[]).behind(stage)),
            ..Scene::killed()
        };
        let (left, read, pauses) = read_by(scene, proved);
        assert_eq!(left.refused, None, "stage {stage}");
        assert_eq!((&read, pauses), (reads, 0), "stage {stage}");
        assert_eq!(left.log, ORDER, "stage {stage}");
    }
}

/// Step 2 takes the reset bit for clear only where two readings of the whole list give one place and one bit, and step 3 opens no device file on a bit that the list did not lead to. The function advertises function-level reset: the dword of the capability its list leads to reads bit 28 set, and the dword at the place the list left reads it clear. The first reading takes ticks 0 to 4, decides its place at tick 2 and reads the dword at tick 4. In the first row the list leaves ahead of that dword and stays; in the second it leaves around the dword and leads back. Each ends at step 2 with the device file unopened.
///
/// The case rejects a step 2 that takes the bit from one reading: it reads the orphan's bit clear and opens the device file of a function that the proof is not built for, at which open the kernel can attempt its reset.
#[test]
fn a_clear_reset_bit_that_the_list_did_not_lead_to_is_refused_at_step_2_with_the_device_file_unopened()
 {
    const CLEAR_ELSEWHERE: Images = (
        |config| {
            config[0x41] = 0x90;
            config[0x90..0x92].copy_from_slice(&[0x10, 0]);
            config[0x94..0x98].copy_from_slice(&[0, 0, 0, 0x10]);
            config[0x54..0x58].fill(0);
        },
        |config| {
            config[0x41] = 0x50;
            config[0x54..0x58].copy_from_slice(&[0, 0, 0, 0x10]);
            config[0x94..0x98].fill(0);
        },
    );
    type Row = (&'static str, Moves, &'static str);
    let rows: [Row; 2] = [
        (
            "from the first reading's dword on",
            &[(4, u32::MAX)],
            "the capability list leads to a PCI Express capability at 0x90, where the function's shape read it at 0x50",
        ),
        (
            "around the first reading's dword and back",
            &[(4, 5)],
            "the function-level-reset bit reads set",
        ),
    ];
    for (what, moves, why) in rows {
        let scene = Scene {
            flr: true,
            history: Some(History::of(CLEAR_ELSEWHERE, moves).behind(0)),
            ..Scene::killed()
        };
        let left = refuses_by(proved, scene, (Step::Shape, why), &[], LEFT);
        assert_eq!(left.log, ORDER[..2], "{what}");
    }
}

/// The control of the cases above: step 7 asks for the capability's place and its reset bit, and another link of the list that changes is no reason to refuse. From the device file's open on the entry at `0x40` reads another id, and in a second image the capability links on to a new entry at `0xa0`; the capability stands at `0x50` with nothing pending, and the proof passes. A step 7 that held the whole list to what step 2 read would refuse both.
#[test]
fn another_link_that_changes_behind_the_open_is_no_reason_to_refuse() {
    let another_id: fn(&mut Vec<u8>) = |config| config[0x40] = 0x05;
    let one_more: fn(&mut Vec<u8>) = |config| {
        config[0x51] = 0xa0;
        config[0xa0..0xa2].copy_from_slice(&[0x05, 0x00]);
    };
    for (relisted, what) in [
        (another_id, "another id at 0x40"),
        (one_more, "a new entry at 0xa0 behind the capability"),
    ] {
        let scene = Scene {
            relisted_at_open: Some(relisted),
            ..Scene::killed()
        };
        let left = left_by(scene, proved);
        assert_eq!(left.refused, None, "{what}");
        assert_eq!(
            (left.certificate, left.mark),
            (read_backs(), false),
            "{what}"
        );
        assert_eq!(left.log, ORDER, "{what}");
    }
}

/// [`Shown`] answers for Transactions Pending only in a capability that its last read of the shape judged. Asked with no shape read, over a function whose list leads to a PCI Express capability with nothing pending, it is an error and no pass; and so it is again behind a read of the shape that was refused, here over a status word that has come to read all ones. A `Shown` that fell back on a walk of its own, or kept the place of an earlier read, would read the bit at a place that the last read of the shape did not bound.
#[test]
fn transactions_pending_asked_with_no_capability_judged_is_an_error_and_no_pass() {
    let dir = Dir::new(OPENED, Some(false));
    let shown = Shown::over(Command::file_backed(dir.path()).unwrap(), Began::Reading);
    let why = "the function's shape judged no PCI Express capability to read it in";
    assert_eq!(shown.no_request_pending().unwrap_err().to_string(), why);
    assert!(!shown.flr().unwrap(), "the fixture's shape");
    shown.no_request_pending().unwrap();
    relist(dir.path(), |config| config[0x06..0x08].fill(0xff));
    let refused = shown.flr().unwrap_err().to_string();
    assert_eq!(refused, "the status word reads all ones");
    assert_eq!(shown.no_request_pending().unwrap_err().to_string(), why);
}

/// Step 3: a group that another holder has and a request the kernel refuses both end the proof at the device file, with no register read.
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
        assert_eq!(left.log.last(), Some(&"device file: open"), "{why}");
    }
}

/// Step 4: behind an open that returned, a command register of all zeroes, of all ones, with memory decoding clear or with bus mastering still set is refused ahead of every register of the controller.
#[test]
fn a_command_register_that_is_invalid_or_not_quiet_behind_the_open_is_refused() {
    for (behind_open, why) in [
        (0, "the command register reads all zeroes"),
        (u16::MAX, "the command register reads all ones"),
        (0x0400, "memory decoding reads clear"),
        (LEFT, "bus mastering reads set"),
    ] {
        let scene = Scene {
            behind_open,
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Command, why), &[]);
        assert_eq!(left.log.last(), Some(&"config: command"), "{why}");
    }
}

/// Step 5: the open returned, at which the kernel may attempt a reset, and a register of the controller reads all ones or cannot be read: the open showed nothing, and the proof is refused at that read with nothing written.
#[test]
fn registers_that_read_invalid_behind_an_open_that_returned_are_refused() {
    let ones = Planted::Reads(u32::MAX);
    for (register, planted, why) in [
        (
            Register::Capabilities,
            ones,
            "the capabilities' low word reads all ones",
        ),
        (
            Register::Configuration,
            ones,
            "the configuration reads all ones",
        ),
        (Register::Status, ones, "the status reads all ones"),
        (
            Register::Capabilities,
            Planted::Fails,
            "the capabilities' low word: broken pipe",
        ),
        (
            Register::Configuration,
            Planted::Fails,
            "the configuration: broken pipe",
        ),
        (Register::Status, Planted::Fails, "the status: broken pipe"),
    ] {
        let scene = Scene {
            planted: vec![(register, 0, planted)],
            ..Scene::killed()
        };
        refuses(scene, (Step::Registers, why), &[]);
    }
}

/// Step 5: registers that read all zeroes behind a quiet command register are no controller's. Their enable bit reads clear and their ready bit reads clear, so a proof that judged them by those two alone would write nothing and certify them; the capabilities' low word, whose queue size no controller reports as zero, is refused where it is read, ahead of the configuration and of the branch on the enable bit.
#[test]
fn registers_that_read_all_zeroes_are_refused_at_the_capabilities_with_nothing_written() {
    let scene = Scene {
        capabilities: 0,
        configuration: 0,
        status: 0,
        ..Scene::killed()
    };
    let why = "the capabilities' low word reads no queue size";
    let left = refuses(scene, (Step::Registers, why), &[]);
    assert_eq!(left.log, ORDER[..5]);
}

/// Step 5: a capabilities' low word that reads a timeout and no queue size is no controller's either. The word is `0x0100_0000`, a timeout field of 1 over a queue size of zero, beside the configuration and the status of a killed owner's controller: a proof that judged the queue size under a mask that took in the timeout's bits would read the word for a controller's, go on to the configuration and write the disable. The proof ends at the capabilities, ahead of its read of the configuration.
#[test]
fn a_capabilities_low_word_with_a_timeout_and_no_queue_size_is_refused_ahead_of_the_configuration()
{
    let scene = Scene {
        capabilities: 0x0100_0000,
        ..Scene::killed()
    };
    let why = "the capabilities' low word reads no queue size";
    let left = refuses(scene, (Step::Registers, why), &[]);
    assert_eq!(left.log, ORDER[..5]);
}

/// Step 6, the first wait: an enabled controller whose ready never sets is refused when the wait has taken its count of reads, 1,000 reads 10 ms apart on the scripted clock, with nothing written.
#[test]
fn a_ready_that_never_sets_is_refused_at_the_wait_s_count_with_nothing_written() {
    let scene = Scene {
        status: READY & !BIT,
        ..Scene::killed()
    };
    let why = "ready stayed clear through 1000 reads of the status";
    let left = refuses(scene, (Step::Disable, why), &[]);
    assert_eq!(left.waited, Duration::from_secs(10));
    assert_eq!(status_reads(&left), 1_001, "step 5's and the wait's 1,000");
}

/// Step 6, the second wait: a controller that never drops ready behind the disable is refused when the wait has taken its count, with the disable its one write and no call behind the wait's last read.
#[test]
fn a_ready_that_never_drops_is_refused_at_the_wait_s_count_behind_the_one_write() {
    let scene = Scene {
        drops_ready: None,
        ..Scene::killed()
    };
    let why = "ready stayed set through 1000 reads of the status";
    let left = refuses(scene, (Step::Disable, why), &[DISABLED]);
    assert_eq!(left.waited, Duration::from_secs(10));
    assert_eq!(status_reads(&left), 1_001, "step 5's and the wait's 1,000");
    assert_eq!(left.log.last(), Some(&"registers: status"));
}

/// Step 6: a wait is held to the controller's own timeout where that is shorter than the count. A timeout field of 1 is 500 ms, 50 reads, and a controller that drops ready at 510 ms is refused; a field of 0 leaves no read, and the proof is refused ahead of its write.
#[test]
fn a_wait_is_held_to_the_controller_s_own_timeout_where_that_is_shorter() {
    let timeout = |field: u32| (CAPABILITIES & 0x00ff_ffff) | (field << 24);
    let scene = Scene {
        capabilities: timeout(1),
        drops_ready: Some(Duration::from_millis(510)),
        ..Scene::killed()
    };
    let why = "ready stayed set through 50 reads of the status";
    let left = refuses(scene, (Step::Disable, why), &[DISABLED]);
    assert_eq!(left.waited, Duration::from_millis(500));
    assert_eq!(status_reads(&left), 51, "step 5's and the wait's 50");
    let scene = Scene {
        capabilities: timeout(0),
        ..Scene::killed()
    };
    let why = "the controller's timeout leaves a wait no read of the status";
    refuses(scene, (Step::Disable, why), &[]);
}

/// Step 6: a status that reads all ones or cannot be read inside a wait is refused there, and the wait reads no further; a write of the disable that fails is refused with no poll behind it. A failed access is no value: the proof takes none of them for a register that reads clear.
#[test]
fn an_invalid_or_failed_access_inside_the_disable_is_refused_where_it_is_made() {
    for (planted, why) in [
        (Planted::Reads(u32::MAX), "the status reads all ones"),
        (Planted::Fails, "the status: broken pipe"),
    ] {
        let scene = Scene {
            planted: vec![(Register::Status, 2, planted)],
            drops_ready: None,
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Disable, why), &[DISABLED]);
        assert_eq!(left.waited, Duration::from_millis(20), "{why}");
    }
    let scene = Scene {
        write_fails: true,
        ..Scene::killed()
    };
    let why = "the disable's write: broken pipe";
    let left = refuses(scene, (Step::Disable, why), &[]);
    assert_eq!(left.log, ORDER[..8]);
}

/// Step 7: behind a wait that passed, a configuration that reads enabled again, a status that reads ready again, an invalid or failed read of either, and a command register that shows bus mastering set are each refused at the certificate. The disable is the one write, and the mark stands.
#[test]
fn a_certificate_that_reads_a_mismatch_or_an_invalid_register_is_refused() {
    let mismatch = |configuration: u32, status: u32| {
        format!(
            "configuration {configuration:#010x} and status {status:#010x} do not read disabled"
        )
    };
    let (ones, settled) = (Planted::Reads(u32::MAX), READY & !BIT);
    let (configuration, status) = (Register::Configuration, Register::Status);
    for (planted, why) in [
        (
            (configuration, 1, Planted::Reads(ENABLED)),
            mismatch(ENABLED, settled),
        ),
        (
            (status, 4, Planted::Reads(READY)),
            mismatch(DISABLED, READY),
        ),
        (
            (configuration, 1, ones),
            "the configuration reads all ones".to_owned(),
        ),
        ((status, 4, ones), "the status reads all ones".to_owned()),
        (
            (configuration, 1, Planted::Fails),
            "the configuration: broken pipe".to_owned(),
        ),
        (
            (status, 4, Planted::Fails),
            "the status: broken pipe".to_owned(),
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

/// Step 8: a close that fails, the device file's or `config`'s, is refused behind a certificate that was read, with both closes made and the mark standing.
#[test]
fn a_close_that_fails_is_refused_with_both_closes_made_and_the_mark_standing() {
    for closing in [Closing::DeviceFile, Closing::Config] {
        let scene = Scene {
            close_fails: Some(closing),
            ..Scene::killed()
        };
        let left = refuses(scene, (Step::Close, "broken pipe"), &[DISABLED]);
        let closes = &left.log[left.log.len() - 2..];
        assert_eq!(
            closes,
            ["device file: close", "config: close"],
            "{closing:?}"
        );
    }
}

/// Step 9: a removal of the mark that fails is the proof's refusal, behind every other step, with the certificate handed over.
#[test]
fn a_removal_that_fails_is_the_proof_s_refusal() {
    let scene = Scene {
        lift_fails: true,
        ..Scene::killed()
    };
    let left = left_by(scene, proved);
    let refused = Some((Step::Mark, "broken pipe".to_owned()));
    assert_eq!((left.refused, left.mark), (refused, true));
    assert_eq!(left.certificate, read_backs());
    assert_eq!(left.log, ORDER);
}

/// A refusal's line names its step by its number in the module's table and by its words, ahead of what the step read: the nine lines, each written out.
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
        (Step::Registers, "step 5 (the controller's registers): x"),
        (Step::Disable, "step 6 (the controller's disable): x"),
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

/// The device file's own registers lie at the controller's offsets, each read little-endian: the low word of the capabilities at 0x00, the configuration at 0x14 and the status at 0x1c, each read by its value over an ordinary file of 32 distinct bytes, so that neither another offset nor another byte order reads the same, and the one write lands in the configuration's four bytes and no other.
#[test]
fn the_device_file_s_registers_lie_at_the_controller_s_offsets_and_its_write_is_the_configuration_s()
 {
    let base = crate::bind::fixture::temp_base();
    let dir = crate::scratch::own_dir(&base, "quiet-registers", 0o700);
    let path = dir.join("region");
    let region: Vec<u8> = (0..32).collect();
    fs::write(&path, &region).unwrap();
    let registers = DeviceFile::file_backed(&path).unwrap();
    let read = (
        registers.capabilities().unwrap(),
        registers.configuration().unwrap(),
        registers.status().unwrap(),
    );
    registers.configure(DISABLED).unwrap();
    let closed = Registers::close(registers);
    let written = fs::read(&path).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(read, (0x0302_0100, 0x1716_1514, 0x1f1e_1d1c));
    let mut expected = region;
    expected[0x14..0x18].copy_from_slice(&[0x00, 0x40, 0x46, 0x00]);
    assert_eq!(written, expected);
    closed.unwrap();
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
