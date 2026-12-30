//! A [`Job`] names its frame's header and body by address, in the packet that a hold keeps. [`Job::lies_in`] tells whether a hold keeps that packet. The caller of [`pass`] must keep the packet's header and body live, readable and unwritten throughout the call.

use std::ptr::NonNull;

use crate::net::auth::{BodyChecked, BodyKeys};
use crate::net::datagram::{HEADER_LEN, PeerId};
use crate::storage::NicHold;

/// # Safety
///
/// `bytes` returns the same range on every call, and `ahead` the same pointer for one `lead`. Behind a pointer from `ahead`, the `lead` bytes up to the range and the range itself lie in one allocation and stay readable while the value lives, and the pointer may read them all.
pub unsafe trait Held {
    fn bytes(&self) -> &[u8];

    /// The address `lead` bytes before the range, or `None` where the packet's buffer starts behind it.
    fn ahead(&self, lead: u32) -> Option<NonNull<u8>>;
}

// SAFETY: `NicHold::bytes` exposes the same range for the lifetime of the hold. The range starts at the span's offset in a buffer that the hold keeps off the free stack, and `device_addr` gives a pointer into the pool's whole backing.
unsafe impl Held for NicHold<'_> {
    #[inline]
    fn bytes(&self) -> &[u8] {
        NicHold::bytes(self)
    }

    #[inline]
    fn ahead(&self, lead: u32) -> Option<NonNull<u8>> {
        let (offset, _) = self.span();
        // SAFETY: the buffer holds `offset` bytes before the range, and `lead` is no more.
        (lead <= offset).then(|| unsafe { self.device_addr().sub(lead as usize) })
    }
}

pub struct Job<P> {
    pub place: P,
    pub peer: PeerId,
    pub key_epoch: u32,
    pub endpoint: u32,
    header: NonNull<u8>,
    /// Bytes from the header's first to the body's first, [`HEADER_LEN`] at least.
    lead: u32,
    body_len: u32,
}

// SAFETY: Only `frame` dereferences the pointer, and its caller must keep the packet live and readable. `P: Send` permits transferring `place` across threads.
unsafe impl<P: Send> Send for Job<P> {}

impl<P> Job<P> {
    /// The job of the frame whose body is the range of `hold` and whose header starts `lead` bytes before it. `None` where the packet's buffer holds no whole header there.
    #[inline]
    pub fn new<H: Held>(
        place: P,
        peer: PeerId,
        key_epoch: u32,
        endpoint: u32,
        lead: u32,
        hold: &H,
    ) -> Option<Self> {
        Some(Self {
            place,
            peer,
            key_epoch,
            endpoint,
            header: hold.ahead(lead).filter(|_| lead as usize >= HEADER_LEN)?,
            lead,
            body_len: u32::try_from(hold.bytes().len()).ok()?,
        })
    }

    #[inline]
    pub fn body_len(&self) -> usize {
        self.body_len as usize
    }

    /// Whether `hold` keeps the packet that the job names, with the job's body as its range.
    #[inline]
    pub(super) fn lies_in<H: Held>(&self, hold: &H) -> bool {
        hold.ahead(self.lead) == Some(self.header) && hold.bytes().len() == self.body_len()
    }

    /// # Safety
    ///
    /// The caller must keep the packet of the hold that [`Job::new`] took, and leave its header and body unwritten, for the lifetime of the returned borrows.
    unsafe fn frame(&self) -> (&[u8; HEADER_LEN], &[u8]) {
        // SAFETY: `new` took the pointer from a hold with the header's bytes behind it and the body `lead` bytes on, and the caller keeps both live and unwritten.
        unsafe {
            let body = self.header.add(self.lead as usize);
            (
                self.header.cast().as_ref(),
                std::slice::from_raw_parts(body.as_ptr(), self.body_len()),
            )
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
    #[inline]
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
/// The caller must keep the packet of the hold that [`Job::new`] took for `job`, and leave its header and body unwritten, for the call.
pub(super) unsafe fn pass<P: Copy>(keys: &BodyKeys, job: &Job<P>) -> Verdict<P> {
    // SAFETY: `pass`'s caller keeps the packet and leaves its header and body unwritten through `keys.check`.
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
