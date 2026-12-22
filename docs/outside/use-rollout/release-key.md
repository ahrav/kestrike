# The day before the wave: a release written by hand, put to the gate

This file records one question about the deploy gate (`crates/kestrike/src/failover/rollout/gate.rs`): what the
gate answers when the release or the authorization of a `Start` holds one fault that a person can make, and what
an accepted fault costs. The cases are `failover::rollout::tests::release::*` in
`crates/kestrike/src/failover/rollout_tests/release.rs`:

```sh
cargo test -p kestrike --test failover_unit -- rollout::tests::release::
```

The fixture zone has hosts 1 and 2 of color A, which own shards 1, 5 and 2, and hosts 3 and 4 of color B, which
own shards 3 and 4. Every host reports the old build. Both caps are 1, the observation window is 10, the progress
bound 10,000 and the hold-alarm bound 5,000. Ticks stand 20 apart, so a count of ticks below is a time on that
scale: tick 251 is the hold-alarm bound and tick 502 the progress bound.

The list of 27 faults was fixed ahead of the first case. Two rows were added behind it and are marked.

## Refused faults

Each case asserts the reason, that no shard restarts, and that the corrected command reads `Accepted`.

| # | The fault | Decision | Case |
| --- | --- | --- | --- |
| 1 | the format list holds no set for the target | `Refused(Digest)` | `a_fault_in_the_format_list_...` |
| 2 | two unequal sets for the target | `Refused(Digest)` | the same |
| 3 | no set for a digest a fresh host reports | `Refused(Digest)` | the same |
| 4 | a reported digest's set reads less than the target's set writes | `Refused(Incompatible)` | the same |
| 5 | the target's set reads less than a reported digest's set writes | `Refused(Incompatible)` | the same |
| 9 | an empty color order | `Refused(Authorization)` | `a_fault_in_the_color_order_...` |
| 10 | the order lacks the authorization's color | `Refused(Authorization)` | the same |
| 11 | the order repeats a color | `Refused(Authorization)` | the same |
| 14 | the first `Start` names the order's second color | `Refused(Order)` | the same |
| 15 | the authorization's target is another build's | `Refused(Authorization)` | `a_fault_in_the_authorization_...` |
| 16 | the authorization names another zone | `Refused(Authorization)` | the same |
| 17 | `until_us` equals the gate's clock | `Refused(Authorization)` | the same |
| 22 | a renewal of the installed id with one more format entry | `Refused(Authorization)` | `the_installed_id_takes_a_later_end_and_no_other_changed_field` |
| 23 | a renewal with another configuration digest or policy number | `Refused(Authorization)` | the same |
| 24 | the installed id with another target | `Refused(Authorization)` | the same |
| 27 | a `Start` on a halted gate | `Refused(Halted)` | `a_digest_the_list_lacks_...` |

Three readings of these rows:

- `Refused(Authorization)` stands for nine faults here, of the color order, the authorization and the installed
  id. The decision carries no detail (`TickOutcome::details` reads `None`).
- `Refused(Incompatible)` names neither the digest, nor the family of the 21, nor the direction. The gate drops
  the refusal of `rollout::compatible` that holds the family and the direction (`fn formats` in `gate.rs`).
  `Refused(Digest)` names no digest either (case `a_refused_format_list_carries_no_detail`).
- A renewal takes a later end and no other change: one more format entry is refused as another target is.

## Accepted faults

| # | The fault | What the ticks publish | Shards restarted before it shows | Ticks until it shows | The command that ends it |
| --- | --- | --- | --- | --- | --- |
| 6 | no set for the digest of a host whose report is stale at the `Start` | `Held/stale`; `Halted/digest` on the host's first fresh report | 0 | 1, as a hold | none that the runbooks allow; the gate takes a `Resume` with a `Start` of another id in one batch, or that release as a `Rollback` |
| 7 | a host whose fresh report names no digest | `Held/stale` | 0 | 1; the hold alarm on tick 251 | none; the wave admits on the tick the report names a build |
| 8 | two rows swapped in every set of the list | as the list in order: `Done` | 3 | never | nothing to end |
| 12 | the order lacks color B | `Done` | 3 | never | a `Start` of another id whose order starts at B: 2 restarts. With the order A, B it restarts the 3 of A again |
| 13 | a `Start` for a color no zone host holds | `Done` on tick 1 | 0 | never | a `Start` for a color that hosts hold |
| 18 | `until_us` one hour above the wall clock | admits fifty years on | as the wave | never | a `Start` of the installed release under a nearer end |
| 19 | `until_us` at the largest value | admits five hundred years on | as the wave | never | the same |
| 20 | the target is the build every host reports | `Done` | 3, each onto the build it ran | never | nothing to end |
| 21 | each restarted host returns on its present build | `Verifying/canary`, then `Halted/progress-unverified` | 1, the canary | 502 | `Abandon` of the canary with a `Resume`, then a `Start` of another id, which restarts the canary's shard again |
| 23 | a first `Start` with any configuration digest and policy number | as with any other values | 3 | never | nothing reads either field |
| 25 | another id for the same target behind a done color | for the next color `Refused(Order)`; for the done color `Done` again | 3, each a second time | never | nothing to end |
| 26 | a forward release sent as a `Rollback` on a halted gate | `Admitting`, the halt cleared | as the wave | never | nothing to end |

Two rows added behind the fixed list:

- **21b, a restarted host returns on a build the list lacks**, as where the target digest was taken from another
  file than the executable that seals the host's report. The canary restarts, and the first fresh report halts
  the wave `Halted/digest` on tick 2 (case `a_restart_that_returns_on_a_build_the_list_lacks_...`). It ends as
  row 6 does.
- **The neighbor of 21, a right target and one host whose unit still starts the old file.** The first two shards
  verify, the third returns on the old build, and the wave reads the same pair as row 21 at the same bound
  (case `a_restart_that_returns_on_the_present_build_halts_the_wave_at_the_progress_bound`). Two readings tell
  the two apart, and `status.json` prints neither: which action stands unreleased, the canary in row 21 and a
  later restart here (`Gate::unreleased`), and whether a fresh report of the zone names the target digest, none
  in row 21 and host 1 here. The command that ends it differs too: here an `Abandon` of that action with a
  `Resume` lets the installed id restart the shard again and the color reads `Done`; in row 21 the abandoned
  action is the canary, the release admits nothing behind it, and only another release id goes on.

Nine cases hold the roads out of rows 6, 12, 18 and 21b:

- `a_digest_the_list_lacks_passes_the_start_under_a_stale_report_and_halts_the_wave_once_fresh` and
  `a_listed_set_that_fails_the_comparison_passes_the_start_under_a_stale_report_and_halts_once_fresh`: seven ways
  on from row 6's halt, and from the same halt as `Halted/incompatible`. A `Start` of the installed id with the
  list corrected, a `Start` of another id and a `Start` that carries a return each read `Refused(Halted)`. A
  `Resume` alone reads `Accepted` and the pair stays. A `Resume` with the corrected installed id in one batch
  reads `Refused(Authorization)` for the `Start`. A `Resume` with a `Start` of another id in one batch, and that
  release sent as a `Rollback`, each read `Accepted` and the tick admits.
- `a_resume_beside_a_refused_start_of_another_id_leaves_the_build_halt_latched`: behind row 21b's halt, a
  `Resume` with a `Start` of another id in one batch leaves `Halted/digest` where that `Start` is refused: with
  `Refused(Digest)` where the other id lacks the digest too, and with `Refused(Busy)` while the installed id's
  canary stands unreleased. With an `Abandon` of that canary ahead of the two in the batch, all three read
  `Accepted` and the tick admits.
- `a_resume_while_the_offending_report_is_stale_clears_a_digest_halt_and_the_wave_admits_again` and
  `a_resume_while_the_offending_report_is_stale_clears_an_incompatible_halt_and_the_wave_admits_again`: a zone
  with a third host of color A and a host cap of 2. The third restart returns on a build the list lacks, or on
  one whose listed set fails the comparison, and the wave
  reads `Halted/digest`. With that host's report stale, a `Resume` reads `Accepted`, the halt stays cleared, and
  the same tick restarts the fourth shard, on the third host. A `Resume` beside a `Start` of another id reads
  the same: the `Start` is refused `busy` for the unreleased restart, and the tick admits under the installed
  release. The next fresh report halts the wave again. The latch reads fresh reports alone, and a host that
  holds an unreleased restart is exempt from the hold on an unknown build.
- `a_resume_beside_a_refused_start_holds_stale_where_the_offending_host_holds_no_restart`: the same batch where
  the offending host is one the wave has not restarted. The ticks read `Held/stale` and restart nothing until
  the report is fresh, and then `Halted/digest` again.
- `a_rollback_from_a_digest_halt_ahead_of_any_restart_restarts_each_shard_onto_its_present_build`: from row 6's
  halt, a `Rollback` of another id toward the build every host runs restarts 3 shards of A and 2 of B.
- `an_order_without_a_zone_color_reads_done_and_reaches_that_color_under_another_id_alone`: the five ways to
  reach color B behind row 12.
- `a_start_of_the_installed_release_under_a_nearer_end_ends_a_far_authorization`: the next tick reads
  `Held/authorization`.

## Counts

- 27 faults: 15 refused, 11 accepted, and row 23 both, refused as a renewal and unread at a first `Start`.
- Shards that restart for nothing or a second time: 3 in row 20, 1 in row 21, 3 in row 25, and 3 more in row 12
  where the corrected order lists the done color first. Row 12 leaves 2 hosts on the old build behind `Done`.
- 3 of the 12 show at the gate: rows 6 and 7 as a hold on the first tick, row 21 as a halt at the progress
  bound. The other 9 read `Done` or run on.

## What a check ahead of the send could read

A pure function of the release, the authorization, one `status.json` and the host reports the loop holds, with
no store and no gate, could refuse these ahead of the queue:

| Check | Rows it catches |
| --- | --- |
| one set for the target; one set for the digest of each held report, fresh or stale, compatible with the target's in both directions, with the host, the digest, the family and the direction printed | 1 to 5, and 6 |
| each zone host holds a report that names a digest | 7 |
| the order is not empty, repeats no color and holds the authorization's color | 9, 10, 11 |
| the authorization names the document's `zone` and the release's target | 15, 16 |
| `until_us` lies above `observed_us` by a least margin and by no more than a longest life | 17, 18, 19 |
| the target differs from at least one reported digest | 20 |
| `gate.state` reads `Idle` or `Done` ahead of a `Start` | 27 |

That is 12 of the 16 rows the gate refuses and 5 of the 12 it accepts. With the directory file as a fifth input, a
check that each color of the order is the `color` of a listed host of the zone, and that each color a
shard-owning host holds is in the order, adds rows 12 and 13: 7 of 12. A check built from the target's own
source can compare the target's listed set with its `FormatSet::current`, which catches row 8 for that one
entry. Rows 14, 22, 23 as a renewal, 24 and 25 need the installed release and its done colors, which the gate holds and no
document prints. Row 21 needs the file a host's unit starts. Rows 23 and 26 leave nothing to read.

## The sources of a release's values

For each value: the place the runbooks name, a program of this tree that prints it, and the runbooks' mark.

| Value | Where the text sends the person | A program that prints it | Mark |
| --- | --- | --- | --- |
| release id | chosen by the sender; a changed release takes a new one (RB-rollback step 2) | none prints the id the gate holds | none |
| target digest | the SHA-256 of the executable that seals the host's report (`BuildIdentity::running`) | none of this tree; `sha256sum` of that file gives the same bytes (one run, on the test executable) | blocked: the read of a host's processes and builds |
| configuration digest, policy number | named once, as fields a changed release carries (RB-rollback step 2) | none; no code reads either | none |
| color order | not stated | none; the `color` of each host stands in the directory file | none |
| the format set of the target and of each other digest | RB-activation step 11 | none; `FormatSet::current` is compiled into each build | blocked |
| zone | `{zone_name}` | `status.json` prints `zone` | none |
| `until_us` | "above the gate's clock" (RB-wave step 2); `observed_us` by name in RB-rollback step 2 | `status.json` prints `observed_us`, beside the wall clock `observed_at_us` | none |
| each host's reported digest | the host report | none (`{report_viewer}`) | blocked |
| `gate.state` | `status.json` | `status.json` | none |
| a stored shard record's format | `kestrike-record` | `kestrike-record`, its `format:` line | none |

A build's own set is 21 rows of a read range and a write range, 84 numbers, from 30 constants in 16 modules of
that build's source. `FormatSet::new` takes the rows by position, and 17 of this build's 21 rows equal another
row of the set.

## The runbooks against the key

Read at the base: RB-wave's header rows and its steps 1 and 2 whole, RB-activation step 11 whole, RB-rollback
step 2's target proof and deviation, RB-emergency-stop step 2. The rest by search for each label.

**The 16 rows the gate refuses.** Each has a sentence that names the cause under its reason, and the corrected
command reads `Accepted` in its case. Three notes:

- Rows 4 and 5: the text's act is "stop" (RB-wave step 2, Deviation). The decision names no set, so finding the
  set at fault rests on the read of the listed sets, which the text marks blocked.
- Rows 22 to 24: RB-wave's Deviation names the cause, "the release id is bound to another target or descriptor",
  and says "correct the named input". The correction, another release id sent for the first color of its order,
  stands in RB-rollback step 2 alone.
- Row 27: the text's road is a `Resume`, then the `Start`. For a halt `digest` or `incompatible` whose cause is
  the installed release's own list, the gate refuses that road at each step (the cases of rows 6 and 21b).

**The 12 rows the gate accepts.** The check of the text that would catch each ahead of the send:

| Rows | The check | Can it be made today |
| --- | --- | --- |
| 6 | RB-activation step 11: a set for each digest a host may still report, "fresh, stale or none yet". RB-wave step 1 asks for each digest a fresh host reports | marked blocked: the read of a host's launch record |
| 8 | RB-activation step 11: each listed set equals its artifact's declaration | marked blocked: no command prints a set |
| 21 | RB-activation step 11 and RB-wave step 2: the build each supervisor would start | marked blocked |
| 25 | RB-rollback step 2's target proof states the cost of a new id. RB-wave has no such sentence | yes, by reading |
| 26 | RB-rollback step 2's target proof: a `Rollback` names the earlier artifact's digest, under two persons | yes, by reading |
| 7, 20, 23 | none. Row 7 holds on its first tick. Row 20 restarts what the sender asked for. Row 23's fields are read by nothing | |
| 12, 13 | none: no step compares the color order with the colors of the zone's hosts | |
| 18, 19 | none: no step and no parameter bounds the life of an authorization | |

So 2 of the 12 meet a check that can be made today, 3 a check under a blocked mark, and 7 none. Of the 7, four
cost something the sender did not ask for: rows 12 and 13, and rows 18 and 19.
