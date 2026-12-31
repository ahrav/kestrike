# 2026-12-31. A report entry never holds a refused recovery beside a refused load

`VolumeEntry::held_load` reads no entry whose recovery part has the
outcome `refused` as a held load's. That holds for metadata `unloadable`
as it held before for `collided` and `metadata-failed`. The decoder of
the host report therefore refuses an entry of phase `held` that carries a
tenure, a recovery refused with next step `hold`, and a load's refusal.
The rule `held_restart` of the report's contract says the same.

Reason: a load runs behind the recovery that acquired the entry's
tenure, and that recovery completed. An entry that names both refusals
would state two causes for one held process. Until this change such an
entry passed as a held load's unless the recovery was refused at one of
the two bump holds, and beside a refusal of the lineage arm the pages
`hold-recorded-holder` and `load-refused` would both fire on it. A
reading of the host code found no path that builds the entry: `recover`
marks the recovery completed where it returns the tenure, and the
bring-up copies that part.

The report stays at schema 16. Its contract freezes the decoder's rules
at the first sealed report of a production build, and no production build
exists: a default build compiles no constructor of the host gate. The
decoder refuses one more encoding, which no builder writes, and accepts
none that it refused before.
