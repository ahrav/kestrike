use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use spdk_sys as sys;

static LIVE: AtomicBool = AtomicBool::new(false);

pub(crate) struct HeldLog(());

impl HeldLog {
    /// `begin` returns `None` while another `HeldLog` of the process is live or draining.
    ///
    /// # Safety
    ///
    /// The caller must keep other threads from logging through SPDK during the process's first `begin` call.
    pub(crate) unsafe fn begin() -> Option<Self> {
        if LIVE.swap(true, Ordering::AcqRel) {
            return None;
        }
        // SAFETY: On the first call, the caller keeps other threads from logging through SPDK until `begin` returns.
        unsafe { sys::spdk_sys_log_hold() };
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
