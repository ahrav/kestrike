# 2027-01-02. A host that reads itself unhealthy nominates nobody and votes no one DEAD

While the host agent reads its own host unhealthy, the host publishes no
nomination, upholds none that it published, keeps no age of a refused takeover,
and answers UNKNOWN in the place of DEAD where it is asked for its vote
(OWN-HEALTH: `Watch::nomination` and `Watch::stands` in
`crates/kestrike/src/failover/detect/host.rs`, `Agent::answer` in
`crates/kestrike/src/host/agent.rs`). An ALIVE answer still goes out. The bit
counts no longer toward the brake on correlated declarations, since an unhealthy
observer nominates nothing that a brake could hold.

**What an operator sees: a shard can stand longer without an owner than before.**
Where the standby's host is unhealthy, the shard waits until the zone loop has
named another host and that host's own takeover has passed its fence. The
unhealthy standby took such a shard over at once, and in two histories of the
simulated fleet the shard then moved a second time. Where the standby turned
healthy again ahead of the loop's bound, and beside a healthy standby, nothing is
longer. And where a volume holds its three attaches and the second standby turns
unhealthy too, or no other host can be had, or one other host sends no report and
is not lost, the shard of a lost owner waits until the standby's host is well:
until this change the unhealthy standby served that shard.

Reason: a host is unhealthy while a shard that it owns is held or silent. A
takeover by such a host puts a second shard on a host that could not load its
first, and no history shows that it can load the second. The rule that an
unhealthy host nominates nobody is the older one, and it came back by a ruling.

The fault that had turned the rule is cured by another standby for the unhealthy
one and not by the unhealthy host. Two hosts that each held one shard and stood by
for each other both read unhealthy, and with nothing beside the rule nobody took
either shard over. The zone loop names another standby on two roads, and both
stand as they were:

- beside an owner whose host reads live, once three reports in a row of the
  standby's host read unhealthy (SILENT-STANDBY in
  `crates/kestrike/src/failover/zone_loop/silent.rs`);
- behind a lost owner, once the live standby stated no nomination for
  `nomination_due_us`, 150 s at the defaults (LOST-OWNER-SUCCESSOR there).

What measures a host's *hearing* stays as it was: the detector's self-suspicion,
an untrusted clock, the refusal to answer DEAD or ALIVE on evidence that is too
old, a vote that reads declared beside a silent suspicion, and the target that is
kept from the owner's first unhealthy heartbeat that lists it.
