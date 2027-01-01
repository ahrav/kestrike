# 2026-12-31. The byte rows of failed reads and writes stand aside for a known wide count

The guard of `read-failed-byte` and of `write-failed-byte` asks whether
the same entry states the wide count of the same commands:
`{"field": "entries.read_failed", "known": true}` and the same of
`entries.write_failed`. A count of 0 is known, as is every whole number
that is not negative; a member that is absent, null or anything else is
unknown. The validator takes `known` in a guard alone, true alone, on a
delta row alone and on a number of the row's own series alone, so it
refuses a guard on the report's schema.

An entry that the guard sets aside is not skipped. The byte row reads
its own count there, so the tenure keeps its highest reading, and takes
the entry as a report with no rise, as it takes a report that omits the
entry: its latch ends and it fires nothing. The latch thus ends at the
first accepted report that shows the row no rise, and the highest
reading of a tenure never ends. Reason: while a set-aside entry changed
nothing of the row, one failure could raise two tickets behind a report
that omitted the entry, and a new owner's first failure could raise none
behind a healthy tenure whose entries were all set aside.

Reason: the guard listed report schemas 13 to 16, and a schema names the
form in which an agent seals a report and not the form of each entry's
counts; two builds can seal one schema. An agent that seals one of those
schemas and reads link version 13 seals such an owner's entry with the
byte count alone. The byte row was then set aside and the wide row had
no count to read, so failed commands raised no ticket, where an agent
that seals schema 12 raised the same failure by the byte row. A guard on
the count also needs no change when a schema is added.

This replaces the guard that listed schemas and the filter form that
took schema numbers, which no other row used. The catalog's `version`
stays 1, as when its closed row shape gained other members. An evaluator
outside this repository has to read `known` ahead of a catalog that
states it.
