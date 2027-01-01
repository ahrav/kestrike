# 2027-01-01. The owner program states a standby's limits and then ends its wait

On 2027-01-01 we chose to let the lab build's `run` hold a named
standby's wait open until its pair in the volume record states the
limits of its plan's storage, for three role reads at the most. The run
then ends with status 7, as before. It serves nothing, connects no
driver and takes no shard over.

Reason: a planned transfer toward a pair that states no limits goes on
with no comparison. Its refusal needs a build ahead of it whose program
makes a standby state its limits, and no program did.

- The turns, the refusal of a takeover and the last read stand in
  `crates/kestrike/src/host/stating.rs`, which test and lab builds alone
  compile. The cases drive them there over the store double.
- A wait can attempt a takeover with no nomination where the volume record
  marks the shard's owner as removed. The program's vetting step refuses
  that turn ahead of its first request.
- The program stops the controller that its stage attached ahead of the
  wait's first status, and answers that the volume is attached. So a
  named standby whose live attach has no pair enrolls one.
- `first_records` lets a standing record through that names this host
  standby. It refused every record of another owner, so no start over such a
  record reached the wait.
- A store write of unknown outcome ends a standby's run with the cycle's
  status, 9, where a waiting role's status hid it.

Each start of a named standby writes the shard record back once with the
same bytes. A supervisor that starts it again raises that version each
time. We did not pause between the turns: the next start tries again.

Still open: the file store is one host's, so two lab hosts with a store
each do not read each other's pairs. A plan on `nvme` or `hdd` states no
limits.

This replaces the entry of 2026-12-25 in `docs/DECISIONS.md` that opens
"The lab build's `run` runs no standby's wait". In the entry of
2026-12-29 on a target whose pair states no limits it replaces the words
that the program ends a standby's wait ahead of the role read, so that
no restart enrolls a pair or writes limits. That entry's order of the two
builds stands: this is the build ahead of the refusal.
