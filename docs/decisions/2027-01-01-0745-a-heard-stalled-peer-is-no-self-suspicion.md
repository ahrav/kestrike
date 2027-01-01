# 2027-01-01. A peer that is heard while its work stands still stays out of a host's self-suspicion count

`Watch::suspected` of `crates/kestrike/src/failover/detect/host.rs` leaves out a peer whose suspicion reads
gray where its last close was observed and did not read it silent, and where its newest heartbeat reported
it healthy and was admitted in the window which that close ended or in the open one. Reason: the count asks
whether the observer is cut off. A heartbeat that arrived says that it is not, whatever the peer's progress
reads. The count leaves out a freshly declared peer on the same ground.

With such peers in the count and a threshold of three, three hosts whose volumes stopped together made each
standby that watched them suspect its own network, and a dead owner beside two stalled ones was not
nominated while the stall lasted. The stalled owners do not need the count: the arbiter nominates a gray
suspect on votes of two observer classes alone, and that rule stands.

A peer whose last close read it silent follows the rule of a return from silence. Any other gray peer that
no other rule leaves out still counts in three states: neither the last closed window nor the open one
admitted a heartbeat from it, its newest heartbeat reports it unhealthy, or its last close was unobserved.
In the third the observer may have heard the peer, and the count takes it in all the same, on the side that
nominates nobody.

Three limits stand beside the rule; each ran on the detector's own fixture, with a window of 10, a
threshold of 3 and a dwell of 20. The count goes by the time at which the detector admits a heartbeat: one
that was received ahead of a close and admitted behind it counts for the later window, so a silent owner
can be nominated in a window in which nothing arrived. Behind windows of silence, one peer that is heard at
a time lets the demand end, so a silent owner can be nominated on partial hearing. And a count at the
threshold at the demand's deadline renews the demand: with three peers that report themselves unhealthy and
healthy in turn, a silent owner beside them was nominated at no tick of the run, with this rule and without
it. A nomination moves no shard by itself: the arbiter asks for a quorum of votes ahead of it, and the
takeover behind it checks the fence ahead of its conditional write of the shard record.

A time of receipt alone does not end the first limit. Where a close is due, a turn of the host agent closes
the window first and admits the turn's heartbeats behind it, all at the turn's own time, since its input
carries them as bytes alone. And the detector counts a heartbeat for the window that is open at the call,
whatever time comes with it. One way to end the limit is an input that carries the time of receipt together
with a detector that counts by it. That changes an interface and the rule of the windows, and it is no part
of this decision.

Open: hosts that stall and then declare themselves held count from their first unhealthy heartbeat until
the close that reads them declared.
