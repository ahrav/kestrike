# 2026-12-31. A gated start can hold the store lane at two instants of an invalidation, and the next start records the coverage that it adopted

This adds two words to those of `KESTRIKE_CELL_INSTANT`, beside the entries of
2026-12-15 and 2026-12-30 on the measurement cell in
[Decisions](../DECISIONS.md) that open "The gated `start` takes the instant of
a crash exercise" and "A gated start can arm a hold of a capture pass, or of
its Publish". It replaces neither. Paths are under `crates/kestrike/src/`, and
`gated/` is `storage/device/spdk/hardware_tests/gated/`.

**The two instants.** At `invalidation-unwritten` the owner took the pattern's
first invalidation, and the store lane has not made the store write of its
coverage page. At `invalidation-committed-unanswered` that write committed, and
its completion has not reached the owner. The hold stops the lane's thread at
the first page job of the tenure and no turn of the owner, which serves on. An
inline lane, which runs its jobs on the owner's thread, holds nothing.

**The two reads of the hook.** The hold stands on the one hook of the lane,
`LANE_HOOK` of `host/lane.rs`. The function `ran` of that file reads it at two
further points under `cfg(test)`, in the two arms that run a page job: ahead of
the page requests' run, and behind its return, ahead of the completion's send.
No other job gained a read, and no path of a hit or of a fill holds one. In the
arm of a page job with no suffix step the call stands in a `let` now, so that a
read can follow it. The calls and their order are as they were.

**The read-back.** The lane cannot tell a page's write from a read of it, and
the reply is opaque to it. So at each of the two points the lane reads the page
back through its own client and hands the hook the page. `gated/invalidation.rs`
decodes it. Ahead of the write the hold stands only where the page does not
exclude the version of the invalidation in flight. Behind it the hold stands
only where the page carries the fence of this tenure and excludes that version.
A page job that fails its read goes on and leaves no record of the instant.
Reason: neither a returned job nor a journal write proves a commit. The lane
reads back only where a second thread-local names the shard to read, which a
tenure armed at one of these two instants sets. So a tenure of the capture pass
makes no added store read, and an unarmed tenure reads the hook's thread-local
alone.

**The records.** The owner's record of the hold gains the member `page`: the
side of the write, the page's number, whether the write committed, and the
invalidation by its key, its version and whether its journal record is known to
lie inside the persisted prefix. Behind that record the owner answers no ask,
because an answer would replace it under its one name. The owner of the start
behind the interruption writes `cell-adopted.<ordinal>` at its first serving
turn, ahead of the socket's bind: the intervals of that key in the coverage
that its recovery adopted, and whether they exclude the version. Reason: a miss
of the key does not prove that the recovery adopted the invalidation. Only an
owner that entered its tenure writes that record, so its kind joins `OWNED` of
`storage/device/spdk/hardware_tests/cell/exercise.rs`, from which every reader
of such records counts it, by the entry of 2026-12-27 that opens "A record that
only an entered owner writes joins every reader of such records".

**The fill.** `fill` sends the pattern through its first invalidation and no
act behind it, prints the hold's record and the instant's word, and writes no
ledger row for that invalidation. The wire's own wait ends the invalidation
after 5 s while the lane still holds. `fill` then reads the key until the
channel ends or its limit passes. So the kill starts at the instant's word and
waits for no end of `fill`, which its limit can bring first.

**The check at the committed instant.** Three judgments join the crash's check:

- Where the owner's record does not show the hold at its point with its member
  and a committed write, the cycle is no result.
- A hit of the key at a version that the invalidation covers fails with
  `check:unanswered-commit-served`, whichever reply the dead owner had or had not
  seen.
- An adopted coverage that does not exclude the version fails with
  `check:adopted-coverage`, also where the key misses.

Where the last two hold together, `RESULT` names the adopted coverage, which is
the cause of the hit, and the report lists both codes. An adopted record of
another session, start, instant, page, key or version is refused. The key of
the invalidation stays outside the rule on missed fills at both instants, and
that rule judges every other key as it stands.

**The check at the unwritten instant.** Until a later page of this ticket lands, a cycle held at `invalidation-unwritten` is recorded and is no result: `check` states the hold, the adopted coverage entry and the key's answer, prints no `RESULT` line, gives no verdict on that key and exits 1, and the exercise of two instants stays open.
The report then holds a null `result`, and `no_result` tells two reasons apart:
the adopted coverage excludes the version already, or no rule of the check
judges the key behind a removal that was taken and not acknowledged. A failing
code of the other rules stands ahead of that reason, `check:1` and `check:2`
among them. The instant is new, so no cycle that failed before passes now.

**Limits.** A cycle is evidence of the class simulation result, also on a real
volume: it samples one run of the test build's composition over a store that is
a directory of files, under the assumption that a deployed composition equals
the one its evidence ran. The unanswered commit is a page write that committed
while its completion is held on the lane's thread. No timeout of a production
store is produced, and the owner's handling of an answer of unknown outcome
inside one tenure is not run.
