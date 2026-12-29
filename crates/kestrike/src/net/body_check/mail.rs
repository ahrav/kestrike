//! A one-value mailbox: `post` replaces the waiting value and `collect` takes it.
//!
//! Invariant: the mailbox's pointer is null or the one owner of a `Box<T>` that `post` leaked into it. Each swap moves that ownership whole, to the pointer or out of it.

use std::marker::PhantomData;
use std::sync::atomic::Ordering;

use super::runtime::{Mail, Runtime};

pub struct Mailbox<T, R: Runtime> {
    waiting: R::Mail<T>,
    owns: PhantomData<Box<T>>,
}

// SAFETY: Each swap transfers exclusive ownership of a `Box<T>`, so `T: Send` suffices for cross-thread access.
unsafe impl<T: Send, R: Runtime> Send for Mailbox<T, R> {}
// SAFETY: as for `Send`.
unsafe impl<T: Send, R: Runtime> Sync for Mailbox<T, R> {}

impl<T, R: Runtime> Default for Mailbox<T, R> {
    fn default() -> Self {
        Self {
            waiting: R::Mail::null(),
            owns: PhantomData,
        }
    }
}

impl<T, R: Runtime> Mailbox<T, R> {
    /// `post` returns the box occupying the slot at the swap, or `None` if the slot was empty.
    pub fn post(&self, value: Box<T>) -> Option<Box<T>> {
        let replaced = self.waiting.swap(Box::into_raw(value), Ordering::AcqRel);
        Self::owned(replaced)
    }

    pub fn collect(&self) -> Option<Box<T>> {
        if self.waiting.load(Ordering::Acquire).is_null() {
            return None;
        }
        Self::owned(self.waiting.swap(std::ptr::null_mut(), Ordering::AcqRel))
    }

    fn owned(pointer: *mut T) -> Option<Box<T>> {
        // SAFETY: `post` obtained each non-null `pointer` from `Box::into_raw`. The swap transfers sole ownership of that box to the caller.
        (!pointer.is_null()).then(|| unsafe { Box::from_raw(pointer) })
    }
}

impl<T, R: Runtime> Drop for Mailbox<T, R> {
    fn drop(&mut self) {
        drop(self.collect());
    }
}
