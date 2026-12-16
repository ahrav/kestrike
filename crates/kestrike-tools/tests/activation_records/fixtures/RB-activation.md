# RB-activation: a fixture runbook of nine steps

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 4 |
| Status | DRAFT |
| Decision authority | `{escalation_owner}` approves; `{approver}` checks each step's evidence. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (step 9, the decision to open the gate) |
| Verification | A record of each step's evidence, signed by both persons. |
| Evidence | The record of steps 1 to 9. |

Steps 1 to 8 are READ-ONLY. A step that reads TWO-PERSON-REQUIRED in its prose and not in its
Effect item is not marked.

### Step 1: The supervisor retries

- **Effect:** READ-ONLY
- **Precondition:** the change ships an owner process.
- **Action:** confirm that the supervisor reruns an ended incarnation after a backoff
  (`Incarnation::next`).
- **Evidence:** the policy's source and one run.

### Step 2: The settle time covers a detach

- **Effect:** READ-ONLY
- **Precondition:** the change lets the reconciler act.
- **Action:** confirm the settle time.
- **Evidence:** the configured value.

### Step 3: Every host has its storage

- **Effect:** READ-ONLY
- **Precondition:** the change ships an owner process.
- **Action:** read each host's volume.
- **Evidence:** the listing.

### Step 4: The service has a report source

- **Effect:** READ-ONLY
- **Precondition:** the change wires the service.
- **Action:** read the service's configuration.
- **Evidence:** the configuration.

### Step 5: Operator commands exist

- **Effect:** READ-ONLY
- **Precondition:** the change opens a gate.
- **Action:** run each command's help.
- **Evidence:** the help texts.

### Step 6: Registrant room

- **Effect:** READ-ONLY
- **Precondition:** the change lets a standby register.
- **Action:** count the registrants.
- **Evidence:** the count.

### Step 7: A planned request has a bound

- **Effect:** READ-ONLY
- **Precondition:** the change ships a request transport.
- **Action:** read the bound.
- **Evidence:** the bound's source.

### Step 8: A warm restart reads a trusted clock

- **Effect:** READ-ONLY
- **Precondition:** the change ships an owner process. The decision of step 9 is
  TWO-PERSON-REQUIRED; this step is not.
- **Action:** read the clock's contract.
- **Evidence:** the reading.

### Step 9: Decide

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** steps 1 to 8 hold with evidence.
- **Action:** `{escalation_owner}` decides whether the change ships; `{approver}` rechecks the
  evidence of steps 1 to 8 and signs the record only where it holds.
- **Evidence:** the signed record.
