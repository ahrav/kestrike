# 2026-12-31. A reset refuses a root that holds an owner's directory beyond the owners its configuration counts

`reset_swept` of `crates/kestrike/src/host/provision.rs` looks, behind
the root's lock and ahead of every owner's lock, at each name
`owner.<k>` from the count of owners its configuration names up to the
most that one drive takes (`Provision::uncounted`). The look opens each
entry that stands at such a name through the root's descriptor, without
following a link, and reads its metadata; it opens none for data and
takes no lock of such a directory. Where an entry stands at such a name
the reset refuses, names each, and resets neither the store nor an
installed record. Its line names no removal: it tells the operator to
reconcile the layout with the configuration and to keep the key file,
the configuration and whatever shows a binding. A configuration of one
owner counts no `owner.<k>`, so every such name is beyond its count.

A count above the most that one drive takes is refused ahead of that
look and of every owner's lock, and is not clamped: `owners=9` loads
where the endpoints fit, the look beyond such a count visits no name,
and the reset's loop took the lock of each of the nine directories and
removed their local records, the one at `owner.8` among them, a name
that no drive has. The line tells the operator to correct the count.

Reason: a reset removes the local records of the owners that its
configuration counts and empties the one store, which held every
owner's shard. Behind a count that was lowered from four to two it left
`owner.2` and `owner.3` as they stood, their authority records among
them, beside a store that held nothing of theirs any more: each record
named a tenure of the ended cycle, which is the harm the reset's own
text gives for the owners it does clean.

The other choice, cleaning those directories too behind their locks,
was not taken. A reset removes what the configuration it was admitted
under names and no more; a lab word that cleaned directories which no
configuration names would remove records on a guess. The refusal
leaves the layout with the operator. Its line advises no removal by a
name alone, since the name says nothing of what stands there. A key
file or a configuration can be placed at an owner's name: raising the
count makes no directory of it, and taking it away breaks the path that
names it. And that a directory stands there says nothing of whether the
binding its record shows can be discarded.

What a later start of such an owner reads: behind the refusal, its
record as it stood, in a root whose store the reset did not empty. The
refusal does not further change how the record and the store stand to
each other, and it establishes no agreement between them. Once the
count is raised far enough to cover every entry, where every other
check passes, and a reset has ended well, a start reads no local record
there, as the start of any owner behind a reset does.

Limits:

- The look is at names. An entry of any type at a name beyond the count
  refuses, an empty directory, a file and a link that leads nowhere
  among them, and a directory of an owner under another name than
  `owner.<k>` is not seen.
- The count is the one of the configuration the reset was admitted
  under. A count that is raised far enough leaves no entry beyond it,
  and the reset then cleans each owner the count names, as before; a
  count raised by less refuses for the entries that stay beyond it.
- The refusal stands ahead of every owner's lock, so no owner's
  directory is swept and no lock file is made behind it. The root's
  directory is swept by the acquisition of the root's lock, which the
  command makes ahead of the reset, so the line says that the store and
  the installed records are not reset and does not say that nothing is
  removed.

The case, of `crates/kestrike/src/host/provision_tests.rs`:
`a_reset_of_a_root_that_holds_owners_beyond_its_configuration_s_count_removes_nothing`
makes a root of two counted owners that holds `owner.2` and `owner.3`
with a record in each, and reads the refusal, every record and a staged
file of a counted owner as they stood, and the two directories beyond
the count unchanged; with the count at four the reset removes each
record.
`a_reset_under_a_count_above_the_drive_s_most_owners_refuses_and_removes_no_record`
counts nine owners over nine directories and reads the refusal, every
record of the root and of the two owners as it stood, and the ninth
directory with its record's bytes and no lock file.
