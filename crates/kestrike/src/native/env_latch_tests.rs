//! The first `Environment::initialize` past the configuration checks latches the process, so
//! every later `initialize` that passes them returns `AlreadyInitialized`, whatever the earlier
//! outcome.
//!
//! The earlier outcome here is a failed pre-init hook, the one failure the public
//! `Environment::initialize` reaches without initializing SPDK and DPDK in the test process.
//! The environment's pre-init hook is `native::mempool::register`, and DPDK's mempool ops table
//! refuses a registration once it is full. The steps call `register` until it is refused, then
//! call `Environment::initialize` with a valid configuration several times: the first attempt
//! returns `PreInit` with the refusal's code, and each later one returns `AlreadyInitialized`.
//!
//! The steps change their process for good: the latch is set, the ops table is full, and each
//! refused registration writes a line to DPDK's log, which every thread of a process shares.
//! So each test runs its body in a fresh child process of the test executable. The steps run
//! once in that child, in order, and the test asserts there on the plain values that run
//! recorded; the process that runs the other tests keeps its latch, its ops table and its log
//! unchanged. These tests exercise the pre-init hook's failure alone; the branches past DPDK's init
//! (a timer failure, a wrong core, a success) need hugepages or a scripted step.

use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use super::env::{EnvConfig, EnvError, Environment};
use super::mempool;

/// More calls of `register` than DPDK's ops table has entries, so the table
/// is full before the calls run out: each successful call adds three ops.
const REGISTER_CALLS: usize = 64;

/// The valid attempts after the first one.
const LATER_ATTEMPTS: usize = 4;

/// The longest a test waits for the child that runs its body.
const CHILD: Duration = Duration::from_secs(120);

/// What the one run of the steps saw.
struct Seen {
    /// The calls of `register` that succeeded before the refused one.
    registered: usize,
    /// The code of the first refused `register`, if any call was refused.
    refusal: Option<i32>,
    /// The result of `register` called again after the refusal.
    still_refused: Result<(), i32>,
    /// The error of a refused configuration before any valid attempt.
    config_before: Option<EnvError>,
    /// The error of the first valid attempt; `None` when it initialized.
    first: Option<EnvError>,
    /// The error of each later valid attempt, in order.
    later: Vec<Option<EnvError>>,
    /// The error of a refused configuration after the valid attempts.
    config_after: Option<EnvError>,
    /// The result of `register` called after every attempt.
    refused_at_end: Result<(), i32>,
}

/// One attempt with a valid configuration: core 0, a hugepage directory
/// path that is valid UTF-8 without a NUL byte, and no allowed device.
fn valid_attempt() -> Option<EnvError> {
    let config = EnvConfig {
        core: 0,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &[],
    };
    Environment::initialize(&config).err()
}

pub(crate) fn refused_pre_init() -> Option<EnvError> {
    let full = (0..REGISTER_CALLS).any(|_| mempool::register().is_err());
    full.then(valid_attempt).flatten()
}

#[unit_fixture]
/// One attempt with a configuration the checks refuse: a core beyond every
/// core DPDK knows.
fn refused_configuration() -> Option<EnvError> {
    let config = EnvConfig {
        core: u32::MAX,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &[],
    };
    Environment::initialize(&config).err()
}

#[unit_fixture]
/// Runs the steps once for the process and returns what they saw. Each test calls it only
/// inside its child.
fn seen() -> &'static Seen {
    static SEEN: OnceLock<Seen> = OnceLock::new();
    SEEN.get_or_init(|| {
        let mut registered = 0;
        let mut refusal = None;
        for _ in 0..REGISTER_CALLS {
            match mempool::register() {
                Ok(()) => registered += 1,
                Err(code) => {
                    refusal = Some(code);
                    break;
                }
            }
        }
        let still_refused = mempool::register();
        let config_before = refused_configuration();
        let first = valid_attempt();
        let later = (0..LATER_ATTEMPTS).map(|_| valid_attempt()).collect();
        let config_after = refused_configuration();
        let refused_at_end = mempool::register();
        Seen {
            registered,
            refusal,
            still_refused,
            config_before,
            first,
            later,
            config_after,
            refused_at_end,
        }
    })
}

#[unit_fixture]
/// The refusal's code, with the premise that the pre-init hook was made to
/// fail and keeps failing: a `register` was refused before the calls ran
/// out, and `register` is refused with the same code after it and after
/// every attempt.
fn refusal_code(seen: &Seen) -> i32 {
    let code = seen.refusal.unwrap_or_else(|| {
        panic!(
            "premise: no register() was refused in {REGISTER_CALLS} calls ({} succeeded)",
            seen.registered
        )
    });
    assert_eq!(
        seen.still_refused,
        Err(code),
        "premise: register() keeps its refusal once the ops table is full"
    );
    assert_eq!(
        seen.refused_at_end,
        Err(code),
        "premise: register() is still refused after every attempt"
    );
    code
}

/// The fault is in place: DPDK's ops table refuses a registration as full,
/// and a refused configuration returns `Config` before any valid attempt.
#[test]
fn the_pre_init_hook_is_refused_once_the_ops_table_is_full() {
    crate::exact_child::run(
        "native::env_latch_tests::the_pre_init_hook_is_refused_once_the_ops_table_is_full",
        CHILD,
        || {
            let seen = seen();
            let code = refusal_code(seen);
            assert_eq!(
                code,
                libc::ENOSPC,
                "the refusal is not the full ops table's"
            );
            assert_eq!(
                seen.config_before,
                Some(EnvError::Config),
                "a refused configuration did not return Config before the first valid attempt"
            );
        },
    );
}

/// The first valid attempt runs the failing hook and returns `PreInit` with
/// the refusal's code.
#[test]
fn the_first_valid_initialize_returns_pre_init_with_the_refusal_code() {
    crate::exact_child::run(
        "native::env_latch_tests::the_first_valid_initialize_returns_pre_init_with_the_refusal_code",
        CHILD,
        || {
            let seen = seen();
            let code = refusal_code(seen);
            assert_eq!(
                seen.first,
                Some(EnvError::PreInit(code)),
                "the first valid initialize after the hook was made to fail"
            );
        },
    );
}

/// The failed attempt latched the process: the second valid attempt and
/// every later one returns `AlreadyInitialized`, though the hook would
/// still fail if it ran.
#[test]
fn every_later_valid_initialize_returns_already_initialized() {
    crate::exact_child::run(
        "native::env_latch_tests::every_later_valid_initialize_returns_already_initialized",
        CHILD,
        || {
            let seen = seen();
            let code = refusal_code(seen);
            assert_eq!(
                seen.first,
                Some(EnvError::PreInit(code)),
                "premise: the first valid initialize failed at the pre-init hook"
            );
            assert_eq!(seen.later.len(), LATER_ATTEMPTS);
            assert_eq!(
                seen.later,
                vec![Some(EnvError::AlreadyInitialized); LATER_ATTEMPTS],
                "a valid initialize after the failed one did not return AlreadyInitialized"
            );
        },
    );
}

/// The latch refuses only attempts that pass the configuration checks: in
/// the latched process a refused configuration still returns `Config`.
#[test]
fn a_refused_configuration_still_returns_config_in_the_latched_process() {
    crate::exact_child::run(
        "native::env_latch_tests::a_refused_configuration_still_returns_config_in_the_latched_process",
        CHILD,
        || {
            let seen = seen();
            assert_eq!(
                seen.later.first(),
                Some(&Some(EnvError::AlreadyInitialized)),
                "premise: the process is latched"
            );
            assert_eq!(
                seen.config_after,
                Some(EnvError::Config),
                "a refused configuration in the latched process"
            );
        },
    );
}
