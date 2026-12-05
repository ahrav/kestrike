A retirement request reads ahead of the correlated hold's latch, and the
plan keeps its bytes. While a shard's owner requests its volume's
retirement, `Zone::assess` in
`crates/kestrike/src/failover/zone_loop/plan.rs` returns
`RetirementRequested` ahead of the shard's receipt and of its volume's
health, and `Zone::replacements` gives a shard in that state no `Replace`
step. So the loop writes no version of a receipt that stands behind the
request, the latch of the correlated hold included, also on a tick whose
records meet `plan::hold_due` beside another impaired or lost volume of
the zone. The record `zone-loop-volume-replacement-actuation` of
`verification/obligations.json` states this behind "also under the zone
holds", with the two cases that run it:
`failover::zone_loop::tests::replace::a_retirement_request_over_a_created_receipt_writes_no_hold_beside_an_impaired_volume`
and its control
`failover::zone_loop::tests::replace::without_the_request_the_impairment_latches_the_created_receipt_until_the_release`.
`verification/intake/disagreement-a-loss-beside-an-impaired-volume-behind-a-retirement-request.json`
names the reading this decides. Read by its letter, that record's
sentence that a loss beside another impaired volume latches a held
receipt stood against the clause of `zone-loop-deploy-phase-requests`
that a shard whose owner requests retirement while its records meet
`hold_due` keeps the survey's blocker; the second holds, and the first
now names the request. The cost: a request that ends by itself after the
other volume recovered leaves nothing that carries the impairment
forward, and the loop's own step flips the shard with no release. Step 3
of `docs/runbooks/failover/RB-retirement.md` has the operator read, for
a request that ended by itself, whether another volume of the zone read
impaired or lost while the request stood, and treat the shard's flip
behind such a span as a flip made with no release. The change that
brings this entry holds no line of production code. A run that shows a
production owner raising the request over a receipt in flight reopens
this decision. Reason: three agreed places state the behavior and one
model admits it. The `hold_due` clause of
`zone-loop-deploy-phase-requests` has its test,
`failover::zone_loop::tests::deploy::a_due_hold_on_a_shard_that_requests_retirement_latches_nothing_and_halts_no_gate`.
`zone-loop-volume-replacement-actuation` states that "a lost owner host
and a retirement request write no receipt, call no provider and flip
nothing". ONE-STATE in
`crates/kestrike/src/failover/zone_loop/status.rs` orders
`RetirementRequested` ahead of a receipt of a later generation. And
`quint/loss.qnt`, which models no request, admits the history the case
runs behind the request's end: a loss, its create, the other shard's
impairment and recovery with no step of the lost shard between them, and
the flip. The pull request that brings this entry states a directed run
of that history under the model's `safety`. It was a host run on tools
of another architecture than the Quint lane pins, with the run added to
the runner in memory, and it is no lane result and no receipt. The flip
behind the request's end puts no published data at risk: it starts the
shard cold on a new volume, which a release would also do. The request
is an operator's page of its own, `retirement-requested`, and step 3 of
RB-retirement makes the zone's diagnosis while it stands. The other
course, a latch behind the request, changes production code on the
tick's path and two runbooks for a history that needs four conditions at
once: a lost volume, a retirement request of its owner over it, another
volume of the zone that reads impaired and then in use again inside the
request, and a request that ends with no exit of the operator. The
harness limit: the fleet world has no action for a loss that the listing
alone shows, and none for a request that starts behind a receipt and
ends by itself. Its `Action::LoseVolume` loses the volume's data with
the listing, and its `Action::Retire` serves a request through exit B of
RB-retirement. So the two cases run on the zone loop's doubles, where
the test sets the owner's entry and clears its flip request by hand.
What stays unknown: whether a production owner raises a retirement
request over a receipt in flight; what ends such a request in production
with no exit taken; and what the loop does behind the request's end over
a receipt at `Issued`, which no run covered. The committed case runs a
receipt at `Created`. A run of the same history on the same doubles that
was not committed ended the same way with no receipt and with a receipt
at `Open`: an unheld receipt and a flip with no release.
