# 2026-12-31. A run of one owner reads the layout it plans from in the table and plans no volume as a fresh one, and its roll takes no file of another table, Region, host or state directory or of a request deadline that the table's open refuses

Ahead of its plan and of the owner lock, the `run` of a configuration of
one owner opens the table and sends it one read of the volume's record
(`lab_layout`, from `crates/kestrike/src/host/owner_store.rs`). A table
that does not open or answer ends the run with status 1. A table that
holds no record of the volume ends it with status 2, behind which the
supervisor starts no child. A run of several owners keeps the file store
and writes its ranges' first records there itself.

While the owner serves, the reread of its configuration ahead of a roll
(`reread` in `run/tenure.rs` of the owner program) loads the file once
and refuses, ahead of the plan, a file that names another table or Region
than the serving owner's, a file that names another host, a file that
names another state directory, and a file whose request deadline the
store client does not take, in the words of the table's settings
(`table::settings`). The two state directories are compared as the two
configurations hold their paths, with no read of the file system.

Reason: the layout is a value the start is planned from, and the seed is
its one writer. A run that planned a volume with no record as a fresh one
would serve a layout that no record states. The reread exists so that a
roll admits no file that the next start of the same host turns back. A
roll onto another table would serve records that no seed of that table
wrote; a roll onto another host's number would hold the volume under a
number other than the one the shard's record names its owner; a roll onto
another state directory would have the next start read another
directory's mappings, assignment and watermark log, or none; and a roll
onto a request deadline at or under the store client's floor would end
the serving tenure for a start that fails at the table's open, as each
start behind it would.

The reread judges the file alone, as before: the key file, the admission
of the file's places, the endpoint's caps and the layout against the
volume's record stay the next start's.

This narrows one entry of [Decisions](../DECISIONS.md) and replaces none.
The entry of 2026-12-28 that opens "The owner that the start plan builds
composes its own next start, the same plan again" says "A file that
loads and plans lets the roll go on, also where it differs from the
running one", and names `plan::judged` as the judgment. In the owner
program such a file is refused where it names another table, Region, host
or state directory than the serving owner's or a request deadline that
the store client does not take. The reader loads the file once and hands
the loaded configuration to `plan::judged`, which took a path and loaded
the file itself and takes a loaded configuration with this change. The
entry's reason for comparing the file with no volume stands, and so do
its limits.
