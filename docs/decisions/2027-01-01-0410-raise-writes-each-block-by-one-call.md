# 2027-01-01. An in-place raise of the watermark log writes each block of its file by one call

An in-place raise, `FileLog::write_slots` of
`crates/kestrike/src/storage/store/watermark.rs`, changes each 4,096-byte
block of the log's file (`BLOCK`) by one write call, from the block's
first changed slot to its last, in the file's order. This adds to the
entry of 2026-12-28 in [Decisions](../DECISIONS.md) that opens "An
in-place raise of the watermark log refuses an open file of another
length than its table's"; its checks, the errors of a write and the one
data sync stay.

Reason: a raise wrote each slot by a call of its own, with one data sync
behind all of them. A sync of another process, or the kernel's own
writeback, could send a cached block to the device between two of those
calls. A device that requires no stable pages could then read the block
while the next call changed it, and a crash ahead of the raise's sync
left a slot half changed. The next load refuses such a file on the
slot's digest, and a zone reconciler over it does not start. The fault
was found by reading; no device has shown it or its cure.

The read ahead of the writes: where unchanged slots stand between two
changed ones of a block, the raise reads that span from the file and
writes the unchanged slots back as read. Every read stands ahead of the
first write, so a read that fails ends the raise with nothing written.
That is a new way for a raise to fail: the read's error, `UnexpectedEof`
where the file was cut behind the look at its length. The log drops its
open file, as behind every other error of the in-place write. The client
stays withdrawn; its alarm is `Log` if it was clear before the write.

The log reads through the file its writer staged, so
`HeldDirectory::unnamed_with` of
`crates/kestrike/src/bind/held_directory.rs` opens an unnamed staging
file for reading and writing (`O_TMPFILE | O_RDWR`), for every caller.

Limits: on a file system that writes back in units above 4,096 bytes, as
one with a larger block does, two calls of one raise can change one
unit, and the fault stands between them. A write call that lands in part
can still end inside a slot. In either case, the load refuses the file if
a slot's bytes no longer match its digest.
