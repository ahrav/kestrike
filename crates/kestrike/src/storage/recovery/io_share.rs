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
//! its buffer and is offered again at a later tick. The attach's two root probes
//! and its RESET roots, with each failed root write retried up to `metadata_retries` times, run outside the share.
//! Guarded first-format signature reads bypass the share. The bucket charges metadata commands at issue and drains
//! with elapsed time regardless of command completion.
//! First-format clear commands run outside the share. Each failed command permits up to `metadata_retries` retries with identical bytes.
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
//! PASS-PACE sets the earliest tick at which the share admits a capture pass's next checkpoint-unit write.
//! [`IoShare::pace`] takes the pass's remaining bulk bytes and its remaining tick budget.
//! [`PASS_AIM`] scales the ticks from the pass's first hand-over to the end of that budget, and
//! [`PASS_INTERVALS`] intervals cap the result. The capped result gives the pacing deadline in ticks from the first
//! hand-over.
//! [`IoShare::admit`] subtracts each bulk charge it admits from those bytes and adds it to the open group, which
//! begins at the first charge after the previous group's wait. [`IoShare::paced`] reads true once
//! `over * group / left` ticks have passed since the group's first charge: `group` is the group's bytes, `left` the
//! bytes left plus `group`, and `over` the ticks the latest hand-over leaves, counted from that first charge. With
//! `None` handed over, `paced` reads true at every tick. HOST-SHARE governs whether the bucket admits each charge.
//!
//! One `IoShare` exists per owner: its volume's attach builds it and moves it into the volume, and `IoShare` is a
//! move-only type, so that volume holds the owner's single budget.

/// The bytes of the capacity a bulk charge leaves to suffix blocks: one delta block.
pub(crate) const RESERVE: u64 = super::delta::UNIT_LEN as u64;

/// The host's recovery I/O share: `bytes` per `interval` for the whole host, split evenly over its `owners`, each
/// owner draining `bytes / owners` per `interval` ticks from a bucket of at most that many bytes. While the host runs
/// at most `owners` owners, none attaching again within one interval of its previous attach's last charge, the
/// owners' charges in any span of one interval sum to at most `bytes` plus the owners' bucket capacities, at most
/// `2 * bytes`. The gate's two nominal root probes, root writes, and guarded first-format signature reads run
/// outside the share.
/// First-format clear commands also run outside the share.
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

/// A pass's pacing deadline falls at most `PASS_INTERVALS` intervals after its first hand-over.
pub(crate) const PASS_INTERVALS: u64 = 5;

/// `PASS_AIM` scales the ticks from the pass's first hand-over to the end of its budget before `PASS_INTERVALS`
/// caps the result.
pub(crate) const PASS_AIM: (u64, u64) = (3, 5);

/// A capture pass's latest hand-over: the bulk bytes left, less the charges since, the ticks they spread over, and
/// the tick of the hand-over.
#[derive(Debug, Clone, Copy)]
struct Spread {
    left: u64,
    over: u64,
    at: u64,
}

/// One owner's recovery I/O accounting; see the module documentation.
#[derive(Debug)]
pub(crate) struct IoShare {
    part: u64,
    interval: u64,
    divided: bool,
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
    /// PASS-PACE: the running pass's latest hand-over, the tick of its first hand-over, and the open group's first
    /// tick and bytes.
    spread: Option<Spread>,
    since: Option<u64>,
    group: (u64, u64),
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
            divided: host.owners > 1,
            held: 0,
            bulk: u128::from(capacity - RESERVE) * ticks,
            suffix: u128::from(capacity) * ticks,
            drained: 0,
            opened: None,
            used: 0,
            refused: false,
            peak: 0,
            saturated: 0,
            spread: None,
            since: None,
            group: (0, 0),
        })
    }

    /// Records a pass's hand-over at `now`: `left` remaining bulk bytes and a budget of `leaves` ticks. `None`
    /// clears the spread, the first hand-over's tick and the open group.
    pub(crate) fn pace(&mut self, now: u64, over: Option<(u64, u64)>) {
        let Some((left, leaves)) = over else {
            (self.spread, self.since, self.group) = (None, None, (0, 0));
            return;
        };
        let since = *self.since.get_or_insert(now);
        let spent = now.saturating_sub(since);
        let span = PASS_INTERVALS.saturating_mul(self.interval);
        let aim = (u128::from(leaves) + u128::from(spent)) * u128::from(PASS_AIM.0)
            / u128::from(PASS_AIM.1);
        let over = u64::try_from(aim.min(span.into())).map_or(0, |aim| aim.saturating_sub(spent));
        self.spread = Some(Spread {
            left,
            over,
            at: now,
        });
    }

    /// Returns true when no spread is recorded, when the open group holds no bytes, or when `over * group / left`
    /// ticks have passed since the open group's first charge. PASS-PACE defines `over`, `group` and `left`.
    pub(crate) fn paced(&self, now: u64) -> bool {
        let (Some(spread), (tick, group @ 1..)) = (self.spread, self.group) else {
            return true;
        };
        let over = (u128::from(spread.over) + u128::from(spread.at)).saturating_sub(tick.into());
        let left = u128::from(spread.left) + u128::from(group);
        u128::from(now.saturating_sub(tick)) >= over.saturating_mul(group.into()) / left
    }

    /// Subtracts `bytes` from the recorded spread's bytes left and adds them to the open group. A charge at a tick
    /// where [`paced`](Self::paced) returns true starts the next group.
    fn spent(&mut self, now: u64, bytes: u64) {
        if self.spread.is_none() {
            return;
        }
        if self.paced(now) {
            self.group = (now, 0);
        }
        self.group.1 = self.group.1.saturating_add(bytes);
        if let Some(spread) = self.spread.as_mut() {
            spread.left = spread.left.saturating_sub(bytes);
        }
    }

    /// `of_host` exposes [`IoShare::of`] to crate tests outside `crate::storage`.
    #[cfg(test)]
    pub(crate) fn of_host(host: HostShare, largest: u64) -> Option<Self> {
        Self::of(host, largest)
    }

    /// Load I/O charges the host share when `host.owners > 1`.
    pub(crate) fn charges_load(&self) -> bool {
        self.divided
    }

    /// Charges `bytes` of `class` at `now` and returns whether the bucket holds them; a refusal charges nothing and
    /// marks the window saturated. A `now` before the last drain drains nothing and charges the open window. A bulk
    /// charge the bucket holds counts into the recorded spread.
    #[must_use]
    pub(crate) fn admit(&mut self, now: u64, bytes: u64, class: IoClass) -> bool {
        let fits = self.charge(now, bytes, class);
        if fits && class == IoClass::Bulk {
            self.spent(now, bytes);
        }
        fits
    }

    fn charge(&mut self, now: u64, bytes: u64, class: IoClass) -> bool {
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
        if fits {
            self.held = held;
            self.used = self.used.saturating_add(bytes);
        } else if !self.refused {
            self.refused = true;
            self.saturated += 1;
        }
        fits
    }

    /// Returns `bytes` the volume charged at this tick for a command the device then turned away.
    pub(crate) fn refund(&mut self, bytes: u64) {
        let charged = u128::from(bytes) * u128::from(self.interval);
        (self.used, self.held) = (self.used.checked_sub(bytes))
            .zip(self.held.checked_sub(charged))
            .expect("a refund returns a charge of this tick");
    }

    /// `holds` returns whether the bucket holds `bytes` of `class` at `now` and refunds the charge on success.
    /// `holds` preserves the recorded spread.
    #[must_use]
    pub(crate) fn holds(&mut self, now: u64, bytes: u64, class: IoClass) -> bool {
        let held = self.charge(now, bytes, class);
        if held {
            self.refund(bytes);
        }
        held
    }

    /// The most bytes charged in one window so far.
    pub(crate) fn peak(&self) -> u64 {
        self.peak.max(self.used)
    }

    /// The windows that refused at least one charge so far.
    pub(crate) fn saturated(&self) -> u64 {
        self.saturated
    }

    /// The part plus the bucket capacity, the most bytes one window can charge, saturating at `u64::MAX`. [`Self::of`]
    /// sets `suffix` to the `u64` capacity times the nonzero `interval`, so the quotient is that capacity exactly.
    pub(crate) fn limit(&self) -> u64 {
        let capacity = self.suffix / u128::from(self.interval);
        self.part.saturating_add(capacity as u64)
    }

    /// `span_beside` returns the ticks an empty bucket needs to admit `bytes` bulk bytes while other charges take
    /// `beside` bytes per `over.max(1)` ticks. The bytes above the bulk room wait for the part's drain less those
    /// charges. If `bytes` fits in the bulk room, `span_beside` returns 0. Otherwise, it returns `u64::MAX` when
    /// other charges meet or exceed the drain rate.
    pub(crate) fn span_beside(&self, bytes: u64, (beside, over): (u64, u64)) -> u64 {
        let (interval, over) = (u128::from(self.interval), u128::from(over.max(1)));
        let waiting = (u128::from(bytes) * interval).saturating_sub(self.bulk);
        let drained = u128::from(self.part) * over;
        let left = drained.saturating_sub(u128::from(beside) * interval);
        if waiting == 0 {
            return 0;
        }
        match left {
            0 => u64::MAX,
            left => u64::try_from(waiting.saturating_mul(over).div_ceil(left)).unwrap_or(u64::MAX),
        }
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
