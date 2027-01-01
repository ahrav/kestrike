# 2026-12-31. A tenure's fence keeps no witness of a page it read and has not fenced

A fence pass that read a coverage page and did not fence it drops the
read, and a later pass reads the page anew (`Fencing::fence_pages` of
`crates/kestrike/src/storage/cache/coverage.rs`). Nothing compares the
values of the two reads; the store client's watermark holds the second
to the version and the fence of the first. So the fence does not hold the store to one value a version
for a page it has read and not yet fenced: it keeps no value and no
version of such a page. What it keeps across passes is a place in a
pass's order (FENCE-TURN), and a pass acts on a page only as that pass
read it. The fence holds the store to one value a version from the
acknowledged success of its fence write on: a re-read that shows another
value under the known version is never adopted, and where it passes the
checks of its fence, placement and form it is answered as a store
regression (`Fencing::reread`). A read that one of those checks refuses
keeps that check's error. The module's text states this at
FENCE-BEFORE-USE.

Reason: the guard would be a second mechanism beside `Fencing::reread`,
a digest compared in the loop of every start, for a fault that lies
outside the store's contract.

- It would see that fault only between two reads of one start: a read,
  no acknowledged write of the page behind it, and a later read at the
  same version with another value. Whether the unacknowledged write
  committed is not what the fence observes: where it committed before
  that read, the read shows another version, and a read at the same
  version does not show that the write will not commit. The same fault ahead of the start's first
  read, or between two starts, goes unseen with it and without it.
- The tenure has adopted nothing from a read it did not fence. It adopts
  a page only from the acknowledged success of its own write, which is
  conditioned on the version the same pass read. Nothing it served,
  admitted or acknowledged rests on the dropped read. One thing does rest
  on it: a pass that read a page of format 1 stores the pages it writes
  in format 2 because every unfenced page it read passed the placement
  check (PLACEMENT), the pages it read and did not fence among them,
  whether the width left them out or their own write was not
  acknowledged. The check held for the value that pass read.
- Every write over an existing store record is a compare-and-swap on its
  version. A store that answers two values for one version breaks each of
  them, and a check at one step of one loop makes no tenure safe over such
  a store.
- What can be held cheaply is held. The store client's watermark holds
  each read of a page to its version and its fence, across a restart
  (`Watermark::check` of `crates/kestrike/src/storage/store/watermark.rs`),
  for a fenced page and an unfenced one alike. `Fencing::reread` holds
  the whole value of each fenced page, which the tenure keeps as its
  write basis.

What a read under one version and one fence could change unseen is the
page's saturation, its format and its entries.

The form that was weighed and not built is a witness taken only for a
page whose write had no acknowledged success in the pass that read it,
whether or not the write committed: the read's
version and a digest of the page's fence, saturation, format and
entries, one slot a page beside the known values, 16 to 24 bytes each.
A page that a pass read and sent no write for, since the width left it
out or the pass was held, takes no witness in this form.
A later read of the page at that version with another digest would
latch the regression that `Fencing::reread` answers, and no write would
be built from it. It would cost one pass over the page's bytes, up to
`C_page`, for each retried page at two points, behind its unacknowledged
write and at its next read, and it would stand as a second mechanism: an
unfenced page has no known value to compare with, since a known value
is what fenced means to the fencing, so `Fencing::reread`'s comparison
cannot carry it. A witness taken for every page a pass read would cost
one such pass a page on every start, also on a store that throttles
nothing.
