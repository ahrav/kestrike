# 2027-01-01. The unchanged coverage model takes an INVALIDATE over a waiting re-read and a second entry behind an unknown write, and neither side changes

The unchanged `quint/coverage.qnt` is the model of both schedules and neither
side changes.

- An INVALIDATE of a page whose re-read waits is the model's `invalidate`,
  which has no guard on `stale` or `oversized` and keeps both.
- A second entry on a page behind a write of unknown outcome is the model's
  `hold` with `full` followed by `cover`, or by `invalidate` where the write
  carries the second entry alone.

Behind such an INVALIDATE the model keeps a mark that the client drops. The
mark only permits a later `reread` or `saturateId` that the client leaves out,
and no property of `safety` reads it. So the model admits more than the client
there, and the replay holds the client to the model's set less that one
element at states 13 and 14 of `invalidateOverAConditionReread` and 10 to 13
of `invalidateOverARejectionReread`, where the client must also refuse the
late reply of the replaced re-read as `Withdraw::Unpaired`.

Four committed traces take both schedules through the client.
`invalidateOverAConditionReread`, `secondEntryBehindAnUnknownWrite` and
`secondEntryAloneBehindAnUnknownWrite` end 2, 4 and 3 steps past the nine-step
bound of `coverage-safety` behind the fenced start, where `safety` is checked
on that one schedule alone. No trace takes an INVALIDATE of a second key or a
write of held entries over a waiting re-read, or an INVALIDATE over a re-read
that `Fencing::cover_reread` issued.

In `quint/joins.qnt` the guard `covers` of `coverageReplacement` reads
`stale`, so that joined model refuses an INVALIDATE while a mark stands and is
narrower than the client there. Its record has no replay and claims no tie to
the code.

The product's road to the first schedule is an owner's gate that closes and
opens again while the re-read waits. `Owner::cover_open` ends every page
request in flight when it finds the gate closed, `Owner::cover_continues` then
refuses the saved re-read, also once the gate is open again, and the owner's
next write of the page replaces it in the fencing.

Reason: the replay's head and the record `coverage-trace-correspondence` named
both schedules as not reached, and no text said which side is right. A guard
in `invalidate`, or a step that clears the mark there, would take schedules
from the model and change the counts of its searches, and no property that the
searches check fails without it.
