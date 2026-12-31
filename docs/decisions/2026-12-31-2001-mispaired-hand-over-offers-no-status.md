# 2026-12-31. A hand-over that names another shard or volume than the session gets no final status and no held-load line

A bring-up that ends short of `Live` is given a hand-over, which names the
shard and the volume of each status that the bring-up builds for its end:
the final status of a setup fault, of a held load, of a hold over a root of
an unsupported version, of a first format that the volume's guard held back
and of a suspended authority, and the parked status of a request to retire.
The line that a clock refusal writes to the hand-over's sink takes its
`shard=` and `volume=` from the hand-over as well.

From 2026-12-31 `bring_up` and `ended_short` in
`crates/kestrike/src/host/serve.rs` hold those two names once to the shard
and the active volume of the tenure's session, on each of the two short
paths: `bring_up` ahead of its first turn, for a setup fault, and
`ended_short` behind the last turn, for every other end. Under a hand-over
that names another shard or another volume the bring-up builds none of
these statuses, hands nothing over to the cell, retains nothing for the
cold fallback and writes no `line=held-load` record. The exit, the
fallback's verdict and the custody are those of a hand-over that names the
session. Until this decision only the parked status of a request was held
to the session.

In the line's place a reader of the journal finds the run's own
`open volume=<id> incarnation=<n> refused <cause>` line alone, which names
the run it was announced with and carries, for a clock refusal,
`LoadRefusal::Unrestorable cause=Clock` with the same `reason=` and
`sub_reason=`; no line then states a generation, an owner or an attempt for
the hand-over's shard and volume.

Reason: an entry under the hand-over's names states that the owner of the
named shard examined the named volume. Where the session that ended holds
another shard or another volume that is false, and the zone loop joins an
entry to a shard by its tenure, which another shard's record can hold as
well. The line's `generation=`, `owner=` and `attempts=` are the session's
and its `shard=` and `volume=` the hand-over's, so a line under such a
hand-over would mislead its reader in the same way. The driver builds its
hand-over from the inputs under which it read its role and acquired its
tenure. The comparison adds no refusal: it holds each status of a short
bring-up to what its session read, as the serving duties end a tenure
whose holder names another volume than its bump committed.

This replaces no decision.
