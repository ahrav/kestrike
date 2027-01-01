# 2026-12-31. A held load's shape never carries a refused recovery

`VolumeEntry::held_load` reads no entry whose recovery part has the
outcome `refused` as a held load's. That holds for metadata `unloadable`
as it held before for `collided` and `metadata-failed`. The decoder of
the host report therefore refuses each entry of phase `held` that
carries a tenure, a recovery refused with next step `hold`, and a load's
refusal. The rule `held_restart` of the report's contract says the same.
An entry with no tenure or with another next step decodes as before, and
no shape names it.

Reason: a load runs behind the recovery that acquired the entry's
tenure, and that recovery completed. A final entry that names both
refusals would state two causes for one held process. Until this change
such an entry passed as a held load's unless the recovery was refused at
one of the two bump holds. Beside a refusal of the lineage arm the page
`hold-recorded-holder` and the ticket `load-refused` would both fire on
it. A reading of the host code found no path that builds the entry:
`recover` marks the recovery completed where it returns the tenure, and
the bring-up copies that part.

The report stays at schema 16. Its contract freezes the decoder's rules
at the first sealed report of a production build. No host that this tree
ships seals a report in production: the shipped builds compile no
constructor of the host gate. The tree shows no history of a deployment
outside it, and a production build that had sealed any report would ask
for a new version. The decoder refuses one family of encodings more,
which no builder of this tree writes, and accepts none that it refused
before.
