# 2026-12-30. Judge a takeover on a made mark by a boundary record that names the preempt

A takeover of the forms `foreign` and `refused` gets a boundary record that
names the device's preempt as what excluded the former, and the crash
exercise's `check` judges such a cycle on the second host by it, by the fence
record there and by the former's pending record. Files are under
`crates/kestrike/src/storage/device/spdk/hardware_tests/`; the guide
`gated/guide.md` states each member, rule and exit.

Reason: the landed boundary rests on a detach and on two listings of the
provider, and a cycle of these forms has neither. Its order comes from the
exercise's own steps and from the device's Reports, and no time of the two
hosts is compared. The former's pending record states the length and the
SHA-256 of its ledger under `ledger`, ahead of the line behind which the second
host starts, so each row inside that length was acknowledged ahead of the
preempt and each row behind it counts as one behind the boundary. `mark`
(`gated/takeover/marked.rs`) and `probe` on the former's host write the record,
and state what that host knows and nothing of the preempt.

The record holds a member `form` and, in `former`, the start's ordinal, the
digest of its start record and the digest of its pending record as `mark` read
it, since two launches of one ordinal and session differ by the second alone
and two streams of one start by the third. A record that mixes a member or a
limit of the two takeover forms is refused by its name, and the landed form
keeps its bytes. A record of this form judges a start that
`cell-takeover.<start>` shows as one of the same word, and every other record a
start with none (`armed` of `cell/boundary.rs`).

This replaces, in the entry of the same day in [Decisions](../DECISIONS.md) on
a start of the second host armed `foreign` or `refused`, the limit that nothing
holds the second host's word to the former's, and the caller's comparison of
the named extents, which the check now makes (`gated/takeover/pairing.rs`).

The former's end counts by two causes. `Exit::Retire` with the former's own
tenure is what `withdrawn` of `host/serve.rs` gives behind a Report that shows
a holder which the former's records do not name. `Exit::Rerun(Withdrawn)` is
what it gives where a command of the cache met the refusal first; a withdrawn
store client gives it too, so it counts only beside a refused write of the
former's stream. A silent former is a finding only where its end states another
cause. Where the records state no end of it, one with no cause or one behind a
requested stop, or where an end by one of the two causes came behind an ask of
`probe` or behind the look of `mark`, the cycle is no result: a stop ends any
tenure, and the others can befall a former that the preempt deposed a moment
later. The second cause is undecided too where no record of the stream's end
was carried and where a write of it has no terminal.

A cycle passes also where its records do not show a write that was on its way
at the preempt: the result tells that by the word `at_preempt`, one of
`aborted`, `outstanding` and `not-shown`. Reason: the stream refills an extent
as soon as its write ends, so a volume that answers with conflicts alone would
never give a cycle, and a conflict shows a refused write and not when it was
submitted. A cycle in which nothing shows that the preempt met the stream is no
result. So is one that is checked in the arm `control`, in which the standing
rules ask the former for nothing, and one whose second host connected a `fill`
ahead of the check, whose value can stand in the place of the former's.

The key that the standing rules excuse gives no result where it misses,
wherever it stands: the act that the former's ledger lacks can have taken
effect with no acknowledgment, so the miss shows neither a lost fill nor a kept
one. The verified and the pending blocks name their start by the first 32
digits of the digest of its record, since two runs on one volume can repeat the
session, the extent and the sequence number, and a verified block that an
earlier run left would else read as this one's. Behind a fence that shows the
takeover, each failure is told ahead of each reason that withholds a pass, so
no acknowledgment of the former behind the boundary goes untold.

A pass says: behind the fence that the device granted, no acknowledgment of the
former stands in the ledger, and an ask of the former got none. The order comes
from the exercise's own steps and from the device's Reports: no time of the two
hosts is compared. The exercise made the mark with no detach, so the cycle
shows what the device answers to a preemption of a live registrant's key and
nothing of the takeover's fence.

The cases run over the two simulated rigs of that entry on the second host's
start (`gated/takeover/pairing_tests.rs`). The device there belongs to one
thread, so the check runs behind both tenures and reads the answers that the
second host's owner gave while it served.
