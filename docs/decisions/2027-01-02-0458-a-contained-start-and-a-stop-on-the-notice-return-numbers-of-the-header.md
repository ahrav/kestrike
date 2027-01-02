# 2027-01-02. Through the C interface a contained start returns `KESTRIKE_START_CONTAINED`, 4, and a stop that returned on a containment's notice returns `KESTRIKE_OK`, each with its record. This replaces one clause of the entry of 2026-12-27 that opens "A dataplane fault of the hosted client that the runtime cannot prove stopped is contained by holding"

The clause replaced stands in `docs/DECISIONS.md` under "The hosted
client": "a contained start and a stop that returned on the notice
return the library's number for a failure inside it, since the header
binds neither to a number". That entry keeps its words, and every other
clause of it stands.

What stands in the clause's place, at version 6 of the interface
(`KESTRIKE_ABI_VERSION` of `crates/kestrike-c/include/kestrike.h`):
since version 5 `kestrike_start` returns `KESTRIKE_START_CONTAINED`, 4,
for a contained start and writes `kestrike_start_result`, the all-zero
token and the stages the start completed; and `kestrike_stop` returns
`KESTRIKE_OK` for a stop that returned on a containment's notice and
writes its report, whose `stages_present` reads `KESTRIKE_PRESENT`. The
library's number for a failure inside it, `KESTRIKE_PANICKED`, 2,
answers a panic that the library caught and nothing else.

Reason: the decision of 2026-12-30 that opens "Through the C interface
a contained start returns its own number" made the change with its
reason, that a caller could not tell a containment from a fault of the
library and read nothing of what the process still held, and it names
the entry of 2026-12-27 as amended. The entry of 2026-12-27 still reads
as it was written, and a reader who comes to it first reads a rule that
the header left at version 5. This entry replaces the clause by its
words, so that a search of the decisions for that clause finds what
stands now.

No number, layout, export or version of the C interface moves with this
entry.
