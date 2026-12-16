//! What a samples file gives the figures: one [`Request`] a row, in the file's order, with the
//! phases the file opens; and two helpers over those rows, the count of requests in flight and
//! the text of a JSON object.

use crate::measure::samples::Outcome;
use crate::measure::tape::quoted;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Load,
    Steady,
    Saturation,
}

impl Stage {
    /// The phases in the order a driver's file holds them.
    pub(super) const ALL: [Stage; 3] = [Stage::Load, Stage::Steady, Stage::Saturation];

    pub(super) fn word(self) -> &'static str {
        match self {
            Stage::Load => "load",
            Stage::Steady => "steady",
            Stage::Saturation => "saturation",
        }
    }
}

/// One request as the figures read it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Request {
    pub(super) stage: Stage,
    pub(super) outcome: Outcome,
    /// The body size of the object's class.
    pub(super) bytes: u64,
    /// The end less the intended send.
    pub(super) latency_us: u64,
    pub(super) end_us: u64,
}

impl Request {
    /// Whether the request counts for a measure: a hit or an acknowledged fill.
    pub(super) fn counts(&self) -> bool {
        matches!(self.outcome, Outcome::Hit | Outcome::Acked)
    }
}

/// One samples file that passed its form's checks. Each span ends at or behind its begin, and
/// each request ends at or behind the begin of its stage's span.
#[derive(Debug)]
pub(super) struct Run {
    /// The members each line carries, in the order the run names them.
    pub(super) members: Vec<(String, u64)>,
    /// `begin_us` and `end_us` of each phase the file opens.
    pub(super) spans: Vec<(Stage, u64, u64)>,
    pub(super) requests: Vec<Request>,
}

/// An edge of a request in the sweep of the count in flight. At one stamp the ends are applied
/// first, then the starts in the order of their rows, which is the variants' order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Edge {
    /// A request that spans time ends.
    End,
    /// The request of the row `row` starts; where `instant` holds it ends at the same stamp.
    Start { row: usize, instant: bool },
}

/// The largest count of requests in flight at one instant among `spans`, each a request's
/// `start_us` and `end_us` with the start at or ahead of the end, in the order of the file's
/// rows, as far as the stamps and that order force it.
/// A request that spans time is in flight from its start to the instant before its end, so a
/// request that starts where another ends takes that one's place. A request that starts and
/// ends at one stamp holds one slot at that stamp beside the requests that span it and beside
/// each request that starts at that stamp on an earlier row: a closed loop admits its requests
/// in the order of their rows, so the earlier row's request was in flight as the later one
/// started. It holds no slot beside a request that starts at its stamp on a later row, and
/// several such requests at one stamp may have run one behind another, so together they count
/// as one.
pub(super) fn in_flight(spans: impl Iterator<Item = (u64, u64)>) -> u64 {
    let mut edges: Vec<(u64, Edge)> = Vec::with_capacity(spans.size_hint().0.saturating_mul(2));
    for (row, (start, end)) in spans.enumerate() {
        let instant = start == end;
        edges.push((start, Edge::Start { row, instant }));
        if !instant {
            edges.push((end, Edge::End));
        }
    }
    edges.sort_unstable();
    let (mut now, mut most) = (0i64, 0i64);
    for (_, edge) in edges {
        match edge {
            Edge::End => now -= 1,
            Edge::Start { instant: true, .. } => most = most.max(now + 1),
            Edge::Start { .. } => {
                now += 1;
                most = most.max(now);
            }
        }
    }
    most.unsigned_abs()
}

/// The JSON object of `members`, each a name and its value's JSON text, in the order given.
pub(super) fn object(members: impl IntoIterator<Item = (String, String)>) -> String {
    let members: Vec<String> = members
        .into_iter()
        .map(|(name, value)| format!("{}: {value}", quoted(&name)))
        .collect();
    format!("{{{}}}", members.join(", "))
}
