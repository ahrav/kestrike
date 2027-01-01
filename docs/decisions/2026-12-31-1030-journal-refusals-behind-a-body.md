# 2026-12-31. A PUT refused for the journal behind its written body counts with those refused ahead of it

`entries.put_refusals.journal` of the host's report holds both counts of the
owner: PUTs refused ahead of their grant, and PUTs whose body was written and
whose record found no journal room by the end of its wait (`record_refused`).

The status that the client gets names the last observed reason of the wait:
`ObjectPressure` where the journal had too little room, `Contended` where a
required journal had not opened. The end of a wait reads the journal no further,
so the status shows what the owner last observed and not how the journal stands
at that moment: a journal that opened behind the last reading still leaves
`Contended`.

Reason: for one cause the client reads the same status in both counts, and an
operator asks one question of the field: how many PUTs did the journal turn back?
A field of its own would have raised the report's schema number for a share that
the owner's PUT report states already. The field's sentence changed and its place
did not, so the schema stays 16.
