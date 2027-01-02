//! A round's clock and what a round does behind its survey (ACT-BEHIND-SURVEY in `act`).

use std::io;

use kestrike::failover::zone_loop::ZoneLoop;
use kestrike::failover::zone_loop::plan::Survey;
use kestrike::failover::zone_loop::sources::Elapsed;
use kestrike::storage::store::{Store, WatermarkLog};

use crate::sources::Marks;

/// One round's clock and times: the clock that gave the round's survey its `now_us`, read as microseconds
/// since the loop's origin. Each reading marks the round's progress (`Marks::mark`).
pub struct Round<'a, C> {
    marks: &'a Marks<C>,
    origin: u64,
    /// The survey's `now_us`.
    pub now_us: u64,
    pub tick_us: u64,
}

impl<'a, C> Round<'a, C> {
    pub(crate) fn new(marks: &'a Marks<C>, origin: u64, (now_us, tick_us): (u64, u64)) -> Self {
        Self {
            marks,
            origin,
            now_us,
            tick_us,
        }
    }
}

impl<C: FnMut() -> io::Result<u64>> Elapsed for Round<'_, C> {
    fn elapsed_us(&mut self) -> Option<u64> {
        let now = self.marks.mark().ok()?;
        Some(now.saturating_sub(self.origin))
    }
}

/// What a round does behind its survey (ACT-BEHIND-SURVEY).
pub trait Acts {
    /// Called once a round with the survey the round made, by the loop that made it.
    fn act<S, L, C>(
        &mut self,
        zone_loop: &mut ZoneLoop<S, L>,
        survey: &Survey,
        round: Round<'_, C>,
    ) where
        S: Store,
        L: WatermarkLog,
        C: FnMut() -> io::Result<u64>;

    /// Called once, behind the loop's last round, whatever ended the loop.
    fn ended(&mut self) {}
}

/// The rounds of a service that plans: each carries nothing out.
#[derive(Debug, Clone, Copy, Default)]
pub struct Plans;

impl Acts for Plans {
    fn act<S, L, C>(&mut self, _: &mut ZoneLoop<S, L>, _: &Survey, _: Round<'_, C>)
    where
        S: Store,
        L: WatermarkLog,
        C: FnMut() -> io::Result<u64>,
    {
    }
}
