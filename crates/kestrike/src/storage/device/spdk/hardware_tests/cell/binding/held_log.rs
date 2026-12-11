use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use spdk_sys as sys;

use crate::native::Environment;

static LIVE: AtomicBool = AtomicBool::new(false);

/// `INSTALLED` records whether a hold has installed the shim's process-wide log callback.
static INSTALLED: AtomicBool = AtomicBool::new(false);

pub(crate) struct HeldLog(());

impl HeldLog {
    /// `begin` returns `None` while another `HeldLog` of the process is live or draining. It also returns `None` for a hold that would install the callback while the environment's latch is set.
    ///
    /// # Safety
    ///
    /// During the call that installs the callback, the caller must keep other threads from logging through SPDK and from initializing the environment.
    pub(crate) unsafe fn begin() -> Option<Self> {
        // SAFETY: `initialize` sets the latch before its first native step. During callback installation, the caller excludes concurrent SPDK logging and environment initialization.
        unsafe { Self::begin_at(Environment::latched()) }
    }

    /// # Safety
    ///
    /// The contract of `begin` holds, and `latched` is false only while no thread of an SPDK environment runs.
    pub(crate) unsafe fn begin_at(latched: bool) -> Option<Self> {
        if LIVE.swap(true, Ordering::AcqRel) {
            return None;
        }
        if latched && !INSTALLED.load(Ordering::Acquire) {
            LIVE.store(false, Ordering::Release);
            return None;
        }
        // SAFETY: On the installing call, the caller keeps other threads from logging through SPDK until `begin_at` returns.
        unsafe { sys::spdk_sys_log_hold() };
        INSTALLED.store(true, Ordering::Release);
        Some(Self(()))
    }
}

impl Drop for HeldLog {
    fn drop(&mut self) {
        // SAFETY: the call touches the shim's own state alone.
        unsafe { sys::spdk_sys_log_release() };
        let mut err = std::io::stderr().lock();
        let (mut part, mut refused) = ([0u8; 4096], 0u64);
        loop {
            let mut counted = 0;
            // SAFETY: `part` is writable for its length and `counted` for one count.
            let taken = unsafe {
                sys::spdk_sys_log_take(part.as_mut_ptr().cast(), part.len(), &raw mut counted)
            };
            refused = refused.saturating_add(counted);
            let _ = err.write_all(&part[..taken]);
            // A short take emptied the buffer.
            if taken < part.len() {
                break;
            }
        }
        if refused > 0 {
            let _ = writeln!(err, "cell: SPDK's log buffer refused {refused} lines");
        }
        let _ = err.flush();
        LIVE.store(false, Ordering::Release);
    }
}
