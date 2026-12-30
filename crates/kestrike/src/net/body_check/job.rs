//! A [`Job`] owns a copy of its frame's header and names the frame's body by address. [`Job::lies_in`] checks the body's address bounds. The caller of [`pass`] must keep the body's backing storage live and readable throughout the call.

use std::ptr::NonNull;

use crate::net::auth::{BodyChecked, BodyKeys};
use crate::net::datagram::{HEADER_LEN, PeerId};
use crate::net::frame::{Frame, accepted_put_data};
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
    header: [u8; HEADER_LEN],
    body: NonNull<u8>,
    body_len: usize,
}

// SAFETY: Only `body` dereferences the pointer, and its caller must keep the backing storage live and readable. `P: Send` permits transferring `place` across threads.
unsafe impl<P: Send> Send for Job<P> {}

impl<P> Job<P> {
    pub fn new<H: Held>(
        place: P,
        peer: PeerId,
        key_epoch: u32,
        endpoint: u32,
        header: &[u8; HEADER_LEN],
        hold: &H,
    ) -> Self {
        let body = hold.bytes();
        Self {
            place,
            peer,
            key_epoch,
            endpoint,
            header: *header,
            body: NonNull::from(body).cast(),
            body_len: body.len(),
        }
    }

    pub fn body_len(&self) -> usize {
        self.body_len
    }

    pub(super) fn lies_in(&self, bytes: &[u8]) -> bool {
        let held = bytes.as_ptr_range();
        let start = self.body.as_ptr().cast_const();
        held.start <= start && start.wrapping_add(self.body_len) <= held.end
    }

    /// # Safety
    ///
    /// The caller must keep the storage from which [`Job::new`] derived the body pointer live and readable for the lifetime of the returned borrow.
    unsafe fn body(&self) -> &[u8] {
        // SAFETY: the caller keeps the range live and readable, and `new` recorded this pointer with this length.
        unsafe { std::slice::from_raw_parts(self.body.as_ptr(), self.body_len) }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Verdict<P> {
    pub place: P,
    pub passed: bool,
    pub checksum: u32,
    pub key_epoch: u32,
    checked: BodyChecked,
    header: [u8; HEADER_LEN],
}

impl<P> Verdict<P> {
    pub(in crate::net) fn checked(&self) -> &BodyChecked {
        &self.checked
    }

    /// [`pass`] supplied these header bytes from [`Job::new`] to `keys.check`, even when `passed` is false.
    pub fn header(&self) -> &[u8; HEADER_LEN] {
        &self.header
    }

    /// The frame of [`header`](Self::header) and of `datagram[HEADER_LEN..]`. The owner parsed the datagram ahead of the job, and the checker authenticated this copy of its header, so [`accepted_put_data`] repeats no check of that parse. `None` where `datagram` ends ahead of its body.
    pub fn frame<'v>(&'v self, datagram: &'v [u8]) -> Option<Frame<'v>> {
        accepted_put_data(&self.header, datagram.get(HEADER_LEN..)?)
    }
}

pub struct Refused<H, P> {
    pub hold: H,
    pub job: Job<P>,
}

/// # Safety
///
/// The caller must keep the storage from which [`Job::new`] derived `job`'s body pointer live and readable for the call.
pub(super) unsafe fn pass<P: Copy>(keys: &BodyKeys, job: &Job<P>) -> Verdict<P> {
    // SAFETY: `pass`'s caller keeps the original body storage live and readable through `keys.check`.
    let body = unsafe { job.body() };
    let checked = keys.check((job.peer, job.key_epoch), job.endpoint, &job.header, body);
    Verdict {
        place: job.place,
        passed: checked.passed(),
        checksum: checked.checksum(),
        key_epoch: checked.key_epoch(),
        checked,
        header: job.header,
    }
}
