# 2026-12-31. A record write that refuses behind its move syncs the directory once

The record write for a caller that replaces the file it read
(`Mappings::write_kept_over` of `crates/kestrike/src/bind/mappings.rs`)
opens and syncs the record's directory once where it refuses behind the
move of its file to the record's displaced name (REFUSAL-SYNCED,
`Mappings::refusal_synced`). This amends the entry of 2026-12-21 in
[Decisions](../DECISIONS.md) that opens "The record write for a caller
that replaces the file it read publishes by an exchange with the
record's name". It replaces the words of that entry's image (7), "any
earlier image behind a power cut, since no rename of the write is
synced by itself", for a write that refused behind its move: every
other word of the entry stands, its eight images of a crash among them.

Reason. A write that refused behind its move had renamed its file to
the displaced name, and in most refusals had exchanged the two names,
swapped them back and unlinked its file. It returned with those acts in
the directory's cache alone. The refusal told its caller what the names
link, `Displaced` for another party's file at the record's name among
its causes, and a power cut behind the return could leave an earlier
image: the written file at the record's name and the other party's file
at the displaced name. The caller had been told the opposite and had no
sync of its own behind a refusal.

What the write does. Behind the last rename and unlink of a refusal
that follows the move, it opens the directory and syncs it, once: at
the exchange that fails, at a look that fails or finds another file,
at a swap back that fails, and at an unlink of the file read that
fails. The steps are `DirectoryOpen` and `DirectorySync` of
`crates/kestrike/src/bind/record_step.rs`. Where the sync returns, the
write returns its refusal as it is. Where the open or the sync fails,
the write returns one error of that failure's kind. Its text opens "the
sync of the record's directory behind this write's refusal failed",
holds the failure and the refusal, and says that the directory's
entries are not confirmed on the device. That error carries no
`Unconfirmed`: the watermark log's reload, the write's one caller,
returns `NotFound` for `Displaced` as a path that names another file,
which its callers answer with a restore of the log, and a directory
whose copy on the device is unknown is no such state. The reload
returns the error under its standing rule for a record's refusal, kind
`Other` where the failure's kind is `NotFound` or `InvalidData`.

Limits. The sync shows nothing of what the swap back and the cleanup
did: the refusal alone says that, and a swap back that failed is synced
as it stands. The write makes one attempt. A crash ahead of the sync
leaves the images of the entry of 2026-12-21, the two between the
exchange and the swap back among them. A write that refuses at its move
or ahead of it renamed nothing of the record and syncs nothing, and a
write that publishes makes the one sync it made. The soak store's
renewal and the watermark log's renewal of a file of the written
format, which link their copy and exchange it with no move
(`Mappings::renewed_in`), are as they were. The cases script each call
and read the calls a write made; none cuts power.
