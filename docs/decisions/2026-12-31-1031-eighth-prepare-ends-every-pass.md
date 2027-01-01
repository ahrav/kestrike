# 2026-12-31. An eighth PREPARE ends every deferral of the maintenance call that a longer body holds

A turn that takes a fragment of a longer body leaves the maintenance call for at
most four turns in a row, and for fewer where the eighth PREPARE behind the last
call comes first (`Owner::passes_maintenance`). This bounds the deferral that the
fragment holds, and no more. A full volume passes turns by a rule of its own
(`Owner::full_passes`), also behind the fourth. A turn that reaches the
maintenance stage makes no call while the rest between two calls lasts
(`MAINTAIN_REST_US`).

Reason: a full volume passes a call only while it holds free what eight PREPAREs
can claim. A fragment passed the call whatever their count, so uploads could draw
on the room under the marks that no reading had granted them.

A PUT that begins to wait ends the deferral too, in the turn in which the owner
takes it as a waiter, whatever it waits for (`run_wait_woke` in `net/owner.rs`).
One that found no free run has a call in each turn behind that one as well. One
that waits for the journal alone has that one call and no further one: its claim
has tried no run, so it carries no mark of a missing run. The call gives the
journal no room. That comes with the journal's open, the end of its writes and
the ends that a store step raises. The call is kept because it costs one call for
each such PUT, and to tell the two waits apart would take a second word beside
the one that already ends the stage's rest.

The bound on a fragment's deferral stays a count of turns and takes no time
bound beside it: a turn that takes a fragment does the owner's work, and four of
them stand behind one call however long they take. The followed body keeps its
bound of 32 microseconds. No drive was read under this change.
