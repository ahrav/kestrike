//! [`Job::lies_in`] checks address bounds. The caller of [`pass`] must keep the backing storage for both pointers live and readable throughout the call.

use std::ops::Range;
use std::ptr::NonNull;

use crate::net::auth::{BodyChecked, BodyKeys};
use crate::net::datagram::{HEADER_LEN, PeerId};
use crate::storage::NicHold;

/// # Safety
///
/// `bytes` returns the same range on every call, and that range stays readable while the value lives.
pub unsafe trait Held {
    fn bytes(&self) -> &[u8];
}

// SAFETY: `NicHold::bytes` exposes the same readable range for the lifetime of the hold.
unsafe impl Held for NicHold<'_> {
    fn bytes(&self) -> &[u8] {
        NicHold::bytes(self)
    }
}

pub struct Job<P> {
    pub place: P,
    pub peer: PeerId,
    pub key_epoch: u32,
    pub endpoint: u32,
    header: NonNull<[u8; HEADER_LEN]>,
    body: NonNull<u8>,
    body_len: usize,
}

// SAFETY: Only `frame` dereferences the pointers, and its caller must keep their backing storage live and readable. `P: Send` permits transferring `place` across threads.
unsafe impl<P: Send> Send for Job<P> {}

impl<P> Job<P> {
    /// `new` returns `None` unless `header` and `body` are ranges of `hold.bytes()` and `header` spans [`HEADER_LEN`] bytes.
    pub fn new<H: Held>(
        place: P,
        peer: PeerId,
        key_epoch: u32,
        endpoint: u32,
        hold: &H,
        header: Range<usize>,
        body: Range<usize>,
    ) -> Option<Self> {
        let bytes = hold.bytes();
        let header: &[u8; HEADER_LEN] = bytes.get(header)?.try_into().ok()?;
        let body = bytes.get(body)?;
        Some(Self {
            place,
            peer,
            key_epoch,
            endpoint,
            header: NonNull::from(header),
            body: NonNull::from(body).cast(),
            body_len: body.len(),
        })
    }

    pub fn body_len(&self) -> usize {
        self.body_len
    }

    pub(super) fn lies_in(&self, bytes: &[u8]) -> bool {
        let held = bytes.as_ptr_range();
        let inside = |start: *const u8, len: usize| {
            held.start <= start && start.wrapping_add(len) <= held.end
        };
        inside(self.header.as_ptr().cast(), HEADER_LEN) && inside(self.body.as_ptr(), self.body_len)
    }

    /// # Safety
    ///
    /// The caller must keep the storage from which [`Job::new`] derived both pointers live and readable for the lifetime of the returned borrows.
    unsafe fn frame(&self) -> (&[u8; HEADER_LEN], &[u8]) {
        // SAFETY: the caller keeps both ranges live and readable, and `new` recorded these pointers with these lengths.
        unsafe {
            let body = std::slice::from_raw_parts(self.body.as_ptr(), self.body_len);
            (self.header.as_ref(), body)
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Verdict<P> {
    pub place: P,
    pub passed: bool,
    pub checksum: u32,
    pub key_epoch: u32,
    checked: BodyChecked,
}

impl<P> Verdict<P> {
    pub(in crate::net) fn checked(&self) -> &BodyChecked {
        &self.checked
    }
}

pub struct Refused<H, P> {
    pub hold: H,
    pub job: Job<P>,
}

/// # Safety
///
/// The caller must keep the storage from which [`Job::new`] derived `job`'s pointers live and readable for the call.
pub(super) unsafe fn pass<P: Copy>(keys: &BodyKeys, job: &Job<P>) -> Verdict<P> {
    // SAFETY: the caller's contract is `frame`'s.
    let (header, body) = unsafe { job.frame() };
    let checked = keys.check((job.peer, job.key_epoch), job.endpoint, header, body);
    Verdict {
        place: job.place,
        passed: checked.passed(),
        checksum: checked.checksum(),
        key_epoch: checked.key_epoch(),
        checked,
    }
}
