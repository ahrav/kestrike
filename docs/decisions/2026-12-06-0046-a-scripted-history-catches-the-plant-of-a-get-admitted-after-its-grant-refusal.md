The plant `r03-grant-refusal` is caught by a scripted history, and its record names that history in `expected` with
a `miss_cause` of `null`. The family `gr1` of `net/world_tests/histories/grant_refused.rs` sends the owner a GET whose
grant is the session's window plus one, waits for the refusal, sends the same request ID with a grant equal to the
window, and hands the owner's wire slot of that identity to `judge_row` of `histories/refused.rs`, which judges it
through the existing rules "a settled GET's row held an admitted request" and "a refused GET's wire identity stayed
unsettled"; its sibling's first GET asks for the window and is admitted, two controls hold the two rules and three
hold the three premises. No rule text is added. The frames are the script's own, built from the header of the GET the
scene's setup issued and sealed under the client's key, and no client holds a request of their identity. Reason: the
plant's record declared the cause `workload`: every profile runs the planted check and no simulated client asks
above its session's window, because the product's client takes the smaller of its own window and the session's, so
the refusal is reached only by a peer of another build, whose frame a scripted history can send. The obligation
record `an-ended-or-answered-wire-identity-is-never-admitted` states the property, and the refused-GET histories
already judge the same slot for a pressure refusal, so the judgment is shared and not written a second time. A
request of the product's client under the forged identity would add that client's retransmissions and its own
sequence numbers to the history and would end at the refusal, where the judged state is the owner's slot alone; the
cost of leaving it out is that the sibling's admitted GET has no client to acknowledge it and ends at the wait it
asked for, so the sibling shows an admission and not a completed read. The answer premises read the owner's counts
of GETs refused `InvalidRequest` and of GETs admitted, which a refusal that settles nothing moves as the head's does.
The runner counts a catch only for a suspect of a name `expected` holds, so the history stands there beside the
five profiles, which still run the planted check and judge nothing of it, and the `miss_cause` is `null` because a
later run that misses the plant should exit 1 for a miss without its cause. `cluster-long` stays out of `expected`
as before: the record's earlier evidence sentence stated that the planted grant check fired in all 247,397
`cluster-long` runs of one 60 s sweep at commit 3a9e2b08d and that the profile has no passing run on the unpatched
head at the default counts, so it gives no verdict, and with the `miss_cause` now `null` this entry holds that reason.
