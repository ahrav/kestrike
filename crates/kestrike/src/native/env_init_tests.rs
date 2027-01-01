//! Scripted native steps and a local latch drive environment initialization
//! through its production coordinator.

use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use spdk_sys as sys;

use super::super::pin::{PinError, PinStep};
use super::super::watchdog::Watchdog;
use super::{
    EnvConfig, EnvError, EnvSteps, Environment, Files, Finalizer, PciAddress, Reservation, placed,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    PreInit,
    Init,
    Timers,
    Core,
    Finalize(Finalizer),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    name: String,
    core_mask: String,
    main_core: i32,
    shm_id: i32,
    single_segments: bool,
    hugedir: String,
    env_context: String,
    no_pci: bool,
    allowed: Vec<(u32, u8, u8, u8)>,
}

struct Script {
    latch: Arc<AtomicBool>,
    pre_init: Result<(), i32>,
    init: i32,
    timers: i32,
    core: u32,
    steps: Vec<Step>,
    options: Option<Options>,
    /// Each native log the coordinator had these steps replay.
    replayed: Vec<String>,
    captures: bool,
    hook: Option<Box<dyn FnMut(Step)>>,
    /// What the host's posture reads: whether a registration gives a device frames.
    posture: Option<bool>,
    /// What the pin's step answers ahead of the init: whether its call made the ring.
    pin: Result<bool, PinError>,
    /// The calls of the pin's step.
    pinned: usize,
    /// The page hold the pin refused, as it reads behind the init.
    unpinned: Option<PinError>,
    log: &'static str,
    /// What the init returns, where a case scripts it: the case's own initialization, run as the init's last act in place of the scripted result and log.
    returns: Option<Box<dyn FnOnce() -> (i32, String)>>,
}

impl Script {
    fn healthy(core: u32) -> Self {
        Self {
            latch: Arc::new(AtomicBool::new(false)),
            pre_init: Ok(()),
            init: 0,
            timers: 0,
            core,
            steps: Vec::new(),
            options: None,
            replayed: Vec::new(),
            captures: true,
            hook: None,
            posture: Some(false),
            pin: Ok(false),
            pinned: 0,
            unpinned: None,
            log: "probe report\n",
            returns: None,
        }
    }

    fn step(&mut self, step: Step) {
        self.steps.push(step);
        if let Some(hook) = &mut self.hook {
            hook(step);
        }
    }
}

/// # Safety
///
/// The caller must ensure `ptr` points to a NUL-terminated string that lives
/// for the call.
unsafe fn text(ptr: *const libc::c_char) -> String {
    // SAFETY: the caller guarantees that `ptr` points to a NUL-terminated
    // string valid for this call.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

impl EnvSteps for Script {
    fn latch(&self) -> &AtomicBool {
        &self.latch
    }

    fn pre_init(&mut self) -> Result<(), i32> {
        self.step(Step::PreInit);
        self.pre_init
    }

    fn posture(&mut self) -> Option<bool> {
        self.posture
    }

    fn pin(&mut self) -> Result<bool, PinError> {
        self.pinned += 1;
        self.pin
    }

    fn unpinned(&mut self) -> Option<PinError> {
        self.unpinned
    }

    unsafe fn init(&mut self, opts: &sys::spdk_env_opts) -> (i32, String) {
        self.step(Step::Init);
        let allowed = if opts.pci_allowed.is_null() {
            Vec::new()
        } else {
            // SAFETY: the caller's contract: `pci_allowed` points at
            // `num_pci_addr` addresses that outlive this call.
            unsafe { std::slice::from_raw_parts(opts.pci_allowed, opts.num_pci_addr) }
                .iter()
                .map(|a| (a.domain, a.bus, a.dev, a.func))
                .collect()
        };
        // SAFETY: the caller's contract: each string field points at a
        // NUL-terminated string that outlives this call.
        let options = unsafe {
            Options {
                name: text(opts.name),
                core_mask: text(opts.core_mask),
                main_core: opts.main_core,
                shm_id: opts.shm_id,
                single_segments: opts.hugepage_single_segments,
                hugedir: text(opts.hugedir),
                env_context: text(opts.env_context.cast_const().cast()),
                no_pci: opts.no_pci,
                allowed,
            }
        };
        self.options = Some(options);
        match self.returns.take() {
            Some(returns) => returns(),
            None => (self.init, self.log.into()),
        }
    }

    fn captures(&mut self) -> bool {
        self.captures
    }

    fn replay(&mut self, log: &str) {
        self.replayed.push(log.to_owned());
    }

    unsafe fn init_timers(&mut self) -> i32 {
        self.step(Step::Timers);
        self.timers
    }

    fn core(&mut self) -> u32 {
        self.step(Step::Core);
        self.core
    }

    unsafe fn finalize(&mut self, finalizer: Finalizer) {
        self.step(Step::Finalize(finalizer));
    }
}

const CORE: u32 = 3;
const ALLOWED: [PciAddress; 2] = [
    PciAddress {
        domain: 0,
        bus: 0x1f,
        device: 0,
        function: 0,
    },
    PciAddress {
        domain: 1,
        bus: 6,
        device: 2,
        function: 1,
    },
];

/// Tests that compare `Options::hugedir` with `POOL` require `POOL` to resolve to itself.
pub(crate) const POOL: &str = "/dev";

fn config(allowed: &[PciAddress]) -> EnvConfig<'_> {
    EnvConfig {
        core: CORE,
        hugepage_dir: Path::new(POOL),
        allowed,
    }
}

#[derive(Debug, Clone)]
struct Observed {
    result: Result<(), EnvError>,
    steps: Vec<Step>,
    options: Option<Options>,
    latched: bool,
}

fn attempt(config: &EnvConfig<'_>, latch: &Arc<AtomicBool>, script: &mut Script) -> Observed {
    script.latch = Arc::clone(latch);
    let result = Environment::initialize_with(config, script, None, None).map(|env| {
        assert_eq!(env.probe_log(), "probe report\n");
    });
    let steps = std::mem::take(&mut script.steps);
    // A refusal counts as probed exactly where the steps reached the native initialization.
    if let Err(refused) = &result {
        let reached = steps.contains(&Step::Init) && !matches!(refused, EnvError::Unprobed { .. });
        assert_eq!(refused.probed(), reached, "{refused:?} behind {steps:?}");
    }
    Observed {
        result,
        steps,
        options: script.options.take(),
        latched: latch.load(Ordering::Acquire),
    }
}

/// Runs the environment's initialization over the scripted steps with `hugepage_dir` as its hugepage directory, and returns its result with the count of the steps it called.
pub(crate) fn scripted(hugepage_dir: &Path) -> (Result<(), EnvError>, usize) {
    let mut script = Script::healthy(CORE);
    let latch = Arc::clone(&script.latch);
    let config = EnvConfig {
        hugepage_dir,
        ..config(&[])
    };
    let observed = attempt(&config, &latch, &mut script);
    (observed.result, observed.steps.len())
}

struct Case {
    name: &'static str,
    script: Script,
    result: Result<(), EnvError>,
    steps: &'static [Step],
}

const THROUGH_CORE: &[Step] = &[Step::PreInit, Step::Init, Step::Timers, Step::Core];

/// The pin's refusal of a posture it cannot read.
const UNREAD: PinError = PinError {
    step: PinStep::Posture,
    code: 0,
};

/// The pin's refusal where the kernel makes no ring.
const RINGLESS: PinError = PinError {
    step: PinStep::Ring,
    code: libc::EPERM,
};

/// The pin's refusal of a page the library mapped, at a full table.
const FULL: PinError = PinError {
    step: PinStep::Page,
    code: libc::ENOSPC,
};

fn cases() -> Vec<Case> {
    let with = |change: fn(&mut Script)| {
        let mut script = Script::healthy(CORE);
        change(&mut script);
        script
    };
    vec![
        Case {
            name: "pre-init failure",
            script: with(|s| s.pre_init = Err(-libc::EEXIST)),
            result: Err(EnvError::PreInit(-libc::EEXIST)),
            steps: &[Step::PreInit],
        },
        Case {
            name: "environment init failure",
            script: with(|s| {
                s.init = -libc::ENODEV;
                s.log = "PCI_BUS: Probe PCI driver: net_ena (1d0f:ec20) device: 0001:06:02.1 (socket 0)\n";
            }),
            result: Err(EnvError::Init(-libc::ENODEV)),
            steps: &[Step::PreInit, Step::Init],
        },
        Case {
            name: "timer failure",
            script: with(|s| s.timers = -libc::ENOMEM),
            result: Err(EnvError::Timers(-libc::ENOMEM)),
            steps: &[
                Step::PreInit,
                Step::Init,
                Step::Timers,
                Step::Finalize(Finalizer::Environment),
            ],
        },
        Case {
            name: "timers already initialized",
            script: with(|s| s.timers = -libc::EALREADY),
            result: Ok(()),
            steps: THROUGH_CORE,
        },
        Case {
            name: "wrong core",
            script: with(|s| s.core = CORE + 1),
            result: Err(EnvError::Core {
                expected: CORE,
                found: CORE + 1,
            }),
            steps: &[
                Step::PreInit,
                Step::Init,
                Step::Timers,
                Step::Core,
                Step::Finalize(Finalizer::Timers),
                Step::Finalize(Finalizer::Environment),
            ],
        },
        Case {
            name: "success",
            script: Script::healthy(CORE),
            result: Ok(()),
            steps: THROUGH_CORE,
        },
        // The pin's step stands behind the pre-init hooks and ahead of the init: a ring the kernel refuses ends the initialization there, by name.
        Case {
            name: "a ring the pin cannot make",
            script: with(|s| (s.posture, s.pin) = (Some(true), Err(RINGLESS))),
            result: Err(EnvError::Pin(RINGLESS)),
            steps: &[Step::PreInit],
        },
        // The library fails a page whose hold the pin refused and can go on with another, so an init that returned 0 is refused by the kept name. The hold is taken at the init's return: no later step runs, so no timer's or core's failure stands in its place, and no finalizer runs with no stop of a probed device proven.
        Case {
            name: "a page hold refused inside an init that returned 0",
            script: with(|s| s.unpinned = Some(FULL)),
            result: Err(EnvError::Pin(FULL)),
            steps: &[Step::PreInit, Step::Init],
        },
        Case {
            name: "a page hold refused ahead of a timer failure",
            script: with(|s| (s.unpinned, s.timers) = (Some(FULL), -libc::ENOMEM)),
            result: Err(EnvError::Pin(FULL)),
            steps: &[Step::PreInit, Step::Init],
        },
        Case {
            name: "a page hold refused ahead of a wrong core",
            script: with(|s| (s.unpinned, s.core) = (Some(FULL), CORE + 1)),
            result: Err(EnvError::Pin(FULL)),
            steps: &[Step::PreInit, Step::Init],
        },
        Case {
            name: "a page hold refused inside an init that failed",
            script: with(|s| {
                s.init = -libc::ENOMEM;
                s.unpinned = Some(FULL);
            }),
            result: Err(EnvError::Pin(FULL)),
            steps: &[Step::PreInit, Step::Init],
        },
    ]
}

#[derive(Debug, PartialEq, Eq)]
enum Mismatch {
    Result(Result<(), EnvError>),
    Steps(Vec<Step>),
    LatchClear,
    Options(Box<Option<Options>>),
}

fn judge(case: &Case, observed: &Observed, allowed: &[PciAddress]) -> Result<(), Mismatch> {
    if observed.result != case.result {
        return Err(Mismatch::Result(observed.result.clone()));
    }
    if observed.steps != case.steps {
        return Err(Mismatch::Steps(observed.steps.clone()));
    }
    if !observed.latched {
        return Err(Mismatch::LatchClear);
    }
    let expected = case.steps.contains(&Step::Init).then(|| options(allowed));
    if observed.options != expected {
        return Err(Mismatch::Options(Box::new(observed.options.clone())));
    }
    Ok(())
}

/// A valid attempt after a latched outcome refuses, calls no step and
/// leaves the latch set.
fn judge_retry(observed: &Observed) -> Result<(), Mismatch> {
    if observed.result != Err(EnvError::AlreadyInitialized) {
        return Err(Mismatch::Result(observed.result.clone()));
    }
    if !observed.steps.is_empty() {
        return Err(Mismatch::Steps(observed.steps.clone()));
    }
    if !observed.latched {
        return Err(Mismatch::LatchClear);
    }
    Ok(())
}

fn options(allowed: &[PciAddress]) -> Options {
    Options {
        name: "kestrike".into(),
        core_mask: format!("[{CORE}]"),
        main_core: i32::try_from(CORE).unwrap(),
        shm_id: -1,
        single_segments: false,
        hugedir: POOL.into(),
        env_context: "--log-level=pmd.net.ena.driver:info --log-level=bus.pci:info".into(),
        no_pci: allowed.is_empty(),
        allowed: allowed
            .iter()
            .map(|a| (a.domain, a.bus, a.device, a.function))
            .collect(),
    }
}

#[test]
fn every_initialization_branch_latches_once_and_finalizes_in_reverse() {
    for allowed in [&[][..], &ALLOWED[..]] {
        let config = config(allowed);
        for mut case in cases() {
            let latch = Arc::new(AtomicBool::new(false));
            let observed = attempt(&config, &latch, &mut case.script);
            assert_eq!(judge(&case, &observed, allowed), Ok(()), "{}", case.name);
            let again = attempt(&config, &latch, &mut Script::healthy(CORE));
            assert_eq!(judge_retry(&again), Ok(()), "{}", case.name);
        }
    }
}

/// THE POSTURE IS READ AHEAD OF THE LATCH. A posture that cannot be read
/// refuses an environment that is allowed a device, by name, with no step
/// called, the latch clear and a caller's reservation left in its slot.
/// The same latch then admits the initialization once the posture reads,
/// as on a host that was put right. An environment that is allowed no
/// device gives no device a frame: over the unread posture it starts, with
/// the pin's step not called. The pin's step is called exactly on a posture
/// that gives frames.
///
/// The case rejects a refusal behind the latch, which a process spends
/// once, and a refusal of an environment with no device.
#[test]
fn an_unread_posture_refuses_ahead_of_the_latch_and_only_an_environment_that_is_allowed_a_device() {
    let latch = Arc::new(AtomicBool::new(false));
    let unread = |latch: &Arc<AtomicBool>| {
        let mut script = Script::healthy(CORE);
        (script.posture, script.latch) = (None, Arc::clone(latch));
        script
    };
    let mut script = unread(&latch);
    let refused = Environment::initialize_with(&config(&ALLOWED), &mut script, None, None);
    assert_eq!(refused.err(), Some(EnvError::Pin(UNREAD)));
    assert!(!EnvError::Pin(UNREAD).probed());
    assert_eq!((script.steps.len(), script.pinned), (0, 0));
    assert!(!latch.load(Ordering::Acquire), "the refusal spends nothing");

    let mut reserved = Reservation::of(&latch);
    let refused =
        Environment::initialize_with(&config(&ALLOWED), &mut script, Some(&mut reserved), None);
    assert_eq!(refused.err(), Some(EnvError::Pin(UNREAD)));
    assert!(reserved.is_some(), "the reservation stays with its holder");
    assert!(script.steps.is_empty());
    script.posture = Some(true);
    let started =
        Environment::initialize_with(&config(&ALLOWED), &mut script, Some(&mut reserved), None);
    assert!(started.is_ok(), "{started:?}");
    assert_eq!((script.steps.as_slice(), script.pinned), (THROUGH_CORE, 1));

    let mut deviceless = unread(&Arc::new(AtomicBool::new(false)));
    let started = Environment::initialize_with(&config(&[]), &mut deviceless, None, None);
    assert!(started.is_ok(), "{started:?}");
    assert_eq!(
        (deviceless.steps.as_slice(), deviceless.pinned),
        (THROUGH_CORE, 0)
    );
    let mut frameless = Script::healthy(CORE);
    let started = Environment::initialize_with(&config(&ALLOWED), &mut frameless, None, None);
    assert!(started.is_ok(), "{started:?}");
    assert_eq!(frameless.pinned, 0);
}

/// The finalizers a finish of `env` runs, in order, under a watchdog that does not expire.
fn finalizers(env: Environment) -> Vec<Finalizer> {
    let mut ran = Vec::new();
    let finished = env.finish_with(&Watchdog::standing(), |finalizer| ran.push(finalizer));
    assert!(finished.is_ok(), "{finished:?}");
    ran
}

/// WHO LAID THE RING ENDS IT, for an environment that is started and
/// finished directly. Where its own pin's step made the ring, its finish
/// ends the ring behind the environment's finalizer. Where that step met a
/// ring that stood, and on a posture that asked for none, its finish ends
/// none: that ring is its maker's.
///
/// The case rejects a finish that never ends the ring, which leaves the
/// pins of a finalized library standing, and one that ends a ring another
/// caller made.
#[test]
fn a_finish_ends_the_ring_its_own_initialization_made_and_no_other() {
    let finished = |posture: Option<bool>, pin: Result<bool, PinError>| {
        let mut script = Script::healthy(CORE);
        (script.posture, script.pin) = (posture, pin);
        let env = Environment::initialize_with(&config(&ALLOWED), &mut script, None, None);
        finalizers(env.expect("the environment starts"))
    };
    let down = [Finalizer::Timers, Finalizer::Environment];
    assert_eq!(
        finished(Some(true), Ok(true)),
        [down[0], down[1], Finalizer::Ring]
    );
    assert_eq!(finished(Some(true), Ok(false)), down);
    assert_eq!(finished(Some(false), Ok(true)), down);
}

/// A page hold refused inside an initialization that returned 0, on the
/// road a start takes: the probe ran, so the initialization runs no
/// finalizer and hands back the environment live and not ready, which
/// names the hold. Its timers were not initialized, so the finish its
/// holder makes, behind the stop of the devices it was allowed, runs the
/// environment's finalizer and no timer's, and then ends the ring that
/// initialization made.
///
/// The case rejects an initialization that finalizes the library itself,
/// with no stop of a probed device proven: its steps then hold a finalizer.
#[test]
fn a_hold_refused_inside_an_init_that_returned_0_leaves_the_environment_live_for_its_holder_s_stop()
{
    let mut script = Script::healthy(CORE);
    (script.posture, script.pin, script.unpinned) = (Some(true), Ok(true), Some(FULL));
    let config = config(&ALLOWED);
    let env = Environment::initialize_files(&config, None, &mut script, None, None);
    let env = env.expect("the environment comes back live");
    assert_eq!(env.unheld(), Some(FULL));
    assert_eq!(script.steps, [Step::PreInit, Step::Init]);
    assert_eq!(finalizers(env), [Finalizer::Environment, Finalizer::Ring]);
    let ready =
        Environment::initialize_files(&config, None, &mut Script::healthy(CORE), None, None);
    assert_eq!(ready.expect("a ready environment").unheld(), None);
}

/// Entrants that race on one latch elect one winner: exactly one runs the
/// native steps, and every other refuses `AlreadyInitialized` before any
/// step, whichever thread's swap lands first.
#[test]
fn concurrent_entrants_elect_one_native_initializer() {
    const ENTRANTS: usize = 8;
    let config = config(&[]);
    let latch = Arc::new(AtomicBool::new(false));
    let start = std::sync::Barrier::new(ENTRANTS);
    let observed: Vec<Observed> = std::thread::scope(|scope| {
        let entrants: Vec<_> = (0..ENTRANTS)
            .map(|_| {
                scope.spawn(|| {
                    let mut script = Script::healthy(CORE);
                    start.wait();
                    attempt(&config, &latch, &mut script)
                })
            })
            .collect();
        entrants
            .into_iter()
            .map(|entrant| entrant.join().unwrap())
            .collect()
    });
    let (winners, refused): (Vec<_>, Vec<_>) = observed
        .iter()
        .partition(|observed| observed.result.is_ok());
    assert_eq!(winners.len(), 1, "one entrant wins the latch");
    assert_eq!(winners[0].steps, THROUGH_CORE);
    for observed in refused {
        assert_eq!(judge_retry(observed), Ok(()));
    }
}

/// An entrant released while `ahead_of` runs its argument swaps the latch after the argument returns, and `ahead_of` skips its argument once the latch is set.
#[test]
fn an_entrant_swaps_the_latch_behind_a_run_that_read_it_clear() {
    const PAUSE: std::time::Duration = std::time::Duration::from_millis(200);
    let config = config(&[]);
    let latch = Arc::new(AtomicBool::new(false));
    let entering = std::sync::Barrier::new(2);
    let mut during = None;
    let (ran, entered) = std::thread::scope(|scope| {
        let entrant = scope.spawn(|| {
            let mut script = Script::healthy(CORE);
            entering.wait();
            attempt(&config, &latch, &mut script)
        });
        let ran = super::ahead_of(&latch, || {
            entering.wait();
            std::thread::sleep(PAUSE);
            during = Some(latch.load(Ordering::Acquire));
        });
        (ran, entrant.join().unwrap())
    });
    assert_eq!((ran, during), (true, Some(false)));
    assert_eq!(entered.result, Ok(()));
    assert_eq!(
        (entered.steps.as_slice(), entered.latched),
        (THROUGH_CORE, true)
    );
    let mut late = false;
    assert!(!super::ahead_of(&latch, || late = true));
    assert!(!late, "the argument ran behind the set latch");
}

#[test]
fn an_invalid_configuration_calls_no_step_and_leaves_the_latch_clear() {
    let nul = OsStr::from_bytes(b"/dev/huge\0pages");
    let not_utf8 = OsStr::from_bytes(b"/dev/huge\xffpages");
    let invalid = [
        EnvConfig {
            hugepage_dir: Path::new(nul),
            ..config(&[])
        },
        EnvConfig {
            hugepage_dir: Path::new(not_utf8),
            ..config(&[])
        },
        EnvConfig {
            core: sys::RTE_MAX_LCORE,
            ..config(&[])
        },
    ];
    let latch = Arc::new(AtomicBool::new(false));
    let mut script = Script::healthy(CORE);
    for config in &invalid {
        let observed = attempt(config, &latch, &mut script);
        assert_eq!(observed.result, Err(EnvError::Config), "{config:?}");
        assert!(observed.steps.is_empty(), "{config:?}");
        assert!(!observed.latched, "{config:?}");
        assert_eq!(
            Environment::initialize(config).err(),
            Some(EnvError::Config),
            "{config:?}: the public entry refuses the same configuration"
        );
    }
    let valid = attempt(&config(&[]), &latch, &mut script);
    assert_eq!(valid.result, Ok(()));
    assert_eq!(valid.steps, THROUGH_CORE);
    for config in &invalid {
        let observed = attempt(config, &latch, &mut script);
        assert_eq!(observed.result, Err(EnvError::Config), "{config:?}");
        assert!(observed.steps.is_empty(), "{config:?}");
        assert!(observed.latched, "{config:?}");
    }
}

/// A reservation holds the latch ahead of the initialization it admits.
/// While it lives, a second reservation and an entrant without one are
/// refused before any step. Dropped unspent, it clears the latch. An
/// initialization whose configuration is refused leaves it in its holder's
/// slot with the latch set, and the holder's drop then clears the latch. An
/// initialization past its configuration checks takes it out of the slot
/// and spends it, and the latch then stays set.
#[test]
fn a_reservation_holds_the_latch_until_it_is_spent_or_dropped() {
    let latch = Arc::new(AtomicBool::new(false));
    let mut script = Script::healthy(CORE);
    let reserved = Reservation::of(&latch).expect("a clear latch admits a reservation");
    assert!(
        Reservation::of(&latch).is_none(),
        "a second reservation is refused"
    );
    let entrant = attempt(&config(&[]), &latch, &mut script);
    assert_eq!(judge_retry(&entrant), Ok(()), "an entrant without it");
    drop(reserved);
    assert!(
        !latch.load(Ordering::Acquire),
        "a reservation dropped unspent clears the latch"
    );

    let invalid = EnvConfig {
        core: sys::RTE_MAX_LCORE,
        ..config(&[])
    };
    let mut reserved = Reservation::of(&latch);
    assert!(reserved.is_some());
    let refused = Environment::initialize_with(&invalid, &mut script, Some(&mut reserved), None);
    assert_eq!(refused.err(), Some(EnvError::Config));
    assert!(
        script.steps.is_empty(),
        "a refused configuration calls no step"
    );
    assert!(
        reserved.is_some() && latch.load(Ordering::Acquire),
        "a refused configuration leaves the reservation with its holder and the latch set"
    );
    drop(reserved);
    assert!(
        !latch.load(Ordering::Acquire),
        "the holder's drop leaves the environment unspent"
    );

    let mut reserved = Reservation::of(&latch);
    assert!(reserved.is_some());
    let started =
        Environment::initialize_with(&config(&[]), &mut script, Some(&mut reserved), None);
    assert!(started.is_ok(), "{started:?}");
    assert!(
        reserved.is_none(),
        "the initialization took the reservation"
    );
    assert_eq!(script.steps, THROUGH_CORE);
    assert!(latch.load(Ordering::Acquire), "a spent reservation latches");
    assert!(Reservation::of(&latch).is_none());
    let later = attempt(&config(&[]), &latch, &mut Script::healthy(CORE));
    assert_eq!(judge_retry(&later), Ok(()));
}

#[test]
fn the_judges_reject_a_reset_latch_a_skipped_finalizer_and_a_reversed_order() {
    let mut cases = cases();
    let wrong_core = cases
        .iter_mut()
        .find(|case| case.name == "wrong core")
        .unwrap();
    let latch = Arc::new(AtomicBool::new(false));
    let observed = attempt(&config(&[]), &latch, &mut wrong_core.script);
    let wrong_core = &*wrong_core;
    assert_eq!(judge(wrong_core, &observed, &[]), Ok(()));
    let cleared = Observed {
        latched: false,
        ..observed.clone()
    };
    assert_eq!(judge(wrong_core, &cleared, &[]), Err(Mismatch::LatchClear));
    let again = attempt(&config(&[]), &latch, &mut Script::healthy(CORE));
    assert_eq!(judge_retry(&again), Ok(()));
    let rerun = Observed {
        result: Ok(()),
        steps: THROUGH_CORE.to_vec(),
        options: Some(options(&[])),
        latched: true,
    };
    assert_eq!(judge_retry(&rerun), Err(Mismatch::Result(Ok(()))));
    let mut skipped = observed.clone();
    skipped.steps.pop();
    assert!(
        matches!(judge(wrong_core, &skipped, &[]), Err(Mismatch::Steps(_))),
        "a skipped environment finalizer"
    );
    let mut reversed = observed;
    reversed.steps[4..].reverse();
    assert!(
        matches!(judge(wrong_core, &reversed, &[]), Err(Mismatch::Steps(_))),
        "the environment finalized before the timers"
    );
}

/// An initialization has its steps replay the init's native log on the
/// error stream, once, unless its caller keeps the log: the caller's text
/// then gets the log and no step replays it. Both hold for an init that
/// succeeded and for one that failed, whose log says why.
#[test]
fn an_initialization_replays_its_native_log_unless_its_caller_keeps_it() {
    for init in [0, -libc::ENOMEM] {
        let script = || Script {
            init,
            ..Script::healthy(CORE)
        };
        let came_up = |result: Result<Environment, EnvError>| match result {
            Ok(env) => {
                assert_eq!(env.probe_log(), "probe report\n");
                Ok(())
            }
            Err(error) => Err(error),
        };
        let expected = match init {
            0 => Ok(()),
            rc => Err(EnvError::Init(rc)),
        };

        let mut replaying = script();
        let result = Environment::initialize_with(&config(&[]), &mut replaying, None, None);
        assert_eq!(came_up(result), expected, "init {init}");
        assert_eq!(replaying.replayed, ["probe report\n"], "init {init}");

        let mut keeping = script();
        let mut kept = String::from("ahead\n");
        let caller = Some(&mut kept);
        let result = Environment::initialize_with(&config(&[]), &mut keeping, None, caller);
        assert_eq!(came_up(result), expected, "init {init}");
        assert_eq!(keeping.replayed, [""; 0], "init {init}: no replay");
        assert_eq!(kept, "ahead\nprobe report\n", "init {init}: the kept log");
    }
}

#[test]
fn a_kept_log_with_no_capture_stream_refuses_ahead_of_the_reservation_s_spend_and_of_every_step() {
    let uncaptured = || Script {
        captures: false,
        ..Script::healthy(CORE)
    };
    let mut script = uncaptured();
    let latch = Arc::clone(&script.latch);
    let mut reserved = Reservation::of(&latch);
    let mut kept = String::from("ahead\n");
    let refused = Environment::initialize_with(
        &config(&[]),
        &mut script,
        Some(&mut reserved),
        Some(&mut kept),
    );
    assert_eq!(refused.err(), Some(EnvError::Capture));
    assert!(!EnvError::Capture.probed());
    assert_eq!(script.steps, [], "the refusal precedes every native step");
    assert_eq!(
        (script.replayed.len(), kept.as_str()),
        (0, "ahead\n"),
        "the refusal writes no log"
    );
    assert!(
        reserved.is_some(),
        "the refusal leaves the caller's reservation in its slot"
    );
    drop(reserved);
    assert!(
        !latch.load(Ordering::Acquire),
        "the reservation dropped unspent clears the latch"
    );
    let mut kept = String::new();
    let unreserved =
        Environment::initialize_with(&config(&[]), &mut uncaptured(), None, Some(&mut kept));
    assert_eq!(unreserved.err(), Some(EnvError::Capture));
    let mut replaying = uncaptured();
    let came_up = Environment::initialize_with(&config(&[]), &mut replaying, None, None);
    assert!(
        came_up.is_ok(),
        "a caller that keeps no log starts as before"
    );
    assert_eq!(replaying.replayed, ["probe report\n"]);
}

unsafe extern "C" {
    fn spdk_log(
        level: libc::c_int,
        file: *const libc::c_char,
        line: libc::c_int,
        func: *const libc::c_char,
        format: *const libc::c_char,
        ...
    );
}

fn logged(line: &CStr) {
    // SAFETY: DPDK's log stream is open, and `line` is NUL-terminated.
    unsafe { libc::fputs(line.as_ptr(), sys::rte_log_get_stream().cast()) };
}

/// # Safety
///
/// The caller must meet the contract of `Hold::begin`.
pub(crate) unsafe fn held_start(
    files: Option<&crate::bind::HeldStart>,
    kept: &mut String,
    mut at_init: impl FnMut() + 'static,
) -> Result<(), EnvError> {
    let mut script = Script {
        timers: -libc::ENOMEM,
        ..Script::healthy(CORE)
    };
    script.hook = Some(Box::new(move |step| match step {
        Step::PreInit => logged(c"EAL: ahead of the init\n"),
        Step::Init => {
            let _ = super::capture(|| logged(c"EAL: captured\n"));
            let (file, func, error) = (c"start.c", c"start", c"the init failed\n");
            // SAFETY: Each C string is NUL-terminated, and the format consists entirely of literal text.
            unsafe { spdk_log(0, file.as_ptr(), 7, func.as_ptr(), error.as_ptr()) };
            at_init();
        }
        Step::Finalize(Finalizer::Environment) => logged(c"EAL: behind the init\n"),
        _ => {}
    }));
    let latch = Arc::clone(&script.latch);
    let reservation = Reservation::of(&latch).expect("a fresh latch reserves");
    // SAFETY: `held_start`'s caller meets the contract of `Hold::begin`.
    unsafe { Environment::held_with(&config(&[]), files, script, reservation, kept) }.map(drop)
}

/// A start over scripted steps that is allowed two devices and keeps its native log in `kept`. With `held`, the start runs under a hold of the native log, as [`Environment::initialize_held`] runs it, and the hold has buffered that text where the initialization begins; without, it runs as a start that keeps its log with no hold. The scripted initialization writes `report` to DPDK's log stream under the capture, as the native one writes its report, calls `at_return` as its last act there, and returns `rc`. Behind that return the steps allocate nothing of their own: their list has room for the two steps behind an initialization that returned 0. Such an initialization gives its environment back, with the log it keeps.
///
/// # Safety
///
/// The caller must meet the contract of `Hold::begin`.
#[cfg(all(debug_assertions, not(loom)))]
pub(crate) unsafe fn captured_start(
    held: Option<&'static CStr>,
    report: &'static CStr,
    rc: i32,
    kept: &mut String,
    at_return: impl FnOnce() + 'static,
) -> Result<Environment, EnvError> {
    let mut script = Script::healthy(CORE);
    script.steps.reserve(8);
    script.hook = Some(Box::new(move |step| {
        if let (Some(held), Step::PreInit) = (held, step) {
            logged(held);
            // SAFETY: DPDK's log stream is open. The flush hands the hold a text that ends with no line feed.
            unsafe { libc::fflush(sys::rte_log_get_stream().cast()) };
        }
    }));
    script.returns = Some(Box::new(move || {
        super::capture(|| {
            logged(report);
            at_return();
            rc
        })
    }));
    let latch = Arc::clone(&script.latch);
    let reservation = Reservation::of(&latch).expect("a fresh latch reserves");
    let config = config(&ALLOWED);
    if held.is_some() {
        // SAFETY: `captured_start`'s caller meets the contract of `Hold::begin`.
        return unsafe { Environment::held_with(&config, None, script, reservation, kept) };
    }
    let reserved = Some(&mut Some(reservation));
    Environment::initialize_with(&config, &mut script, reserved, Some(kept))
}

/// The premise of a refusal that covers the process: the harness's own thread allocates where it begins its wait for the case and not behind it, and its state reads `S` once it waits.
#[cfg(all(debug_assertions, not(loom)))]
pub(crate) fn harness_waits() {
    let waits = || {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let state = stat.rsplit_once(") ").map(|(_, state)| state);
        state.is_some_and(|state| state.starts_with('S'))
    };
    let waited = crate::native::hosted_tests::reaches(waits);
    assert!(waited, "the premise: the harness's thread waits");
}

#[cfg(all(debug_assertions, not(loom)))]
const TAKEN: &str = "native::env::init_tests::a_refused_growth_of_the_held_lines_keeps_whole_lines_and_loses_the_rest";

/// A growth the allocator refuses while the held lines are taken keeps whole lines and loses the rest. In a child process of the case's own, a hold's buffer is filled with lines of 1000 bytes until it refuses five, and the lines are taken once for each count from zero on: the test allocator grants that many allocations from the take's entry and refuses every later one, until a take meets no refusal. One row takes the lines into an empty log, and one into a log that holds a line, as the lines held behind an initialization are taken.
///
/// The buffer holds 65,536 bytes, so it holds 65 of the lines, and the taken bytes grow by 4096 at a time, which ends inside a line. Every take leaves the log's own line, then held lines that are each whole, then the count of the five refused lines or nothing. Written out by hand: into an empty log, a take that is granted its first growth and no second keeps the four lines that 4096 bytes hold whole, with the count, which fits the room those bytes have; a take that meets no refusal keeps the 65 lines and the count.
///
/// Two further takes stand behind the sweep. One goes into a log that ends inside a line, with the take's first growth alone refused: no held line is kept, the count is granted, and it stands on a line of its own behind the log's text. The other takes two held lines, a whole one and one with a byte that is no text. Refused nothing, the take leaves both, the byte as U+FFFD. Granted the growth of its bytes and refused the text's own memory, it leaves neither: the loss of a refused conversion takes the whole line ahead of the byte with it.
///
/// The case rejects a take that grows its bytes, its text or its count line with no leave of the allocator, which ends the child at the count that refuses it, and one that keeps the cut line of the part that found no room. It rejects a count that is joined to the log's last line where the take kept no held line, and a conversion that is made with no leave of the allocator.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_refused_growth_of_the_held_lines_keeps_whole_lines_and_loses_the_rest() {
    use crate::instrument::{refusals, refuse_behind, refuse_every, refuse_next};
    crate::exact_child::run(TAKEN, std::time::Duration::from_secs(120), || {
        harness_waits();
        let line = format!("{}\n", "l".repeat(999));
        let offered = std::ffi::CString::new(line.clone()).unwrap();
        let count = "kestrike: the held log's buffer refused 5 lines\n";
        for own in ["", "EAL: kept ahead of the take\n"] {
            let whole = [own, line.repeat(65).as_str(), count].concat();
            let ended = (0..32).find(|granted| {
                // SAFETY: The child's sole thread has exclusive access to the SPDK and DPDK log settings during installation.
                let hold = unsafe { super::Hold::begin() };
                (0..70).for_each(|_| logged(&offered));
                drop(hold);
                let mut log = String::from(own);
                let fired = refusals();
                refuse_behind(*granted);
                super::held(&mut log);
                refuse_every(false);
                let fired = refusals() - fired;
                let row = format!("own {own:?}, granted {granted}");
                let taken = log.strip_prefix(own).expect("the log's own line stays");
                let lines = taken.strip_suffix(count).unwrap_or(taken);
                let cut = lines.split_inclusive('\n').find(|held| *held != line);
                assert_eq!(cut, None, "{row}: each held line is whole");
                if own.is_empty() && *granted == 1 {
                    let first = [line.repeat(4).as_str(), count].concat();
                    assert_eq!(log, first, "{row}: the lines of the first part");
                }
                if fired == 0 {
                    assert_eq!(log, whole, "{row}: no refusal, every line and the count");
                }
                fired == 0
            });
            assert!(ended.is_some(), "own {own:?}: a take met no refusal");
        }
        // The count behind a log that ends inside a line: the take's first growth alone is refused, so it keeps no held line and is granted the count.
        let tail = "EAL: a log that ends with no line feed";
        // SAFETY: The child's sole thread has exclusive access to the SPDK and DPDK log settings during installation.
        let hold = unsafe { super::Hold::begin() };
        (0..70).for_each(|_| logged(&offered));
        drop(hold);
        let mut log = String::from(tail);
        let fired = refusals();
        refuse_next();
        super::held(&mut log);
        assert_eq!(refusals() - fired, 1, "the take's first growth is refused");
        assert_eq!(log, [tail, "\n", count].concat(), "the count's own line");
        // Held bytes that are no text, the second line's `0xff`: each row is the allocations granted ahead of the refusal, or none for no refusal, and what the take leaves in an empty log.
        let held = [
            c"EAL: a whole line\n",
            c"EAL: a byte \xff that is no text\n",
        ];
        let text = "EAL: a whole line\nEAL: a byte \u{FFFD} that is no text\n";
        for (granted, left) in [(None, text), (Some(1), "")] {
            // SAFETY: The child's sole thread has exclusive access to the SPDK and DPDK log settings during installation.
            let hold = unsafe { super::Hold::begin() };
            held.iter().for_each(|line| logged(line));
            drop(hold);
            let mut log = String::new();
            let fired = refusals();
            if let Some(granted) = granted {
                refuse_behind(granted);
            }
            super::held(&mut log);
            refuse_every(false);
            let fired = refusals() - fired;
            let refused = usize::from(granted.is_some());
            assert_eq!(
                (log.as_str(), fired),
                (left, refused),
                "granted {granted:?}"
            );
        }
    });
}

#[cfg(all(debug_assertions, not(loom)))]
const SHARED: &str = "native::env::init_tests::a_line_that_finds_the_hold_s_room_full_behind_an_empty_capture_is_counted_and_not_kept";

/// Under a hold, an initialization whose capture shows nothing leaves the held lines in the hold's buffer, so a line that a step behind it writes shares the buffer's room with them. In a child process of the case's own, a start under a hold writes lines of 1000 bytes ahead of its initialization until the buffer, of 65,536 bytes, holds 65 of them and has refused five; its initialization returns 0 with an empty capture; and its timers' step writes one more such line. No allocation is refused. The start comes up with an empty probe log, and the log it keeps holds the 65 lines and the count of six refused lines: the timers' line found no room, and it is counted with the five.
///
/// The case states the cost of a capture that goes back alone, and rejects a start that loses the late line with no count of it, and one that puts held lines into the probe log of a capture that shows nothing.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_line_that_finds_the_hold_s_room_full_behind_an_empty_capture_is_counted_and_not_kept() {
    crate::exact_child::run(SHARED, std::time::Duration::from_secs(120), || {
        let line = format!("{}\n", "l".repeat(999));
        let offered = std::ffi::CString::new(line.clone()).unwrap();
        let mut script = Script::healthy(CORE);
        script.hook = Some(Box::new(move |step| match step {
            Step::PreInit => (0..70).for_each(|_| logged(&offered)),
            Step::Timers => logged(&offered),
            _ => {}
        }));
        script.returns = Some(Box::new(|| super::capture(|| 0)));
        let latch = Arc::clone(&script.latch);
        let reservation = Reservation::of(&latch).expect("a fresh latch reserves");
        let mut kept = String::new();
        // SAFETY: The child's sole thread has exclusive access to the SPDK and DPDK log settings during installation.
        let started = unsafe {
            Environment::held_with(&config(&ALLOWED), None, script, reservation, &mut kept)
        };
        let env = started.expect("the start comes up");
        assert_eq!(env.probe_log(), "", "the capture's own log");
        let count = "kestrike: the held log's buffer refused 6 lines\n";
        assert_eq!(kept, [line.repeat(65).as_str(), count].concat());
    });
}

#[cfg(all(debug_assertions, not(loom)))]
const BOUNDED: &str = "native::env::init_tests::a_take_under_a_standing_hold_ends_behind_the_bytes_the_buffer_held_and_leaves_a_writer_s_lines_for_the_next";

/// The take of the held lines under a standing hold ends behind the bytes the buffer held where the take began, whatever a writer adds meanwhile. In a child process of the case's own, a hold's buffer holds 20 lines of 1000 bytes, and a writer on the taking thread puts 4096 bytes of its own lines, a whole part of the take's growth, into the buffer behind each take the shim answers, for as long as the hold stands: it sleeps nowhere and is never disabled while a take runs. The take returns with the 20 lines, whole and in their order, and none of the writer's; the writer ran once, behind the one take. Behind the hold's release, the next take gives the writer's lines, in their order, and nothing else. The same holds where the allocator refuses the taken bytes' growth: for each count from zero on, the allocator grants that many allocations from the take's entry and refuses every later one, until a take meets no refusal; every such take returns with whole lines of the 20, in their order, the writer ran once behind it, and its lines reach the next take whole.
///
/// The case rejects a take that goes on until one comes back short: the writer keeps each one full, so that take does not end inside the case's deadline, with a growth refused as without.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_take_under_a_standing_hold_ends_behind_the_bytes_the_buffer_held_and_leaves_a_writer_s_lines_for_the_next()
 {
    use crate::instrument::{refusals, refuse_behind, refuse_every};
    use std::cell::Cell;
    use std::rc::Rc;
    crate::exact_child::run(BOUNDED, std::time::Duration::from_secs(60), || {
        harness_waits();
        let line = format!("{}\n", "l".repeat(999));
        let offered = std::ffi::CString::new(line.clone()).unwrap();
        let later = format!("{}\n", "w".repeat(1023));
        let written = std::ffi::CString::new(later.clone()).unwrap();
        let whole = line.repeat(20);
        let ended = (0..32).find(|granted| {
            let row = format!("granted {granted}");
            // SAFETY: The child's sole thread has exclusive access to the SPDK and DPDK log settings during installation.
            let hold = unsafe { super::Hold::begin() };
            (0..20).for_each(|_| logged(&offered));
            let writes = Rc::new(Cell::new(0));
            let writer = {
                let (writes, written) = (Rc::clone(&writes), written.clone());
                move || {
                    (0..4).for_each(|_| logged(&written));
                    writes.set(writes.get() + 1);
                }
            };
            super::BEHIND_TAKE.set(Some(Box::new(writer)));
            let mut log = String::new();
            let fired = refusals();
            refuse_behind(*granted);
            super::held(&mut log);
            refuse_every(false);
            let fired = refusals() - fired;
            // The writer stood enabled until here, behind the take's return.
            super::BEHIND_TAKE.set(None);
            assert_eq!(writes.get(), 1, "{row}: one take, and the writer behind it");
            let kept = log.len() / line.len();
            assert_eq!(log, line.repeat(kept), "{row}: whole lines of the 20");
            if fired == 0 {
                assert_eq!(log, whole, "{row}: no refusal, the 20 lines");
            }
            drop(hold);
            let mut next = String::new();
            super::held(&mut next);
            assert_eq!(next, later.repeat(4), "{row}: the writer's lines");
            fired == 0
        });
        assert!(ended.is_some(), "a take met no refusal");
    });
}

const UNREADY: &str = "native::env::init_tests::a_start_over_named_files_that_a_refused_page_hold_left_unready_is_refused_and_not_handed_back";

#[test]
fn a_start_over_named_files_that_a_refused_page_hold_left_unready_is_refused_and_not_handed_back() {
    crate::exact_child::run(UNREADY, std::time::Duration::from_secs(120), || {
        let mut script = Script::healthy(CORE);
        (script.posture, script.pin, script.unpinned) = (Some(true), Ok(true), Some(FULL));
        let latch = Arc::clone(&script.latch);
        let reservation = Reservation::of(&latch).expect("a fresh latch reserves");
        let scratch = crate::bind::ScratchStart::new("env-unready");
        let pool = EnvConfig {
            hugepage_dir: scratch.pool(),
            ..config(&ALLOWED)
        };
        let files = scratch.lock.held_start(scratch.pool()).unwrap();
        let mut kept = String::new();
        // SAFETY: The child's sole thread has exclusive access to the SPDK and DPDK log settings during installation.
        let started =
            unsafe { Environment::held_with(&pool, Some(&files), script, reservation, &mut kept) };
        assert_eq!(
            started.map(drop),
            Err(EnvError::Pin(FULL)),
            "a start that hands this environment back registers and attaches over timers that were never \
             initialized"
        );
    });
}

const UNWOUND: &str = "native::env::init_tests::a_start_that_unwinds_ends_its_hold_and_a_full_buffer_s_refused_lines_are_counted";

#[test]
fn a_start_that_unwinds_ends_its_hold_and_a_full_buffer_s_refused_lines_are_counted() {
    crate::exact_child::run(UNWOUND, std::time::Duration::from_secs(120), || {
        let scratch = crate::bind::ScratchStart::new("env-held-log");
        let files = scratch.lock.held_start(scratch.pool()).unwrap();
        let mut kept = String::new();
        let start = std::panic::AssertUnwindSafe(|| {
            // SAFETY: The child's sole thread has exclusive access to the SPDK and DPDK log settings during installation.
            unsafe { held_start(Some(&files), &mut kept, || panic!("inside the init")) }
        });
        assert!(std::panic::catch_unwind(start).is_err());
        assert!(
            files.made().is_some(),
            "the library was given the start's directory"
        );
        logged(c"EAL: behind the unwind\n");
        let mut left = String::new();
        super::held(&mut left);
        assert!(
            left.starts_with("EAL: ahead of the init\n") && left.ends_with("the init failed\n"),
            "the unwind ended the hold, and the line behind it was not held: {left}"
        );
        // SAFETY: The child's sole thread has exclusive access to the SPDK and DPDK log settings during installation.
        let hold = unsafe { super::Hold::begin() };
        let line = std::ffi::CString::new(format!("{}\n", "l".repeat(1023))).unwrap();
        (0..70).for_each(|_| logged(&line));
        drop(hold);
        let mut counted = String::new();
        super::held(&mut counted);
        let (lines, count) = counted.split_at(64 * 1024);
        assert!(lines.lines().all(|held| held.len() == 1023), "{lines}");
        assert_eq!(count, "kestrike: the held log's buffer refused 6 lines\n");
    });
}

#[test]
fn a_start_with_named_files_asks_for_single_file_segments_in_its_directory_and_no_shared_id() {
    let scratch = crate::bind::ScratchStart::new("env-named");
    let pool = EnvConfig {
        hugepage_dir: scratch.pool(),
        ..config(&ALLOWED)
    };
    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let mut script = Script::healthy(CORE);
    Environment::initialize_files(&pool, Some(&start), &mut script, None, None).unwrap();
    let held = start.made().expect("the start made its directory").path();
    let named = Options {
        hugedir: held.to_str().unwrap().to_owned(),
        single_segments: true,
        ..options(&ALLOWED)
    };
    assert_eq!(script.options, Some(named));

    let config = EnvConfig {
        hugepage_dir: held,
        ..config(&ALLOWED)
    };
    let unheld = placed(&config, None);
    assert!(matches!(unheld, Err(EnvError::Directory(_))), "{unheld:?}");
    let mut script = Script::healthy(CORE);
    Environment::initialize_files(&pool, None, &mut script, None, None).unwrap();
    let unlinked = script.options.unwrap();
    assert!(!unlinked.single_segments && unlinked.shm_id == -1);
}

#[test]
fn a_held_start_places_the_library_in_its_directory_with_named_files_and_no_start_leaves_the_pool()
{
    let scratch = crate::bind::ScratchStart::new("env-placed");
    let pool = EnvConfig {
        hugepage_dir: scratch.pool(),
        ..config(&ALLOWED)
    };
    let (unheld, files) = placed(&pool, None).unwrap();
    let resolved = scratch.pool().canonicalize().unwrap();
    assert_eq!((unheld, files), (resolved, Files::Unlinked));

    let start = scratch.lock.held_start(scratch.pool()).unwrap();
    let (held, files) = placed(&pool, Some(&start)).unwrap();
    let made = start
        .made()
        .expect("the placement makes the start's directory");
    assert_eq!((held.as_path(), files), (made.path(), Files::Named));
    assert_ne!(
        held,
        scratch.pool(),
        "the library is told the start's directory"
    );

    let absent = scratch.pool().join("absent");
    let unmade = scratch.lock.held_start(&absent).unwrap();
    assert_eq!(placed(&pool, Some(&unmade)).err(), Some(EnvError::Config));
}

/// Rejects a placement that hands a start with no held directory whatever directory its configuration names, and one that judges the configured text alone, which a link passes.
#[test]
fn a_start_that_holds_nothing_is_refused_the_directory_of_a_held_start_and_admitted_to_the_pool() {
    let scratch = crate::bind::ScratchStart::new("env-apart");
    let (held, pool) = (scratch.held.path(), scratch.pool().canonicalize().unwrap());
    let [alias, link, absent] = ["alias", "link", "absent"].map(|name| scratch.pool().join(name));
    std::os::unix::fs::symlink(held, &alias).unwrap();
    std::os::unix::fs::symlink(&pool, &link).unwrap();
    let below = held.join("below");
    std::fs::create_dir(&below).unwrap();
    let unheld = |directory: &Path| {
        let config = EnvConfig {
            hugepage_dir: directory,
            ..config(&ALLOWED)
        };
        placed(&config, None)
    };
    for admitted in [scratch.pool(), &link] {
        let handed = (pool.clone(), Files::Unlinked);
        assert_eq!(
            unheld(admitted),
            Ok(handed),
            "the resolved path is handed on"
        );
    }
    for refused in [held, &alias, &below, held.parent().unwrap(), &absent] {
        let Err(EnvError::Directory(line)) = unheld(refused) else {
            panic!("{} is admitted", refused.display());
        };
        let named = line.starts_with(&format!("{}: ", refused.display()));
        assert!(
            named && line.ends_with("name the mount of the hugepage pool"),
            "{line}"
        );
    }
    std::fs::write(held.join("map_0"), "").unwrap();
    let inside = scratch.lock.held_start(held).unwrap();
    let (nested, _) = placed(&config(&ALLOWED), Some(&inside)).unwrap();
    let (above, files) = (
        nested.parent().and_then(Path::parent),
        std::fs::read_dir(&nested).unwrap(),
    );
    assert_eq!(
        (above, files.count()),
        (Some(held), 0),
        "a held start in a held directory gets an empty one two levels below"
    );
}

/// Rejects an initialization that hands the native steps the directory its configuration names where the start holds nothing: every such entry reaches the steps through this one function.
#[test]
fn a_start_that_holds_nothing_reaches_no_step_in_a_held_start_s_directory_and_is_handed_the_resolved_pool()
 {
    let scratch = crate::bind::ScratchStart::new("env-entries");
    let link = scratch.pool().join("link");
    std::os::unix::fs::symlink(scratch.pool(), &link).unwrap();
    let at = |directory| EnvConfig {
        hugepage_dir: directory,
        ..config(&ALLOWED)
    };
    let latch = Arc::new(AtomicBool::new(false));
    let mut script = Script::healthy(CORE);
    let refused = attempt(&at(scratch.held.path()), &latch, &mut script);
    assert!(
        matches!(refused.result, Err(EnvError::Directory(_))),
        "{refused:?}"
    );
    assert!(refused.steps.is_empty() && !refused.latched, "{refused:?}");
    let admitted = attempt(&at(&link), &latch, &mut script);
    let pool = scratch.pool().canonicalize().unwrap();
    assert_eq!(admitted.result, Ok(()));
    assert_eq!(
        admitted.options.map(|options| options.hugedir),
        pool.to_str().map(str::to_owned),
        "the steps are handed the resolved path"
    );
}

/// DPDK's own lines on a host whose pool holds fewer free pages than the library asks: it ends ahead of its bus.
const NO_PAGES: &str = "EAL: Detected CPU lcores: 32\n\
                        EAL: No free 2048 kB hugepages reported on node 0\n\
                        EAL: FATAL: Cannot get hugepage information.\n\
                        EAL: Cannot get hugepage information.\n";

#[test]
fn an_initialization_that_failed_ahead_of_the_bus_probed_no_device_and_gives_the_library_s_words() {
    let started = |log, unpinned| {
        let mut script = Script::healthy(CORE);
        script.init = -libc::EACCES;
        script.log = log;
        script.unpinned = unpinned;
        let ended = Environment::initialize_with(&config(&ALLOWED), &mut script, None, None);
        ended.map(|_| ()).expect_err("the initialization failed")
    };
    let refused = started(NO_PAGES, None);
    assert!(!refused.probed(), "{refused:?}");
    let words = format!("{refused:?}");
    let named = "EAL: No free 2048 kB hugepages reported on node 0 | EAL: FATAL: Cannot get hugepage information.";
    assert!(words.contains(named) && words.contains("-13"), "{words}");

    let page = PinError {
        step: PinStep::Page,
        code: libc::ENOMEM,
    };
    let called = "PCI_BUS: Probe PCI driver: net_ena (1d0f:ec20) device: 0000:1f:00.0 (socket 0)\n";
    for (log, unpinned) in [("", None), (called, None), (NO_PAGES, Some(page))] {
        let refused = started(log, unpinned);
        assert!(refused.probed(), "{refused:?} behind {log:?}");
    }
}

#[cfg(all(debug_assertions, not(loom)))]
const HELD_PAGES: &str = "native::env::init_tests::a_page_the_timers_initialization_maps_is_held_with_every_allocation_refused";

/// A page the EAL maps behind the initialization's return is held with nothing asked of the allocator. The initialization's bus probe has turned the network function's bus mastering on, and the timers' initialization, which the environment's stage runs behind it, asks the EAL's heap for memory, which maps pages where its free memory does not hold the request; the EAL calls the page hold for each page it maps and the release for each it gives up. An allocation that fails in either would end the process with the function in reach of memory. In a child process of the case's own, the process's page hold is installed over a ring that records nothing and refuses its fortieth pin, and a start runs over the scripted steps. In its timers' step, with every allocation of the process refused, the step calls the hold for 64 pages, as the EAL does for the pages it maps, and the release for one of them. The hold takes every page but the fortieth, which the ring refused, the thread makes no allocation call across the 65 calls, and the start comes up. Behind it the table covers the pages it took and not the released one or the refused one, and the pin names the refusal of a page.
///
/// The case rejects a table that keeps its pieces in a map whose nodes it asks the allocator for as they are pinned, and a list of the pieces or of the freed slots that grows where a page is held, given up or released: each meets the refusal and ends the child.
#[cfg(all(debug_assertions, not(loom)))]
#[test]
fn a_page_the_timers_initialization_maps_is_held_with_every_allocation_refused() {
    use std::ffi::c_void;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU64, AtomicUsize};

    use super::super::pin::{self, Hold, Release, Ring};
    use crate::instrument::{allocations, refuse_every};

    /// A ring that takes each pin but the one it refuses, counted from 1, and records nothing.
    struct Plain {
        pins: usize,
        refuse: usize,
    }

    impl Ring for Plain {
        fn pin(&mut self, _: u32, _: usize, _: usize) -> Result<(), i32> {
            self.pins += 1;
            match self.pins == self.refuse {
                true => Err(libc::ENOMEM),
                false => Ok(()),
            }
        }

        fn unpin(&mut self, _: u32) -> Result<(), i32> {
            Ok(())
        }
    }

    const PAGE: usize = 2 << 20;
    /// The address of the case's page `index`: no mapping of the child stands there, and the hold reads no byte of the range it is given.
    fn page(index: usize) -> usize {
        (1 << 44) + index * PAGE
    }
    crate::exact_child::run(HELD_PAGES, std::time::Duration::from_secs(60), || {
        harness_waits();
        let hooks: Arc<Mutex<Option<(Hold, Release)>>> = Arc::default();
        let given = Arc::clone(&hooks);
        let ring = || {
            let ring = Plain {
                pins: 0,
                refuse: 40,
            };
            Ok(Box::new(ring) as Box<dyn Ring + Send>)
        };
        let installed = pin::install_with(ring, move |hold, release| {
            *given.lock().unwrap() = hold.zip(release);
            0
        });
        assert_eq!(
            installed,
            Ok(true),
            "the premise: the page hold is installed"
        );
        let (hold, release) = hooks.lock().unwrap().expect("the library keeps the hold");
        // What the timers' step read: the pages the hold took, one bit a page, and the thread's allocation calls across the holds and the release.
        let read = Arc::new((AtomicU64::new(0), AtomicUsize::new(usize::MAX)));
        let told = Arc::clone(&read);
        let mut script = Script::healthy(CORE);
        script.steps.reserve(8);
        script.hook = Some(Box::new(move |step| {
            if step != Step::Timers {
                return;
            }
            refuse_every(true);
            let calls = allocations();
            let mut taken = 0u64;
            for index in 0..64 {
                // SAFETY: the hold is the pin module's, which reads no byte of the range it is given.
                if unsafe { hold(page(index) as *mut c_void, PAGE) } == 0 {
                    taken |= 1 << index;
                }
            }
            // SAFETY: as for the hold.
            unsafe { release(page(7) as *mut c_void, PAGE) };
            let calls = allocations() - calls;
            refuse_every(false);
            told.0.store(taken, Ordering::SeqCst);
            told.1.store(calls, Ordering::SeqCst);
        }));
        let started = Environment::initialize_with(&config(&ALLOWED), &mut script, None, None);
        assert!(started.is_ok(), "the start comes up: {:?}", started.err());
        // Every page but the fortieth, which the ring refused.
        let all_but_the_fortieth = !(1u64 << 39);
        assert_eq!(read.0.load(Ordering::SeqCst), all_but_the_fortieth);
        assert_eq!(
            read.1.load(Ordering::SeqCst),
            0,
            "the allocation calls across the holds and the release"
        );
        assert!(pin::covers(page(0), PAGE) && pin::covers(page(63), PAGE));
        assert!(!pin::covers(page(7), PAGE), "the released page is out");
        assert!(!pin::covers(page(39), PAGE), "the refused page is out");
        let refused = PinError {
            step: PinStep::Page,
            code: libc::ENOMEM,
        };
        assert_eq!(pin::refused(), Some(refused), "the refused page is named");
        pin::end();
    });
}
