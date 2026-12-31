# 2026-12-31. The watermark log's record holds its staging file to the log's user ahead of the first byte

A record writer that is given the user its record is held to reads the
owner of its unnamed staging file on the look that reads the mode back,
ahead of the file's first byte and of its link, and refuses
`PermissionDenied` where the owner is another user (`Private::Owner` of
`crates/kestrike/src/bind/mappings.rs`, read in `Mappings::staged_in`).
The watermark log names its user to the writer in each of its four
writes: the whole record, the seed, the converting reload's record and
the renewal of a file of the written format
(`crates/kestrike/src/storage/store/watermark.rs`). This amends the
entry of 2026-12-21 in [Decisions](../DECISIONS.md) that opens "The
watermark log judges a file's owner and mode by one rule at its
admission and behind a whole record", for its words "the look behind a
whole record refuses a new file of another owner with
`PermissionDenied`, the new file in place". Every other word of that
entry stands.

Reason. The log read the new file's owner once, behind the writer's
return. A file the process made as another user than the one the log
runs as, the owner of `/proc/self`, was published first: the record
replaced the standing log, the conversion and the renewal exchanged it
and unlinked the file read, and the seed took the vacant name. The
refusal then left a file that the log's own load refuses, and the file
that loaded was gone.

What a caller sees: the same kind, `PermissionDenied`, with the text
"the staging file's owner does not read back as the user its record is
held to", and nothing written, linked or renamed. The standing log
keeps its inode and its bytes, a vacant name stays vacant, and no
staging and no displaced entry is left. A staging file of the log's
user is written and published as before.

What stays as it was. The look behind the writer's return (`owned`)
reads the published file's owner, mode and link count once more, since
a staged file can change between its link and its publication. The
writer has one look at its staging file: a write that names no user
reads the mode alone (`Private::Mode`), as the soak store's records,
the authority record and the create-only form do, and a write that
reads nothing back sets the mode alone (`Private::No`).

Limits. The cases hand the writer a user other than the one that made
the file. No case runs under two credentials.
