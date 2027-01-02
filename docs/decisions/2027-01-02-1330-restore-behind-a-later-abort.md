# 2027-01-02. Under a stopped report, `restore` holds the target's launch against a later abort mark

Where a stopped report stands and an abort mark is later than it, `restore` of
the host stop controller records a restoration only where the target's record
dates its last launch more than `SKEW_SECONDS` after the abort. This adds to the
entries of 2026-12-23 and 2026-12-25 on a stop request that is open, whose check
it shares, and leaves their rule as it is.

**Reason.** The judge refuses a restoration dated ahead of an abort mark. So
`restore` dated a launch between the stopped report and the abort at the abort's
time. The judge cuts its observation by that time, and the rows between the
start and the abort stayed in it.

**What a caller sees.** Such a `restore` goes from exit 0 to exit 1 at its
bound, with no mark. A start by the operator inside the first seconds behind an
abort is refused too, since a launch up to `SKEW_SECONDS` after the abort can
lie ahead of it.

**No act cures the record, and the refusal says so.** For an open stop request
`restore` tells the operator to stop and start the instance by hand. Here that
would hide the first start: the record names the last launch alone, so the
restoration would be dated by the second start and the judge would cut later
still. The evidence stays without a restoration, is not to be judged as it
stands, and a new run takes the place of this one.

**The exit-0 line.** Behind an abort with no stop request sent the controller
stopped nothing. Where the record dates its last launch not more than `SKEW_SECONDS`
after that abort, the line says that the restoration holds the abort's time and
dates no start, where it said `runs again` and `this start`.

**What does not change.** An abort mark that is not later than the stopped
report, a run with no abort mark, the judge and its cut, and every refusal that
stood before. No code refuses a second start that an operator makes all the
same.
