# 2026-12-31. A reset refuses a root that holds an owner's directory beyond the owners its configuration counts

`reset_swept` of `crates/kestrike/src/host/provision.rs` looks, behind
the root's lock and ahead of every owner's lock, at each name
`owner.<k>` from the count of owners its configuration names up to the
most that one drive takes (`Provision::uncounted`). The look reads each
name through the root's descriptor with no link followed and opens
nothing. Where an entry stands at such a name the reset refuses, names
each, and removes nothing; its line tells the operator to raise the
count of owners or to take the entries away. A configuration of one
owner counts no `owner.<k>`, so every such name is beyond its count.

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
leaves the choice with the operator, who names the owners by the count
or takes their directories away.

What a later start of such an owner reads: behind the refusal, its
record as it stood, in a root whose store the reset did not empty, so
the two still agree. Once the count covers the owner and a reset has
ended well, or the directory is gone, a start reads no local record
there, as the start of any owner behind a reset does.

Limits:

- The look is at names. An entry of any type at a name beyond the count
  refuses, an empty directory among them, and a directory of an owner
  under another name than `owner.<k>` is not seen.
- The count is the one of the configuration the reset was admitted
  under. A root whose count was raised holds no entry beyond it, and
  the reset cleans each owner the count names, as before.
- The refusal stands ahead of every owner's lock, so no owner's
  directory is swept and no lock file is made behind it. The root's
  directory is swept by the acquisition of the root's lock, which the
  command makes ahead of the reset.

The case, of `crates/kestrike/src/host/provision_tests.rs`:
`a_reset_of_a_root_that_holds_owners_beyond_its_configuration_s_count_removes_nothing`
makes a root of two counted owners that holds `owner.2` and `owner.3`
with a record in each, and reads the refusal, every record and a staged
file of a counted owner as they stood, and the two directories beyond
the count unchanged; with the count at four the reset removes each
record.
