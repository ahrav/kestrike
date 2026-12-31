# 2026-12-31. A record write with a file read refuses a file read that is no regular file

`Mappings::write_kept_over` and `Mappings::renewed_in` of
`crates/kestrike/src/bind/mappings.rs` look at the file their caller
read, through its descriptor, ahead of the staging file, and refuse
`InvalidInput` where it is no regular file (`replaceable`). This adds
one refusal to the entry of 2026-12-21 in [Decisions](../DECISIONS.md)
that opens "The record write for a caller that replaces the file it
read publishes by an exchange with the record's name". Every other
word of that entry stands.

Reason. REPLACES-READ names the file the caller read. The write tells
the entry at the record's name from that file by device and inode
(`HeldDirectory::links`), and a directory's descriptor passes that
comparison as a file's does. The write removes the file read by an
unlink, which takes no directory. Handed a directory's descriptor, the
write staged its file, exchanged it with the directory and failed at
the unlink with `EISDIR`: the written file stood at the record's name
and the directory at the displaced name, or at the staging name for a
renewal.

What a caller sees: the refusal comes ahead of the first step, so the
directory holds what it held, with no staging and no displaced entry.
A read of the descriptor's metadata that fails returns its own error
at the same place. The look reads the descriptor and no path. Where
the file read is no regular file and the record's name is one the
writer reserves, the refusal is this one: both are `InvalidInput`.

What stays as it was. `HeldDirectory::rename`, `rename_noreplace` and
`exchange` take any entry. The watermark log's reload opens its file
as a regular file ahead of the write and keeps that open's error. The
writes with no file read take no look.
