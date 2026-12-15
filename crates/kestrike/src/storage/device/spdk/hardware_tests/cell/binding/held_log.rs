//! SPDK log holds share the shim's process-wide log callback.

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use spdk_sys as sys;

use super::super::said::kept;
use crate::native::Environment;

static LIVE: AtomicBool = AtomicBool::new(false);

/// `INSTALLED` records whether a hold has installed the shim's process-wide log callback.
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// `HeldLog::drop` releases the shim's hold before draining. It writes each chunk and any nonzero refused-line count to stderr only if `kept` returns false for that output. While stalled stderr output holds the drain, a further `begin` returns `None`.
pub(crate) struct HeldLog(());

impl HeldLog {
    /// `begin` returns `None` while another `HeldLog` of the process is live or draining. It also returns `None` for a hold that would install the callback while the environment's latch is set.
    ///
    /// # Safety
    ///
    /// During the call that installs the callback, the caller must keep other threads from logging through SPDK.
    pub(crate) unsafe fn begin() -> Option<Self> {
        // SAFETY: During callback installation, the caller excludes concurrent SPDK logging.
        unsafe { Self::begin_at(Environment::latched()) }
    }

    /// When a hold would install the callback, `begin_at` returns `None` if `latched` is true or the latch becomes set before `Environment::ahead` checks it.
    ///
    /// # Safety
    ///
    /// During the call that installs the callback, the caller must exclude concurrent SPDK logging.
    pub(crate) unsafe fn begin_at(latched: bool) -> Option<Self> {
        if LIVE.swap(true, Ordering::AcqRel) {
            return None;
        }
        // SAFETY: On the installing call, the caller keeps other threads from logging through SPDK until `begin_at` returns.
        let hold = || unsafe { sys::spdk_sys_log_hold() };
        let held = match INSTALLED.load(Ordering::Acquire) {
            true => {
                hold();
                true
            }
            false => !latched && Environment::ahead(hold),
        };
        if held {
            INSTALLED.store(true, Ordering::Release);
            return Some(Self(()));
        }
        LIVE.store(false, Ordering::Release);
        None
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
            let text = &part[..taken];
            if !kept(format_args!("{}", String::from_utf8_lossy(text))) {
                let _ = err.write_all(text);
            }
            // A short take emptied the buffer.
            if taken < part.len() {
                break;
            }
        }
        let lost = format_args!("cell: SPDK's log buffer refused {refused} lines\n");
        if refused > 0 && !kept(lost) {
            let _ = err.write_fmt(lost);
        }
        let _ = err.flush();
        LIVE.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests;
