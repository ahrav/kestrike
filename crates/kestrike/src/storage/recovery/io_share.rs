//! The recovery I/O share: the device bytes one host's recovery may issue per interval, split evenly over the host's
//! owners, and each owner's accounting of its part.
//!
//! HOST-SHARE: a [`HostShare`] names the host's recovery bytes per interval and the number of owners the host runs.
//! Each owner's [`IoShare`] is a bucket: it holds the bytes the owner charged, drains the owner's part,
//! `bytes / owners`, over each interval of the clock, and admits a charge while the bytes it holds stay within its
//! capacity. In any span of `t` ticks an owner therefore charges at most its capacity plus `part * t / interval`
//! bytes. The capacity is the largest bulk charge, the [`RESERVE`] and a slack, and at most the part. Attach bounds a
//! checkpoint run's charge by the bulk room, so an empty bucket admits the charge in full. The slack is
//! the part's drain over `1 / SLACK` of an interval, or over one tick of an interval shorter than `SLACK` ticks, so
//! an owner whose capacity is below its part and whose polls fall at most that far apart charges at the part's rate
//! under demand above it, for charges of at most the largest bulk charge; a checkpoint run's charge can take the slack
//! too. One poll charges at most the capacity, so an owner whose polls fall more than
//! `capacity * interval / part` ticks apart, the time the capacity takes to drain, charges less than its part. While
//! the host runs at most `owners` owners under one `HostShare`, and no owner attaches again within one interval of
//! its previous attach's last charge, the charges all its owners make in any span of one interval sum to at most
//! `bytes` plus the owners' capacities, which is at most `2 * bytes`. Each share starts with an empty bucket at its
//! attach, so an owner that attaches again inside that interval adds up to its capacity. The owner count and the
//! attach cadence are the operator's configuration of the host, which each share takes as given; an owner started
//! beyond the count adds its own part and capacity.
//!
//! SHARE-BEFORE-ISSUE: the share charges a named slot's window and suffix-run reads, and checkpoint-unit writes and
//! read-backs, each its byte length as the volume submits it to the device, and suffix-block writes as the suffix log
//! hands one out for writing. A command the bucket cannot hold stays staged with
//! its buffer and is offered again at a later tick, and a command the device turns away returns its charge, so each
//! charged metadata command the device accepts was charged at the tick it was accepted. The attach's two root probes
//! and its RESET roots, with each failed root write retried up to `metadata_retries` times, so at most
//! `2 + 2 * (1 + metadata_retries)` blocks per attach, run outside it. A charge is for issue: the bucket drains with
//! the clock alone, so a command that stalls, fails or never completes holds its bytes only until they drain, and the
//! bucket is empty one interval after its last charge.
//! During a sealed cold bootstrap or at a sealed warm bootstrap's gate under a label other than `Labeled::Shared`, `Volume::submit` charges the recovery I/O share the submitted byte length for each later piece of a longer slot A, each piece of slot B read at the offset a verified longer slot A names, and each piece of a slot B candidate.
//! The share exempts the read of slot A's first block and the slot B probe at its fixed block address.
//! Behind a refused warm load on a sealed area, the share charges every cold root read, the reads of slot A's first
//! block and of slot B at its fixed block address included.
//! On an atomic area under `Labeled::Unlabeled`, `Labeled::Pending` or `Labeled::Committed`, a cold or warm bootstrap
//! that scans the root area first probes both slots, then reads later area blocks whose starting offsets fall within
//! the root area. The share charges each of those later reads its block length at submission.
//!
//! SUFFIX-RESERVE: bulk charges (reads and checkpoint units) leave [`RESERVE`] bytes of the capacity unspent, which
//! only suffix blocks take, so with a checkpoint or a load taking all the bulk room, a suffix block is refused only
//! while the reserve drains from the suffix block before it, `RESERVE * interval / part` ticks and at most one
//! interval. The reserve is one block whatever the interval and the suffix log's flush period: a log that seals blocks
//! faster than that drains one block per such span, and its queue and age caps refuse appends before acknowledgment.
//! A suffix block may also take bulk room, so sustained suffix demand defers bulk charges and the checkpoints they
//! carry; the delta region then fills and the log refuses appends before acknowledgment. Attach refuses an owner part
//! that holds less than its largest bulk charge plus the reserve, so every charge fits an empty bucket.
//!
//! SHARE-REPORT: beside the bucket the share counts its charges in windows, for the recovery report and the pressure
//! gauge. The first window opens at the first charge offered, and each later one at the first charge offered at least
//! `interval` ticks after the previous window opened, whether the bucket holds or refuses that charge. A window
//! counts as saturated once it refuses a charge, one the bucket could not hold when it was offered. A saturated
//! window reads full until it is `interval` ticks old, whether or not the bucket drained since.
//!
//! HOST-POOL: a [`HostPool`] is one word that the owners of one host share, which lends an owner the part of the host
//! share the others leave idle. The word is the theoretical arrival time of the generic cell rate algorithm's
//! virtual scheduling (ITU-T Recommendation I.371, *Traffic control and congestion control in B-ISDN*): the tick at
//! which the charges the pool counted so far have drained at the host's rate, `bytes` per `interval`, kept in 2^-16
//! ticks. Each charge moves the word past the later of the word and the clock by the ticks its bytes take at that
//! rate, rounded up, so the word less the clock is the host's level and a word at or behind the clock is an idle
//! host. An owner that joined a pool counts in it every charge its bucket holds, whatever the word reads, so no
//! owner waits for its own part behind another's loan. A charge its bucket refuses is lent when the word, after the
//! charge, stands at most the owner's largest bulk charge ahead of the clock; a lent charge enters neither the
//! bucket nor the report windows, and a refused loan is the window's refusal. The level less the bytes the buckets
//! hold never passes the largest tolerance of a loan, since a loan leaves the level within it, a charge a bucket
//! holds adds to both, and the word drains at least as fast as the buckets together. The word holds a reading of the
//! owners' clock, so the owners of a pool read one clock from one origin, where a bucket alone needs one unit and
//! rate. While the host runs at most `owners` owners and each counts in one pool under one `HostShare` and that
//! clock, the charges all owners make in any span of one interval therefore sum to at most `bytes` plus the owners'
//! capacities plus the largest bulk charge of a borrowing owner. An owner borrows only while its part holds its
//! capacity plus its largest bulk charge, so that sum stays within `2 * bytes`. A refund takes the charge back out
//! of the word. A clock reading past `u64::MAX >> 16` ticks counts and lends nothing. A charge whose ticks pass
//! `u64::MAX` is lent nothing, an owner whose largest bulk charge takes that many borrows nothing, and a word that
//! reached `u64::MAX` stays there and lends nothing more. Loans go to whichever owner asks first; the pool divides
//! nothing between two borrowers outside its turn.
//!
//! HOST-TURN: a pool's second word is a turn, which the owners that load at one time take one after another, the one
//! with the fewest bytes left first. That is the shortest-remaining-time rule of single-machine scheduling, which
//! gives the jobs on hand the least mean time to completion (Schrage, *A Proof of the Optimality of the Shortest
//! Remaining Processing Time Discipline*, Operations Research 16(3), 1968). An owner queues with a seat, a number
//! from 1 to 255 that no other owner of the pool holds, and the bytes of its load. A queued owner takes the turn at a
//! bulk charge it offers while the word is zero, names a holder with more blocks left than the owner has, or names a
//! holder that refreshed the word in neither the interval the owner's clock reads nor the one before it; a holder
//! refreshes the word at each bulk charge it makes, and one whose refresh stands in a later interval than an asking
//! owner's reading keeps the turn, since the owners of a pool read one clock each at its own poll. The holder's bulk
//! charges are those of an owner outside the queue: its bucket's, and behind them a loan. A queued owner that waits
//! charges no bucket. Its bulk charge is lent only where the pool's word stands at least the owner's largest bulk
//! charge behind the clock, which a holder under demand at the host's rate never leaves and a holder that its device
//! or its polls keep below that rate does. So the waiting owners' parts stand idle in the pool for the holder, which
//! loads at the host's rate where an owner on its own part loads at `1 / owners` of it. What the holder leaves goes
//! to whichever waiting owner asks first once the word stands that far behind, which is at most half the host's rate,
//! since each such loan puts the word ahead of the clock again. Each bulk charge a queued owner makes comes off its
//! bytes left, and a refund puts them back; at zero the owner leaves the queue and frees the turn it holds. Every
//! charge the queue admits is one HOST-POOL admits for an owner outside the queue, so the host's bound stands
//! whatever the turn's word reads, and a seat that two owners share costs the order and no byte of the bound. Suffix
//! blocks and the charges of owners outside the queue are as HOST-POOL states them, a loan to an owner outside the
//! queue included. With `n` owners that queue at one tick, each for `w` bytes under demand above the host's rate, the
//! owners end their loads about when the host's rate has drained `w`, `2w`, up to `n * w` bytes, where on its own
//! part, and in a pool without a turn, every owner ends about when that rate has drained `n * w`. The queue's last
//! owner ends later than on its own part by the bulk charges the waiting owners' empty buckets would hold at the
//! first tick, at the host's rate. Among loads of several lengths queued at one tick, the loads no longer than an
//! owner's own sum to at most `n` times its own, so but for those charges an owner ends no later than on its own
//! part.
//!
//! One `IoShare` exists per owner: its volume's attach builds it and moves it into the volume, and `IoShare` is a
//! move-only type, so that volume holds the owner's single budget.

use std::sync::atomic::{AtomicU64, Ordering};

/// The fraction bits of a pool's ticks: its word counts 2^-16 ticks.
const POOL_FRACTION: u32 = 16;

/// What the owners of one host leave idle of its recovery I/O share, lent through one word they all count their
/// charges in, and the turn its loading owners take; HOST-POOL states the first word and what a loan keeps, and
/// HOST-TURN the second. The pool is those two words and nothing beside them, so it stands wherever every owner of
/// the host reaches it.
#[derive(Debug, Default)]
pub struct HostPool {
    /// The tick, in 2^-16 ticks, at which the charges counted so far have drained at the host's rate.
    drained: AtomicU64,
    /// Zero while no queued owner holds the turn; else the holder's seat in the low [`TURN_SEAT`] bits, the count of
    /// whole intervals at its last refresh in the next [`TURN_STAMP`], and its blocks left, saturating, above them.
    turn: AtomicU64,
}

/// The bits of a turn's word that hold its holder's seat, and those above them that hold its stamp.
const TURN_SEAT: u32 = 8;
const TURN_STAMP: u32 = 24;

impl HostPool {
    /// An idle pool whose turn no owner holds.
    pub const fn new() -> Self {
        Self {
            drained: AtomicU64::new(0),
            turn: AtomicU64::new(0),
        }
    }

    /// The turn's word of a holder at `seat` with `remaining` bytes left, refreshed in whole interval `stamp`.
    fn turn_word(seat: u8, remaining: u64, stamp: u64) -> u64 {
        let blocks = remaining.div_ceil(RESERVE).min(u64::from(u32::MAX));
        let stamp = stamp & ((1 << TURN_STAMP) - 1);
        blocks << (TURN_SEAT + TURN_STAMP) | stamp << TURN_SEAT | u64::from(seat)
    }

    /// Whether the holder that wrote `word` refreshed it two whole intervals or more before whole interval `stamp`,
    /// by less than half the stamp's range: in neither that interval nor the one before it. A word refreshed in a
    /// later interval than `stamp`, which an owner's earlier reading of the clock meets, is fresh.
    fn turn_stale(word: u64, stamp: u64) -> bool {
        let behind = stamp.wrapping_sub(word >> TURN_SEAT) & ((1 << TURN_STAMP) - 1);
        (2..1 << (TURN_STAMP - 1)).contains(&behind)
    }

    /// Lends a charge of `span` word ticks at `now` to an owner that waits for the turn, and returns whether it did:
    /// only a charge of at most `margin` ticks, and only where the word stands `margin` ticks or more behind `now`;
    /// the word then stands `span` past `now`, within what [`Self::lend`] leaves at a tolerance of `margin`.
    fn lend_behind(&self, now: u64, span: u64, margin: u64) -> bool {
        let Some(now) = Self::ticks(now) else {
            return false;
        };
        let moved = |at: u64| {
            let idle = span <= margin && at.checked_add(margin)? <= now;
            idle.then(|| now.checked_add(span)).flatten()
        };
        (self.drained)
            .try_update(Ordering::Relaxed, Ordering::Relaxed, moved)
            .is_ok()
    }

    /// `now` in the word's ticks, or `None` for a reading the word cannot hold.
    fn ticks(now: u64) -> Option<u64> {
        now.checked_mul(1 << POOL_FRACTION)
    }

    /// Counts a charge of `span` word ticks an owner's bucket holds at `now` and returns the ticks counted: the word
    /// moves `span` past the later of itself and `now`, whatever it reads.
    fn count(&self, now: u64, span: u64) -> u64 {
        let Some(now) = Self::ticks(now) else {
            return 0;
        };
        let moved = |at: u64| at.max(now).saturating_add(span);
        (self.drained).update(Ordering::Relaxed, Ordering::Relaxed, moved);
        span
    }

    /// Lends a charge of `span` word ticks at `now` and returns whether it did: the word moves as for a counted
    /// charge, and only where it then stands at most `tolerance` ticks ahead of `now`.
    pub(super) fn lend(&self, now: u64, span: u64, tolerance: u64) -> bool {
        let Some((now, bound)) =
            Self::ticks(now).and_then(|now| Some((now, now.checked_add(tolerance)?)))
        else {
            return false;
        };
        let moved = |at: u64| at.max(now).checked_add(span).filter(|next| *next <= bound);
        (self.drained)
            .try_update(Ordering::Relaxed, Ordering::Relaxed, moved)
            .is_ok()
    }

    /// Takes `span` counted or lent word ticks back out of the word; a word at `u64::MAX` stays there.
    fn take_back(&self, span: u64) {
        let moved = |at: u64| at.saturating_sub(if at == u64::MAX { 0 } else { span });
        (self.drained).update(Ordering::Relaxed, Ordering::Relaxed, moved);
    }
}

/// The bytes of the capacity a bulk charge leaves to suffix blocks: one delta block.
pub(crate) const RESERVE: u64 = super::delta::UNIT_LEN as u64;

/// The host's recovery I/O share: `bytes` per `interval` for the whole host, split evenly over its `owners`, each
/// owner draining `bytes / owners` per `interval` ticks from a bucket of at most that many bytes. While the host runs
/// at most `owners` owners, none attaching again within one interval of its previous attach's last charge, the
/// owners' charges in any span of one interval sum to at most `bytes` plus the owners' bucket capacities, at most
/// `2 * bytes`. The gate's two nominal root probes and the root writes, at most `2 + 2 * (1 + metadata_retries)` blocks per attach, run outside
/// the share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostShare {
    /// The host's recovery device bytes per interval, across all its owners.
    pub bytes: u64,
    /// The span each owner's part drains over, in ticks of the `now` every owner's volume polls read. Each owner on the
    /// host polls with one nondecreasing clock of the same unit and rate; the owner's poll and the soak pass
    /// microseconds.
    pub interval: u64,
    /// The owners the host runs, each under this share; 1 to `MAX_OWNERS` (128).
    pub owners: u32,
}

/// The most owners one host runs: one per volume, at most the volumes one host report holds.
pub const MAX_OWNERS: u32 = crate::failover::report::MAX_ENTRIES as u32;

impl HostShare {
    /// One owner's part: `bytes / owners` per `interval`, or `None` for a zero interval, no owner, more than
    /// [`MAX_OWNERS`] owners, or a part below `largest` bulk bytes plus [`RESERVE`].
    pub(crate) fn part(self, largest: u64) -> Option<u64> {
        if self.interval == 0 || self.owners > MAX_OWNERS {
            return None;
        }
        let part = self.bytes.checked_div(u64::from(self.owners))?;
        (part >= largest.saturating_add(RESERVE)).then_some(part)
    }
}

/// What a charge is for: bulk is a recovery read or a checkpoint-unit command, and a suffix block may take the
/// capacity's reserve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IoClass {
    Bulk,
    Suffix,
}

/// The divisor of the interval whose drain is the capacity's slack; HOST-SHARE states what the slack holds.
const SLACK: u64 = 64;

/// One owner's recovery I/O accounting; see the module documentation.
#[derive(Debug)]
pub(crate) struct IoShare {
    part: u64,
    interval: u64,
    /// The charged bytes the bucket holds, in byte-ticks: each charge adds its bytes times `interval`, and each tick
    /// of the clock drains `part`, so the accounting is exact for every part and interval.
    held: u128,
    /// The most byte-ticks the bucket holds after a bulk charge, the capacity less the reserve, and after a suffix
    /// block, the capacity.
    bulk: u128,
    suffix: u128,
    /// The tick `held` was last drained at.
    drained: u64,
    /// When the current window opened, `None` until the first charge is offered, the bytes charged in it, and whether
    /// it refused a charge.
    opened: Option<u64>,
    used: u64,
    refused: bool,
    /// The most bytes charged in one closed window, and the windows that refused a charge.
    peak: u64,
    saturated: u64,
    /// The host's bytes per interval, the rate a pool's word drains at, and the largest bulk charge, the level a
    /// loan to this owner leaves the pool within.
    host: u64,
    largest: u64,
    /// The pool the owner joined, and the most word ticks the pool stands ahead of the clock after a loan to this
    /// owner: zero for an owner that counts its charges and borrows nothing.
    pool: Option<&'static HostPool>,
    tolerance: u64,
    /// The word ticks the pool counted for the last charge admitted, whether that charge was lent, and the bytes
    /// lent since the attach less the refunded ones.
    counted: u64,
    lent: bool,
    loans: u64,
    /// The owner's place in its pool's turn while it loads, `None` outside the queue.
    queued: Option<Queued>,
}

/// A queued owner's seat, the bytes of its load it has not charged, and the turn's word it wrote last while it held
/// the turn, zero while it waits.
#[derive(Debug, Clone, Copy)]
struct Queued {
    seat: u8,
    remaining: u64,
    word: u64,
}

/// Where a bulk charge stands in its pool's turn; HOST-TURN states what each place charges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Outside,
    Holds,
    Waits,
}

impl IoShare {
    /// The share of an owner draining `host`'s part, or `None` as [`HostShare::part`] refuses it. `largest` is the
    /// owner's largest bulk charge, which with the reserve and the slack sets the capacity.
    pub(in crate::storage) fn of(host: HostShare, largest: u64) -> Option<Self> {
        let part = host.part(largest)?;
        let capacity = (largest.saturating_add(RESERVE))
            .saturating_add(part.div_ceil(SLACK.min(host.interval)))
            .min(part);
        let ticks = u128::from(host.interval);
        Some(Self {
            part,
            interval: host.interval,
            held: 0,
            bulk: u128::from(capacity - RESERVE) * ticks,
            suffix: u128::from(capacity) * ticks,
            drained: 0,
            opened: None,
            used: 0,
            refused: false,
            peak: 0,
            saturated: 0,
            host: host.bytes,
            largest,
            pool: None,
            tolerance: 0,
            counted: 0,
            lent: false,
            loans: 0,
            queued: None,
        })
    }

    /// Joins `pool`, the one every owner of this share's host counts in under the same `HostShare` and clock: from
    /// here the owner counts each charge its bucket holds in the pool, and borrows from it where its part holds its
    /// capacity plus its largest bulk charge and the word holds that charge's ticks, as HOST-POOL states.
    pub(in crate::storage) fn join(&mut self, pool: &'static HostPool) {
        let capacity = (self.suffix / u128::from(self.interval)) as u64;
        let borrows = (capacity.checked_add(self.largest)).is_some_and(|sum| sum <= self.part);
        let tolerance = self.span(self.largest);
        self.tolerance = if borrows && tolerance < u64::MAX {
            tolerance
        } else {
            0
        };
        self.pool = Some(pool);
    }

    /// Queues the owner for its pool's turn at `seat`, which no other owner of the pool holds, with a load of
    /// `remaining` bytes, as HOST-TURN states, in the place of any load it queued before. An owner that joined no
    /// pool or borrows nothing, and a load of no byte, stay outside the queue.
    pub(in crate::storage) fn queue(&mut self, seat: std::num::NonZeroU8, remaining: u64) {
        self.leave();
        if self.pool.is_some() && self.tolerance != 0 && remaining != 0 {
            self.queued = Some(Queued {
                seat: seat.get(),
                remaining,
                word: 0,
            });
        }
    }

    /// Leaves the queue, and frees the turn where the owner holds it.
    pub(in crate::storage) fn leave(&mut self) {
        if let (Some(queued), Some(pool)) = (self.queued.take(), self.pool)
            && queued.word != 0
        {
            let (held, free) = (queued.word, 0);
            let _ = (pool.turn).compare_exchange(held, free, Ordering::Relaxed, Ordering::Relaxed);
        }
    }

    /// Where a bulk charge offered at `now` stands in the turn: a queued owner keeps the turn its word still names,
    /// and takes it where the word is zero, stale or names a holder with more blocks left.
    fn place(&mut self, now: u64) -> Turn {
        let (Some(queued), Some(pool)) = (self.queued.as_mut(), self.pool) else {
            return Turn::Outside;
        };
        let seen = pool.turn.load(Ordering::Relaxed);
        if seen != 0 && seen == queued.word {
            return Turn::Holds;
        }
        let stamp = now / self.interval;
        let mine = HostPool::turn_word(queued.seat, queued.remaining, stamp);
        let blocks = |word: u64| word >> (TURN_SEAT + TURN_STAMP);
        let open = seen == 0 || HostPool::turn_stale(seen, stamp) || blocks(mine) < blocks(seen);
        let took = open
            && (pool.turn)
                .compare_exchange(seen, mine, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok();
        queued.word = if took { mine } else { 0 };
        if took { Turn::Holds } else { Turn::Waits }
    }

    /// Takes an admitted bulk charge of `bytes` off a queued owner's load: at zero the owner leaves the queue, and
    /// a holder with bytes left refreshes the turn's word, which it holds no longer where another owner wrote it.
    fn loaded(&mut self, now: u64, bytes: u64) {
        let (Some(queued), Some(pool)) = (self.queued.as_mut(), self.pool) else {
            return;
        };
        queued.remaining = queued.remaining.saturating_sub(bytes);
        if queued.remaining == 0 {
            self.leave();
        } else if queued.word != 0 {
            let next = HostPool::turn_word(queued.seat, queued.remaining, now / self.interval);
            let kept = (pool.turn)
                .compare_exchange(queued.word, next, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok();
            queued.word = if kept { next } else { 0 };
        }
    }

    /// The pool's word ticks `bytes` take at the host's rate, rounded up, and `u64::MAX` for more than the word holds.
    fn span(&self, bytes: u64) -> u64 {
        let ticks = u128::from(bytes) * u128::from(self.interval);
        (ticks.checked_mul(1 << POOL_FRACTION))
            .and_then(|ticks| u64::try_from(ticks.div_ceil(u128::from(self.host))).ok())
            .unwrap_or(u64::MAX)
    }

    /// Charges `bytes` of `class` at `now` and returns whether the bucket holds them or the owner's pool lent them; a
    /// refusal charges nothing and marks the window saturated. A `now` before the last drain drains nothing and
    /// charges the open window.
    #[must_use]
    pub(crate) fn admit(&mut self, now: u64, bytes: u64, class: IoClass) -> bool {
        let elapsed = now.saturating_sub(self.drained);
        if elapsed > 0 {
            let drain = u128::from(elapsed) * u128::from(self.part);
            (self.held, self.drained) = (self.held.saturating_sub(drain), now);
        }
        if (self.opened).is_none_or(|opened| now.saturating_sub(opened) >= self.interval) {
            self.peak = self.peak.max(self.used);
            (self.opened, self.used, self.refused) = (Some(now), 0, false);
        }
        let room = match class {
            IoClass::Bulk => self.bulk,
            #[cfg(test)]
            IoClass::Suffix if NO_RESERVE.with(std::cell::Cell::get) => self.bulk,
            IoClass::Suffix => self.suffix,
        };
        let held = (self.held).saturating_add(u128::from(bytes) * u128::from(self.interval));
        #[cfg(test)]
        let room = if IGNORE.with(std::cell::Cell::get) {
            if held > room {
                BYPASSED.with(|bypassed| bypassed.set(true));
            }
            u128::MAX
        } else {
            room
        };
        let fits = held <= room;
        let bulk = class == IoClass::Bulk;
        let place = if bulk { self.place(now) } else { Turn::Outside };
        if fits && place != Turn::Waits {
            self.held = held;
            self.used = self.used.saturating_add(bytes);
            self.counted = (self.pool).map_or(0, |pool| pool.count(now, self.span(bytes)));
            self.lent = false;
            if bulk {
                self.loaded(now, bytes);
            }
            return true;
        }
        let lent = (self.pool).and_then(|pool| {
            let span = self.span(bytes);
            let lent = match place {
                Turn::Waits => pool.lend_behind(now, span, self.tolerance),
                Turn::Outside | Turn::Holds => pool.lend(now, span, self.tolerance),
            };
            lent.then_some(span)
        });
        if let Some(span) = lent {
            (self.counted, self.lent) = (span, true);
            self.loans = self.loans.saturating_add(bytes);
            if bulk {
                self.loaded(now, bytes);
            }
            return true;
        }
        if !self.refused {
            self.refused = true;
            self.saturated += 1;
        }
        false
    }

    /// Returns `bytes` the volume charged at this tick for a command the device then turned away, the last charge
    /// admitted, so the bucket, the window and the pool hold a metadata command's bytes only once the device
    /// accepted it.
    pub(crate) fn refund(&mut self, bytes: u64) {
        if let Some(queued) = self.queued.as_mut() {
            queued.remaining = queued.remaining.saturating_add(bytes);
        }
        if let Some(pool) = self.pool {
            pool.take_back(std::mem::take(&mut self.counted));
        }
        if std::mem::take(&mut self.lent) {
            self.loans = (self.loans.checked_sub(bytes)).expect("a refund returns the last loan");
            return;
        }
        let charged = u128::from(bytes) * u128::from(self.interval);
        (self.used, self.held) = (self.used.checked_sub(bytes))
            .zip(self.held.checked_sub(charged))
            .expect("a refund returns a charge of this tick");
    }

    /// The most bytes charged in one window so far.
    pub(crate) fn peak(&self) -> u64 {
        self.peak.max(self.used)
    }

    /// The windows that refused at least one charge so far.
    pub(crate) fn saturated(&self) -> u64 {
        self.saturated
    }

    /// The bytes the owner's pool lent it since the attach, less the refunded ones.
    #[cfg(test)]
    pub(crate) fn loans(&self) -> u64 {
        self.loans
    }

    /// Whether the owner wrote the turn's word at its last bulk offer or charge and has bytes of its load left.
    #[cfg(test)]
    pub(crate) fn holds_turn(&self) -> bool {
        self.queued.is_some_and(|queued| queued.word != 0)
    }

    /// The part plus the bucket capacity, the most bytes one window can charge, saturating at `u64::MAX`. [`Self::of`]
    /// sets `suffix` to the `u64` capacity times the nonzero `interval`, so the quotient is that capacity exactly.
    pub(crate) fn limit(&self) -> u64 {
        let capacity = self.suffix / u128::from(self.interval);
        self.part.saturating_add(capacity as u64)
    }

    /// An empty bucket admits `capacity - RESERVE` as one bulk charge.
    pub(crate) fn bulk_room(&self) -> u64 {
        (self.bulk / u128::from(self.interval)) as u64
    }

    /// Whether the window open at `now` refused a charge; a window `interval` ticks old reads not full, whether or
    /// not a later charge opened the next one.
    pub(crate) fn full(&self, now: u64) -> bool {
        self.refused
            && (self.opened).is_some_and(|opened| now.saturating_sub(opened) < self.interval)
    }
}

#[cfg(test)]
thread_local! {
    /// A planted defect: every charge fits.
    pub(crate) static IGNORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether the armed [`IGNORE`] admitted a charge above its room on this thread since a test last cleared the
    /// flag. The first such charge is one the limiter refuses unarmed: the bucket held the same bytes until it.
    pub(crate) static BYPASSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect: suffix blocks take bulk room alone, with no reserve.
    pub(crate) static NO_RESERVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
