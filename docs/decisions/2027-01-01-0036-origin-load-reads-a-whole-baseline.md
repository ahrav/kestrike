# 2027-01-01. The game-day judge writes an origin breach over a baseline collected whole alone, and two held details say what they measured

The rule `origin-load` of `gameday-judge` compares the origin's request rate
behind the stop with the rate of the baseline window. It writes `disproven`,
confirms its guardrail and sets `past_stop_condition` only where the span of
`origin.jsonl` in `coverage.json` covers the baseline window whole: `from` at
or before the window's start and `to` at or behind its end (`unverified` in
`crates/kestrike-tools/src/gameday/judge.rs`). Where it does not and an
interval passes the bound, the rule reads `unobserved`. Its detail then holds
the gap's sentence and one that names the part of the baseline window the
collection covers and says that the excess is unverified. Under an unmet
reach the guardrail is confirmed on the same condition, and the sentence of a
withheld breach is not added.

Reason: the baseline's rate is the count of the collected requests over the
window's whole length. A log that starts inside the window lacks requests, so
the rate reads too low, and the judge wrote a breach that did not happen and
said that the responders went past a stop condition.

What stays: a baseline collected whole with no request in it can be
exceeded, and the breach stands. A collection that starts late for the run
window alone, or for the clock error ahead of the stop, and covers the
baseline window whole keeps its breach. No upper bound on the baseline's rate
from another source stands in for the collection.

The `held` details of two rules say what they measured. That of `origin-load`
ends with the graded interval of the highest observed rate, its origin
requests and its seconds, where the requests within the clock error of the
stop count toward the rate and are printed apart, or says that no interval
holds a request. That of `no-origin-before-hit` says that the rule compares
the stamp of an origin request with the client's send time of the key's first
hit, and that delivery order is unobserved.

The library now differs from the reference judge whose results
`crates/kestrike-tools/src/gameday/rules_recorded.json` holds: the reference
writes the breach over a baseline collected in part, and it writes both
`held` details without those words. No recorded row shows the first
difference, since the one recorded breach of the rule collects the baseline
whole. The replay of the recorded rows states the second once and changes no
row.

The readiness judge compares a run's stored record with its own judgment of
the evidence, key by key, so a record that an earlier build wrote reads as
different where the entry of one of the two rules changed. The tree holds no
record of a real run.

This replaces no decision.
