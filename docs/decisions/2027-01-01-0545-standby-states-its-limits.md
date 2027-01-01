# 2027-01-01. The owner program states a standby's limits and then ends its wait

On 2027-01-01 we chose to let the lab build's `run` hold a named
standby's wait open until its pair in the volume record states the
limits of its plan's storage, for three turns at the most, each with one
role read. The run then ends with status 7, as before; with status 3
where the last role read finds this host the owner; and with status 6 or 9
where the wait ended on another refusal or the store's cycle did not end
whole. It serves nothing, connects no driver and takes no shard over.

Reason: a planned transfer toward a pair that states no limits goes on
with no comparison. Its refusal needs a build ahead of it whose program
makes a standby state its limits, and no program did.

- The turns, the refusal of a takeover and the last read stand in
  `crates/kestrike/src/host/stating.rs`, which test and lab builds alone
  compile. The cases drive them there over the store double.
- A wait can attempt a takeover with no nomination where the volume record
  marks the shard's owner as removed. The program's vetting step refuses
  that turn ahead of its first request. Its persist step refuses behind
  that, so a wait that starts no takeover at the mark does not state its
  limits as not admitted there. The pair stays as it is.
- The program stops the controller that its stage attached ahead of the
  wait's first status, and answers that the volume is attached. So a
  named standby whose live attach has no pair can enroll one.
- `first_records` lets a standing record through that names this host
  standby. It refused every record of another owner, so no start over such a
  record reached the wait.
- A store write of unknown outcome or an unavailable read ends a standby's
  run with the cycle's status, 9, where a waiting role's status hid it. The
  role read behind the wait counts among them. Behind status 7 the last line
  names the role that the read gave and, for a standby, what its pair states.
  With no role read it says that the turn was refused at the mark, that the
  records were not read or that the process states no limits; behind status 9
  the line of the end names the cycle.
- `init` signs the incarnation that the volume record asks for: that of the
  pair it holds for the host's live attach, and else one above the attach's
  number. It signed 1 for every host, which fits an attach of number 0 with
  no pair alone. Where the state directory's store holds no record that gives
  such a number, it signs 1. Where the record gives one, `init` refuses to
  keep an assignment of another incarnation, and the file keeps its bytes.

A start of a named standby writes the shard record back with the same bytes:
once as a rule, twice where a later turn renews a pair whose renewal an
earlier turn lost, and once at the most at the mark. A supervisor that starts
it again raises that version with each write-back. We did not pause between
the turns: the next start tries again.

Still open: the file store is one host's, so two lab hosts with a store
each do not read each other's pairs. A plan on `nvme` or `hdd` states no
limits.

This replaces the entry of 2026-12-25 in `docs/DECISIONS.md` that opens
"The lab build's `run` runs no standby's wait". In the entry of
2026-12-29 on a target whose pair states no limits it replaces the words
that the program ends a standby's wait ahead of the role read, so that
no restart enrolls a pair or writes limits. That entry's order of the two
builds stands: this is the build ahead of the refusal.
