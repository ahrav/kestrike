# RB-route-network: investigation guide for the network route

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 10 |
| Status | DRAFT |
| Outcome | The operator knows which hosts suspect themselves and has opened the procedure its row names, or has recorded an observation with no action. |
| Applies to / excludes | Every alarm row whose `route` is `network`. |
| Entry conditions | A network alarm fired. |
| Global abort | A step would act: every action is a step of the procedure the table names. |
| Required access | `{report_viewer}`; `{state_dir}`. |
| Decision authority | `{oncall}` |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` |
| Verification | The procedure the table names is open, or the observation is recorded. |
| Escalation | `{escalation_network}`; `{escalation_owner}` as well where `verdicts.lost` reads above 0 or nothing read shows a network fault (step G1). |
| Entry points | `self-suspect-host` (page); `self-suspect-zone` (ticket). |
| Evidence | The alarm record and the fields read, in `{evidence_store}`. |

An alarm confers no authority. A page never licenses a takeover, a replacement, a retirement or a hold release.

## Decision table

| Alarm | Severity | Means | Read first | Procedure |
| --- | --- | --- | --- | --- |
| `self-suspect-host` | page | The host's detector holds self-suspicion: at least `self_suspect` peers held a suspicion at one tick with no veto, no fresh declared reading, no recovery from a declared hold on healthy heartbeats that progress, no gray suspicion whose last close was observed and did not read the peer silent, nor UNKNOWN over a silence, and whose newest heartbeat reported it healthy and was admitted in the window which that close ended or in the open one, and no return from a silent suspicion (a healthy heartbeat with fewer than two empty windows behind it, or as many as the heartbeat's delivery bound spans; a returned suspect counts all the same while `self_suspect` or more silent suspects have been heard healthy since their suspicion began), so the host nominates no takeover, refuses revalidation and reports its repair demand until the first successful tick that neither counts as many nor renews the demand, at or after the deadline that the last tick that did either set; a tick at or before that deadline renews the demand where the count is one short of `self_suspect`, at least one peer is out of it by that gray suspicion alone and at least two of the counted peers had an observed last close whose window admitted nothing from them (SELF-SUSPICION in `failover/detect/host.rs`). | `detector.self_suspect_us`, `detector.peers` | [RB-blocker](RB-blocker.md#a-host-that-suspects-itself) |
| `self-suspect-zone` | ticket | The reconciler counts hosts with a fresh report whose detector holds self-suspicion. | `zones.hosts.self_suspect`, a count that names no host and that `status.json` prints as `part.hosts.self_suspect` ([reading the reconciler status](README.md#reading-the-reconciler-status)): record the count with the document's `tick`. The alarm record names the row, the series, the time and the severity and carries no count (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). Then the fresh host reports' `detector.self_suspect_us` (step G1) | Observation; read each host's `self-suspect-host`. |

### Step G1: Read the detector

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired.
- **Target proof:** `self-suspect-host`: the host the alarm names. `self-suspect-zone`: the zone of the alarm's
  series. The count reads at `part.hosts.self_suspect` of `status.json`, and no read names a host;
  the hosts are those of the zone whose report advanced within the fresh window and
  whose host part reads `detector.self_suspect_us` above 0, each of which also fires `self-suspect-host` on its
  own report.
- **Action:** on `self-suspect-zone`, first take the hosts the directory lists for the zone (the command that
  lists them under the read role: `TBD - BLOCKS EXECUTION`; the directory file is unreadable to it), read the
  host part of each fresh report among them, and list the hosts that read `detector.self_suspect_us` above 0;
  the `self-suspect-host` pages that fired name the same hosts. For each host, named or listed, read
  `detector.self_suspect_us` and `detector.peers` of the host part
  ([reading a host report](README.md#reading-a-host-report)); list the other hosts of its partition and zone that
  read the same. A host's partition is a field of the directory, and the command that reads the directory under
  the read role is `TBD - BLOCKS EXECUTION`, as above: until it exists, list the zone's other self-suspecting
  hosts from the pages that fired and record that the partitions were not read.
- **Expected invariant:** a self-suspecting host nominates nothing; the owners it stands by for keep their shards,
  but for one whose attach the takeover fence has already ended: the host takes that shard over once
  the fence has marked every displaced host ([RB-blocker](RB-blocker.md#a-host-that-suspects-itself)).
- **Timeout:** the arbiter's dwell.
- **Deviation:** several partitions' hosts suspect themselves together: a zone network event is one possible cause.
  Three lost hosts can give the same reading without a network fault if each observer's last accepted sync still
  names them as owners or standbys and all three count as suspects on a tick at that observer. `detector.peers`
  gives the suspected and tracked counts, not the peers' names; `detector.self_suspect_us` gives the dwell left
  at the last tick. These fields do not distinguish the two causes. In either case escalate to
  `{escalation_network}`. Read `verdicts.lost` of `status.json`: where it is above 0, or nothing read shows a network
  fault, include that zone count and send the escalation to `{escalation_owner}` as well. The count is the zone's and
  names none of this detector's peers, and one that reads null or was not read is not zero. While the partitions are
  unread, several hosts of the zone that suspect themselves
  together are escalated the same way, with the record that their partitions were not read.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the fields.

### Step G2: Open the procedure

- **Effect:** READ-ONLY
- **Precondition:** step G1.
- **Target proof:** the table's row of the alarm.
- **Action:** open the procedure the row names.
- **Expected invariant:** every action is that procedure's.
- **Timeout:** none.
- **Deviation:** the row reads "Observation": record the reading and read each host's `self-suspect-host`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the procedure opened.

On the reconciler service of this tree no host report is fresh (its report source answers `Unreachable`), so
`zones.hosts.self_suspect` reads 0 there and `self-suspect-zone` stays quiet.

Behind a release that steps the frame's version, `OwnerUnavailable` at a client's host can be the version's
step and no fault of a path: the owner's host tells it by its row `frames-other-version`
([RB-route-deploy](RB-route-deploy.md)), and
[RB-wave step 9](RB-wave.md#step-9-cross-a-host-over-a-mappings-format-step) states what each side loses until
both stand on one version.
