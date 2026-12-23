//! Each thread holds the owner's rule for a waiting GET that is bound to a read, the reader's rule for a PARKED
//! frame that names a started request, and the counts of both.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use super::serve::Answer;

/// The owner's rule for a duplicate GET or a repeated ACK of a request that waits on its read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// PARKED answers the GET frames of a parked request.
    Tree,
    /// Each such frame draws one PARKED answer.
    Each,
    /// The owner uses the span in microseconds as the minimum interval between PARKED answers for the same
    /// request.
    Spaced(u64),
}

/// `gets` and `acks` count the answers the owner queued for a GET frame and for an ACK, `shared` and `dropped`
/// the answers the ring shared and dropped, and `spaced` the frames inside a span.
/// `fresh` counts PARKED frames the reader accepts before START for an undecided request. After START, `kept`
/// counts frames that preserve the request's count, and `counted` counts frames that restart it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) gets: u32,
    pub(crate) acks: u32,
    pub(crate) shared: u32,
    pub(crate) dropped: u32,
    pub(crate) spaced: u32,
    pub(crate) fresh: u32,
    pub(crate) kept: u32,
    pub(crate) counted: u32,
}

const ZERO: Counts = Counts {
    gets: 0,
    acks: 0,
    shared: 0,
    dropped: 0,
    spaced: 0,
    fresh: 0,
    kept: 0,
    counted: 0,
};

thread_local! {
    static RULE: Cell<Rule> = const { Cell::new(Rule::Tree) };
    static READER: Cell<bool> = const { Cell::new(false) };
    static REPEATED: Cell<bool> = const { Cell::new(false) };
    static COUNTS: Cell<Counts> = const { Cell::new(ZERO) };
    static LAST: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
}

/// Sets the owner's rule and whether a PARKED frame restarts a started request's count, and clears the spans.
pub(crate) fn set(rule: Rule, reader: bool) {
    RULE.with(|cell| cell.set(rule));
    READER.with(|cell| cell.set(reader));
    LAST.with(|last| last.borrow_mut().clear());
}

#[inline]
pub(crate) fn answers() -> bool {
    RULE.with(Cell::get) != Rule::Tree
}

#[inline]
pub(crate) fn reader() -> bool {
    READER.with(Cell::get)
}

pub(crate) fn take() -> Counts {
    COUNTS.with(|cell| cell.replace(ZERO))
}

fn count(change: impl FnOnce(&mut Counts)) {
    COUNTS.with(|cell| {
        let mut counts = cell.get();
        change(&mut counts);
        cell.set(counts);
    });
}

/// Records whether the ACK the serve core just accepted repeats its request's base and grant.
pub(crate) fn repeated(same: bool) {
    REPEATED.with(|cell| cell.set(same));
}

/// Whether the latest accepted ACK since the previous call repeated its request's base and grant.
pub(crate) fn take_repeated() -> bool {
    REPEATED.with(|cell| cell.replace(false))
}

/// Returns whether the owner may answer `request` at `now_us`. Under `Rule::Spaced` a span runs from the later of
/// `progress_us` and the previous admitted answer, and an admitted answer starts a new span at `now_us`.
pub(crate) fn admits(request: u64, now_us: u64, progress_us: u64) -> bool {
    let span = match RULE.with(Cell::get) {
        Rule::Tree => return false,
        Rule::Each => return true,
        Rule::Spaced(span) => span,
    };
    let due = LAST.with(|last| {
        let mut last = last.borrow_mut();
        let from = last
            .get(&request)
            .map_or(progress_us, |at| progress_us.max(*at));
        let due = now_us >= from.saturating_add(span);
        if due {
            last.insert(request, now_us);
        }
        due
    });
    if !due {
        count(|counts| counts.spaced += 1);
    }
    due
}

/// Counts the owner's answer to a GET frame (`get`) or to an ACK.
pub(super) fn answered(get: bool, answer: Answer) {
    count(|counts| match answer {
        Answer::Queued if get => counts.gets += 1,
        Answer::Queued => counts.acks += 1,
        Answer::Shared => counts.shared += 1,
        Answer::Dropped => counts.dropped += 1,
    });
}

/// Counts a PARKED frame the reader took for an undecided request.
pub(crate) fn took(started: bool, restarted: bool) {
    count(|counts| match (started, restarted) {
        (false, _) => counts.fresh += 1,
        (true, false) => counts.kept += 1,
        (true, true) => counts.counted += 1,
    });
}

/// Under `Rule::Spaced`, ends `request`'s span, so its next frame is admitted.
pub(crate) fn reopen(request: u64) {
    LAST.with(|last| last.borrow_mut().remove(&request));
}
