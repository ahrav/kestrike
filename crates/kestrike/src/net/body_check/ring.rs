//! A bounded ring from one [`Producer`] to one [`Consumer`].
//!
//! Invariants:
//!
//! - Each ring has a unique `Producer` and a unique `Consumer`. `push` and `pop` require exclusive access to their respective ends, so at most one push and one pop can run concurrently.
//! - `push` writes a slot and then stores `tail` with `Release`; `pop` loads `tail` with `Acquire` before it reads a slot. `pop` stores `head` with `Release` after it moved a value out, and `push` loads `head` with `Acquire` before it writes that slot again.
//! - `tail - head` lies in `0..=slots` in wrapping 32-bit arithmetic, and `slots` is a power of two.
//! - `ring` allocates the slots once. `push` and `pop` allocate nothing and return without waiting.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::runtime::{Runtime, Slot, Word};

#[repr(align(128))]
pub(super) struct Padded<T>(pub(super) T);

pub(super) struct Shared<T, R: Runtime> {
    pub(super) head: Padded<R::Word>,
    pub(super) tail: Padded<R::Word>,
    pub(super) slots: Box<[R::Slot<T>]>,
}

// SAFETY: the one `Producer` and the one `Consumer` of a ring reach a slot through `push` and `pop` alone, whose `tail` and `head` stores order every write of a slot before its read and every read before the next write.
unsafe impl<T: Send, R: Runtime> Send for Shared<T, R> {}
// SAFETY: as for `Send`.
unsafe impl<T: Send, R: Runtime> Sync for Shared<T, R> {}

impl<T, R: Runtime> Drop for Shared<T, R> {
    fn drop(&mut self) {
        let tail = self.tail.0.load(Ordering::Relaxed);
        let mut head = self.head.0.load(Ordering::Relaxed);
        while head != tail {
            // SAFETY: `&mut self` grants exclusive access. The wrapping sequence from `head` up to but excluding `tail` visits each remaining initialized slot exactly once.
            drop(unsafe { self.slots[self.index(head)].take() });
            head = head.wrapping_add(1);
        }
    }
}

impl<T, R: Runtime> Shared<T, R> {
    #[inline(always)]
    pub(super) fn index(&self, at: u32) -> usize {
        at as usize & (self.slots.len() - 1)
    }
}

pub struct Producer<T, R: Runtime> {
    pub(super) shared: Arc<Shared<T, R>>,
    pub(super) tail: u32,
    pub(super) head: u32,
}

pub struct Consumer<T, R: Runtime> {
    pub(super) shared: Arc<Shared<T, R>>,
    pub(super) head: u32,
    pub(super) tail: u32,
}

/// `ring` uses the smallest power of two at least `capacity`, with a minimum of one slot. It returns `None` if `capacity > 2^31`.
pub fn ring<T, R: Runtime>(capacity: u32) -> Option<(Producer<T, R>, Consumer<T, R>)> {
    let slots = capacity.max(1).checked_next_power_of_two()?;
    let shared = Arc::new(Shared {
        head: Padded(R::Word::new(0)),
        tail: Padded(R::Word::new(0)),
        slots: (0..slots).map(|_| R::Slot::empty()).collect(),
    });
    let producer = Producer {
        shared: Arc::clone(&shared),
        tail: 0,
        head: 0,
    };
    let consumer = Consumer {
        shared,
        head: 0,
        tail: 0,
    };
    Some((producer, consumer))
}

impl<T, R: Runtime> Producer<T, R> {
    pub fn slots(&self) -> u32 {
        self.shared.slots.len() as u32
    }

    /// # Errors
    ///
    /// `push` returns `value` when every slot holds a value that `pop` has yet to move out.
    #[inline]
    pub fn push(&mut self, value: T) -> Result<(), T> {
        let slots = self.slots();
        if self.tail.wrapping_sub(self.head) == slots {
            self.head = self.shared.head.0.load(Ordering::Acquire);
            if self.tail.wrapping_sub(self.head) == slots {
                return Err(value);
            }
        }
        let slot = &self.shared.slots[self.shared.index(self.tail)];
        // SAFETY: `tail - head < slots` identifies an empty slot. On first use the slot starts empty; on reuse the acquired `head` orders the previous read before this write. The `Release` store to `tail` publishes the value to the consumer.
        unsafe { slot.write(value) };
        self.tail = self.tail.wrapping_add(1);
        self.shared.tail.0.store(self.tail, Ordering::Release);
        Ok(())
    }
}

impl<T, R: Runtime> Consumer<T, R> {
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.head == self.tail {
            self.tail = self.shared.tail.0.load(Ordering::Acquire);
            if self.head == self.tail {
                return None;
            }
        }
        let slot = &self.shared.slots[self.shared.index(self.head)];
        // SAFETY: `head != tail` identifies a slot that holds a value. The acquired `tail` orders the producer's write of the slot before this read. The `Release` store to `head` returns the slot to the producer.
        let value = unsafe { slot.take() };
        self.head = self.head.wrapping_add(1);
        self.shared.head.0.store(self.head, Ordering::Release);
        Some(value)
    }
}
