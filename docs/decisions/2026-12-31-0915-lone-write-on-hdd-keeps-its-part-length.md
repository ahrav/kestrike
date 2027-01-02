# 2026-12-31. A lone large write on `hdd` keeps parts of 32,768 bytes at every transfer grant

A large write that finds no other write at an `hdd` volume leaves in parts of an
eighth of the transfer that the controller grants, and of no fewer than 32,768
bytes (`few_part` in `crates/kestrike/src/storage/device/spdk/disk.rs`,
`JOINS_FROM` in `crates/kestrike/src/storage/device/parts.rs`). So such a write
leaves in up to eight parts at a grant of 262,144 bytes and in up to four at one
of 131,072. This holds where the queue pair is long enough for the plan's parts.
Behind a short one, such as one of 64 entries, a write leaves in the parts that
stand free, up to four, as the sizing page states.

Reason: an `st1` volume counts a write under 32,768 bytes as an operation of its
own. An eighth of a shorter grant lies under that length, and each part of the
write would then cost the volume an operation.

The other choice was to cut a lone write in eight at the grant of 262,144 bytes
alone and to give it the parts of a write beside another at each shorter one. A
lone write of 131,072 bytes would then leave in two parts. The floor keeps the
part length that the full grant has.

What stays open: the recorded `st1` volume grants 262,144 bytes. The shorter
grants are held by cases over the scripted controller, and no run has compared
the two choices on a volume.
