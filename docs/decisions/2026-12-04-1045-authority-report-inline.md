`Volume::authority_report` is `#[inline(always)]`. Reason: the report is
a value of twelve fields and 120 bytes that the function writes through a
pointer, so a caller that keeps it copies it again, and beside the release
profile's one codegen unit the read of a serving owner's report took more
instructions than under 16 units, part of them in the function's own
body, where the compiler read two of the authority's fields a second
time. Inlined, each caller builds the report where it keeps it and reads
only the fields it uses: the status read and the owner's report entry both
take fewer instructions and less time than they did under 16 units. The
cost is the body's text once for each of the owner's six reads of it.
