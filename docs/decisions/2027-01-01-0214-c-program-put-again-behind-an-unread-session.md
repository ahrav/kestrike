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
5 ms and submits the same key, version and bytes as a new write, until one
attempt ends published with one session at both of its reads.

The step returns at once behind an attempt that ended published with its
session read, behind one that ended stopped or contained, and behind a submit
with no completion, as one that the table refused for another cause than a
full table. Behind every other attempt it reads the clock twice, ahead of the
rest and behind it, and submits a further attempt only where the first read
stands more than the rest ahead of the step's deadline and the second still
ahead of it. The deadline so bounds the submit of each further attempt. It
does not bound the time at which the step returns: the step waits for each
attempt it submitted, and a rest can end late.

The step read no session for a published attempt where its two reads of the
deciding endpoint's row do not hold the same count of activations and the same
active session, where the row holds no active session, where the completion
names no endpoint, and where a read of the rows holds no row of that endpoint,
as one whose call did not answer. The rule compares the count and the session
and no other member of the row: a change of the row's state alone adds no
attempt.

The reply's put fact and its `us` are of the last attempt that ended
published and, where none did, of the last attempt, and the owner that the
status states is that attempt's. `attempts` counts the attempts and stands at
4,294,967,295 from that count on. Where an attempt ended published the reply
reads `ok` with no `refused`, also where later attempts did not publish.
Neither an attempt that ended unknown nor a failed reply shows that nothing
was published: an owner can have published a put whose attempt ended unknown,
and the step then replies `failed`.

The retry is the program's own and stands in the loop that holds its other
retries. The library sends no put again, and no line of the library or of the
hosted client changes.

## Reason

The step returned at its first attempt that ended published, whatever it read
of that attempt's session. The road the rule is made for, which follows from
the code and which no case and no run produced: an owner is started again cold
at its endpoint, and its successor's session is activated between the put's
read of the rows ahead of its submit and the put's admission. The successor
publishes the put, the two reads differ, and the service states no session. It
then sees no owner change at that endpoint, and the `get` behind the put fails
with `check:get` on the cold owner's misses, with a cache that did nothing
wrong. A good run of the exercise's cold arm through the C entry could so read
red. On that arm no wrong run passed by it; this entry says nothing of the
other arms.

The further attempt shows the start an owner change at that endpoint only
where the put before it stated a session there and the session that the
further attempt holds at both reads is another one. A start whose earlier put
stated no session at the endpoint sees no change by it. The time to the first
hit is stated behind a complete get alone.

The hosted program's word was changed for the same road, by the entry of
2026-12-30 in `docs/DECISIONS.md` that opens "The program's word `put` puts
its object again behind an attempt that ended `Published` under a session it
did not read". The C program's request steps follow the hosted program's
behind an owner change, as `docs/agents/c-interface.md` states, so the step
takes the same rule: which attempts it puts again, which attempt's put fact
it answers with, and that it states no `refused` beside a put that published.
The two agree in those three ahead of the hosted service's own check of a
containment. Where the runtime reads contained behind a step, the hosted
service answers `failed code=check:contained` in the reply's place. The header
gives no call that tells a contained runtime, so the C program makes no such
check: where a later attempt ended contained it answers `ok` with the earlier
publication. A C `ok` is no sign that the runtime still serves.

A further attempt is a new write of the same object by the exercise's one
writer. Where it publishes, it costs one rest and one more put of the object.
It need not publish: the step then puts again while the clock gives leave and
answers with the last attempt that ended published.

## What stays, accepted

The step still returns a put with no session read where it ends ahead of an
attempt that published with one session at both reads: at an attempt that
ended stopped or contained, at a submit with no completion, and where the
clock gives no leave for a further attempt, which is ahead of a rest that
would reach the deadline and behind a rest that ended at it or past it. The
start then sees no owner change at that endpoint. Closing that asks a second
mechanism, a status text for a session that was not read; the entry on the
hosted word accepts the same endings for the same reason.

One difference from the hosted word is kept. `put_again` leaves the owner's
status of the latest failed attempt in its out-parameter also where an attempt
published, and the step prints it beside no put that published; the hosted
word returns none there. Neither reply then holds a `refused`.

## Limits

No case starts a runtime. The cases run the step over the stand-in's scripted
owner (`crates/kestrike-c/tests/c_client/scripted.c`), which keeps what a put
published, holds one request at a time and moves a clock of its own. Its acts
`cold` and `moved` stand for the road above and do not produce it: the owner
keeps none of the objects it held, keeps the next put and ends it published,
and only then holds a further session in its row. A case so shows two reads
around a published put that differ, and not which session's owner published
the put. A put that the scripted owner publishes under a row with no session
is the script's own: the engine's client refuses a put while it holds no
active session. A rest that ends late is an act of the stand-in's clock, and
no case waits on the host's. So the cases show the program's step over the
header's calls and nothing of the request driver. No run on hardware and no
cold restart on a real host stands behind this entry.
