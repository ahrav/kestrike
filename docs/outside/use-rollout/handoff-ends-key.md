# The ends of an accepted planned request at its owner, keyed from the code

Outside seat `outside-use-rollout`, bet 7. Base `main` at `714fd26f87df`. The rows were written at 03:53Z on
23 December 2026, ahead of reading a step of `RB-handoff.md` or the rows of `RB-route-deploy.md`. The line
numbers were set right against the base at 04:04Z, with no row added or dropped.

A row is one end of a request that the owner's ledger accepted (`Binding::Accept`): a `Transfer` to the named
standby or a `Restart`. The eight refusals of the ledger start nothing and are bet 2's rows.

## The five answers

1. **Where**: the arm of `Planned::step` (`failover/planned/machine.rs`, `M`) or of the driver
   (`host/duties_roll.rs`, `D`) that ends the request.
2. **Label**: the value of `entries.exit.status` that the owner's tracker reads at that end (`ExitTracker`,
   `failover/report.rs:2618-2752`).
3. **Exit**: the incarnation's exit (`host/exit.rs`), or "serves on" where the tenure resumes in place.
4. **Gate**: which of the gate's three readings of the owner's entry the label meets (`rollout/gate.rs`):
   `handled` at 4298 (`withdrawn`, `waiting`, `exited`), `refused` at 4314 (`restarting-transfer-refused`),
   `resumed` at 4328 (any `resumed-*`). A transfer verifies only beside a latched `handled` and the target's
   lineage recovery (`Latched`, 1020-1060; `Admitted::read`, 1078-1113). The tree pins the rule in
   `a_transfer_verifies_only_once_its_owner_reported_its_own_exit_at_or_past_the_withdrawal`.
5. **Catalog**: the rows of `alarms.json` whose condition names the label. `exit-restarting` (ticket, one
   report) names the six `restarting-*` labels. `exit-stuck` (ticket, 90 reports) names `withdrawn` and
   `waiting`. The case `each_exit_label_meets_the_rows_that_name_it` holds this column for all 15 labels.

## The rows

"Run" names the end of the sequence case that reaches the row. A row with no run is read from its arm and built
by no case.

| Row | End | Where | Label | Exit | Gate | Catalog | Run |
| --- | --- | --- | --- | --- | --- | --- | --- |
| K1 | The deadline passes ahead of the first view, or for a restart ahead of an open at `Opened`, an idle pass and a reconciled read | `D:620` | `resumed-deadline` | serves on | `resumed` | none | `transfer/deadline` |
| K2 | The request names another tenure than the session's | `D:636` | `resumed-store` | serves on | `resumed` | none | none: the ledger admits only the tenure's own |
| K3 | The first view's record names another shard or tenure, or leaves `E` no room for the exit's bumps | `M:419`, `M:704` | `resumed-store` | serves on | `resumed` | none | none |
| K4 | The first view's record names no standby, for a restart, or another standby than the target, for a transfer | `M:419`, `M:712` | `resumed-standby` | serves on | `resumed` | none | `restart/no-standby`, `transfer/self-target` |
| K5 | The capture cannot publish: no policy, every later start refused, or the open stopped | `D:641` | `resumed-cut` | serves on | `resumed` | none | `transfer/no-capture`, `restart/no-capture` |
| K6 | A transfer whose target the first view shows unenrolled on the active volume | `D:644` | `resumed-standby` | serves on | `resumed` | none | none |
| K7 | A restart that waits for `Opened`, an idle pass and a reconciled read | `D:650` | `received` | serves on, no end: K1 ends it | none | none | none |
| K8 | The deadline passes in the drain | `M:415` | `resumed-deadline` | serves on | `resumed` | none | none |
| K9 | A later record names another tenure or shard, or no room in `E` | `M:419`, `M:704` | `resumed-store` | serves on | `resumed` | none | none |
| K10 | A later record names no standby or another, or a later view shows the target unenrolled beside the acknowledged certify | `M:419`, `M:712`, `D:744` | `resumed-standby` | serves on | `resumed` | none | none |
| K11 | The Publish is acknowledged over a record that names no new checkpoint of this session | `M:528` | `resumed-cut` | serves on | `resumed` | none | none |
| K12 | A transfer's capture finds no free slot | `M:532` | `resumed-cut` | serves on | `resumed` | none | none |
| K13 | The capture pass or its Publish is refused | `M:535` | `resumed-cut` | serves on | `resumed` | none | none |
| K14 | The Publish's store request fails or is unknown | `M:536` | `resumed-store` | serves on | `resumed` | none | none |
| K15 | The certify is refused | `M:570`, `M:616` | `resumed-cut` | serves on | `resumed` | none | none |
| K16 | The certify's store request fails or is unknown | `M:571`, `M:617` | `resumed-store` | serves on | `resumed` | none | none |
| K17 | The certify is acknowledged and one of W1 to W4 fails, or a transfer holds no Publish of its own | `M:588`, `M:598`, `M:630` | `resumed-cut` | serves on | `resumed` | none | none |
| K18 | A published fill's first PUT RESULT waits in the reply rings past the deadline | `M:415`, RESULT-BEFORE-WITHDRAWAL in `D` | `resumed-deadline` | serves on | `resumed` | none | none |
| K19 | A restart withdraws and restarts | `M:677`, `D:835` | `restarting-planned` | `Rerun(Planned)` | none | `exit-restarting` | `restart/commit` |
| K20 | Another cause withdrew the authority ahead of the planned withdrawal | `D:835-858` | `withdrawn` | the exit the earlier cause names | `handled` | `exit-stuck` at 90 reports | none |
| K21 | A transfer withdraws and issues no write: no certified read, no gate, or the lane refuses the submit | `D:928` | `restarting-transfer-refused` | `Rerun(Planned)` | `refused` | `exit-restarting` | none |
| K22 | The transfer write is acknowledged and settles the outstanding transfer | `M:647`, `D:803` | `exited` | `Stopped` | `handled` | none | `transfer/commit` |
| K23 | The store refuses the transfer write, and the view sent after it names this tenure | `M:651`, `M:664` | `restarting-transfer-refused` | `Rerun(Planned)` | `refused` | `exit-restarting` | `transfer/moved`, `transfer/denied` |
| K24 | The store refuses the transfer write, and the view sent after it names a later `(g, E)` | `M:651`, `M:670` | `exited` | `Deposed` | `handled` | none | `transfer/taken-over` |
| K25 | The transfer's reply is lost, and the view sent after it names this tenure | `M:655`, `M:664` | `restarting-transfer-unknown` | `Rerun(Planned)` | none | `exit-restarting` | `transfer/unknown-uncommitted` |
| K26 | The transfer's reply is lost, and the view sent after it names a later `(g, E)` | `M:655`, `M:670` | `exited` | `Deposed` | `handled` | none | `transfer/unknown-committed` |
| K27 | The transfer is refused or unknown, and no view sent after it reads the record, or the record it reads names an earlier tenure or another shard | `M:664-674` | `withdrawn`, or `waiting` once a record names the receipt's tenure | none: the withdrawn tenure polls on | `handled` | `exit-stuck` at 90 reports | none |
| K28 | The store client raises an alarm on the transfer: `Log`, `Regression`, `Namespace` or `Withdrawn` | `D:353` | `withdrawn` | `Rerun(Withdrawn)` | `handled` | `exit-stuck` at 90 reports | `transfer/skewed` |
| K29 | An acknowledged transfer whose receipt settles no outstanding transfer of the tenure | `D:334` | as K25 to K27 | as K25 to K27 | as K25 to K27 | as K25 to K27 | none |

29 rows. 10 are reached by 13 runs: K1, K4, K5, K19, K22, K23, K24, K25, K26 and K28. K28 is reached by one run
whose store commits the write and answers with a version past the next. 17 are read from their arm and built by
no case. K2 cannot be reached through the ledger. K7 is a wait and no end.

`transfer/self-target` is a transfer request whose target is the owner itself. No shipped part sends one. The
record names no owner as its own standby, so the request ends at K4 on its first view, `resumed-standby`, with
no drain stage and `E` unchanged. The case `a_self_targeted_transfer_binds_as_the_ledger_binds_every_operation`
holds two more readings, both by a run. Delivered while another transfer's drain runs, it binds `Busy` and
starts nothing, and that transfer goes on to its write and moves the shard. Delivered first, it is accepted,
and a copy of a lower sequence that arrives behind its resume binds `LowSequence`.

## Rows that carry risk, fixed ahead of the walk

- **K22, K24, K26 and K28**: the shard moved, the owner's process ends, and the gate's `handled` rests on a
  label of the ended tenure.
- **K21 and K23**: the gate's `refused` rests on a label of the ended tenure.
- **K19**: the healthy end of a wave's restart carries a label that `exit-restarting` names.
- **K27**: no host serves the shard and no step of the process ends the wait.
