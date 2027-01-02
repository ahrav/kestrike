# 2027-01-02. Through the C interface a stop that returned on a containment's notice returns a number of its own, `KESTRIKE_STOP_CONTAINED`, 5, and the interface's version moves to 7. This replaces one clause of the decision of 2026-12-30 that opens "Through the C interface a contained start returns its own number"

The clause replaced: "`kestrike_stop` returns `KESTRIKE_OK` with a
report whose outcome reads `KESTRIKE_OUTCOME_CONTAINED`, `held_present`
absent and `stages_present` present with the stages the start
completed; a report can be written only behind success, by the
interface's rule that a refusal writes nothing, so a number of the
stop's own for a containment would have been a second way to say what
the outcome says. Whether the process may end is read from that report,
in the header's table "When the process may end", where it was read
from the stop's return." That entry keeps its words, and its other
clauses stand.

What stands. `kestrike_stop` returns `KESTRIKE_OK` only where it read
its release, so `KESTRIKE_OK` from a stop says again, as the headers of
versions 3 and 4 said, that the network function is stopped and the
process may end, whatever else the report holds. A stop that returned
on a containment's notice returns `KESTRIKE_STOP_CONTAINED`, 5, the
next free number behind a contained start's, and writes the report it
wrote before, byte for byte: the contained outcome, no release stage
and, present, the stages the start completed. It is, beside a contained
start, the second answer other than `KESTRIKE_OK` whose call writes its
record. The header's table "When the process may end" gives its
decision for each number of a start and of a stop, and reads "stays
alive" for a number it does not name. The version moves from 6 to 7
with the header's constant, the boundary's constant, the table of
values and the load target's line. No record, no other number and no
exported name moves.

The words. Each sentence that the header, the C interface's guide, the
runbook on a client's key and the two obligation records held stands
as it stood. Where the stop's number makes one untrue, NOT KEPT stands
behind it with one input, what the code does on that input and the full
name of the case that holds it, and behind that a sentence on what the
number means.

Reason. The decision of 2026-12-30 gave the saving of one number as its
reason, and it overlooked a program whose source is older and is
compiled again. A program that was compiled for an older header and
only loads the newer library is turned away at its start by the version
word. A program whose source was written for the header of version 3 or
of version 4, where `KESTRIKE_OK` from a stop said that the process may
end, and that is compiled again over the header of version 5 or of
version 6, carries the new version word and starts. It then ends its
process behind a stop that returned on a containment's notice, where a
device can go on writing into memory that the kernel has given away,
and nothing in its build or at its start says so. With a number of its
own the return says what the report says, so such a source is right
with no change: it keeps its process alive behind every answer of a
stop but `KESTRIKE_OK`.

What a caller sees. A program built against the header of version 6
reads `KESTRIKE_START_CONFIG_RECORD` from its start and is rebuilt. A
source that read `stages_present` behind `KESTRIKE_OK`, as versions 5
and 6 asked, is right as it stands: that member reads as it read, and
behind `KESTRIKE_OK` it now always reads `KESTRIKE_ABSENT`. A source
that took every answer of a stop but `KESTRIKE_OK` for "stays alive"
is right as it stands. A source that named each answer of a stop and
ended its process behind the ones it did not name has to name
`KESTRIKE_STOP_CONTAINED`; the table's line on a number it does not
name says which way such a source has to fall.

Weighed and not taken:

- **The report alone, with a stronger sentence in the header.** The
  fault is a source that reads no sentence of the new header: it was
  written for another one.
- **`KESTRIKE_PANICKED` for the notice, as at versions 3 and 4.** A
  caller could then not tell a containment from a fault of the library
  and would read nothing of what the process still holds, which the
  decision of 2026-12-30 cured.

The two exercise programs and the first program keep their look at the
report's stages beside the number. Cases: through the boundary's call
under its guard, a stop on the notice returns the new number with the
report written, a stop that waits returns it on a notice that comes
meanwhile, and a stop that read a held release, with the stopped
outcome or the contained one, returns `KESTRIKE_OK`
(`native::hosted::boundary::calls_tests`); the first program with its
look at the stages taken out, and the service with both of its looks at
the report taken out, the stages' and the outcome's, still stay alive
behind a contained stop (the crate's `header` and `c_client` targets).
