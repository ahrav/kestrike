# 2027-01-02. The park of a held warm load says one line behind its proven stop, and behind a turn that unwound it reads no role

Two forms of the park that HELD-WARM-PARK of
`crates/kestrike/src/host/fallback.rs` decides. Both stand in
`incarnate` (`crates/kestrike/src/host/incarnation.rs`).

The line. The park at the bound publishes no status, so no report says
that the process reached it. Where that park begins, the incarnation
writes one line to the caller's error sink (`Composition::sink`), as it
writes the lines `program-unlocked` and `connect-wait`:

```text
line=held-warm-park shard=<s> volume=<id> pid=<pid> incarnation=<n>[ cycle=unproven]
```

It is written once, behind the caller's stop that returned `Ok` and
ahead of the park's first reading of the stop request and its first role
read. So the line says that the custody of the start passed its stop and
that the process stands parked with no device. An owner program hands
its standard error as that sink. Step P1 of
`docs/runbooks/failover/RB-blocker.md` names the line as the proof that
the owner reached the park; the access of that read on the owner's host
stays marked as blocking there.

The park behind a turn that unwound (UNPROVEN-PARK-READS-NOTHING). A
warm bring-up whose turn unwound parks at the count as a held one does,
as the judges ruled. Behind that unwinding a store call can stand that
no tally counted, so nobody has proved the cycle of that store client
whole (CYCLE-NEEDS-PROOF in `crates/kestrike/src/host/turns.rs`). Ahead
of this change such an end ended its process and issued no further
request on the client. The park keeps that: it issues no store request,
a role read among them, and no device command. It waits for the stop
request alone and ends `Exit::Stopped`. The caller is told ahead of the
park, twice: the refused open it is handed ahead of its stop names the
unwinding as its cause, and the park's line ends ` cycle=unproven`. At
the park's end both owners read the cycle as not proven by the one
function `Cycle::read`, so a lab `run` ends with status 9 and no start
follows until the `reset`.

Reason: a role read on a client whose last call unwound can take the
reply of the interrupted request for its own, since a reply carries no
mark of its request (STORE-CONTRACT in `docs/storage-assumptions.md`).
A park that went on reading its role would act on such a reply.

What this arm does not keep of the judges' conditions, whose words
stand. The park is left as the park ahead of this change is left, at a
changed role, at a failed role read on a withdrawn client or at a stop:
this arm is left at a stop alone. A successor's takeover of the shard
goes on, since the parked process holds no device and sends no command,
and does not end this park: the process stays until it is stopped. The
case
`the_park_behind_a_turn_that_unwound_reads_no_role_and_ends_at_the_stop_request_alone`
of `crates/kestrike/src/host/incarnation_held_warm_tests.rs` holds both.

Rejected:

- An unwound end that does not park. It would keep the client unread as
  well, and it takes the unwound bring-up out of the ends the judges
  named.
- A parked status for the line's purpose. The rule of the parked status
  has a parked process with no served tenure publish nothing.
- A line on every park. The parks behind a refused sequence, a request
  to retire and a retired role publish a parked status, which the host's
  reports carry.

Limits. No case runs an owner program through the park: the cases read
the line from the sink of the incarnation's test driver. The journal's
read on the owner's host has no stated access. An agent's health rule is
unchanged, so this arm reads silent in the park and, where the record
names a standby on another host, the bit turns false once the silence
passes the restart grace.
