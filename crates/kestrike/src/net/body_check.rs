//! `BodyChecker` retains each accepted `NicHold` until `take` releases it and returns the corresponding `Verdict` in push order.

use std::collections::VecDeque;
use std::ops::Range;

use crate::storage::NicHold;

use super::auth::KeyRing;
use super::datagram::PeerId;

pub(super) struct Job<P> {
    pub(super) place: P,
}

impl<P> Job<P> {
    pub(super) fn new(
        place: P,
        _peer: PeerId,
        _key_epoch: u32,
        _endpoint: u32,
        hold: &NicHold<'_>,
        header: Range<usize>,
        body: Range<usize>,
    ) -> Option<Self> {
        let len = hold.bytes().len();
        let inside = header.start <= header.end && header.end <= body.start && body.end <= len;
        inside.then_some(Self { place })
    }
}

pub(super) struct Verdict<P> {
    pub(super) place: P,
}

pub(super) struct Refused<'a, P> {
    pub(super) hold: NicHold<'a>,
    pub(super) job: Job<P>,
}

pub(super) struct BodyChecker<'a, P> {
    capacity: usize,
    out: VecDeque<(NicHold<'a>, Job<P>)>,
}

impl<'a, P: Copy + Send + 'static> BodyChecker<'a, P> {
    pub(super) fn start(
        capacity: u32,
        cpu: Option<usize>,
        _ring: &KeyRing,
    ) -> std::io::Result<Self> {
        if cpu.is_some() {
            return Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        }
        let capacity = capacity as usize;
        Ok(Self {
            capacity,
            out: VecDeque::with_capacity(capacity),
        })
    }

    pub(super) fn rekey(&mut self, _ring: &KeyRing) {}

    pub(super) fn push(&mut self, hold: NicHold<'a>, job: Job<P>) -> Result<(), Refused<'a, P>> {
        if self.out.len() == self.capacity {
            return Err(Refused { hold, job });
        }
        self.out.push_back((hold, job));
        Ok(())
    }

    pub(super) fn take(&mut self) -> Option<Verdict<P>> {
        let (_hold, job) = self.out.pop_front()?;
        Some(Verdict { place: job.place })
    }

    pub(super) fn out(&self) -> u32 {
        self.out.len() as u32
    }

    pub(super) fn failed(&self) -> bool {
        false
    }

    pub(super) fn end(mut self) -> Vec<Verdict<P>> {
        std::iter::from_fn(|| self.take()).collect()
    }
}
