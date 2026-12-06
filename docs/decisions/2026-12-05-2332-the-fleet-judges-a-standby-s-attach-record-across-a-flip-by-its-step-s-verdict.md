The fleet catalog gains the legal scenario `standby-across-flip`, which judges a standby's attach record whose
volume write commits across a flip by the verdict of the zone loop's `RecordAttach` step: the step returns no
witness, so its row waits `OwnerNotReady`, and a row that advances fails the run under the rule text "a standby's
attach record returned its witness on a volume a flip displaced". The flip is the operator's exit B of
RB-retirement for a shard whose owner parked on a volume of an earlier format and whose record names no standby,
and the flip's shard write is parked in the store double (`Arm::Hold`) and released by a write hook ahead of the
step's volume write. Reason: the obligation record `admitted-set-enrollment-is-not-ownership` states that a
standby's step returns no witness when a flip's shard write lands between its reads and its volume write, and one
library test held that clause; the fleet ran both standby steps over the production zone loop and host wait and
judged neither. Three options were weighed. The outcome the ticket named, no attach request and no Register on the
displaced volume, holds with and without the read after the write, since `host::stand_by` discards the result of
`enroll_standby` and the loop's `Attach` step reads the shard record itself, so it cannot separate the two and
stays an assertion of the scenario's test. A judgment by the count of store reads of the enrolling host's view
period would separate them and would judge a request count where the property is about the witness. The step's
verdict is the witness as the loop receives it, so the scenario judges that. The flip is the operator's and not the
loop's own: a shard whose volume reads lost or whose record holds a pending receipt plans `Replace` steps and no
standby step (`assess` in `failover/zone_loop/plan.rs`), so the loop's flip never meets its own attach record,
while a bring-up that parked with a retirement request carries no serving state and the loop reads no request for
its shard. A delayed write (`Arm::Delay`) cannot form the order, because the store applies it at the next request,
which is the step's first read; the parked write and its release ahead of the step's one volume write form it on
every root tried, 1 to 40. The scenario judges the attach record alone: the enrollment's result reaches no caller,
so no fleet verdict can read it, and the library test stays its one witness.
