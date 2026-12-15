use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use spdk_sys as sys;

use super::super::said::kept;
use crate::native::Environment;

static LIVE: AtomicBool = AtomicBool::new(false);

/// `INSTALLED` records whether a hold has installed the shim's process-wide log callback.
static INSTALLED: AtomicBool = AtomicBool::new(false);

pub(crate) struct HeldLog(());

impl HeldLog {
    /// `begin` returns `None` if the process's live mark is set, `spdk_sys_log_hold` refuses the hold, or the environment's latch is set when the hold would install the callback.
    ///
    /// # Safety
    ///
    /// During callback installation, the caller must have exclusive access to SPDK's log callback and DPDK's log stream. This constraint covers SPDK and DPDK logging, `spdk_log_open`, `spdk_log_open_ext`, `spdk_log_close`, `rte_openlog_stream`, `rte_log_get_stream`, `rte_eal_init`, and `rte_eal_cleanup`.
    pub(crate) unsafe fn begin() -> Option<Self> {
        // SAFETY: `begin`'s caller has the exclusive access that `begin_at` requires during callback installation.
        unsafe { Self::begin_at(Environment::latched()) }
    }

    /// When a hold would install the callback, `begin_at` returns `None` if `latched` is true or the latch becomes set before `Environment::ahead` checks it. Where `spdk_sys_log_hold` refuses the hold, `begin_at` returns `None` and clears the live mark it set.
    ///
    /// # Safety
    ///
    /// During callback installation, the caller must have exclusive access to SPDK's log callback and DPDK's log stream. This constraint covers SPDK and DPDK logging, `spdk_log_open`, `spdk_log_open_ext`, `spdk_log_close`, `rte_openlog_stream`, `rte_log_get_stream`, `rte_eal_init`, and `rte_eal_cleanup`.
    pub(crate) unsafe fn begin_at(latched: bool) -> Option<Self> {
        // SAFETY: The caller has exclusive access to SPDK's log callback and DPDK's log stream while `spdk_sys_log_hold` installs the callback.
        let hold = || unsafe { sys::spdk_sys_log_hold() };
        let ahead = |install: &mut dyn FnMut()| Environment::ahead(install);
        entered((&LIVE, &INSTALLED), latched, ahead, hold).then(|| Self(()))
    }

    pub(crate) fn aside() {
        if LIVE.load(Ordering::Acquire) {
            let drain = || drained(&mut Kept(std::io::stderr().lock()));
            let _ = super::super::tools::threaded(Box::new(drain));
        }
    }
}

fn entered(
    (live, installed): (&AtomicBool, &AtomicBool),
    latched: bool,
    ahead: impl FnOnce(&mut dyn FnMut()) -> bool,
    hold: impl Fn() -> bool,
) -> bool {
    let given = || {
        let answer = hold();
        if !answer {
            live.store(false, Ordering::Release);
        }
        answer
    };
    if !installed.load(Ordering::Acquire) {
        if latched {
            return false;
        }
        let mut won = false;
        let clear = ahead(&mut || {
            won = !live.swap(true, Ordering::AcqRel) && given();
            if won {
                installed.store(true, Ordering::Release);
            }
        });
        if won || clear || !installed.load(Ordering::Acquire) {
            return won;
        }
    }
    !live.swap(true, Ordering::AcqRel) && given()
}

fn drained(err: &mut impl Write) {
    let (mut part, mut refused, mut ended) = ([0u8; 4096], 0u64, true);
    loop {
        let mut counted = 0;
        // SAFETY: `part` is writable for its length and `counted` for one count.
        let taken = unsafe {
            sys::spdk_sys_log_take(part.as_mut_ptr().cast(), part.len(), &raw mut counted)
        };
        refused = refused.saturating_add(counted);
        if let Some(last) = part[..taken].last() {
            ended = *last == b'\n';
        }
        let _ = err.write_all(&part[..taken]);
        // A short take emptied the buffer.
        if taken < part.len() {
            break;
        }
    }
    if refused > 0 {
        if !ended {
            let _ = err.write_all(b"\n");
        }
        let _ = err
            .write_all(format!("cell: the held log's buffer refused {refused} lines\n").as_bytes());
    }
    let _ = err.flush();
}

struct Kept<'a>(std::io::StderrLock<'a>);

impl Write for Kept<'_> {
    fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
        if !kept(format_args!("{}", String::from_utf8_lossy(text))) {
            self.0.write_all(text)?;
        }
        Ok(text.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Drop for HeldLog {
    fn drop(&mut self) {
        // SAFETY: the call touches the shim's own state alone.
        unsafe { sys::spdk_sys_log_release() };
        drained(&mut Kept(std::io::stderr().lock()));
        LIVE.store(false, Ordering::Release);
    }
}

#[cfg(test)]
#[path = "held_log_tests.rs"]
mod tests;
