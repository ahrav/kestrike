# 2027-01-01. The window that makes the kept run passes over a victim whose key has an open upload and decides again

Where the removal of a victim that the window by place named ends
`Replacing`, because the key of an open upload has the victim's fingerprint,
as the same key has, the window sets that resident aside
(`Window::set_aside` of `crates/kestrike/src/storage/window.rs`, which
`window_step` of `crates/kestrike/src/storage/maintain.rs` calls). Its next
step takes the resident's units as fixed and decides again over the same
span. Where no position is left the window passes to its next span, and it
rests behind its round as before; while it rests, a call under the low-unit
mark is the hand's.

This adds to three entries in [Decisions](../DECISIONS.md): those of
2026-12-27 that open "Headroom makes the kept run from the residents of one
window" and "A window of the kept run gives up an object bound since the
last met reading", and the one of 2026-12-28 that opens "A resident is new
to the window of the kept run". A position holds no resident that the
removal refused in this span, beside what those entries list. In the first
of them the sentence "The stage names no second window while an extent of
the first is in flight" has one exception: behind a refused victim the
window names its next position at once, also while victims of the refused
position are on their way, and that entry's bound on what one window evicts
applies per position containing that free run.

Reason: what the window may not remove now is no part of the run that it
makes. The policy's hand passes over such a resident by the same rule.

A refused position counts as no position. The round of four spans goes on
over it, and so does the turn of the volume behind which a window that makes
runs ahead of several waiting uploads rests. So the window also rests where
every position holds the old object of an open upload.

What stays: the removal alone refuses, and an open upload keeps its key's
old object until it ends; the window reads no fill table and learns of the
upload from the refused commit. A poisoned or corrupt shard still rests the
window at once. The refusal asks for no more work, as before, so where
nothing else of the call asks for it the owner rests at most
`MAINTAIN_REST_US` ahead of the call that decides again.

Price: what the window evicted for a position ahead of its refusal can be
lost for that run, at most one window's evictions for each refusal, which is
one resident fewer than the kept run has units. Limit: the resident stays
aside for the decisions over one span. A later span that holds it, or a
later round, reads its holders again and can name it again.
