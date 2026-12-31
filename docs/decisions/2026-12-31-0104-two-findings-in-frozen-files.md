# 2026-12-31. Two findings stay unrepaired in files that the chaos contract freezes

The pre-push hook's row of the suite tool's cases starts for no change of a
workspace member's manifest alone, on a ref line with a comparison base, and
runs none of the tool's unit cases
(`crates/kestrike-tools/src/hook/table.rs`). And `chaos-receipt-replay` can
sleep in one write (`written` of
`crates/kestrike-tools/src/tools/chaos_receipt_replay.rs`). Both stay.

Reason: each repair changes a file that `frozen_paths` of
`chaos/project.yaml` lists and that the build digests of the chaos harness
and of the chaos judges both hash. It takes the route of the entry of
2026-12-10 under "Guidance" in [Decisions](../DECISIONS.md#guidance) that
opens "For a frozen path", and it makes every stored run receipt stale, so
every run of record is made again behind the stop note and the answer that
[the chaos guide](../agents/chaos.md#when-the-receipts-of-record-are-made-again)
asks for. The gain is one row of a hook and one arm of a tool. That road
stays open; it is not taken for these two alone.

What each finding means while it stands:

- A push that changes a member's manifest alone does not start the row, on a
  ref line with a comparison base, and no push starts the tool's unit cases.
  Other rows of the hook can still refuse such a push. Where none does, the
  first run that shows the
  broken case is the workspace suite, unless the author runs the command
  that `AGENTS.md` gives.
- The replay writes through a second open of its output pipe that does not
  block. Where it makes none, a write to a pipe that another writer keeps
  full can sleep until the pipe's reader takes data. The replay reads a stop
  signal at a later wait for room that times out or is interrupted, or once
  it has written every line, and not at the return of that write. The doc comment of `writable` in
  `crates/kestrike-tools/src/stream.rs`, a frozen path as well, names two of
  the callers that wait there and says nothing of the write behind the
  wait; [the pre-push checks](../agents/ci.md#pre-push-checks) name the
  others.

What brings a repair back: a change of one of these files that has the runs
of record made again for a reason of its own, or a stop of the replay that
such a write held. This replaces no entry. Decided in the owner's place.
