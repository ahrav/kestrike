use super::super::super::journal::Cause;
use crate::storage::checkpoint::SuffixLimits;
use crate::storage::recovery::suffix::SuffixLog;

fn bound_at(log: &SuffixLog, limits: &SuffixLimits, now: Option<u64>, ahead: u64) -> Option<Cause> {
    let last = log.head().saturating_add(ahead);
    let ends = log.recorded();
    if last >= log.bound() {
        return Some(Cause::Region);
    }
    // The room of record bytes is no capacity here: `cause` reads it as `Room`, which ends a run that publishes no pass.
    let blocks = log.headroom();
    if blocks.is_some_and(|(left, short)| left <= ahead && short > 0) {
        return Some(Cause::Capacity);
    }
    if last >= ends.end || last >= ends.certified.saturating_add(limits.uncertified) {
        return Some(Cause::Certificate);
    }
    let backlog = log.backlog(|| now)?;
    let open = u64::from(!log.empty_from(log.head()));
    let sealed = backlog.blocks.saturating_sub(open);
    let stalled = backlog.age_ns.is_none_or(|age| age > limits.oldest_ns);
    let queued = sealed.saturating_add(1).saturating_add(ahead) > backlog.limit;
    (queued || stalled).then_some(Cause::Queue)
}

pub(crate) fn cause(
    log: &SuffixLog,
    (limits, margin): (&SuffixLimits, u64),
    now: Option<u64>,
) -> Option<Cause> {
    let bound = bound_at(log, limits, now, 0).or_else(|| bound_at(log, limits, now, 1));
    bound.or_else(|| log.handoff_due(margin).then_some(Cause::Room))
}
