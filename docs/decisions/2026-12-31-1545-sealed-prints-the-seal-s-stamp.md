# 2026-12-31. `kestrike-reconciler sealed --field` takes the five names of the seal's stamp

`sealed --field <name>` takes, beside the names under `zones.`, the five
names that the reconciler status contract holds outside `zones.`:
`sealed_at_us`, `sequence`, `writer`, `writer.boot` and `writer.host`
(`Field::named` in `crates/kestrike-reconciler/src/part.rs`). Each prints
that member of the accepted status on one line, as the contract's cases
write it: the two numbers as JSON numbers, `writer.boot` as 32
hexadecimal digits in a JSON string, and `writer` as the object of both.
The whole part that the word prints with no `--field` stays the object
that `status.json` prints as `part`, byte for byte. A status that holds
no part of the configuration's zone ends 1 for a name of the stamp as
for every other name. This extends the entry of 2026-12-29 in
`docs/DECISIONS.md` that opens "The reconciler has two read-only words
more", whose sentence on a `--field` name it widens by the five names;
no word of that entry changes. The decision was made in place of the
repository's owner, with the change that lets an operator read the
seal's stamp through the word.

How the stamp is read. `StatusKey::sealed_part` of
`crates/kestrike/src/failover/report/status/codec.rs` returns the stamp
of the status it accepted (`Stamp`: the writer, the sequence and the
seal time) beside the part of the zone, so one read of the file and one
verification give both, and no source outside the status module names
the status reader or the decoded status. The two invariants of the
obligation catalog that state what the word prints and what production
code takes of a status gain the words for the stamp
(`a-operator-viewers-read-and-write-nothing` and
`reconciler-status-codec-bounded-labelled-and-authenticated`).

Reason. The status files stay in the state directory after a run ends,
and the word printed a field of a status of any age at exit 0 with
nothing in its answer to show the age. The form is the smallest that
shows it: it leaves the default output and every reader of it alone.
The stamps of one run of the service do not fall, so where both reads
lie in one continuous run over one state directory, a stamp read
ahead of a field bounds the field's seal time from below and its age
from above: the field is of a status sealed at that stamp or later.

Not chosen. A header on the whole part changes the bytes that every
reader of the part takes. A `--field` that may stand more than once
widens the command line for one read's sake. A further function of the
status module, beside the two that production code calls, verifies one
file twice.

Limits. The stamp is the writer's wall clock as it read at the start of
the tick that sealed, or a higher stamp that the run held, its own last
one or one microsecond above the stamp of the seal it accepted at its
start. It is no time of the publish, and the
runbooks call it weak evidence against a stepped clock: the journal's proof
of a publish stays the runbooks' proof, and the stamp is one read more
beside it. The bound's premise is one continuous run of the service over
one state directory. Across a restart of the host or of the service
between the two reads, or a changed state path, the pair is discarded
and read again: a start can take up an earlier seal than the one a read
saw, as behind a loss of power between a publish's rename and the
directory's sync, and it prints no line for a seal it accepted; a run
that found no seal at its start, or one it could not read or refused,
says in its journal that its seals carry the wall clock's reading. The
bound is on the stamps' values, and no case holds it against a loss of
power. Two runs of the word are two reads of the file, between which
a running service can publish; the order above, the stamp first, is
what keeps the pair a bound.
