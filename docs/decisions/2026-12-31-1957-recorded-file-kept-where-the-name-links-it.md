# 2026-12-31. A whole record and a seed of the watermark log keep their file only where the log's name still links it

`FileLog::record` and `FileLog::seed` of
`crates/kestrike/src/storage/store/watermark.rs` look at the log's name
once more behind the writer's return, and so behind its directory sync,
and keep the written file for in-place raises only where the name
links it on the directory's mount (`FileLog::placed`, the check that
`FileLog::finished` made for a reload). Where the name links another
file or none they return `NotFound` and the log holds no open file.
This adds to the entry of 2026-12-15 in [Decisions](../DECISIONS.md)
that opens "A file the soak store overwrites in place stands under one
name", whose words "The watermark log compares its path with the open
file again after the sync" speak of an in-place raise. Every word of
that entry stands.

Reason. The record writer looks at the record's name behind its rename
and ahead of its directory sync. A file that another writer renamed
over the path between that look and the sync's return was the one a
later load read, and the record and the seed returned success and kept
the handle of a file that no name led to. The store client clears its
`Log` alarm on a raise that succeeds, and a raise falls to a whole
record where the log holds no open file, where it brings two or more
new marks and where a new mark finds no free slot. So the client
reported durable a watermark that the log's path did not hold. The
invariant: every admitted client's watermark is one the log holds
(WATERMARK of `crates/kestrike/src/storage/store/client.rs`).

What a caller sees: `NotFound` from the record or the seed, behind the
writer's own errors and behind the look at the new file's owner, mode
and link count, which keep their order. A lookup of the name that
fails returns its own error, the mount's cause among them. The other
writer's file stands at the path with its bytes. The store client
withdraws under `Log`; the zone reconciler's `init` and the soak
store's seed return the error as they return every other error of the
seed. A reload returns what it returned: its check is the same call.

Limits. The look is one read behind the sync. A rename over the path
behind it is met by the next in-place raise, which refuses `NotFound`
ahead of its write, or by the next load. A raise that falls to a whole
record replaces whatever file the path names at its rename, as a
record does, so a caller whose record was refused for another file at
the path does not answer the refusal with a second record.
