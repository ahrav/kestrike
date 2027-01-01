# 2026-12-31. A PUT refused for the journal behind its written body counts with those refused ahead of it

`entries.put_refusals.journal` of the host's report holds both counts of the
owner: PUTs refused ahead of their grant, and PUTs whose body was written and
whose record found no journal room by the end of its wait (`record_refused`).

A rise has one of two causes: the journal had opened and had too little room, or
a required journal never opened. The status that the client gets tells them
apart: `ObjectPressure` for the first, `Contended` for the second.

Reason: for one cause the client reads the same status in both counts, and an
operator asks one question of the field: how many PUTs did the journal turn back?
A field of its own would have raised the report's schema number for a share that
the owner's PUT report states already. The field's sentence changed and its place
did not, so the schema stays 16.
