# 2026-12-31. A pressed capture pass on `nvme` goes at 533 MB a second and lowers the journal's charge

While the journal presses a pass on a local drive, the pass takes a unit each
15,360 nanoseconds, and a journal block is charged three eighths of its bytes on
the recovery I/O share, the part that a unit is charged
(`AttachShape::pressed_share` in `crates/kestrike/src/storage/device/shape.rs`,
`Volume::price_units` in `crates/kestrike/src/storage/volume/checkpoint.rs`).
This replaces, for a pressed pass on `nvme`, the 400 MB a second of the entry of
2026-12-28 in `docs/DECISIONS.md` that opens "A capture pass takes the recovery
I/O share of its device kind".

Reason: a pass begins with half of the delta region left. Over 15.1 million
slots it took longer than an owner at its full rate takes to fill that half, and
every upload then waited until the pass ended. On one drive, two lives of each
build and 4,000,000 uploads of 1,000 bytes flat out, each evicting one object:

| | 400 MB, blocks charged whole | 533 MB, three eighths |
| --- | --- | --- |
| Longest upload | [measured, record held by the campaign] ms | [held] ms |
| Uploads sent again, first life | [held] | none |
| Least room in the region | [held] blocks | [held] blocks |
| Uploads a second, first life | [held] | [held] |
| A pass, first life | [held] s | [held] s |
| 99th percentile of a hit beside it, at half, first life | [held] us | [held] us |

Inside the last [held] s of a pass that percentile read [held] us for [held], too short a
time to judge by. Over 1.1 million slots nothing moved: [held] uploads
a second for [held]. The charge alone left a wait of 0.6 s in each
pass of a simulated owner.

What stays: a pass that nothing presses, `ebs` and `hdd` in each state, the order
of a pass's steps, and one unit command at a time on `nvme`. A policy is graded
where its fast interval is under a third of its paced one, which keeps `nvme` at
one command. The rule of a volume's region keeps 400 MB a second, so no volume
gets a shorter region, and the start's line names fewer blocks a second than such
an owner carries.

Limits: in simulation the wait comes back near 19 million slots, or where the
walk of the slots takes some 4.6 s. A longer region ends it as well. It needs a
new layout and a start that reads more, and it is not part of this.
