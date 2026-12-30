//! The proof's route to a controller against the running kernel, on a host of the kind with no IOMMU, in two cases that no lane runs: what the kernel's acts at the open of the function's device file leave of the function and of its controller, and that the group opens again behind the route's close; and the proof itself on a controller no owner holds, with the driver's attach behind it. Each runs as root, alone in its process, on a function reserved for it that no owner holds: no mount and no holder of its namespace, its kernel driver unbound and the function on `vfio-pci`, which is the operator's bind. Neither kills an owner.
//!
//! The route's case writes nothing: no register of the controller and no byte of the function's configuration space. What changes under it is the kernel's doing at each open and each close of the device file.
//!
//! ```text
//! KESTRIKE_QUIET_FUNCTION=<the function's PCI address> \
//!     cargo test -p kestrike --lib storage::device::spdk::hardware_tests::quiet_route::the_route_reads -- --ignored --nocapture
//! ```
//!
//! It prints the function's shape, its command register ahead of the first open, and for each of two opens the command register and the low word of the controller's capabilities, its configuration and its status behind the open, then the command register behind the close. It stops behind the first two lines, ahead of the first open, where the function's shape reads function-level reset or cannot be read, as the proof stops at its step 2. A stop at any line leaves every descriptor closed with the process and nothing written by the case.
//!
//! The proof's case takes a volume of the kind that `kestrike-bind` bound, by the mappings file of its state directory, on a host whose hugepage counts outside a reserved pool all read 0. Its first step is the read an owner's start makes of the host's posture ahead of its environment, [`DmaObserved::admitted`] under the policy of its attach: a host which that read refuses ends the case there, with the controller unwritten. It makes one write, the proof's: the controller's configuration with the enable bit clear, where that bit read set. Then the driver attaches, passes its canary, stops with the disable proven and detaches.
//!
//! ```text
//! KESTRIKE_MAPPINGS=<the state directory's mappings file> \
//!     cargo test -p kestrike --lib storage::device::spdk::hardware_tests::quiet_route::the_proof_lifts -- --ignored --nocapture
//! ```
//!
//! It holds the volume's owner lock from its first line to its end. It prints each call of the proof behind the microseconds since the proof began, then the proof's result with its time and whether the mark stands, then the time of the environment's start and the time of the attach with its canary. A refused proof ends the case there: the controller is disabled or as it stood, bus mastering is off by the kernel's own act at the open, and every descriptor closes with the process. The mark the case lifts is one it wrote in a directory of its own, which it removes: no stop wrote it, and the volume's state directory holds no mark by this case.

use std::path::Path;
use std::time::{Duration, Instant};

use super::super::quiet::{Config, Controller, OnHost, QUEUE_ENTRIES, Registers};
use super::super::quiet_port;
use super::cell::binding::Host as CellHost;
use super::cell::binding::proof::proved;
use super::cell::measure::UNSTOPPED;
use crate::bind::{BOOT_MARK_NAME, Host, InstanceMark, Mappings, OwnerLock, SysfsKernel};
use crate::native::{
    BUS_MASTER, DEV_RESET, DeviceFile, DeviceRegisters, DmaObserved, DmaPolicy, EnvConfig,
    Environment, MEMORY, NativeDma, Register, Unopened,
};
use crate::storage::owner_fixture::TestPlatform;

/// A part of the proof's controller with each of its answers printed behind the microseconds since the proof began: the gated run's own order log.
struct Traced<T>(T, Instant);

impl<T> Traced<T> {
    fn said<A: std::fmt::Debug>(&self, call: &str, answer: A) -> A {
        eprintln!(
            "{:>9} us  {call}: {answer:x?}",
            self.1.elapsed().as_micros()
        );
        answer
    }
}

impl<C: Controller> Controller for Traced<C> {
    type Config = Traced<C::Config>;
    type Registers = Traced<C::Registers>;

    fn config(&self) -> std::io::Result<Self::Config> {
        let opened = self.0.config();
        let _ = self.said("config: open", opened.as_ref().map(drop));
        opened.map(|config| Traced(config, self.1))
    }

    fn registers(&self) -> Result<Self::Registers, Unopened> {
        let opened = self.0.registers();
        let _ = self.said("device file: open", opened.as_ref().map(drop));
        opened.map(|registers| Traced(registers, self.1))
    }
}

impl<C: Config> Config for Traced<C> {
    fn flr(&self) -> std::io::Result<bool> {
        self.said("config: shape", self.0.flr())
    }

    fn command(&self) -> std::io::Result<u16> {
        self.said("config: command", self.0.command())
    }

    fn no_request_pending(&self) -> std::io::Result<()> {
        self.said("config: pending", self.0.no_request_pending())
    }

    fn close(self) -> std::io::Result<()> {
        let Self(config, began) = self;
        Traced((), began).said("config: close", config.close())
    }
}

impl<R: Registers> Registers for Traced<R> {
    fn capabilities(&self) -> std::io::Result<u32> {
        self.said("registers: capabilities", self.0.capabilities())
    }

    fn configuration(&self) -> std::io::Result<u32> {
        self.said("registers: configuration", self.0.configuration())
    }

    fn status(&self) -> std::io::Result<u32> {
        self.said("registers: status", self.0.status())
    }

    fn configure(&self, configuration: u32) -> std::io::Result<()> {
        let _ = self.said("registers: configuration, to write", configuration);
        self.said("registers: the write", self.0.configure(configuration))
    }

    fn close(self) -> std::io::Result<()> {
        let Self(registers, began) = self;
        Traced((), began).said("device file: close", registers.close())
    }
}

/// The function's shape reads no function-level reset, which the proof judges ahead of any open, and a shape that cannot be read fails the case there. Behind each of two opens of the device file the function's memory decoding reads set beside bus mastering clear, as the proof's step 4 asks, and the controller's three registers read valid, with a queue size in the capabilities' low word, as the proof's step 5 asks. Behind each close bus mastering reads clear. The second open, behind the close of every descriptor of the first, is not refused: the group is free again for the driver's own open in the same process.
#[test]
#[ignore = "needs a cell: root and a spare controller of the kind on vfio-pci with no IOMMU behind it and no holder, named by KESTRIKE_QUIET_FUNCTION of the module documentation"]
fn the_route_reads_a_controller_no_owner_holds_and_opens_again_behind_its_close() {
    let bdf = std::env::var("KESTRIKE_QUIET_FUNCTION")
        .expect("set KESTRIKE_QUIET_FUNCTION; see the module docs");
    let (host, kernel) = (Host::system(), SysfsKernel);
    let controller = OnHost {
        host: &host,
        kernel: &kernel,
        bdf: &bdf,
    };
    let config = controller.config().unwrap();
    let flr = config.flr();
    eprintln!("shape: function-level reset {flr:?}");
    eprintln!("ahead of the first open: command {:x?}", config.command());
    let flr = flr.expect("the function's shape, ahead of the first open");
    assert!(!flr, "the function-level-reset bit reads set");
    for open in ["the first open", "the open behind the close"] {
        let registers = (controller.registers())
            .unwrap_or_else(|unopened| panic!("{open} of the device file: {unopened}"));
        let command = config.command();
        let capabilities = registers.capabilities();
        let configuration = registers.configuration();
        let status = registers.status();
        eprintln!(
            "behind {open}: command {command:x?}, capabilities' low word {capabilities:x?}, configuration {configuration:x?}, status {status:x?}"
        );
        let closed = registers.close();
        let behind_close = config.command();
        eprintln!("behind the close: command {behind_close:x?}");
        closed.unwrap();
        assert_eq!(
            command.unwrap() & (MEMORY | BUS_MASTER),
            MEMORY,
            "memory decoding set and bus mastering clear behind {open}"
        );
        let capabilities = capabilities.unwrap();
        assert_ne!(
            capabilities,
            u32::MAX,
            "the capabilities' low word behind {open}"
        );
        assert_ne!(
            capabilities & QUEUE_ENTRIES,
            0,
            "the queue size of the capabilities' low word behind {open}"
        );
        assert_ne!(
            configuration.unwrap(),
            u32::MAX,
            "the configuration behind {open}"
        );
        assert_ne!(status.unwrap(), u32::MAX, "the status behind {open}");
        assert_eq!(
            behind_close.unwrap() & BUS_MASTER,
            0,
            "bus mastering behind the close of {open}"
        );
    }
    config.close().unwrap();
}

/// The proof, the cell's own [`proved`], on the volume's controller while no owner holds it, and the driver's attach behind the proof's close in the same process. The mark of this boot stands in a directory of the case's own, so a refused proof leaves no mark in the volume's state directory. Each call the proof makes of the controller prints behind its microseconds, and the proof's time and the start's two times print behind them.
#[test]
#[ignore = "needs a cell: root and a disposable volume of the kind that no process holds, bound by kestrike-bind with no IOMMU behind it and named by KESTRIKE_MAPPINGS, on a host whose hugepages all stand in a reserved pool"]
fn the_proof_lifts_a_mark_of_this_boot_on_a_controller_no_owner_holds_and_the_driver_attaches_behind_it()
 {
    let observed = DmaObserved::read(&NativeDma);
    let policy = DmaPolicy {
        allow_no_iommu: true,
    };
    assert!(
        observed.admitted(policy),
        "the start's read of the host ahead of its environment: {observed:?}"
    );
    let (lock, mappings) = super::locked();
    let nvme = mappings.nvme.as_ref();
    let nvme = nvme.expect("the mappings record a volume");
    let bdf = &nvme.bdf;
    let host = CellHost::system();
    let (_, boot) = host.0.instance_and_boot().unwrap();
    let marks = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "quiet-route", 0o700);
    std::fs::write(marks.join(UNSTOPPED), &boot).unwrap();
    let began = Instant::now();
    let controller = Traced(
        OnHost {
            host: &host.0,
            kernel: &SysfsKernel,
            bdf,
        },
        began,
    );
    let at = (nvme, mappings.marks.nvme);
    let proof = proved(&host, &controller, at, std::thread::sleep, &marks, &boot);
    let proof_took = began.elapsed();
    let kept = std::fs::read(marks.join(UNSTOPPED)).is_ok();
    std::fs::remove_dir_all(&marks).unwrap();
    eprintln!(
        "the proof: {proof:?} in {} us; the mark stands: {kept}",
        proof_took.as_micros()
    );
    proof.unwrap();
    assert!(!kept, "the proof's last step removed the mark");
    let core = {
        // SAFETY: reads this thread's CPU.
        u32::try_from(unsafe { libc::sched_getcpu() }).unwrap()
    };
    let allowed = [super::address(bdf)];
    let env = Environment::initialize(&EnvConfig {
        core,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &allowed,
    })
    .unwrap();
    let environment_took = began.elapsed() - proof_took;
    let arena = super::arena_on(TestPlatform::linux(), 16, 5);
    let (registration, mut disk) = super::start(&lock, &env, &arena);
    let attach_took = began.elapsed() - proof_took - environment_took;
    eprintln!(
        "behind the proof: the environment in {} us, the attach and its canary in {} us, {} us in all from the proof's end",
        environment_took.as_micros(),
        attach_took.as_micros(),
        (environment_took + attach_took).as_micros()
    );
    super::stop(&mut disk);
    super::teardown(registration, disk);
    let within = Duration::from_secs(59);
    assert!(
        proof_took + environment_took + attach_took <= within,
        "the proof and the start behind it, inside what the restart grace leaves"
    );
}

impl<P: quiet_port::Port> quiet_port::Port for Traced<P> {
    type Config = Traced<P::Config>;
    type Registers = Traced<P::Registers>;

    fn config(&self) -> std::io::Result<Self::Config> {
        let opened = self.0.config();
        let _ = self.said("config: open", opened.as_ref().map(drop));
        opened.map(|config| Traced(config, self.1))
    }

    fn registers(&self) -> Result<Self::Registers, Unopened> {
        let opened = self.0.registers();
        let _ = self.said("device file: open", opened.as_ref().map(drop));
        opened.map(|registers| Traced(registers, self.1))
    }

    fn mark(&self) -> Option<InstanceMark> {
        self.said("function: mark", self.0.mark())
    }

    fn address(&self) -> &str {
        self.0.address()
    }
}

impl<R: DeviceRegisters> DeviceRegisters for Traced<R> {
    fn read(&self, register: Register) -> std::io::Result<u32> {
        self.said(&format!("registers: {register:?}"), self.0.read(register))
    }

    fn control(&self, value: u32) -> std::io::Result<()> {
        let _ = self.said("registers: DEV_CTL, to write", value);
        self.said("registers: the write", self.0.control(value))
    }
}

impl<R: quiet_port::Registers> quiet_port::Registers for Traced<R> {
    fn reset_flag(&self) -> std::io::Result<bool> {
        self.said("device file: reset flag", self.0.reset_flag())
    }

    fn close(self) -> std::io::Result<()> {
        let Self(registers, began) = self;
        Traced((), began).said("device file: close", registers.close())
    }
}

#[test]
#[ignore = "needs a cell: root and a spare ENA function on vfio-pci with no IOMMU behind it and no holder, named by KESTRIKE_QUIET_PORT_FUNCTION; the case runs the network function's proof on it twice, then sets the device's reset with no write behind it, closes, and runs the proof once more; it writes DEV_CTL alone and prints each call behind its microseconds"]
fn the_port_s_proof_resets_a_network_function_no_owner_holds_and_passes_again_behind_its_close() {
    let bdf = std::env::var("KESTRIKE_QUIET_PORT_FUNCTION")
        .expect("set KESTRIKE_QUIET_PORT_FUNCTION to the spare function's PCI address");
    let (host, kernel) = (Host::system(), SysfsKernel);
    let bound = host.instance_mark(&bdf);
    let bound = bound.expect("the spare function's instance mark ahead of the first open");
    let proved = |run: &str| {
        let began = Instant::now();
        let on_host = OnHost {
            host: &host,
            kernel: &kernel,
            bdf: &bdf,
        };
        let mut certificate = None;
        let keep = |proof: quiet_port::Certificate| {
            certificate = Some(format!("{proof:?}"));
            Ok(())
        };
        let port = Traced(on_host, began);
        let proved = quiet_port::admitted(&port, bound, std::thread::sleep, keep);
        eprintln!(
            "{run}: {proved:?} in {} us; its certificate: {certificate:?}",
            began.elapsed().as_micros()
        );
        proved.map(|()| assert!(certificate.is_some(), "{run} handed on its certificate"))
    };
    let written = |run: &str, value: u32| {
        let device = DeviceFile::open(&host, &kernel, &bdf)
            .unwrap_or_else(|unopened| panic!("{run}: the device file: {unopened}"));
        let wrote = DeviceRegisters::control(&device, value);
        let closed = device.close();
        eprintln!("{run}: DEV_CTL written {value}: {wrote:?}; the close: {closed:?}");
        wrote.and(closed).unwrap();
    };
    for run in ["the first proof", "the proof behind the close"] {
        proved(run).unwrap_or_else(|refusal| panic!("{run}: {refusal}"));
    }
    written("a proof cut between its two writes", DEV_RESET);
    let Err(refusal) = proved("the proof behind the cut one") else {
        eprintln!("the open behind a cut proof cleared the reset: the proof behind it passes");
        return;
    };
    let refusal = refusal.to_string();
    eprintln!("the open behind a cut proof left the reset set: {refusal}");
    written("the reset taken back by the case", 0);
    proved("the proof behind the case's own write")
        .unwrap_or_else(|refusal| panic!("the function behind the case: {refusal}"));
    assert!(
        refusal.ends_with("reads a reset in progress ahead of the write"),
        "the refusal behind a cut proof: {refusal}"
    );
}

const POLL: Duration = Duration::from_millis(5);
const KILL_WITHIN: Duration = Duration::from_secs(120);
const NEXT_WITHIN: Duration = Duration::from_secs(120);
const STANDS: u32 = 20;

fn awaited<T>(what: &str, within: Duration, mut read: impl FnMut() -> Option<T>) -> T {
    let began = Instant::now();
    loop {
        if let Some(read) = read() {
            return read;
        }
        assert!(began.elapsed() < within, "{what}: not within {within:?}");
        std::thread::sleep(POLL);
    }
}

#[test]
#[ignore = "needs a cell: root on a host with no IOMMU where a lab build of this tree's owner serves under its unit. KESTRIKE_KILLED_STATE names the owner's state directory and KESTRIKE_OWNER_PID the serving owner's process, the supervisor's child. The case prints when to send SIGKILL to that process and sends none itself. It reads the state directory alone: the unit's journal holds the lifted line, and a client's request shows the service"]
fn a_killed_owner_s_next_start_lifts_its_mark_behind_both_proofs_and_the_start_behind_it_stands_with_no_boot()
 {
    use std::os::unix::fs::MetadataExt;
    let state = std::env::var("KESTRIKE_KILLED_STATE")
        .expect("set KESTRIKE_KILLED_STATE to the owner's state directory");
    let state = Path::new(&state);
    let pid = std::env::var("KESTRIKE_OWNER_PID")
        .expect("set KESTRIKE_OWNER_PID to the serving owner's process");
    let pid: u32 = pid.parse().expect("KESTRIKE_OWNER_PID is a process id");
    let host = Host::system();
    let boot_shown = || {
        host.shown_instance_and_boot()
            .expect("the host's instance and boot")
    };
    let (instance, boot) = boot_shown();
    let record = Mappings::read(&state.join("mappings")).expect("the state directory's mappings");
    record
        .check_current(&instance, &boot)
        .expect("the mappings are this host's from this boot");
    assert!(
        record.nvme.is_some() && record.eni.is_some(),
        "the mappings record a volume and a network function"
    );
    let standing = || {
        let marked = OwnerLock::boot_mark_ahead(state, &boot).expect("the mark's read");
        let entry = std::fs::metadata(state.join(BOOT_MARK_NAME)).ok()?;
        marked.then(|| (entry.ino(), entry.mtime(), entry.mtime_nsec()))
    };
    let laid = standing().expect("the serving owner's mark of this boot stands");
    let process = Path::new("/proc").join(pid.to_string());
    let name = std::fs::read_to_string(process.join("comm")).expect("the owner's process");
    assert_eq!(name.trim(), "kestrike-owner", "process {pid}");
    eprintln!("send SIGKILL to process {pid} now: the case waits {KILL_WITHIN:?} for its end");
    awaited("the end of the owner's process", KILL_WITHIN, || {
        (!process.exists()).then_some(())
    });
    let killed = Instant::now();
    eprintln!("process {pid} is gone; its mark: {:?}", standing());
    let next = awaited(
        "a mark of this boot that another start laid: while the killed owner's mark stands, a claim or a \
         proof was refused, and the unit's journal holds the line",
        NEXT_WITHIN,
        || standing().filter(|mark| *mark != laid),
    );
    eprintln!(
        "{} ms behind the process's end the killed owner's mark is lifted and the next start's stands",
        killed.elapsed().as_millis()
    );
    for second in 1..=STANDS {
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(
            standing(),
            Some(next),
            "the start behind the lift ended inside {second} s"
        );
    }
    assert_eq!(
        boot_shown().1,
        boot,
        "no boot between the kill and the start that stands"
    );
}
