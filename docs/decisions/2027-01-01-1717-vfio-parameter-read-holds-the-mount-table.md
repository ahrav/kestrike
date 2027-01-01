# 2027-01-01. A start's read of VFIO's no-IOMMU parameter holds the parameter's path to the mount table, and a parameter that a mount covers is no reading

The native port's read of VFIO's module parameter
`enable_unsafe_noiommu_mode` (`PosturePort::vfio_no_iommu` for `Host` in
`crates/kestrike/src/native/dma.rs`) passes the parameter's path through
`Host::kernel` of `crates/kestrike/src/bind/identity.rs` ahead of its
open. Both reads of a start go through that reader: the read ahead of the
arena (`DmaObserved::read`) and the registration's mode step
(`ArenaRegistration::register_with`). The reading is `None` where the
bind module's rule counts the path as covered, where the calling thread's
mount table cannot be read, and where the table fails its check. Behind a
path that passes, the parameter reads as before: an absent parameter is
the mode off, an open that fails otherwise and a read that gives no byte
are no reading, the byte `Y` is the mode on and another byte the mode off.

`Host::kernel` goes from `pub(super)` to `pub(crate)`. No other line
under `crates/kestrike/src/bind/` changes.

What a caller sees: a start in a mount namespace where a mount stands
over the parameter, over a directory that leads to it below `sys`, or
over `sys` as anything but the whole `sysfs`, and a start whose thread's
mount table does not read or fails its check, reads `vfio_no_iommu: None`.
Ahead of its arena such a start returns `StartError::Dma` with both
readings, and a registration refuses at its mode step. Before, the start
read an absent parameter beneath the mount as the mode off and went on
where the IOMMU class listed a unit. A kernel without the parameter, on
a path no mount covers, still reads as the mode off, so a host with a
guest IOMMU unit and no such parameter still starts. A mount beside the
parameters' directory refuses nothing.

The invariant: the posture is observed, never inferred. A start and a
registration go on only under a posture whose two host observations are
the kernel's own readings.

Reason: beneath a mount an absent parameter says nothing of the kernel's
mode. A VFIO that ran without an IOMMU read as one that does not, the
start passed its read ahead of the arena, and the registration admitted
virtual addresses on the same reading, so devices got addresses under a
posture the start's policy forbids. The class's read beside it already
refused a cover; the parameter's did not. The cover has one judgment in
the tree, the bind module's, and the reader stands in the native module,
so the judgment is made visible to the crate and not written again.

This narrows the limit of the entry of 2026-12-26 in `docs/DECISIONS.md`
that opens "The native bring-up holds a start's DMA policy to the host's
posture ahead of its arena". Of that limit's two clauses the first no
longer holds: a parameter that a mount hides is no reading. The second
stands for the kernel's own file: any byte but `Y` reads as the mode off.
The kernel writes `Y` or `N` with a newline. Other content needs a file
placed over the parameter, which is a mount over it and so no reading.

What it costs: each read of the parameter reads and checks the calling
thread's mount table once more, beside the class's read, which does the
same. Both stand at a start's two reads of its posture and on no path
that serves a request.

Not shown: the cover is judged by the mount table as read at that
moment, under the bind module's stated limit that a table which is itself
another file system's text is outside the guard. The parameter is opened
by its path behind the judgment, and nothing holds the place between the
two, so a mount made or a value changed behind the read is not seen. The
registration's fresh read narrows that span and does not close it. The
cases run over a scratch host whose mount table is a file; no case
mounts over the running host's parameter.

Rejected:

- A second judgment of a cover in the native module. Two rules for one
  question drift, and the bind module's is the one its cases hold.
- A reader of the parameter under `crates/kestrike/src/bind/host.rs`
  beside `Host::guest_iommu`. It moves the decoder into the bind module
  for the same judgment, at more lines there than one word.
- The binder's own read of the parameter (`Binder::vfio_ready`), shared.
  It trims the whole text and bounds it, so it reads text behind `Y` and
  an oversized value otherwise than the decoder does, and the binder
  keeps one mount table for its whole check.
- A decoder that takes the kernel's two encodings alone. Behind this
  decision other content stands only under a mount, which already gives
  no reading.
