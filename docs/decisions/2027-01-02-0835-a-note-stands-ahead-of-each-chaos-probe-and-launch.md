# A pushed note stands ahead of each probe and each launch of the chaos contract

On 2027-01-02 we chose that a session of the chaos contract pushes a note
ahead of each start: each start of the tool `probe-fence` and each launch of
the harness. [The chaos guide](../agents/chaos.md) states the rule with the
fence check of "Run a scenario".

The rule:

- The note is a file under `chaos/loop/stops/` that names the fence, or the
  scenario and the run id, the time, and the revision at which the start
  runs. It goes up alone in its commit, from the tip of the campaign's branch
  that the pre-push hook last admitted, before the start.
- The push is the lock. An open note of a probe or a launch holds every other
  probe and every other launch on every worker. Of two such notes the earlier
  one in the branch's history goes first.
- Only the session that wrote such a note closes it, by a line: for a probe,
  the exit 0 that it saw and the blob id of the receipt. A note whose probe
  ended otherwise, and a note whose session is lost, waits for the lead.
- A credential fence whose probe was once not refused, or whose probe's end
  is unknown, stays held until a later probe of it exits 0 and a whole report
  of the contract check names it no more.
- That the contract check names no fence is read from a whole report alone,
  which the guide defines by the command's exit and its exact last line. A
  whole line that names a fence is read however the report ends.
- The look at the launcher's sources comes ahead of the first start of the
  launcher in the fence check, the validator's start among them.

What it narrows:

- An answer for the runs no longer lifts the probe or the finding of a
  credential fence that is held so, an end of the contract check that is no
  whole report, or a difference of the sources.
- A probe and a launch no longer start while another start's note stands
  open, whatever the receipt in the session's own tree reads.
- The validator of the fence check no longer starts on sources that differ
  from the reviewed ones.

It widens nothing. Every stop of the fence check stands as it stood, and no
sentence on who answers a stop changes.

What it costs: one commit and one push through the hook ahead of each start,
one behind it, and a wait for the lead behind each note that its own session
did not close.

Reason: the entry of 2026-12-24 in [Decisions](../DECISIONS.md) that opens
"The tool `probe-fence` records a fence's probe of the chaos contract" gave
up the file. A probe that was not refused leaves no receipt, and its one
line of cause stays with the session that saw it. The tool removes the
earlier receipt in one working tree alone. So a worker that is lost behind
that removal leaves every other worker with a receipt that reads as a fence
that held, and nothing tells the next worker of the probe. The note stands
on the shared branch before the start, so it is there whatever becomes of
the worker. No time ties a receipt to its note, since each worker reads a
clock of its own, so the session that saw the exit closes the note.

This continues that entry and replaces no decision.
