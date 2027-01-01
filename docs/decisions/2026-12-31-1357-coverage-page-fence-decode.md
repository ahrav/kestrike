# 2026-12-31. A stored coverage page whose fence breaks PAGE-FENCE does not decode

From 2026-12-31 the page's decoder and the store client's encoding of a
page hold its fence to one rule (PAGE-FENCE, `Session::is_page_fence`
in `crates/kestrike/src/storage/recovery/session.rs`). Three forms
pass: zero, which an empty page holds, a seal, which is a generation
at epoch zero, and an activated session. The product writes no
other. Either page decoder answers Field for any other fence, behind
its checks of the length, the magic and the version. The encoding of
a client's write answers Version for a page of format 1 and Length
for entry bytes past u32, and then Field for the fence; a replacement
meets its successor rule ahead of the encoding. The decoder owns the
refusal: the fence step of a tenure's start and the resume of a fresh
acquisition (`Fresh::unfenced`) lose their own tests of such a fence,
which no read reaches behind the decoder. Decided in the owner's place.

This narrows two entries of `docs/DECISIONS.md`. In the entry of
2026-12-25 on `Fresh::resume`, the resume's own test of such a
fence goes. In the entry of 2026-12-28 on the count of lost owners
at unfenced generations, a stamp at a nonzero epoch that no attempt
activates is no longer read as unjudged: the page does not decode.

Reason: the client checks each page that decodes against its mark and
raises the mark in memory by it, ahead of every check of a caller,
and the log write behind a group of reads covers the mark of a page
that the caller's check refused. One damaged page with an impossible
high fence then made the mark refuse, as a regression, the page that
repairs it, across a reopen. The property this keeps: above the held
version, or under no mark, such a page is refused at the read and the
mark stays, in memory and in the log, so a client that opens again
reads the correction wherever the log's own mark admits it. At or
below the held version the read is a regression that withdraws the
client, as for any bytes there that do not decode.

What each caller gets for such a page above its client's mark:

- A restart or a fresh acquisition parks with the store's codec error,
  as for any page that does not decode. A takeover that reads the
  page behind its first write asks for a restart, which parks. Every
  later start refuses while the page stands. Where a restart found no
  holder and the resume of a fresh acquisition reads such a page 0,
  the restart's own refusal parks. The parked process does not read
  the page again: behind a rewrite it needs a restart or a change of
  its role. The host's branch for a newer fence that is no activated
  session stays, for the seal of a later generation.
- A serving owner's re-read withdraws the tenure with the codec's
  error and names the authority no newer fence.
- The reconciler gets the codec's error from its read of page 0. Ahead
  of the standby's attach entry it writes nothing. The check behind
  that entry's write returns the same error, with the entry kept and
  no witness of it returned.
- The zone loop's attach record step alarms on it, where it waited
  for the owner. Where its read of the owner met the page, the slot
  waits as behind an owner that is not ready: it holds no unit, and
  its host's time does not count. The alarm stops the shard's later
  steps of the tick, as over any record that does not decode. Behind
  that alarm, where a lost owner went uncounted, the status part reads
  `part.flags.store` false, so the zone's count of lost owners at
  unfenced generations is no whole count there. `complete.store` of
  the same document is the survey's own bit and can read true beside
  it, so it does not make a zero of that count a whole one. The deploy
  gate does not see that step's read: it holds on a tick whose survey reads
  the page itself, for an exit of an unfenced generation.

At or below the mark each of them gets the regression in the codec's
place: a recovery takes its sequence's exit and does not park on
the page, a serving owner withdraws for the regression, and the loop
alarms on its withdrawn client.

Two limits stand. The rule is one of form: it does not ask whether the
shard issued the number, since the decoder holds no shard record. A
damaged page whose fence has the form of a seal or of an activated
session above every real one still decodes, and its fence can still
raise the mark above the page that repairs it. And the rule holds
for the marks that a client raises, not for one that its log already
holds. Where an earlier build raised a mark to a fence that breaks
the rule, the mark still loads, and the damaged page at the marked
version is a regression at each open on that log, as is every page that
repairs it at a lower fence. Where no valid fence reaches the mark,
rewriting the page does not repair that client. It needs a decision
on its log, which can hold floors of other records as well.
