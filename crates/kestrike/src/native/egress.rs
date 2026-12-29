//! A port's count of outbound packets past the host's bandwidth allowance, read on a thread that may wait for the device and asked for by the thread that polls the port.
//!
//! The ENA driver holds the thread that reads the count until the device answers one command on its admin queue. [`Burst::read_apart`](super::burst::Burst::read_apart) splits the ask from the read: the burst keeps [`Asks`] on the polling thread, and the caller runs [`EgressReader::answer`] on another thread of the process.
//!
//! Invariants owned by this module:
//!
//! - ONE-RIGHT: one boxed value is the right to read the port's count, and whoever holds the box alone reads. It stands with the burst, in the mailbox of the asks, with the reader inside one [`EgressReader::answer`], or in the mailbox of the answers. So one read at most is asked or under way.
//! - NEVER-WAITS: [`Asks::take`] moves the box by atomic swaps and wakes the reader where it posted an ask. It makes no call of the device's driver and waits for no thread.
//! - HOME-FIRST: [`Asks::recall`] returns with the box in the burst's hands. An ask the reader has not begun comes back unread, and a read under way is waited for. The burst recalls the box ahead of each stop of its port and ahead of handing the port out, and asks for no read before the port runs again. So no read meets a port that is stopping, stopped, restarting or given back.
//! - OWN-LIFE: an answer is given only from the mailbox of the answers, and a box that a recall brought back is posted as a new ask. So no answer of the port ahead of a stop is given behind it.

use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use crate::net::body_check::{Mailbox, Std};
use crate::storage::contain;

/// How long a recall sleeps between two looks for the box while a read is under way.
const LOOK: Duration = Duration::from_micros(50);

/// One port's read of its count, for a thread that may wait for the device. `None` is a read that gave no count.
pub struct EgressRead(Box<dyn FnMut() -> Option<u64> + Send>);

impl EgressRead {
    /// `read` may call the port's driver by the port's ID: it runs only as [`Port::egress_read`](super::burst::Port::egress_read) allows.
    pub fn new(read: impl FnMut() -> Option<u64> + Send + 'static) -> Self {
        Self(Box::new(read))
    }

    /// # Safety
    ///
    /// The port that gave the read is started, and no stop, reset, re-initialization, start or close of it begins before the call returns.
    unsafe fn run(&mut self) -> Option<u64> {
        (self.0)()
    }
}

/// The right to read the port's count (ONE-RIGHT), with the answer of the read last made.
struct Right {
    read: EgressRead,
    count: Option<u64>,
}

#[derive(Default)]
struct Exchange {
    asked: Mailbox<Right, Std>,
    answered: Mailbox<Right, Std>,
}

/// The reader's end, which the thread that may wait holds.
pub struct EgressReader(Arc<Exchange>);

impl EgressReader {
    /// Makes the read that stands asked, waiting for the device as long as its driver does, and returns at once where none stands. A read that unwinds is answered with no count.
    pub fn answer(&self) {
        let Some(mut right) = self.0.asked.collect() else {
            return;
        };
        // SAFETY: the box came out of the asks, where only the burst over the port puts it and only while that port runs, and the burst recalls the box ahead of each stop of the port and ahead of handing it out (HOME-FIRST).
        right.count = contain(|| unsafe { right.read.run() }).ok().flatten();
        // One box exists, and it is here, so the mailbox is empty.
        drop(self.0.answered.post(right));
    }
}

/// The polling thread's end, which the burst over the port holds.
pub(super) struct Asks {
    exchange: Arc<Exchange>,
    /// The box, while neither an ask nor an answer stands.
    home: Option<Box<Right>>,
    /// Wakes the reader's thread without a wait. `false` where the wake found no room, and the next look makes it again.
    wake: Box<dyn Fn() -> bool>,
    woken: bool,
}

impl Asks {
    pub(super) fn new(read: EgressRead, wake: impl Fn() -> bool + 'static) -> (Self, EgressReader) {
        let exchange = Arc::<Exchange>::default();
        let reader = EgressReader(Arc::clone(&exchange));
        let right = Right { read, count: None };
        let asks = Self {
            exchange,
            home: Some(Box::new(right)),
            wake: Box::new(wake),
            woken: false,
        };
        (asks, reader)
    }

    /// Asks for one read and takes its answer: the call that finds nothing asked posts the ask, later calls return `Pending` until the read has ended, and the call behind its end returns what it gave.
    pub(super) fn take(&mut self) -> Poll<Option<u64>> {
        if let Some(right) = self.home.take() {
            drop(self.exchange.asked.post(right));
            self.woken = (self.wake)();
            return Poll::Pending;
        }
        let Some(mut right) = self.exchange.answered.collect() else {
            if !self.woken {
                self.woken = (self.wake)();
            }
            return Poll::Pending;
        };
        let count = right.count.take();
        self.home = Some(right);
        Poll::Ready(count)
    }

    /// Whether an ask, a read under way or an answer stands.
    pub(super) fn out(&self) -> bool {
        self.home.is_none()
    }

    /// Takes the box back (HOME-FIRST). A read under way holds the calling thread until it ends, which the driver's completion timeout bounds, 3 seconds where the device states none. A read that outlives it is a stalled native call, and the calling thread stays with it as with a stalled stop: the box is the only proof that no thread is inside the driver.
    pub(super) fn recall(&mut self) {
        while self.home.is_none() {
            let exchange = &self.exchange;
            self.home = (exchange.asked.collect()).or_else(|| exchange.answered.collect());
            if self.home.is_none() {
                std::thread::sleep(LOOK);
            }
        }
    }
}

impl Drop for Asks {
    fn drop(&mut self) {
        self.recall();
    }
}
