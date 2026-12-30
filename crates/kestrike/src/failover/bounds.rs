//! The caller supplies every serving bound. Construction requires positive bounds except for `tau`, which may be zero. The renewal threshold must fit in `u64`, and `delta` must exceed it.
//!
//! - WINDOW-OUTLIVES-RENEWAL: `delta > max(P_report, T_report) + T_report + tau`, so a belief taken from one Report is open when the next Report is certified. One Report is pending at a time: a first Report that takes `r0` delays the next submission past its due time by `max(0, r0 - P_report)`, which makes `max(P_report, T_report) + T_report` the tight interval from a submission to the next Report's certification.
//!
//! The bound assumes each Report reaches certification within `T_report`, the next submission occurs as soon as both the period has elapsed and the pending Report has completed, and the clock error stays within `tau`. A scheduling stall of arbitrary length delays a submission past that point, and the window can then close between two Reports that each meet their deadline.
//!
//! - PATIENCE: a serving Report renews the window while its certification stands at most `R` behind its submission, where `R` is the bounds' patience ([`Bounds::report_patience`]). `R` is `T_report` for every bounds [`Bounds::new`] returns. A belief counts from its Report's submission, whatever the time of its certification, so the answer's delay shortens what is left of the window and takes nothing from its premise (Gray and Cheriton, *Leases: An Efficient Fault-Tolerant Mechanism for Distributed File Cache Consistency*, 1989: the term a holder may use is the granted term less the delay of the messages that carried it). `Bounds::patient`, which the crate's test build alone compiles, returns the greatest `R` under which `delta > max(P_report, R) + R + 1 + T_report + tau`, or `T_report` where that value lies below it. One Report is pending at a time, so under the submission assumed above the Report behind one that renewed goes out at most `max(P_report, R)` behind that one's submission. Certified inside its patience, it finds the window of the one that renewed open, which is WINDOW-OUTLIVES-RENEWAL with `R` in the deadline's place. Given up one unit behind its patience, it leaves the Report behind it its deadline inside that window.

/// The most recorded pairs a volume record holds. A Report that lists every recorded pair is conclusive only under
/// a registrant bound `N_reg` of at least this value.
pub const MAX_REGISTRANTS: usize = 8;

/// A bound the caller supplies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Parameter {
    /// `N_reg`: the most registrants a Report may carry before its holding is inconclusive; [`Bounds::covers_recorded_pairs`] states when the registrant rule reads a higher count as a second registrant.
    RegistrantMax,
    /// `N_retry`: construction requires it to be positive.
    RetryMax,
    /// `delta`: the serving window after a Report's submission.
    Window,
    /// `T_report`: the time by which a Report must be certified after its submission.
    ReportDeadline,
    /// `P_report`: the period between Report submissions.
    ReportPeriod,
}

pub(crate) const PAIR_CAP_MIN: usize = 3;

/// Why the bounds were refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoundsError {
    Zero(Parameter),
    /// A timing sum exceeds its counter's range.
    Overflow,
    /// The constructor returns `WindowTooShort` when `delta <= needed_above`, where `needed_above = max(P_report, T_report) + T_report + tau`.
    WindowTooShort {
        window: u64,
        needed_above: u64,
    },
}

/// The bounds, held only in a validated instance. Times share one caller-chosen unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Bounds {
    registrant_max: u32,
    retry_max: u32,
    window: u64,
    report_deadline: u64,
    report_period: u64,
    /// PATIENCE: `R`, at or above `report_deadline`.
    report_patience: u64,
}

impl Bounds {
    /// Validates `N_reg`, `N_retry`, `delta`, `T_report`, `P_report` and the clock error `tau`. A zero refuses in the order [`Parameter`] lists the bounds; `tau` may be zero.
    pub fn new(
        registrant_max: u32,
        retry_max: u32,
        window: u64,
        report_deadline: u64,
        report_period: u64,
        clock_error: u64,
    ) -> Result<Self, BoundsError> {
        let zero = [
            (u64::from(registrant_max), Parameter::RegistrantMax),
            (u64::from(retry_max), Parameter::RetryMax),
            (window, Parameter::Window),
            (report_deadline, Parameter::ReportDeadline),
            (report_period, Parameter::ReportPeriod),
        ];
        if let Some((_, parameter)) = zero.into_iter().find(|(value, _)| *value == 0) {
            return Err(BoundsError::Zero(parameter));
        }
        let needed_above = report_period
            .max(report_deadline)
            .checked_add(report_deadline)
            .and_then(|sum| sum.checked_add(clock_error))
            .ok_or(BoundsError::Overflow)?;
        if window <= needed_above {
            return Err(BoundsError::WindowTooShort {
                window,
                needed_above,
            });
        }
        Ok(Self {
            registrant_max,
            retry_max,
            window,
            report_deadline,
            report_period,
            report_patience: report_deadline,
        })
    }

    /// PATIENCE: these bounds with the greatest patience the window holds under `clock_error`, the value
    /// [`Bounds::new`] took. With `x = delta - tau - T_report - 2`, each difference held at zero, it is the lesser
    /// of `x / 2` and `x - P_report`, and `T_report` where that is less. The first term holds the inequality where
    /// `R` is at least `P_report`, and the second where it is below.
    #[cfg(test)]
    pub(crate) fn patient(self, clock_error: u64) -> Self {
        let room = self
            .window
            .saturating_sub(clock_error)
            .saturating_sub(self.report_deadline)
            .saturating_sub(2);
        let patience = (room / 2).min(room.saturating_sub(self.report_period));
        Self {
            report_patience: patience.max(self.report_deadline),
            ..self
        }
    }

    pub fn registrant_max(&self) -> u32 {
        self.registrant_max
    }

    /// These bounds with `N_reg` one higher, or `None` when `N_reg + 1` overflows: the bounds the restart judges a
    /// Report #1 one row above `N_reg` under, a judgment that ends in a refusal.
    pub(crate) fn one_above(&self) -> Option<Self> {
        Some(Self {
            registrant_max: self.registrant_max.checked_add(1)?,
            ..*self
        })
    }

    /// Whether a Report listing every recorded pair of a volume record is conclusive: `N_reg` is at least
    /// [`MAX_REGISTRANTS`]. Under a smaller bound, [`Report::registrants`](super::evidence::Report::registrants)
    /// reads an over-bound Report as no observation when the caller read no volume record, or when the recorded pairs
    /// and the own pair account for every listed pair and the count; every other over-bound Report is `Excess`. The
    /// second case needs a parse under reservation limits above `N_reg`: attach requires the two equal, and the
    /// parser then refuses the count before reading the entries, which [`NotSole::unparsed`](super::evidence::NotSole::unparsed)
    /// keeps `Excess` unless the volume record is unread. The restart's Report #1 alone reads one row above `N_reg`
    /// (FULL-ABOVE-HOLDS in `failover::restart`).
    pub fn covers_recorded_pairs(&self) -> bool {
        usize::try_from(self.registrant_max).is_ok_and(|max| max >= MAX_REGISTRANTS)
    }

    /// The most recorded pairs an enrollment under this bound leaves in a volume record: `MAX_REGISTRANTS`, or
    /// `N_reg` when that is smaller.
    pub fn pair_cap(&self) -> usize {
        usize::try_from(self.registrant_max).map_or(MAX_REGISTRANTS, |max| max.min(MAX_REGISTRANTS))
    }

    pub fn retry_max(&self) -> u32 {
        self.retry_max
    }

    pub fn report_period(&self) -> u64 {
        self.report_period
    }

    pub fn window(&self) -> u64 {
        self.window
    }

    pub fn report_deadline(&self) -> u64 {
        self.report_deadline
    }

    /// PATIENCE: the most a serving Report's certification may stand behind its submission and renew the window.
    pub fn report_patience(&self) -> u64 {
        self.report_patience
    }
}
