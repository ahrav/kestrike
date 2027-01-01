# 2027-01-01. The game-day judge writes an origin breach only where no uncounted baseline request can undo it, and two held details say what they measured

The rule `origin-load` of `gameday-judge` compares the origin's request rate
behind the stop with the rate of the baseline window. It counts the requests
of that window inside the span of `origin.jsonl` in `coverage.json` and ahead
of the end of observation. It writes `disproven`, confirms its guardrail and
sets `past_stop_condition` for an interval only where the interval's excess
stands with each count of requests in the uncounted parts of the window
(`origin_rates` in `crates/kestrike-tools/src/gameday/window.rs`). That is so
where no part is uncounted, and where each uncounted part lies in the same
interval, surely behind the stop where one is reported, and the interval is no
longer than the window: a request there then adds to the interval's rate at
least what it adds to the baseline's. Where an interval passes the bound on the
counted requests and its excess does not stand, the rule reads `unobserved`.
Its detail then holds the gap's sentence and one that names the part of the
baseline window the collection covers and says that the excess is unverified.
Under an unmet reach the guardrail is confirmed on the same condition, and the
sentence of a withheld breach is not added.

Reason: the baseline's rate is the count of the collected requests over the
window's whole length. A log that starts inside the window may lack requests,
so the rate may read too low, and without this rule the judge could report a
breach that did not happen and say that the responders went past a stop
condition.

What stays: a baseline collected whole with no request in it can be
exceeded, and the breach stands. A collection that starts late for the run
window alone, or for the clock error ahead of the stop, and covers the
baseline window whole keeps its breach. No upper bound on the baseline's rate
from another source stands in for the collection.

Two limits stand, and `unobserved` under either says neither that a breach
happened nor that none did. Where the evidence proves that one of two intervals
is above the bound and not which, the rule can name no interval and writes
none. And no rule reads a row at or behind the end of observation: where a
restoration cuts the baseline window, the requests behind the cut stay
uncounted, also where `origin.jsonl` holds them, and an excess is withheld
unless it stands with each count of them.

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
whole. The replay of the recorded rows states the second once and changes no
row.

The readiness judge compares a run's stored record with its own judgment of
the evidence, key by key, so a record that an earlier build wrote reads as
different where the entry of one of the two rules changed. The tree holds no
record of a real run.

This replaces no decision.
