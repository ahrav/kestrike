# 2026-12-31. An eighth PREPARE ends every deferral of the maintenance call that a longer body holds

A turn that takes a fragment of a longer body leaves the maintenance call for at
most four turns in a row, and for fewer where the eighth PREPARE behind the last
call comes first (`Owner::passes_maintenance`).

Reason: a full volume passes a call only while it holds free what eight PREPAREs
can claim. A fragment passed the call whatever their count, so uploads could draw
on the room under the marks that no reading had granted them.

The bound on a fragment's deferral stays a count of turns and takes no time
bound beside it: a turn that takes a fragment does the owner's work, and four of
them stand behind one call however long they take. The followed body keeps its
bound of 32 microseconds. No drive was read under this change.
