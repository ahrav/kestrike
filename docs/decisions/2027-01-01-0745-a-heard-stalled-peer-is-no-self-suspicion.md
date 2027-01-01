# 2027-01-01. A peer that is heard while its work stands still stays out of a host's self-suspicion count

`Watch::suspected` of `crates/kestrike/src/failover/detect/host.rs` leaves out a peer whose suspicion reads
gray while its last window closed observed and not empty and its newest heartbeat reported it healthy.
Reason: the count asks whether the observer is cut off. A heartbeat that arrived says that it is not,
whatever the peer's progress reads. The count leaves out a freshly declared peer on the same ground.

With such peers in the count and a threshold of three, three hosts whose volumes stopped together made each
standby that watched them suspect its own network, and a dead owner beside two stalled ones was not
nominated while the stall lasted. The stalled owners do not need the count: the arbiter nominates a gray
suspect on votes of two observer classes alone, and that rule stands.

A gray peer that no other rule leaves out still counts in three states: its last window closed with no
heartbeat, its newest heartbeat reports it unhealthy, or its last close was unobserved. In the third the
observer may have heard the peer, and the count takes it in all the same, on the side that nominates nobody.

Open: hosts that stall and then declare themselves held count from their first unhealthy heartbeat until
the close that reads them declared.
