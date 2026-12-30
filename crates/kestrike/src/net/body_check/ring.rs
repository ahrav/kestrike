//! A bounded ring from one [`Producer`] to one [`Consumer`].
//!
//! Invariants:
//!
//! - Each ring has a unique `Producer` and a unique `Consumer`. `write`, `publish` and `pop` require exclusive access to their respective ends, so at most one call of the producer and one `pop` can run concurrently.
//! - `write` puts a value in the slot at the producer's own `tail` and advances that `tail`. `publish` stores the producer's `tail` to the shared `tail` with `Release`, once for every value written since the store before it. `pop` loads the shared `tail` with `Acquire` before it reads a slot. The consumer reads no slot at or past the shared `tail`, and every slot below it was written ahead of the store that covered it.
//! - A written value reaches the consumer at the next `publish`. `write` publishes where it finds the ring full, and the producer's drop publishes, so the ring's drop reaches every written value.
//! - `take` advances the consumer's local `head`. The `Release` store in `release` and the `Acquire` load in `write` order the consumer's read before the producer reuses the slot. `Consumer::drop` calls `release`, so ring cleanup starts at the first untaken position.
//! - `tail - head` lies in `0..=slots` in wrapping 32-bit arithmetic, and `slots` is a power of two.
//! - `ring` allocates the slots once. `write`, `publish` and `pop` allocate nothing and return without waiting.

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

// SAFETY: The `Release` store to `head` in `release` and the `Acquire` load in `write` order the consumer's read before the producer reuses the slot.
unsafe impl<T: Send, R: Runtime> Send for Shared<T, R> {}
// SAFETY: as for `Send`.
unsafe impl<T: Send, R: Runtime> Sync for Shared<T, R> {}

impl<T, R: Runtime> Drop for Shared<T, R> {
    fn drop(&mut self) {
        let tail = self.tail.0.load(Ordering::Relaxed);
        let mut head = self.head.0.load(Ordering::Relaxed);
        while head != tail {
            // SAFETY: `&mut self` grants exclusive access. Producer drop leaves the shared `tail` equal to the producer's final `tail`, so the wrapping range `head..tail` visits each remaining initialized slot exactly once.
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
    /// One past the last slot written.
    pub(super) tail: u32,
    /// The value of the shared `tail`.
    pub(super) published: u32,
    pub(super) head: u32,
}

pub struct Consumer<T, R: Runtime> {
    pub(super) shared: Arc<Shared<T, R>>,
    /// One past the last slot taken.
    pub(super) head: u32,
    /// The value of the shared `head`.
    pub(super) released: u32,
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
        published: 0,
        head: 0,
    };
    let consumer = Consumer {
        shared,
        head: 0,
        released: 0,
        tail: 0,
    };
    Some((producer, consumer))
}

impl<T, R: Runtime> Producer<T, R> {
    pub fn slots(&self) -> u32 {
        self.shared.slots.len() as u32
    }

    /// `write` puts `value` in the next slot, where `pop` reaches it once [`publish`](Self::publish) has run. A full ring ends the burst: `write` publishes before it returns `value`.
    ///
    /// # Errors
    ///
    /// `write` returns `value` when every slot holds a value that `pop` has yet to move out.
    #[inline]
    pub fn write(&mut self, value: T) -> Result<(), T> {
        let slots = self.slots();
        if self.tail.wrapping_sub(self.head) == slots {
            self.head = self.shared.head.0.load(Ordering::Acquire);
            if self.tail.wrapping_sub(self.head) == slots {
                self.publish();
                return Err(value);
            }
        }
        let slot = &self.shared.slots[self.shared.index(self.tail)];
        // SAFETY: The wrapping distance `tail - head < slots` identifies an empty slot. On reuse, the acquired `head` orders the previous read before this write. The consumer can read this value only after `publish` advances the shared `tail` past it in ring order.
        unsafe { slot.write(value) };
        self.tail = self.tail.wrapping_add(1);
        Ok(())
    }

    /// If writes are pending, `publish` makes them all visible to `pop` with one `Release` store to the shared `tail`.
    #[inline]
    pub fn publish(&mut self) {
        if self.published != self.tail {
            self.published = self.tail;
            self.shared.tail.0.store(self.tail, Ordering::Release);
        }
    }
}

impl<T, R: Runtime> Drop for Producer<T, R> {
    fn drop(&mut self) {
        self.publish();
    }
}

impl<T, R: Runtime> Consumer<T, R> {
    /// The producer can write the slot of a taken value again once [`release`](Self::release) has run.
    #[inline]
    pub fn take(&mut self) -> Option<T> {
        if self.head == self.tail {
            self.tail = self.shared.tail.0.load(Ordering::Acquire);
            if self.head == self.tail {
                return None;
            }
        }
        let slot = &self.shared.slots[self.shared.index(self.head)];
        // SAFETY: `head != tail` identifies a slot that holds a value. The acquired `tail` orders the producer's write of the slot before this read. The producer writes the slot again only after `release` stores a `head` past it.
        let value = unsafe { slot.take() };
        self.head = self.head.wrapping_add(1);
        Some(value)
    }

    /// The count of values that `take` returns before it loads the shared `tail` again.
    #[inline]
    pub fn seen(&self) -> u32 {
        self.tail.wrapping_sub(self.head)
    }

    #[cfg(test)]
    pub(super) fn standing(&self) -> u32 {
        let tail = self.shared.tail.0.load(Ordering::Acquire);
        tail.wrapping_sub(self.head)
    }

    /// If takes are pending, `release` returns their slots to the producer with one `Release` store to the shared `head`.
    #[inline]
    pub fn release(&mut self) {
        if self.released != self.head {
            self.released = self.head;
            self.shared.head.0.store(self.head, Ordering::Release);
        }
    }

    /// `pop` releases all pending takes, including the value it takes on success. It also releases pending takes when it returns `None`.
    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        let value = self.take();
        self.release();
        value
    }
}

impl<T, R: Runtime> Drop for Consumer<T, R> {
    fn drop(&mut self) {
        self.release();
    }
}
