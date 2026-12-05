Step D1 of `docs/runbooks/failover/RB-hold-device.md` routes an owner's
entry beside another host's device hold by its phase: an entry that reads
`entries.phase` held keeps the step's own routes, and one that reads
withdrawn or parked goes through the reads of RB-blocker step 2 to the
rows of step 3, which match on each of the fields step 2 reads. The step lists
no label of its own for those two phases. The runbook's new sentences cite
only source files its index entry already anchors, so the index and the
pin of `verification/readiness/failover.json` stay as they are, and the
readiness self-test holds the sentences to the code they are written
from. Reason: the review that found the step ending for an owner
withdrawn on a recorded holder proposed a list of four states in the
step, three withdrawal labels and the recovery check `unheld`. The host
code gives a fifth, a restart parked on a coverage page (`restart_exit`
in `host/recover.rs`), and RB-blocker step 3 is the one table that
matches all of them, with an escalation for an entry no row matches. A
second list in step D1 would have to follow each row added to that
table, and a state it missed would end the procedure at the other
host's escalation as before. The rule of each state stays cited where
RB-blocker states it, which is why no source file is cited anew here.
The debt it leaves: an owner's entry that reads withdrawn on a label no
row matches, as a planned transfer still outstanding does, now ends at
step 3's escalation with the entry where it ended at the other host's
escalation alone.
