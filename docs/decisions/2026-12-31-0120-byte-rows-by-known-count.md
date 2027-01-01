# 2026-12-31. The byte rows of failed reads and writes stand aside for a known wide count

The guard of `read-failed-byte` and of `write-failed-byte` asks whether
the same entry states the wide count of the same commands:
`{"field": "entries.read_failed", "known": true}` and the same of
`entries.write_failed`. A count of 0 is known, as is every whole number
that is not negative; a member that is absent, null or anything else is
unknown. The validator takes `known` in a guard alone, true alone, on a
delta row alone and on a counter of the row's own series alone, so it
refuses a guard on the report's schema and on a shard's number, and it
holds a byte row of the four to the wide count of its own command.

The four rows of failed reads and writes state `command_counter`,
`read` or `write`, and the two rows of a command fire from one mark. A
report's reading of a command is the wide count where the entry
states one, and the byte count otherwise. The mark is the highest
reading of the tenure, whichever count gave it and whichever boot
of the agent sealed it. A reading above the mark raises one ticket,
from the row of the count that was read, and moves the mark there;
the other row fires nothing on that report. A first reading is the
baseline, or counts from zero where the monitor holds the report of the
same boot one sequence below it and that report held no entry of the
shard and tenure. A baseline at its count's largest value is a floor:
a reading below its own count's largest value and no lower than the
floor anchors the mark and raises no ticket for a rise. A report that
omits the entry leaves the mark as it stands. A row also fires on
each report whose reading is its own count at that count's largest
value, 254 or 4,294,967,294, since a count that stands there cannot
show a rise. Neither row holds a latch, so each rise fires (`again`
0). Reason: while each row kept a memory of its own, a rise that one
row read was unknown to the other. Where the entries of one tenure
changed their form, a failure raised no ticket where the wide row
took it as its first reading, and raised two where the wide row still
held an older reading or where an entry stated the wide count alone
and the byte count came back behind a report that omitted the entry.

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
outside this repository has to read `known` and `command_counter` ahead
of a catalog that states them: two rows that it ran as deltas of their
own would lose and double the tickets named above.
