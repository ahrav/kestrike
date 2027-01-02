# 2027-01-02. Six rules that changes of December loosened stand again, one of them in a new form

Between 25 and 29 December 2026 changes of this repository loosened six rules
that stood before them. Three belong to the test programs that judge a recorded
run, and three to the product. Three readers of three makers, none of them the
maker of the changes' writers, held each old rule against its text, its code and
its cases. An old rule gives way only where all three find it false,
contradictory or impossible. At the first reading no rule got three such votes: all
three upheld rules 1, 2 and 4, and on rules 3, 5 and 6 they were divided, since a run
was missing. The runs were made on the same day, over simulated devices, and three
readers of three makers ruled again. Rule 3 gives way to the form that stands there.
Rules 5 and 6 give way only to words that ask for a record which no start has today, so
the refusal stands until such a record is written. The readers themselves ran no
case. Beside each rule stands what the code does today. It goes on doing so until
a change brings the rule back, and no claim rests on a loosened form.

1. **What damage excuses.** A start that takes up a saved set owes the members
   that the set retains, also where it installs nothing. A member is served by a
   live lookup answered behind the activation, at that tenure or a later one, that
   hits its key and label and completes the delivery of its exact bytes, with the
   client accepting both where the history records its decision. For a member that
   nobody served, each row that the capture holds of it needs damage recorded on
   that row's own unit or on its payload unit, behind the capture and at or below the
   tenure. That damage has to lie ahead of the first live lookup, answered behind the
   activation at that tenure or above, that asks for the key or takes it up as a
   colliding candidate. Where no such lookup stands, the first one of any key takes
   its place. A whole read of the unit behind the damage ends the excuse. A refusal
   of the whole load accounts for no member.

   **Today** the judge can excuse a row of a member that nobody served in another
   way: by damage recorded on a journal unit that a refusal names. The tenure must
   not have used the saved set, and the refusal must be of that set by that tenure,
   between this activation and the next. The damage must meet the bounds above on
   the capture, the tenure and the lookup, and lie ahead of both the tenure's first
   answered lookup and the activation's first refusal. A hit with its delivery in a
   later tenure still counts as service, and a later activation is judged anew. The
   test's own harness names the unit: the load's report does not say which block
   failed.

   **Lost by that:** a run passes in which members on no damaged unit went
   unserved, and the coincidence does not show that the block was the cause.

   **Unchanged:** the refusal itself, which the entry of 2026-12-24 on whole-load
   refusal accepts for a damaged journal history. What a whole read of a unit ends
   has changed since. The older rule on that stands as well, by three readers of three
   makers: a restore that answered behind a recorded damage of the entry's unit ends
   the excuse of that damage. The record `history-oracle-judges-positive-preservation`
   carries its mark. Two results
   that leaned on the loosened form are read again before anything rests on them:
   a load that finds no whole data unit, and a history that ends with no verdict.

2. **The reads of a view.** A shard that no fault touches makes one volume-record
   and one shard-record read a view period, and no read of another of its records.
   The check holds the totals of a watch to that: as many reads of the one as of
   the other, inside the range that its periods give. Beside it stands READ-ORDER
   of `failover::poll`: a check uses a shard read taken at or after a point at which
   the volume record held the value that it judges.

   **Today** a view that is refused at admission sends neither read. An admitted one
   sends both in one call, and reads the shard record again where the volume read
   succeeds at a version that the client's watermark did not hold, except where the
   paired shard read failed and the client has withdrawn. The check of a watch still
   bounds the total of the volume reads and allows no read of another record. It
   asks that the shard reads equal the volume reads and one more for each volume
   read that returned a version new to the reading host, and it places those reads in
   no one view.

   **What the change gained** stays as the entry of 2026-12-27 reports it: at a slow
   store fewer PUTs of two clients were refused behind it than ahead of it. That is a
   benefit and no contradiction in the old rule. A change that brings the rule back
   makes the same count ahead of itself and behind, and reports both.

3. **Whose reads are counted.** The serving tenure keeps the count of rule 2. A tenure
   that was deposed and still ran as the watch opened may make one read-only view more
   in its whole life. In it it learns of its successor, and it withdraws in that turn.
   It makes no other read and no write, the drop of an attachment among them, and it
   serves and publishes nothing. No later watch renews that view. Reads, the successor
   seen and the exit are told by tenure. A proved excess fails. Where the totals leave
   open which tenure read, the judge gives no verdict.

   **What this takes the place of.** The older form counted the reads of all tenures of
   the shard together. Three readers of three makers find it false, by a run that
   anybody can repeat: a paused owner made one view more, learned that it was deposed
   and withdrew, with the product's promises kept, and the older count failed that run.
   **Lost by the new form:** the shard's total can pass the older ceiling by one last
   view for each deposed tenure, and a pass of the serving tenure no longer shows that
   a deposed one was idle.

   **Today** the check counts the deposed views of one watch in one pool, by the host
   that sent the request. So one tenure can look again in a later watch, or twice while
   another does not look. This project brings the count by tenure in one change.

4. **A host that reads itself unhealthy.** While a host's own health bit reads
   false, it publishes and confirms no nomination of another host as dead. Asked
   for its vote it answers UNKNOWN where it would have answered DEAD. It still
   relays an ALIVE reading that rests on a recent healthy heartbeat, and it answers
   UNKNOWN for one that does not.

   **Today** the bit bars neither the nomination nor the DEAD vote. It still counts
   as one declaration toward the brake on declarations that come together. The
   host's suspicion of its own hearing and a clock that it does not trust bar both.

   **Lost by that:** the vote of an unhealthy host can decide that another is dead,
   and an unhealthy standby can take a shard with no sign that it can load and serve
   it.

   **The reason that was given** is a stall: two hosts that each own a shard and
   stand by for each other both read themselves unhealthy, and nobody takes either
   shard. That is a fault of its own and no proof against the rule. The entry of
   2026-12-22 gives a standby's place to another host behind three unhealthy reports,
   one behind the other, of one boot of that standby, while the hosts of the owner
   and of the standby both read live and the standby's pair is enrolled on the active
   volume. Behind the loss of an owner's host no such road is shown. So
   this project brings the rule back in one change with a road that holds there too.

5. **Two valid roots of two format IDs under a committed label of single reach.**
   The start refuses and writes nothing. The first form of the rule asked for no
   label: a cold start refused such a pair on every device.

   **Today,** where both nominal slots hold valid roots, exactly one has the label's
   ID and that one is strictly higher by its generation and then its root sequence,
   the code takes the other slot as stale. A cold open then resets only below its
   own session.

6. **The same pair at a cold start on shared reach.** The start refuses and writes
   nothing.

   **Today,** where both generations carry the shard record's own in their upper 32
   bits, both lie below the session and one is strictly higher, the start resets the
   lower slot first under the higher root's ID. A higher root sequence breaks no
   tie. The warm gate and a soak store's refusal are as they were.

   **For 5 and 6** three readers of three makers ruled on a run of each that anybody can
   repeat. On a simulated device a late root write of an earlier format of this shard
   lands, and the old rule refuses a start that would serve whole. So each rule gives
   way, and only to words that ask for a record which no start has today: a durable
   record beside the roots, which shows that this shard wrote both in two earlier
   committed tenures and that the device was this shard's without a break from the first
   of them to this start, with the strictly higher root under the committed label's ID
   where the device has one. **Until such a record is written, the refusal with no write
   stands for each such pair.** The code of today does not keep it: the order of the two
   roots alone decides. This project brings the refusal back in one change.
   **Lost once the new words hold:** a proved stale ID no longer stops a start for a
   look at both roots, and a cold start overwrites them. **What the refusal costs:** a
   healthy device on which such a late write of its own landed stays shut, so for it the
   promise that a device opens again with no person is not kept. Nobody has seen such a
   landing on a device.

Reason: a rule that this project's agents wrote is loosened on a proof, or on a
case that anybody can repeat, that it is impossible, contradictory or false, and
only where independent readers of other makers, who wrote neither the rule nor its
change, find so. These six were loosened without
that. A gain in speed and the trouble of a rule are no such proof. Where the
evidence is disputed, the old rule stands and the dispute is named.

What each costs: under rule 1 runs fail that pass today, each by members that
nobody served and that no damage on their own units explains. The counts of refused
PUTs under rule 2 compare the two forms of that day, and none was taken of the
older form in this tree. Rule 3 gives no verdict on a run whose totals leave
open which tenure read. Rule 4 without a road for the standby's place brings the
reported stall
back. Under rules 5 and 6 a healthy device with such a pair can stay shut, and no
step for an operator is shown here.

As rules these six, rule 3 in the form that stands above, supersede the entry of
2026-12-27 on a view's two reads in one
store call, the entry of 2026-12-27 on a host's own health bit, the entry of
2026-12-26 on a stale slot under a committed single-reach label, and the entry of
2026-12-27 on a cold start on shared reach. Each of them stays as the account of
what the code does until its change lands.
