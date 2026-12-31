# 2026-12-31. The byte rows of failed reads and writes stand aside for a known wide count

The guard of `read-failed-byte` and of `write-failed-byte` asks whether
the same entry states the wide count of the same commands:
`{"field": "entries.read_failed", "known": true}` and the same of
`entries.write_failed`. A count of 0 is known. The validator takes
`known` in a guard alone, true alone and on a number alone.

Reason: the guard listed report schemas, and a schema names the build
that sealed a report. An agent that reads link version 13 seals such an
owner's entry with the byte count alone, under its own schema. The byte
row was then set aside and the wide row had no count to read, so failed
commands raised no ticket. A guard on the count also needs no change
when a schema is added.

This replaces the guard that listed schemas and the filter form that
took schema numbers, which no other row used. The catalog's `version`
stays 1, as when its closed row shape gained other members. An evaluator
outside this repository has to read `known` ahead of a catalog that
states it.
