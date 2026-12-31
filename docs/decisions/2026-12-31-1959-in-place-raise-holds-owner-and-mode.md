# 2026-12-31. An in-place raise of the watermark log holds its file to the log's rule of owner and mode

`FileLog::write_slots` of
`crates/kestrike/src/storage/store/watermark.rs` holds its open file to
the log's one rule of owner and mode (`private`) ahead of its first
slot write, on the read of the file's metadata that gives it the
length, and returns `InvalidData` with the cause `Shared` where the
file is not the log's user's with mode 0600 and no special bit. This
adds to two entries of [Decisions](../DECISIONS.md): the entry of
2026-12-28 that opens "An in-place raise of the watermark log refuses
an open file of another length than its table's", whose first read it
uses, and the entry of 2026-12-21 that opens "The watermark log judges
a file's owner and mode by one rule at its admission and behind a whole
record", whose rule it applies at one more place. Every word of both
entries stands.

Reason. The log admitted a file under the rule and then wrote it in
place for as long as it kept the handle, with no further look at the
owner or the mode. A file whose mode gained a bit of the group or of
others behind the admission took each later raise: the log wrote marks
into a file that its own load refuses and that another account could
read. The rule says that the store writes nothing through a file that
is not exactly mode 0600.

What the raise reads. The user is the one the log held the file to
when it took it: the record, the seed and the reload each keep it
beside the open file (`Table`), so the raise makes no lookup of its
own and gains no call. The order is the name, the link count, then the
owner and mode, then the length, each ahead of the first slot, and the
name and the length again behind the sync. The raise reads none of the
file's bytes.

What a caller sees: behind a change of the file's mode or owner, the
next in-place raise returns `InvalidData` with nothing written and no
sync, the log drops its open file as behind every other error of the
in-place write, and the client withdraws under `Log`. A run of the
zone reconciler prints `the watermark did not record: the watermark
file is not a regular file of this user with mode 0600` and exits 3,
as it does behind the raise's other refusals. A file at mode 0600 of
the log's user is raised as before, in its inode, with one data sync.
The reconciler's guide names the owner and the mode among what a raise
in place looks at.

Limits. The look is one read ahead of the write: a change behind it is
met by the next in-place raise or the next load. A raise that replaces
the file whole publishes a new file and reads the old one's mode at no
point. The shared check of the name and the link count (`unshared`),
which the soak store calls as well, is as it was.
