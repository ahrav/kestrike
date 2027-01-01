# 2027-01-01. Report schema 17 moves the readers first: this build reads schemas 9 to 17 and writes schema 16, and the build that writes schema 17 lands one release later

`READS` is (9, 17) and `SCHEMA` 16 in `crates/kestrike/src/failover/report.rs`.
The link between an owner process and its host's agent stays at version 17
with the read range 10 to 17, since an entry is the same under both schemas.

A schema-17 report is a schema-16 report with 17 bytes more at the end of
its host part, the gauge `detector.declared`: a flag byte, `used` and
`limit`. `used` counts the declarations that stand at the host's detector,
the host's own among them while it reads unhealthy, up to `limit`, the
count from which the detector nominates on declared evidence only with votes
of a second observer class. Every entry, every second owner's part and every
label table stands as it was. A report of schemas 9 to 16 reads the gauge as
unavailable, which is no count of 0. No producer of this build states it,
and a host part that states it seals as schema 16 without it.

REPORT-BOUNDED stays at 94,208 bytes. The longest report that a reader takes
is 93,180 bytes, where the entry of 2026-12-30 on schema 16 in
[Decisions](../DECISIONS.md) gives 93,163: 1,028 bytes stay free at 128
entries, 8 an entry. That entry stands for schema 16, and this decision
replaces nothing else of it.

Two readers follow in the same release. The guard of the alarm rows
`read-failed-byte` and `write-failed-byte` names schema 17, so a rise in a
report of schema 17 never fires both rows of a pair. The guard reads the
report's schema and not the entry. An agent can carry the entry of an owner
process at link version 13 in such a report, with the byte count and no wide
one, and then a rise fires neither row: an operator reads the byte over two
reports, and the silence of the two rows clears no fault. The word `report`
of `kestrike-reconciler` prints the gauge of a report of schema 17, and prints
a report of schema 16 as before.

Reason: with three declared peers the detector part of a report can read 0
suspected and no dwell, as it can with none, so those two readings do not tell
the cases apart. With a reader ahead of the writer, the deploy gate admits
this build beside the build before it and beside the one that writes schema
17. A build that moved both at once would be refused `incompatible` beside
every build before it. The gauge stands at the end of the host part and not
beside the detector's other members, so each earlier member keeps its offset
in the host part and in an entry. The entries and the tag stand 17 bytes later
in the frame.

The cost: one release in which no report holds the gauge. Limit: a zone that
skips this release meets the gate's refusal `incompatible` at the build that
writes schema 17.
