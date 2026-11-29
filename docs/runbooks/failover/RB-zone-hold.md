# RB-zone-hold: set or clear the operator zone hold

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 2 |
| Status | DRAFT |
| Outcome | The zone's reconciler starts no new attach and runs no replacement step past the correlated hold's write while the hold is set, and resumes them when it is cleared. |
| Applies to / excludes | The directory's `zone_hold` flag of one zone. Excludes the zone host hold, which the loop computes from host verdicts. |
| Entry conditions | A zone event in which new attaches or replacements would add risk, or its end. |
| Global abort | The directory file holds other edits than the flag and the version. |
| Required access | `{directory_file}` and the zone's directory lock `{directory_lock}` on `{reconciler_host}`; `{state_dir}`. |
| Decision authority | `{oncall}` and `{approver}` |
| Highest effect and overlays | REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` observes. |
| Verification | `holds.operator` in `status.json` reads the value set. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action; the standby-capacity row `fresh-held-operator` reads a fresh need under the hold. |
| Evidence | Both directory versions and the documents after them, in `{evidence_store}`. |

## What the code does

Under the operator hold the plan withholds `RecordAttach`, `Attach` and reservations that need a new attach, and
runs a `Replace` only when its one write is the correlated hold (HOLDS in `failover/zone_loop/plan.rs`). The other
steps continue: the reservation of a host with a live attach, the designation, the reclaim steps (end, detach,
release), the census release and the retirement of a displaced volume (`failover/zone_loop/replace.rs`). A shard
that needs a fresh host waits (`fresh-held-operator`). On a failed or refused directory read the loop keeps the
last admitted directory's hold.

### Step 1: Set or clear the flag

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** `{approver}` agrees.
- **Target proof:** the directory file's `zone` is `{zone_name}`'s number, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** set `zone_hold` to `true` (or `false`) as [editing the directory file](README.md#editing-the-directory-file)
  states.
- **Expected invariant:** the next document reads the new `directory_version` and `holds.operator`.
- **Timeout:** one tick.
- **Deviation:** the tick reads `Unobserved` with source `Succession` or `Directory`: the file was refused; follow
  the README's rule.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** the opposite value at a raised version.
- **Evidence:** both versions.

### Step 2: Watch what waits

- **Effect:** READ-ONLY
- **Precondition:** the hold is set.
- **Target proof:** the zone's document.
- **Action:** read the shard rows in `status.json` that need a standby or a fresh host (`Enrolling` with `need`
  `Standby` or `Fresh`).
- **Expected invariant:** no new attach starts. A shard that lacks only a standby keeps its owner and serves; a
  shard with a fresh need has a lost owner and stays unserved until the hold clears and a fresh host attaches.
- **Timeout:** `{zone_hold_review}` between reviews of the hold.
- **Deviation:** a shard with no owner waits on a fresh host: weigh clearing the hold.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** step 1 with `false`.
- **Evidence:** the documents.
