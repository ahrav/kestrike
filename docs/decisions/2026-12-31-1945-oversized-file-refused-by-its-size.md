# 2026-12-31. The receipt verifier refuses an oversized file by its size, ahead of its read

The two bounded readers of
`crates/kestrike-tools/src/verify_receipts/shared.rs`, `read_opened` behind
`read_json` and `bounded_read`, judge the size of a regular file on the open
descriptor, beside its type and ahead of its first byte. A file whose status
shows more than the reader's limit behind the descriptor's position is
refused with no byte read and no buffer. The size counts from the position,
as the limit does. The read behind the judgment still stops one byte past
the limit, so a file that grows behind the judgment, or one whose status
shows less than it holds, is refused as before. A file that tells no
position, as one that does not seek, is left to that read, which takes its
bytes up to the limit ahead of the refusal, and the position is asked only
where the whole size is over the limit.

This changes when the tool refuses, under the entry of 2026-11-27 in
[Decisions](../DECISIONS.md) on a change to what a tool checks. It adds to
two entries there. The entry of 2026-12-22 that opens "The lane summary's
reads of its evidence and of the checkout's files" has each reader judge the
file's type ahead of its bytes and wait for no writer of a FIFO; the size
now stands beside that judgment. The entry of 2026-12-21 that opens "The
admission's one read of the Quint declaration" takes a regular file alone;
that read goes through `read_opened`, so an oversized declaration is refused
by its size as well.

Reason: the limit of `read_json` is 1 GiB, and the reader filled its buffer
up to the limit before it could refuse. A declaration, an inventory or a
receipt one byte over it cost that memory for a refusal that the file's
status already gives.

What a caller reads: each of the two readers keeps the sentence it had, "it
holds more than <limit> bytes", and each caller keeps what it makes of that
sentence. The lane tools and `workload-inputs` print it. `read_or_none` of
`evidence.rs` in that directory, which reads the files a receipt binds,
takes a file that the reader refuses for one that is absent or changed, so
credit answers `unbound-input` and says that the file "changed since the
receipt or is missing". One ending changes, for a file that the judgment of
the size refuses. Where the buffer found no room below the limit, the reader
ended an oversized file as "<n> more bytes do not fit in memory", which some
callers keep apart from a refusal of the file and which ends some commands
as a crash. The reader now ends such a file by the limit's sentence, and the
caller by its answer to that: a refusal of the file, and for a file that a
receipt binds the refusal `unbound-input` in the place of the fault. An
oversized file that tells no position, and one that its status gives no more
than the limit, still end by the buffer's sentence where it finds no room
ahead of the limit.
