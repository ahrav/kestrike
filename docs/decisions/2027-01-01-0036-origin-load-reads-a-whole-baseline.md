# 2027-01-01. The game-day judge writes an origin breach only where no uncounted baseline request can undo it, and two held details say what they measured

The rule `origin-load` of `gameday-judge` compares the origin's request rate
behind the stop with the rate of the baseline window. It counts each logged
request of that window ahead of the end of observation. Two counts say how many
more the window may hold. The span of `origin.jsonl` in `coverage.json`
declares that the log lacks no request from its `from` to its `to`, both
included, and outside it nothing caps the requests that the log lacks. Inside
it, at or after the end of observation, the window holds at most as many as the
log's line count less its rows ahead of that end. The rule writes `disproven`,
confirms its guardrail and sets `past_stop_condition` for an interval only
where the interval's excess stays strictly above the bound with each count of
such requests, at each stamp that the evidence layout admits (`Baseline` and
`origin_rates` in `crates/kestrike-tools/src/gameday/window.rs`). Each such
request raises the baseline's rate, and the interval's as well where its stamp
lies in the interval, surely behind the stop where one is reported. Where an
interval passes the bound on the counted requests and no interval's excess
stands, the rule reads `unobserved`. Its detail then holds the gap's sentence
and one that names the interval, the part of the baseline window left out, a
stamp at which requests would undo the excess, and the cap on their count.
Under an unmet reach the guardrail is confirmed on the same condition, and a
withheld one leaves the gap in the rule's detail.

Reason: the baseline's rate is the count of the collected requests over the
window's whole length. A log that starts inside the window may lack requests,
so the rate may read too low, and without this rule the judge could report a
breach that did not happen and say that the responders went past a stop
condition.

The same question stands ahead of every rule's finding and its guardrail, with
the reach met or unmet (`ReadSupport` in
`crates/kestrike-tools/src/gameday/judge.rs`): each is written only where it
stays true whatever rows the collections lack. One that rests on collected rows
does. One that says that a row is absent, such as a drain with no enrollment
and no blocker, needs each collection that would hold the row. Reason: without
it the judge named the guardrail of `standby-again` over blockers collected
from behind the drain's start, where a blocker that it had not read satisfied
the rule. A gap where such a row could stand leaves the absence unproved, and a
gap elsewhere does not; so a rule that read `disproven` over the first now
reads `unobserved`.

What stays: a baseline collected whole with no request in it can be
exceeded, and the breach stands. A collection that starts late for the run
window alone, or for the clock error ahead of the stop, and covers the
baseline window whole keeps its breach. No upper bound on the baseline's rate
from another source stands in for the collection.

Two limits apply to what is reported. `unobserved` under either says neither
that a breach happened nor that none did. Where the missing requests leave some
interval above the bound wherever they lie, and no one interval is above it in
every such case, `origin-load` can name no interval and writes none. And where
a late roles read leaves a shard's state at the stop unread, a rule writes no
finding that depends on that state.

The `held` details of two rules say what they measured. That of `origin-load`
ends with the graded interval of the highest observed rate, its origin
requests and its seconds, where the requests within the clock error of the
stop count toward the rate and are printed apart, or says that no interval
holds a request. That of `no-origin-before-hit` says that the rule compares
the stamp of an origin request with the client's send time of the key's first
hit, or with the end of observation if no hit was seen, and that delivery
order is unobserved.

The library now differs from the reference judge whose results
`crates/kestrike-tools/src/gameday/rules_recorded.json` holds: the reference
writes the breach on the counted requests alone, and it writes both `held`
details without those words. No recorded row shows the first
difference, since the one recorded breach of the rule collects the baseline
whole. The replay of the recorded rows states the second once. The reference
also writes a finding over a collection that lacks the rows it turns on, and
the replay names the nine rows that the library reads otherwise: eight lose a
finding that rests on an absence or on a reference that the evidence does not
read, and one gains a missed drain whose own collections are whole. The file of
recorded rows does not change.

The readiness judge compares a run's stored record with its own judgment of
the evidence, key by key, so a record that an earlier build wrote reads as
different where the entry of one of the two rules changed. The tree holds no
record of a real run.

This replaces no decision.
