//! [`Std`] preserves the memory orderings that code generic over [`Runtime`] specifies for [`Word`] loads and stores and [`Mail`] loads and swaps.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

pub trait Runtime: 'static {
    type Word: Word;
    type Slot<T>: Slot<T>;
    type Mail<T>: Mail<T>;

    fn idle();
}

pub trait Word: Send + Sync {
    fn new(value: u32) -> Self;
    fn load(&self, order: Ordering) -> u32;
    fn store(&self, value: u32, order: Ordering);
}

pub trait Slot<T> {
    fn empty() -> Self;

    /// # Safety
    ///
    /// The slot holds no value, and no other access to the slot overlaps the call.
    unsafe fn write(&self, value: T);

    /// # Safety
    ///
    /// A completed [`write`](Self::write) put a value in the slot that no earlier `take` moved out, and no other access to the slot overlaps the call.
    unsafe fn take(&self) -> T;
}

pub trait Mail<T>: Send + Sync {
    fn null() -> Self;
    fn load(&self, order: Ordering) -> *mut T;
    fn swap(&self, pointer: *mut T, order: Ordering) -> *mut T;
}

#[derive(Debug, Clone, Copy)]
pub struct Std;

impl Runtime for Std {
    type Word = AtomicU32;
    type Slot<T> = UnsafeCell<MaybeUninit<T>>;
    type Mail<T> = AtomicPtr<T>;

    #[inline(always)]
    fn idle() {
        std::hint::spin_loop();
    }
}

impl Word for AtomicU32 {
    #[inline(always)]
    fn new(value: u32) -> Self {
        Self::new(value)
    }

    #[inline(always)]
    fn load(&self, order: Ordering) -> u32 {
        Self::load(self, order)
    }

    #[inline(always)]
    fn store(&self, value: u32, order: Ordering) {
        Self::store(self, value, order);
    }
}

impl<T> Slot<T> for UnsafeCell<MaybeUninit<T>> {
    #[inline(always)]
    fn empty() -> Self {
        Self::new(MaybeUninit::uninit())
    }

    #[inline(always)]
    unsafe fn write(&self, value: T) {
        // SAFETY: the caller's contract gives this call the slot's only access.
        unsafe { (*self.get()).write(value) };
    }

    #[inline(always)]
    unsafe fn take(&self) -> T {
        // SAFETY: the caller's contract gives this call the slot's only access to an initialized value, which this read moves out.
        unsafe { (*self.get()).assume_init_read() }
    }
}

impl<T> Mail<T> for AtomicPtr<T> {
    #[inline(always)]
    fn null() -> Self {
        Self::new(std::ptr::null_mut())
    }

    #[inline(always)]
    fn load(&self, order: Ordering) -> *mut T {
        Self::load(self, order)
    }

    #[inline(always)]
    fn swap(&self, pointer: *mut T, order: Ordering) -> *mut T {
        Self::swap(self, pointer, order)
    }
}
