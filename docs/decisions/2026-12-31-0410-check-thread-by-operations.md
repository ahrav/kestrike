# 2026-12-31. An `ebs` owner asks its body-check thread from 64,000 stated operations a second on

An owner of an `ebs` volume asks one body-check thread where its file states
more than 2,980,000,000 bytes a second and at least 64,000 operations a second
(`AttachShape::body_checkers` and `AttachShape::BODY_CHECK_OPERATIONS` in
`crates/kestrike/src/storage/device/shape.rs`). A file that states no rate asks
none. An owner on `nvme` keeps its three threads and one on `hdd` has none.

Reason: the thread polls without rest, so it holds a second processor at every
load. The gain was read on a volume whose stated operations lie far above the
bound, record held by the campaign. A file states the same bytes for a volume of
16,000 operations, whose owner held that processor too while the bytes alone
decided. A start gives the thread of an `ebs` owner a processor that is free then,
and the host's table of owner budgets names it until that owner ends. A later
start takes other processors while its permitted set has them, and polls on this
one where no other is free.

What a volume below the bound pays: its owner's thread checks each body itself.
Where large bodies fill a volume that states more than those bytes, that thread
is the limit and not the volume.

What a host sees: such an owner needs two permitted processors for three, its
line reads `body_check_threads=0`, and it names no lack of a thread.
