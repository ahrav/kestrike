//! What a samples file gives the figures: one [`Request`] a row, in the file's order, with the
//! phases the file opens.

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

/// How a request ended. A GET ends as `Hit`, `Miss`, `Refused` or `Error`, and a fill as `Acked`,
/// `Refused` or `Error`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ending {
    Hit,
    Miss,
    Acked,
    Refused,
    Error,
}

/// One request as the figures read it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Request {
    pub(super) stage: Stage,
    pub(super) fill: bool,
    pub(super) ending: Ending,
    /// The body size of the object's class.
    pub(super) bytes: u64,
    /// The end less the intended send.
    pub(super) latency_us: u64,
    pub(super) end_us: u64,
}

impl Request {
    /// Whether the request counts for a measure: a hit or an acknowledged fill.
    pub(super) fn counts(&self) -> bool {
        matches!(self.ending, Ending::Hit | Ending::Acked)
    }
}

/// One samples file that passed its form's checks.
#[derive(Debug)]
pub(super) struct Run {
    /// The members each line carries, in the order the run names them.
    pub(super) members: Vec<(String, u64)>,
    /// `begin_us` and `end_us` of each phase the file opens.
    pub(super) spans: Vec<(Stage, u64, u64)>,
    pub(super) requests: Vec<Request>,
}

/// The largest count of requests in flight at one instant among `spans`, each a request's
/// `start_us` and `end_us`. A request is in flight from its start to the instant before its end,
/// so a request that starts where another ends takes that one's place.
pub(super) fn in_flight(spans: impl Iterator<Item = (u64, u64)>) -> u64 {
    let mut edges: Vec<(u64, bool)> = spans
        .flat_map(|(start, end)| [(start, true), (end, false)])
        .collect();
    edges.sort_unstable();
    let (mut now, mut most) = (0i64, 0i64);
    for (_, starts) in edges {
        now += if starts { 1 } else { -1 };
        most = most.max(now);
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
