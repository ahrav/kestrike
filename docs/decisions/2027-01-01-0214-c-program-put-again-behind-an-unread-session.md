# 2027-01-01. The C program's step `put` puts its object again behind an attempt that ended published under a session it did not read, and answers with its last attempt that ended published

The ruling was made in place of the repository's owner. It replaces one clause
of point (1) of
[the decision on the C program's `put`, `get` and `status` behind an owner change](2026-12-30-2345-c-program-put-get-status-behind-owner-change.md):
that the step submits again "until one attempt ends published or the step's
limit leaves no time for a further one", which ended the step at its first
attempt that ended published. The rest of that entry stands, and the older
file stays as it is. Its point (2) holds for each attempt: for a put that it
published the service reads the completion's deciding endpoint and that
endpoint's row, ahead of the submit of the request that published and behind
its completion, and states the session only where both reads hold the same
active one.

## The clause as it now holds

Behind an attempt that ended otherwise than published, stopped or contained,
and behind an attempt that ended published under a session it did not read,
the step `put` of `crates/kestrike-c/native/c_client.c` (`put_again`) rests
5 ms and submits the same key, version and bytes as a new write, inside the
step's one deadline. It does so until one attempt ends published with one
session at both of its reads, or the step's limit leaves no time for a further
attempt. A submit that the table refused for another cause than a full table
ends the step.

The step read no session for a published attempt where its two reads of the
deciding endpoint's row differ, where the row holds no active session, where
the completion names no endpoint, and where a read of the rows holds no row of
that endpoint, as one whose call did not answer.

The step answers with the ending of its last attempt that ended published,
where one did, and with that attempt's owner; else with the ending of its last
attempt. The reply's put fact and its `us` are of that attempt, which need not
be the last, and `attempts` counts every attempt. A put that an owner
published replies `ok` with no `refused`, also where later attempts did not
publish.

The retry is the program's own and stands in the loop that holds its other
retries. The library sends no put again, and no line of the library or of the
hosted client changes.

## Reason

The step returned at its first attempt that ended published, whatever it read
of that attempt's session. Take an owner that is started again cold at its
endpoint, whose successor's session is activated between the put's read of the
rows ahead of its submit and the put's admission. The successor publishes the
put, the two reads differ, and the service states no session. It then sees no
owner change at that endpoint, and the `get` behind the put fails with
`check:get` on the cold owner's misses, with a cache that did nothing wrong. A
good run of the exercise through the C entry could so read red. No wrong run
passed by it.

The hosted program's word was changed for the same road, by the entry of
2026-12-30 in `docs/DECISIONS.md` that opens "The program's word `put` puts
its object again behind an attempt that ended `Published` under a session it
did not read". The C program's request steps follow the hosted program's
behind an owner change, as `docs/agents/c-interface.md` states, so the step
takes the same rule and the same answer in each ending.

A further attempt is a new write of the same object by the exercise's one
writer. Where it publishes, it costs one rest and one more put of the object.
It need not publish: the step then puts again to its limit and answers with
the attempt that published.

## What stays, accepted

The step still returns a put with no session read where it ends ahead of an
attempt that published with one session at both reads: at an attempt that
ended stopped or contained, at a submit with no completion, and at the step's
limit, which leaves no time once the rest of 5 ms would reach it. The start
then sees no owner change at that endpoint. Closing that asks a second
mechanism, a status text for a session that was not read, for a window of one
rest; the entry on the hosted word accepts the same endings for the same
reason.

One difference from the hosted word is kept. `put_again` leaves the owner's
status of the latest failed attempt in its out-parameter also where an attempt
published, and the step prints it beside no put that published; the hosted
word returns none there. The two replies are equal.

## Limits

No case starts a runtime. The cases run the step over the stand-in's scripted
owner (`crates/kestrike-c/tests/c_client/scripted.c`), which keeps what a put
published, holds one request at a time and moves a clock of its own. Its acts
`cold` and `moved` together give the road above: the owner keeps none of the
objects it held, and a session is activated inside the next put that
publishes. So the cases show the program's step over the header's calls and
nothing of the request driver. No run on hardware and no cold restart on a
real host stands behind this entry.
