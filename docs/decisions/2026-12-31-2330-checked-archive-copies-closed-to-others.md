# 2026-12-31. The `spdk-sys` build script's copies of the install's archives take no write from another account

`created` of `crates/spdk-sys/native/select.rs` gives the copy of an archive
the archive's permission bits without the write bits of its group and of
others, and adds the owner's read bit. The copy has neither of those two write
bits from its creation on. `crates/spdk-sys/build.rs` makes `archives.staged`
and, where it needs one, `archives.attempt` under its output directory, each
by a request for the Unix access bits 0700, which the run's umask can only
narrow. A parent's set-group-ID bit can stand beside them and gives no other
account a write. The one that it publishes as `archives` keeps its mode.

Reason: the script checks the copies, and the linker reads them later. A copy
took its archive's permission bits and the directories took the mode of an
ordinary new directory, so an account with a write bit there could change a
copy between its check and the link.

What a caller sees: `archives` is closed to every account but the build's user
and root. An install whose archives others can write still builds, since the
script refuses no archive for that. A copy gives its group and others no read
bit that its archive lacks, and it keeps the archive's modification time, as
before.

This adds to the entry of 2026-12-15 in [Decisions](../DECISIONS.md) that
opens "The `spdk-sys` build script links copies of the install's archives",
which states no mode and stands as it is.

Limit: the modes hold other accounts where the file system enforces them and
where no other account can replace a directory on the way to these copies, the
output directory and the three directories themselves among them. A process of
the build's user, or of root, can still change a copy.
