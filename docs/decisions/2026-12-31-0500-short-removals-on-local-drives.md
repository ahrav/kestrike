# 2026-12-31. An owner of a local drive names a removed object in its journal by allocation and session, and an owner on `ebs` or `hdd` by its whole identity

An owner on `nvme` writes journal kinds 7 and 8, which name the object that went
by its allocation and its session. An owner on `ebs` or `hdd` writes kinds 2 and
3 as before, and its journal stays the same byte for byte. A case holds one
history on a plan of each kind to that. The word is
`AttachShape::shortens_removals` in `crates/kestrike/src/storage/device/shape.rs`.

The plan hands the storage that word (`VolumeConfig::short_removals`). The storage
makes its journal with it, and the plan counts the removals of a journal block by
it (`watermarked` in `crates/kestrike/src/host/plan.rs`). So the units that a plan
keeps for removals whose blocks are not yet durable always fit the form that its
owner writes. At the largest object an owner on `nvme` keeps 20,035 units for
them where one of the long form keeps 6,931.

The format table names no kind. It declares the write of version 7 for the whole
build, since an owner of some kind makes it. The gate then refuses this build
beside each build that reads less, on every kind.

Reason: the measured runs of owners on `ebs` and `hdd` were made with the long
form, so those owners keep it. The reader of the short form stands one release
ahead of this build, so a zone rolls back to that release and keeps its saved
objects.

This replaces one sentence of `docs/DECISIONS.md`, in the entry of 2026-12-30 on
the journal kinds 7 and 8: that the build reads both kinds and writes neither.

Limits: a soak and the gated hardware tests build their own storage and write the
long form on each kind.
