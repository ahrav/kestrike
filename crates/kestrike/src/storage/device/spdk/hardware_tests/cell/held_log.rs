use std::io::Write;

use spdk_sys as sys;

pub(crate) struct HeldLog(());

impl HeldLog {
    pub(crate) fn begin() -> Self {
        // SAFETY: the call touches the shim's own state alone.
        unsafe { sys::spdk_sys_log_hold() };
        Self(())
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
    }
}
