//! A verdict satisfies a gate only as `Pass` with every declared obligation
//! activated; `Violation` keeps the first broken rule and `Inconclusive`
//! names why judgment stopped.

use std::fmt;

use super::evidence::Decision;
use super::ids::{OpId, Tenure};
use super::obligation::Obligation;
use super::row::{Field, ReportKind};

/// Each obligation's activation count and three scope counts a verdict
/// reports beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Activations {
    counts: [u32; Obligation::ALL.len()],
    /// The pending effects whose target tenure went unrecorded, each judged
    /// in every segment at or above its floor.
    pub(crate) unrecorded_targets: u32,
    /// The lookups and removals whose deadline lies in another tenure's
    /// clock domain, each left unjudged against that deadline.
    pub(crate) cross_tenure_deadlines: u32,
    /// `judge_rows` sets this count to the number of cross-timeline pairs
    /// ordered by the recorded interleaving when a per-client verdict is
    /// `Verdict::Pass`.
    pub(crate) cross_timeline_orders: u32,
}

impl Activations {
    pub(crate) fn activate(&mut self, obligation: Obligation) {
        self.counts[obligation as usize] += 1;
    }

    pub(crate) const fn count(&self, obligation: Obligation) -> u32 {
        self.counts[obligation as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Violation {
    pub(crate) obligation: Obligation,
    pub(crate) op: OpId,
    pub(crate) rule: RuleText,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuleText(&'static str);

impl RuleText {
    /// # Panics
    ///
    /// Panics when no list in `lists` holds `text`.
    pub(crate) const fn listed(text: &'static str, lists: &[&[&str]]) -> Self {
        let mut list = 0;
        while list < lists.len() {
            let mut at = 0;
            while at < lists[list].len() {
                if same(text.as_bytes(), lists[list][at].as_bytes()) {
                    return Self(text);
                }
                at += 1;
            }
            list += 1;
        }
        panic!("the rule catalog lists no such text")
    }

    pub(crate) const fn unlisted(text: &'static str) -> Self {
        Self(text)
    }

    pub(crate) const fn text(self) -> &'static str {
        self.0
    }
}

const fn same(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut at = 0;
    while at < left.len() {
        if left[at] != right[at] {
            return false;
        }
        at += 1;
    }
    true
}

impl fmt::Debug for RuleText {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, out)
    }
}

impl fmt::Display for RuleText {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.0, out)
    }
}

impl PartialEq<&str> for RuleText {
    fn eq(&self, text: &&str) -> bool {
        self.0 == *text
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Inconclusive {
    HistoryBound {
        limit: usize,
        rows: usize,
    },
    SearchBound {
        limit: u32,
    },
    DomainBound {
        dimension: &'static str,
        limit: usize,
        observed: usize,
    },
    Truncated,
    Malformed {
        op: OpId,
        field: Field,
    },
    Unresolved {
        op: OpId,
        decision: Decision,
    },
    PoisonedReport {
        op: OpId,
        report: ReportKind,
    },
    AbsentReport {
        op: OpId,
        report: ReportKind,
    },
    /// The continuation reached `limit` in `dimension` and stopped before
    /// dropping any state it carries.
    ContinuationBound {
        dimension: &'static str,
        limit: usize,
    },
    /// A completed response's tenure tag or a client's recorded high-water
    /// names no tenure the activation log activated at or before its
    /// response, or a request's recorded target names none activated at or
    /// before its invocation: a harness failure. Under per-client ordinals
    /// a client row's tag, high-water or target need only name an
    /// activated tenure.
    UnloggedTenure {
        op: OpId,
        tenure: Tenure,
    },
    /// Under per-client ordinals, the lenient reading finds no failure and
    /// the strict reading fails at `op`, so the verdict depends on how rows
    /// of two timelines are ordered.
    CrossClientOrder {
        op: OpId,
    },
    /// The verdict depends on a landing the history does not record: a
    /// key's search fails with each expiry end judged against the samples
    /// known to precede it, and passes once an effect with an unrecorded
    /// target may land in that end's clock domain and bound its sample.
    /// `op` names the failing step of the first search.
    UnplacedSample {
        op: OpId,
    },
    /// Under per-client ordinals, `op` is a row only a shared ordinal lets
    /// the checker judge, as `tenure::per_client_scope` defines.
    PerClientScope {
        op: OpId,
    },
    /// `op` is a captured entry that leaves an activation's retained set
    /// only through a cancelled or timed-out publication, replacement or
    /// invalidation and that no fact row settles, so whether the successor
    /// had to serve it is unknown.
    UnknownExclusion {
        op: OpId,
    },
    /// `op` is a captured entry of a key that no one legal order decides,
    /// or the later attempt at a label that no capture names, or an end
    /// that answers behind an activation where no capture names its label,
    /// for one of the eight reasons of the retention module's list. Beside a
    /// witnessed publication of a captured label that the cut can hold, a
    /// captured label has an acknowledged publication that the cut cannot
    /// hold; or a cancelled or timed-out one stands ahead of a use of it.
    /// Beside a witness that a cut of the key can hold, an earlier
    /// activated tenure restores, uses or ends a captured label of the key
    /// while a cancelled or timed-out effect of the key is open. With any
    /// witness or none, an acknowledged publication with the witness
    /// stands below an activated tenure that uses or restores its label; a
    /// restore or a use of the activated tenure stands on no publication
    /// that the cut can hold, beside one that it cannot; or what excuses
    /// the missing restore of a label supplies no use of it, beside a
    /// witnessed publication behind the capture that no load holds: damage
    /// excuses a required entry, the capture names no publication behind
    /// no acknowledged invalidation with no version, or
    /// visibility ends or an eviction behind the tenure's first restore
    /// alone name the label; or behind such an excuse a cancelled or
    /// timed-out publication without the witness alone could supply the
    /// use, and no row shows that a load brought it; or an eviction that
    /// can be a recovery's refusal leaves an entry one class where it is
    /// recorded and another where it is set aside; or a label was attempted
    /// again behind what took its earlier publication out, or a restore
    /// behind an end may have brought another publication, or a restore of
    /// the end's own tenure overlaps the end, or an end of the label
    /// answers behind an activation that it was invoked ahead of, and the
    /// readings
    /// of the rows part. The
    /// key model lands a
    /// label once and the joint
    /// order is asked inside one activation, so no one legal order says
    /// which publication a row of the label names, and the key's captured
    /// entries are neither required nor live-only; an entry whose restore
    /// damage excuses stays required. Where an end answers behind an
    /// activation, what is open is the time of the end, and not which
    /// publication the label names. The preservation account answers
    /// with it where `check` passes and a point gives a reading: the
    /// account of that key is withheld, where no key that is not withheld
    /// has a revived exclusion or an unserved member that no damage
    /// excuses.
    Republished {
        op: OpId,
    },
    /// The geometry fails [`Geometry::defines_windows`](super::content::Geometry::defines_windows):
    /// its chunk is zero or its header is longer than its chunk, and the
    /// oracle judges bytes only against chunk windows.
    Geometry {
        chunk: usize,
        header: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Pass(Activations),
    Violation(Violation),
    Inconclusive(Inconclusive),
}

impl Verdict {
    pub(crate) fn satisfies(&self, declared: &[Obligation]) -> bool {
        match self {
            Self::Pass(activations) => {
                !declared.is_empty() && declared.iter().all(|&o| activations.count(o) > 0)
            }
            Self::Violation(_) | Self::Inconclusive(_) => false,
        }
    }

    pub(crate) const fn violated(&self) -> Option<(Obligation, &'static str)> {
        match self {
            Self::Violation(violation) => Some((violation.obligation, violation.rule.text())),
            Self::Pass(_) | Self::Inconclusive(_) => None,
        }
    }
}
