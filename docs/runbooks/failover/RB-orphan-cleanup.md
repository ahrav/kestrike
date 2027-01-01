# RB-orphan-cleanup: orphan and retired volume cleanup

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 52 |
| Status | DRAFT |
| Outcome | Each orphan that carries a token tag and each retired volume is found and proven by its tag and by the store's records, and is deleted under two-person control once the delete step names its command; until then the procedure ends with the proof recorded. A tagged volume left `Provisioning` is found and proven the same way, and joins the retired volumes once its record reads retired: by step 4 under two-person control, which names no command yet, or by [RB-volume-unnamed](RB-volume-unnamed.md) for one that lists impaired or lost. |
| Applies to / excludes | A cache volume that no volume record or receipt records (an orphan), a tagged volume whose record still reads `Provisioning` as its create wrote it, which no shard record names and no pending receipt records (a volume left `Provisioning`), and a volume whose record reads retired. Excludes a displaced volume still recorded active ([RB-volume-unnamed](RB-volume-unnamed.md)); the retirement of a volume left `Provisioning` that lists impaired or lost, which the same runbook holds, so that such a volume enters here once its record reads retired; and an untagged volume that no volume record holds: neither its tag nor a record ties it to this cache, so step 1 records it and escalates. |
| Entry conditions | A volume list of the zone, or an operator's cost review. |
| Global abort | Any proof step fails; the requester is the approver; a volume is attached to an instance of a host the directory lists `active` or `draining`, or to an instance that no host of the directory names; the receipt of the token's shard reads `Issued` at the candidate's token, since its create may still be answered; the abort ends for that volume once the receipt has left `Issued` at the token, by the create's retry or by the settlement of step 2's Deviation. |
| Required access | `{ec2_read_role}`; `{store_read_role}`, with the scan of `{store_table}` that step 2 runs; `{directory_file}` on `{reconciler_host}` (step 3's host states). The retire command's access (step 4), the delete command's access, and the read of the provider's audit record that the proofs of steps 4 and 5 need: `TBD - BLOCKS EXECUTION`. The lab words `kestrike-owner retire` (step 4) and `kestrike-owner abandon` (step 2) are no such commands: each takes a lab build of `kestrike-owner`, on the lab host that built it alone ([RB-activation](RB-activation.md)), and the user that owns the state directory its configuration names, and a default build refuses both. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` requests; `{approver}` approves each retirement and each delete. |
| Highest effect and overlays | IRREVERSIBLE, TWO-PERSON-REQUIRED (steps 4 and 5) |
| Execution ownership | `{oncall}` executes; `{approver}` observes the retirement and the delete. |
| Verification | The volume is gone from the zone's listing; for an orphan no shard record, receipt or volume record named it; for a retired volume its record read retired and no shard record or pending receipt named it. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action. Nothing alarms on an orphan. |
| Evidence | For each volume: its tags, the records read, both persons, in `{evidence_store}`. |

## What the code does

- Every volume that a replacement creates at the provider carries its receipt's token in the tag `kestrike:create-token`
  (`TOKEN_TAG` in `crates/kestrike-aws/src/ec2/actions.rs`) and its layout in `kestrike:layout`. The receipt
  records the attempt as `Issued` before the create call and the volume after it (CREATE-AFTER-ISSUE in
  `failover/loss.rs`).
- A forgotten create token: when `CreateVolume` succeeded and its reply was lost, the receipt stays `Issued` and the
  loop repeats the token. EC2 states no time for which it keeps a client token; each time it drops the token the next
  repeat can make one more volume (IDEMPOTENT-PROVISIONING). The receipt records at most one of the token's volumes;
  each other one carries the same token value and no receipt records it. Nothing alarms on it; detecting it in the
  loop is a condition of activation, not built.
- An issued token of a layout the adapter refuses: the adapter sends `CreateVolume` only for a layout that
  `Layout::check_created` admits and that leaves a volume of its spec two payload units or more
  (`VolumeSpec::holds` in `crates/kestrike-aws/src/ec2/actions.rs`), and the create step issues a receipt only
  for such a layout (`Provider::admits`). A receipt issued for a layout this adapter refuses, as by an
  adapter of another build under the same spec, gets no repeat of its create. The create step settles it by the
  adapter's read of the token's volumes (`settle`, one `DescribeVolumes` filtered by the tag
  `kestrike:create-token` and the token; SETTLE-AFTER-REFUSAL in `failover/loss.rs`). The loop sends that
  read also on a tick whose view of the zone's volumes is incomplete for the shard, so two issued receipts
  beside a volume that no record holds each settle (`replace` in `failover/zone_loop/replace.rs`). One volume under the
  token, in the adapter's zone, of its spec's size, IOPS, type, encryption and Multi-Attach setting, under
  the spec's key where the spec names a key ARN or a key ID, whose tag items each hold one value under a key of
  their own, with the
  receipt's layout in `kestrike:layout` and with no snapshot and no source volume, is recorded as a create's
  volume is, and the receipt reads `Created`. The loop then leaves that volume unattached. It judges a created
  replacement on the volume's own row of the zone listing: the row's capacity must leave the receipt's layout
  two payload units or more, and its `kestrike:layout` tag must state that layout (LAYOUT-LISTED in
  `failover/zone_loop/replace.rs`). The settled volume has the spec's size, for which the adapter refuses the layout, so
  each replace step raises that refusal ahead of the attach record, the naming and the flip
  (`replace` in `failover/zone_loop/replace.rs`). A receipt at `Created` whose volume that check refuses holds
  none of the zone's `replacements_inflight_max` units and takes no host's attachment headroom (LAYOUT-LISTED,
  same file), so the loop replaces the zone's other shards beside it. A volume created under
  an earlier spec passes the check while its own capacity and tag hold its layout, whatever the adapter's
  present spec admits. A direct `Reconciler::create_replacement` judges the volume it records the same way, on
  the capacity and tag of one `DescribeVolumes` of that volume (`read_volume` in
  `crates/kestrike-aws/src/ec2/actions.rs`), and refuses `Unlisted` where that read fails, with the volume
  recorded in the receipt either way. A complete listing with no volume under the token moves the
  receipt to its next attempt at `Open`; the loop does so only on a second empty listing of the attempt,
  `create_settle_us` or more after the first and in the same run of the loop, since a restart begins the pair
  again, while a direct `Reconciler::create_replacement` acts on the one listing its provider returns. Two or more volumes under the token, one volume that differs in a compared
  field, and a read that fails leave the receipt `Issued`, and the loop reads again about once per
  `create_settle_us`. The step's result for such a read (`Settle(Ambiguous)` or `Settle(Unread)`) is an outcome
  of the library: no field of `status.json` holds it, so the operator reads the receipt. The read compares
  tags and the volume's shape. It reads no audit record, so it does not show which principal created the
  volume, and a later create under the earlier token can still make a volume after an empty listing.
- A create whose receipt write does not commit: the create step (`create_at` in `failover/reconcile.rs`, which
  `Reconciler::create_replacement` and `Reconciler::create_attempt` run) writes the volume's record after the
  provider's reply, `Provisioning` with no attachment event (`Reconciler::provision`), and only then records the
  volume in the receipt by an exact-version write. A process that stops between the two writes, or a receipt write
  that loses its version condition to a hold latched during the create, leaves a tagged volume with a `Provisioning`
  record that no receipt records. While EC2 keeps the token, the repeat finds that record and writes the receipt.
  Once EC2 has dropped the token, the next repeat can make another volume; the receipt records at most one of the
  token's volumes, and each other one whose record was written keeps its `Provisioning` record; a stale attempt's
  repeat leaves its volume the same way. The loop retires only a volume its
  receipt records as created or one that its own flip, or its replacement on a listed disk, displaced (`reject`, `abandon`, `promote` and
  `retire_displaced` in `failover/zone_loop/replace.rs`), so no step of it retires such a volume.
- A volume left `Provisioning` that lists impaired or lost counts as unnamed. `count_unnamed` and `look_up` in
  `failover/zone_loop/observe.rs` count each listed volume of impaired or lost health that no shard record and no
  pending receipt of the directory's shards names and whose record reads short of retired (`live`), and
  `Provisioning` is short of retired. The alarm `volume-unnamed` reads that count, and its runbook
  [RB-volume-unnamed](RB-volume-unnamed.md) retires the volume and then releases each receipt that a loss judged
  beside it latched (CORRELATED-HOLD in `failover/loss.rs`). The pending receipt of the volume's own shard can be
  one of them: a shard's own volumes are its active volume, the volume its pending receipt records and, while
  that receipt reads `Issued`, the one volume whose `Provisioning` record names the shard (`judge` in
  `failover/zone_loop/observe.rs`), so the volume counts beside that shard's loss once the receipt reads other
  than `Issued`, and the loop latches the
  receipt held (`hold_due` in `failover/zone_loop/plan.rs`). That runbook's global abort stops it for a volume
  whose record read retired before its own retirement began, so this runbook leaves the retirement of such a
  volume to it.
- A retired volume's record reads retired and stays attached after its retirement; no code detaches or deletes it
  (RETIRE-DISPLACED in `failover/zone_loop/replace.rs`; no `DeleteVolume` call exists in the tree).

### Step 1: List the zone's cache volumes by token

- **Effect:** READ-ONLY
- **Precondition:** the entry conditions.
- **Target proof:** `{zone_name}` in `{region}`.
- **Action:** `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --output json --filters Name=availability-zone,Values={zone_name} Name=tag-key,Values=kestrike:create-token --query 'Volumes[].{id:VolumeId,state:State,created:CreateTime,tags:Tags,attachments:Attachments}'`.
  Read the listing only where the command exits 0 and its output is one JSON array: an empty array is a zone that
  holds no such volume, and an absent output, an output of another form or another exit status is unread. Stop at
  an unread listing: it names no candidate and shows no zone empty.
  Group the volumes by the tag's value. Then run the same command without the tag filter, read it by the same rule, and set aside the volumes
  the first listing lacks: a shard's first volume carries no token, so a retired first volume shows only here. Each
  of them whose record `volume#<volume id>` reads retired goes to step 2 as a retired candidate. One with no
  volume record is outside this runbook's scope: it may be foreign, or a shard's first volume whose record was
  never written or was lost, and neither a tag nor a record tells the two apart. Record its id, its creation time
  and its attachments and escalate to `{escalation_owner}`, who decides by the provider's audit record of its
  creation; it is not deleted here. One recorded short of retired leaves the scan: it is in use, or it is
  displaced and belongs to [RB-volume-unnamed](RB-volume-unnamed.md), or it is the first volume of a create that
  stopped behind its volume record (`Reconciler::provision_first`): its record reads `Fresh` with the owner's
  attach event and names a shard whose record is absent or names another volume active. No step of this runbook retires that one, and
  the reconciler's retirement reads the shard record first and finds none while its shard has no record
  (`StoreError::Absent`): record its id, its volume record and the
  read of that shard's record and escalate to `{escalation_owner}`. Ahead of the first listing, record the file
  that `PATH` resolves for `aws` (`type -P aws` in bash) and compare it with `{aws_cli}`. Run both listings as written and add no
  option to them: each ignores the endpoint URLs that the shell's environment and the profile's configuration set
  and runs the AWS CLI on `PATH`, as step 2's scan does. That selects the endpoints of `{region}` where the
  recorded file is `{aws_cli}`, the AWS CLI that the site installed, and authenticates no account; where it is another file,
  or the operator file holds no `{aws_cli}`, both listings are unread. `--query` prints the volumes alone, so a listing that `--max-items` cut carries no
  `NextToken` to show it. For each token value, with one volume under it or more, read the receipt `replacement#<shard>` and
  the shard record `shard#<shard>` of the token's shard ([reading a store record](README.md#reading-a-store-record)),
  with the shard taken from the token as step 2's Target proof reads it: the Deviation's cases turn on those two
  records.
- **Expected invariant:** one volume per token value, and every untagged volume of the zone is without a volume
  record and escalated, recorded short of retired, or listed as a retired candidate, so the scan does not read
  complete while step 2 blocks one of those.
- **Timeout:** none.
- **Deviation:** two or more volumes under one token value: a forgotten token. Once the receipt has recorded one of
  them, each other one is a candidate: an orphan when no volume record names it, a volume left `Provisioning` when its
  record reads so (step 2). A volume under its token, alone or beside others, is a candidate the same way where the
  receipt of its token's shard reads `Created` at the token's own generation and attempt with another volume.
  A stale attempt's repeat makes a volume under a token of its own, which no receipt
  records: a token whose generation is below the receipt's, or whose attempt is below the receipt's current attempt
  at the same generation, marks such a candidate. A volume alone under its token is a candidate too where the
  receipt of its token's shard records it as created, that receipt is superseded (its generation is at or below
  the shard record's; step 2) and the shard record names the volume in no role. The create step writes `Created`
  before its last read of the shard record (`create_at`), so a flip between the two leaves the receipt over a
  volume no shard names. Step 2 takes it as a volume left `Provisioning` when its record reads so. A volume that
  the receipt of its token's shard records as created at a generation above the shard record's is no candidate,
  whatever reach that record states: its replacement is in progress. Where either record cannot be read, the step names no such candidate and its
  evidence says which volumes stayed unread.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the file recorded for `aws`, each listing with its exit status, and the two records read for
  each token value.

### Step 2: Prove the target by the store's records

- **Effect:** READ-ONLY
- **Precondition:** a candidate volume from step 1, or a volume whose record reads retired.
- **Target proof:** the token's four fields: the namespace (32 hexadecimal digits), then the shard, generation and
  attempt (eight each; `Receipt::token`). The namespace must equal the `namespace` of the receipt's `request` and of
  the shard record read in this step; a token of another namespace, or one that does not parse, is no candidate:
  drop that volume. Convert the shard to decimal for the store keys, whose numbers are decimal with no leading
  zero: for the token's eight hexadecimal digits `<shard>`, `printf 'replacement#%d\n' 0x<shard>` prints the
  receipt's key and `printf 'shard#%d\n' 0x<shard>` the shard record's. The decoded receipt prints its own
  token in its `token:` line: hold that line to the volume's tag in its namespace and shard fields, the first 32
  digits and the eight behind them. A shard field that differs shows a key converted wrongly: convert and read
  again. A namespace field that differs is the token of another namespace above. A retired volume with no create-token tag has
  no token to read, and its proof needs none: its own record reads retired, and this step's scan reads every shard
  record and every receipt of the table, the ones of the shard it belonged to among them.
- **Action:** read the volume record `volume#<volume id>`, the shard record `shard#<shard>` and the receipt
  `replacement#<shard>` ([reading a store record](README.md#reading-a-store-record)), with the receipt's
  `request`, `attempt` and `phase`; for a retired volume with no tag, read its volume record alone at this point.
  Then read every shard record and every receipt of the store table. List their
  keys from the table itself, to its last page:

  ```sh
  AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb scan \
    --profile {store_read_profile} --region {region} --table-name {store_table} \
    --consistent-read --projection-expression '#k' --expression-attribute-names '{"#k":"pk"}' \
    --filter-expression 'begins_with(#k, :s) OR begins_with(#k, :r)' \
    --expression-attribute-values '{":s":{"S":"shard#"},":r":{"S":"replacement#"}}' \
    --output json
  ```

  The keys that begin `shard#` and `replacement#` are the list; read each record as above. Run the command as
  written and add no option to it: the AWS CLI then follows the table to its last page, and the listing ignores
  the endpoint URLs that the shell's environment and the profile's configuration set and runs the AWS CLI on
  `PATH`, as the record reads do, so the keys and the records come from the own endpoint of `{region}`. `--max-items` cuts the
  output at its count and adds `NextToken`; `--no-paginate` prints the first page alone, which carries
  `LastEvaluatedKey` when the table holds more; `--starting-token`, and `--segment` with `--total-segments`, read a
  part of the table and mark nothing. An output that carries `NextToken` or `LastEvaluatedKey` was cut short and is
  no list. The command asks for JSON output, whatever format the profile configures: the listing is read only
  where its output is one JSON object that holds an `Items` array and neither `LastEvaluatedKey` nor
  `NextToken`. An absent output, or an output of another form, is unread and is no list, whatever status the
  command ends with. A listing names neither its table nor its account, and an empty `Items` array passes as well. So
  it is the zone's list only where the place is proved for the three values of this command
  ([reading a store record](README.md#reading-a-store-record)) and each key that it holds decodes. A listed key whose
  own read prints `no item:` shows that the two reads went to two places. The shard rows of `status.json` are no such list either: the document holds the shards of the current
  directory alone, and the store keeps the record and the receipt of a shard the directory omits
  ([RB-volume-unnamed](RB-volume-unnamed.md) step 1). A volume record names a shard only where a replacement's
  create or a flip wrote it. Step 4's `retire` writes only under the shard the record names and reads no other
  shard's record, and a tag that is stale or copied names the wrong shard. So only every record of the table shows
  that no other shard names the volume.
- **Expected invariant:** the candidate is one of three, each shown by the records of this step:
  - An orphan: no volume record; no shard record of the table (active, spare) and no receipt of the table (created
    volume) names it; and the receipt of the token's shard has moved past the candidate's token: its generation is
    above the token's, or at the token's generation its attempt is above the token's, or it reads `Created` at the
    token's generation and attempt with another volume.
  - A volume left `Provisioning`: it carries a token tag; its own record reads `Provisioning` with no attachment
    event and no pair, as `Reconciler::provision` wrote it; no shard record of the table names it active or spare;
    no receipt of the table records it while pending; and the receipt of the token's shard has moved past the
    candidate's token as for an orphan, or is superseded and records this volume.
  - A retired volume: its own record reads retired, no shard record of the table names it active or spare, and no
    receipt of the table records it while pending.

  A receipt is pending while its request's generation is above its shard record's, at every reach that record can
  state, and the loop acts on a receipt's created volume only then (`pending` in
  `failover/zone_loop/plan.rs`); at or below that generation the receipt is superseded. The status counts
  a receipt by its phase where its request's generation is above the shard record's and leaves every other one
  out (`Builder::shard` of the status builder). A receipt whose shard record the scan does not show counts as
  pending.
- **Timeout:** none.
- **Deviation:** by case. A stop is for the volume the case names, unless the case says otherwise.
  - The scan fails, its output is absent or is no JSON object that holds an `Items` array, its output is cut short (it carries `NextToken` or `LastEvaluatedKey`), or it ran with an option
    added, or its place is not proved, or a key that it holds reads `no item:`: the list proves nothing; stop for every candidate.
  - A record's read ends otherwise than with the record's fields; each outcome has its act, and a stop of this
    case takes nothing from the record. `no item:` and the key, for the candidate's volume record: the store
    holds no volume record, which the orphan's test of the Expected invariant asks; for the shard record or the
    receipt of the token's shard: the tests of the Expected invariant cannot be made, so stop and escalate to
    `{escalation_owner}` with the tag value and the read. `key refused`: read the key again from
    its source, the listing's volume id or the token's digits converted as the Target proof states, and read
    once more. `no decoder`: correct the decoder's build or its place on `PATH`, as the store read's section
    states, and read once more. Where either outcome stands, stop and escalate with the printed lines. `read failed` whose message on
    standard error names a fault of the operator's side: correct it and read once more, as the store read's
    section states. A `read failed` that stands or that names the store or the read's deadline, or
    `item unreadable`: stop and escalate with the output. A `ver:` line with a `val:` line and no field: the
    decoder refused the value or ended on another status or a signal, and its message, where it printed one,
    says why; stop and escalate with the output.
  - The receipt reads `Open` or `Issued` at the candidate's token: its create may still be answered with this
    volume. While EC2 keeps the token, a retry of the create under it gets this volume and records it in the
    receipt (`create_at`). The loop runs that retry only for a pending receipt (`replace` in
    `failover/zone_loop/replace.rs`, `pending` in `failover/zone_loop/plan.rs`). For a receipt at or below its
    shard record's generation `Reconciler::create_attempt` refuses before the provider call, and the call that
    settles the token, `Reconciler::create_replacement`, has no production command: `TBD - BLOCKS EXECUTION`. A
    pending receipt that also reads `held` gets no retry until its hold is released: the create step refuses
    `Held` before its provider call. [RB-correlated-hold](RB-correlated-hold.md) releases a pending
    receipt alone; a held receipt at or below its shard record's generation gets no release there (its step 2's
    Deviation). Stop, leave the volume and any record of it as they are, and
    escalate to `{escalation_owner}` with the tag value, the receipt and the shard record.
  - The receipt reads `Issued` at the candidate's token and records a layout the adapter refuses (What the code
    does): no retry of its create is sent, and the stop of the case above ends by the settlement. The create
    step makes it (`create_at`), for a pending receipt in the loop and for a superseded one through
    `Reconciler::create_replacement`, whose command is `TBD - BLOCKS EXECUTION` as above; a held receipt takes
    no settling read until its release. On this tree no production path runs the loop's create step, so the
    receipt stays `Issued` until one does. Reread the receipt `replacement#<shard>` and go on by what it reads.
    The branches below read the receipt's `attempt` and `phase`, which `kestrike-record 'replacement#<shard>'`
    prints in its `attempt:` and `phase:` lines ([reading a store record](README.md#reading-a-store-record)). A
    receipt that cannot be read or decoded stops every volume under the token: escalate to `{escalation_owner}`
    with the lines its read printed, the `ver:` and `val:` lines among them where the commands printed them. A decoded receipt goes by its `phase:` line, which reads `open`, `issued`
    or `created` with its volume for the phases the branches name `Open`, `Issued` and `Created`:
    - `Created` with the candidate at the token's attempt: the read found the candidate alone under the token
      and the receipt recorded it. Take the volume from the top of this step under the receipt as it reads now.
      Under a pending receipt the loop leaves the volume unattached and the shard gets no replacement from it:
      escalate to `{escalation_owner}` with the receipt and the volume record. The acts that release the volume,
      the volume's retirement (`Reconciler::retire`) and the receipt's next attempt (`Reconciler::abandon`),
      have no production command: `TBD - BLOCKS EXECUTION`. The next attempt keeps the receipt's layout, which
      the adapter refuses, so the two acts leave the receipt `Open` with no create sent. A lab build of the owner's
      program runs the two acts by one word, `kestrike-owner abandon --config FILE --shard ID --volume ID --others N`.
      It runs only on the lab host that built it ([RB-activation](RB-activation.md)), on the table that FILE
      names, and a default build refuses it with status 2. For that word the scan of this step's proof is held to the account, the Region and the table that FILE names, by its `region` and `table` lines, and repeated against that table right before the word; the word's lock is the state directory's on this host alone and holds out no process of another host that reads the same table. The volume is the one that the receipt
      records, and N is a count that the caller gives of other volumes that read impaired or lost. Above 0 the next
      attempt of a receipt that reads `cause: loss` opens held, unless the receipt was released. The receipt of an
      exit has cases of its own with N above 0. An exit that still stands, whose receipt was not released and whose
      page 0 reads unfenced, opens the next attempt held; where page 0 reads sealed it opens with no hold. An exit
      that is over, whose receipt was released, opens it held, since the release was for the exit. An exit that is
      over, whose receipt was not released, opens it with no hold, as N at 0 does. No lab word releases a hold. Ahead
      of its first write the word refuses `Held` for a held receipt; `Stale` for a receipt that records another volume
      than ID or none, or that names another generation than the one after the shard record's; `SingleReach` for a
      shard of single reach whose receipt holds no judged tenure; `Conflict` for the last attempt number, for a shard
      of single reach whose receipt holds one and whose created volume is not retired yet, and for an exit whose page
      0 the code cannot judge; `Named` for a volume that the shard record names spare while the volume's record reads
      short of retired; and `ForeignVolume` for a volume whose record names another shard or none. Ahead of the
      table's open it ends with status 1 and `the mappings were written on another instance than this host's` over
      a state directory whose mappings another instance wrote, with `the assignment names another instance than this host` over one whose assignment another host's `init` signed, with `the mappings map another volume than the assignment's, or none` over one whose mappings map another volume or none, and with
      `the host's instance or its boot cannot be read` on a host whose instance or boot does not read, each with the act that
      [RB-volume-unnamed step 3](RB-volume-unnamed.md#step-3-retire-the-stranded-volume) gives. A command that
      ended with status 8 or 12, or by a signal, can be given again word for word: behind a move that landed the
      receipt no longer records ID, and the word refuses. Its line gives each record as the line of `retire` does
      ([RB-volume-unnamed step 3](RB-volume-unnamed.md#step-3-retire-the-stranded-volume)), page 0 where it read it,
      the attempt and the volume that the receipt recorded, and whether the next attempt opened held. The act that
      gives the shard a replacement, by admitting the stored layout or by starting a replacement under another layout:
      `TBD - BLOCKS EXECUTION`.
    - `Open` at the attempt after the token's: the read listed no volume under the token, and the receipt moved
      past the candidate's token. A volume that lists under that token is an orphan or a volume left
      `Provisioning` by the tests of the Expected invariant.
    - `Issued` at the token still: no settling read ran, its write did not commit, the read failed, it
      listed two or more volumes or one that differs from the volume the adapter's create makes, or it listed
      none and the running loop has not confirmed that by a second empty read of the attempt. A restart of
      the loop begins that confirmation again. The receipt
      does not say which. Stop for every volume under the token and escalate to `{escalation_owner}` with the
      receipt, the shard record and a listing of the region's volumes under the token; no step of this runbook
      chooses among the volumes. The stop ends when the receipt leaves `Issued` at the token: a settling read
      that returns one volume records it through the create step's two writes, and a confirmed empty read moves
      the receipt to its next attempt. Read the receipt again. The provider's audit record shows which of the
      token's volumes the reconciler's `CreateVolume` made. Where it ties two or more of them to the reconciler's principal and that token, as after a token
      EC2 dropped, it singles none of them out, and no record chooses among them: no
      function takes an operator's choice of volume, and the audit read is blocked as in step 5:
      `TBD - BLOCKS EXECUTION`.
  - A candidate with no volume record that any shard record or receipt names: it is no orphan; stop.
  - A tagged candidate whose record reads short of retired in another form than the `Provisioning` record
    `provision` wrote (an attachment event, a pair or a later state): it is none of this runbook's candidates; stop.
  - A candidate whose record reads `Provisioning` and that a shard record names, or that a pending receipt records:
    its replacement is in progress; stop.
  - A volume left `Provisioning` is not deleted as it stands. One that the listing of
    [RB-volume-unnamed](RB-volume-unnamed.md) step 1 reads impaired or lost: stop here and take that runbook,
    which retires it first and then releases the receipts its count latched, its own shard's among them. That
    runbook takes it at any generation of its shard record, by the receipt test of this step. Any other: no
    stop; it goes on to step 3 and then to step 4, which retires its record under two-person control. This step
    writes nothing. Once its record reads retired, by either runbook, the volume starts again at this step as a
    retired volume.
  - A retired volume that a shard record names active or spare: stop. Its own retired record is the proof, not a
    stop.
  - A retired volume that a pending receipt still records as created: stop. It is a replacement spare the loop
    rejected (`reject` in `failover/zone_loop/replace.rs` retires the record, keeps the receipt and, over a lost
    active volume, leaves the shard waiting for the operator), or a lost replacement that an abandon retired before it moved the receipt (`abandon`
    there completes the volume's retirement, the shard's settling write included, and then moves the receipt by a
    separate write). A running loop keeps an entry in memory
    for an abandon it started, from the abandon's write spend (ABANDON-OWED, same file). The entry holds the
    retirement's witness once a retirement step of this loop has returned it, and the loop then sends the
    receipt's write alone on each later step of the shard, whatever the volume then reads, until the write lands.
    An entry with no witness stays behind a retired-state write that returned unknown, and behind a settling
    shard write that failed over a record that read retired, a refused write included. That record can hold
    another reconciler's rejection, so the loop that keeps such an entry may have sent no retired-state write.
    On a survey that reads the volume's record retired and paired with the shard (the shard record names the
    volume spare, or the volume's record names the shard), a loop that keeps an entry with no witness settles the
    shard record, takes the witness and moves the receipt, whichever writer retired the volume and whatever the
    volume then reads. An entry ends when the receipt's write returns committed, when the abandon reads the receipt
    already open at the next attempt of its request and sends no write, with a retirement call of the loop that
    failed over a record short of retired, ahead of its retired-state write or on an error of that write that
    shows it did not commit, and at the loop's actuation of a survey it admits (`ZoneLoop::actuate`) whose
    records hold no pending receipt that fits the entry (another receipt, or the same receipt once the shard
    record reaches its request's generation), or the volume's record short of retired or unpaired under an entry with no
    witness, or whose directory omits the shard. A survey the loop
    discards ends no entry. One retirement leaves the running loop no entry: a retired-state write that returned
    unknown and committed behind the read of a survey that the loop then actuated. That survey read the record
    short of
    retired and its actuation ended the loop's entry, so the loop sends no receipt write for it. Where the write
    commits behind a survey the loop discarded, the entry is judged by the surveys the loop actuates, as above:
    it stands on one that reads the record retired and paired under the same receipt, where the shard's
    `Replace` step, behind the receipt's hold and a due latch, resumes the abandon, and it ends at one whose
    read the write commits behind as well. A loop with no entry, that one or a restarted loop, moves the
    receipt of a retired record that names the shard, while the shard record names no spare, on one of three
    readings, the last over a named spare as well: the active volume read available on each of the last `loss_ticks` ticks past three settle times
    of the attempt (`withdraws`), a rejected volume's receipt included; the active volume reads lost, the host of the
    volume's attach event reads lost and the volume's listing shows no foreign attachment (`abandon_cut`); or the
    created volume reads lost again on a complete view over the loss run. On every other reading it takes the receipt for a
    rejection's, and the shard waits for the operator. Over a record that names another shard or none each of them
    raises `Step(ForeignVolume)` with no store write. The records show neither the retirement's writer
    nor an entry in a loop's memory, so this step reads these cases the same way. The volume becomes a candidate
    only once the receipt has
    moved past it, by the loop or by `Reconciler::abandon` for that receipt, for which no production command exists:
    `TBD - BLOCKS EXECUTION`. Until then escalate to `{escalation_owner}`; the volume stays attached or billed
    meanwhile.
  - A retired volume that a superseded receipt records: no stop; record the receipt and its version in the evidence.
    A flip that reaches or passes a receipt's generation leaves it so: the flip that serves a retirement request
    opens no receipt of its own (`Reconciler::flip_for` in `failover/reconcile.rs`), and a flip writes a receipt
    that records the volume it displaces back unchanged (`fence`). No step moves a superseded receipt off its
    volume: `Reconciler::abandon` and the create step (`create_at`) refuse it, `Stale` or under a hold `Held`, and
    it stands until the shard's next replacement starts a receipt over it (`prior` reads a recorded volume that is
    retired as settled).
  - A candidate that a receipt of a later generation than its shard record records as created, where that record
    states single reach (`Reach::Instance` or `Reach::Attached`): the receipt is pending, and the zone loop goes on
    from it. Stop for that volume and leave it and its records as they are; the shard's row goes by
    [RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk). The repeated
    scan of step 4 and of step 5 stops on the same case.
- **Retry or reconcile:** reread right before step 4 and right before step 5.
- **Rollback or roll-forward:** none.
- **Evidence:** the records with their versions.

### Step 3: Check its attachments

- **Effect:** READ-ONLY
- **Precondition:** step 2.
- **Target proof:** the volume's `Attachments` from step 1.
- **Action:** compare each attached instance with the hosts of `{directory_file}`: their `instance` and `state`.
  For a volume that waits for a detach, look again with
  `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --output json --volume-ids <volume id> --query 'Volumes[].{id:VolumeId,state:State,attachments:Attachments}'`,
  run as written, under step 1's rules for the file recorded for `aws` and for an unread listing. The look counts
  only where its array holds one volume whose `id` is the volume asked for.
- **Expected invariant:** no attachment, or only instances of hosts the directory lists `retired`. A volume with any
  attachment waits for the detach and enters step 5 only once the Action's fresh look reads `state` `available`
  and an empty `attachments` list (EC2 refuses to delete an attached volume); an unread look shows no detach. A volume left `Provisioning` enters
  step 4 also while it is attached to a retired host's instance: its retirement writes the store's records and
  detaches nothing.
- **Timeout:** none.
- **Deviation:** attached to the instance of a host the directory lists `active` or `draining`: the global abort
  holds. Attached to an instance that no host of the directory names: the global abort holds too; record the
  instance and escalate to `{escalation_owner}`. The directory does not show such an instance as a retired host's,
  and it may be foreign: a retired host stays listed as `retired` (`DirectoryState::Retired` in
  `failover/zone_loop/directory.rs`), since the loop admits no directory that leaves out a host of the one it last
  admitted, or that returns one from retirement (`Directory::succeeds`). Attached only to instances of hosts the
  directory lists `retired`: no deviation; the volume waits as the invariant states. A detach first:
  `TBD - BLOCKS EXECUTION` (O-13; no production command sends a detach or a force-detach).
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the attachments, and each fresh look with its exit status.

### Step 4: Retire a volume left `Provisioning`

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 2 shows a volume left `Provisioning` that its deviation does not send to
  [RB-volume-unnamed](RB-volume-unnamed.md), and step 3 shows no attachment that holds the global abort, both on a
  fresh read; `{approver}`, not the requester, checked the same evidence. An orphan and a retired volume skip
  this step.
- **Target proof:** the volume id and the shard its token names; the volume's own record, which reads
  `Provisioning` as `Reconciler::provision` wrote it; and step 2's scan repeated right before the act: no shard
  record of the table names the volume active or spare, and no pending receipt records it. The create step
  (`create_at`) alone writes that record, with the volume id of the provider's reply to its own create call or,
  for an issued receipt of a layout the adapter refuses, with the id of the one volume its settling read listed
  (What the code does). A reply to the step's own create shows that the reconciler made the volume. A settling
  read compares tags and shape and names no creator, so a record and a receipt that a settlement wrote show
  neither who made the volume nor under which token. The record of a create's reply does not show under which
  token either: the record holds no token and
  names its receipt's shard only where a build that names one created it, and a tag can be stale or copied. With
  a wrong tag, step 2 read the receipt of another shard,
  and a receipt that reads `Issued` under the volume's real token still gets this volume from its retry, which
  would refuse `Conflict` over a retired record on every repeat. The act refuses while the receipt of the shard
  the volume record names reads `Issued` (RETIRE-AFTER-ISSUED-CREATE in `failover/reconcile.rs`), by its own read
  at the time of the act; that read names no token and is no proof, ahead of the approvals, of which create made
  the volume. So the proof also ties the volume to its tag's token, by one of
  two: the receipt of the token's shard records this volume, as a superseded receipt does; or the provider's
  audit record of the volume's `CreateVolume` names the reconciler's principal and the tag's token as its client
  token. A settlement can have written the receipt of the first tie, whatever layout the adapter admits now,
  and no stored field tells a settlement's write from a create's. So the first tie shows the token and not the
  creator, and the act takes the audit record for every volume, under either tie. The read of that audit record
  and its access:
  `TBD - BLOCKS EXECUTION`, as in step 5. `retire` reads the
  volume record and the record of the shard it is given, and no other shard's record: it writes only where the
  volume record names the token's shard (RETIRE-UNDER-NAMED-SHARD in `failover/reconcile.rs`), so the scan and
  not the token's shard shows that no shard names the volume. A record that names no shard, which a create under
  a build that names none left, has no retire act.
- **Action:** `TBD - BLOCKS EXECUTION`. The act is `Reconciler::retire(shard, volume)` with the token's shard
  (`failover/reconcile.rs`), which takes no gate; no production command reaches it. A lab build of the owner's
  program runs the act by the word `kestrike-owner retire --config FILE --shard ID --volume ID`, on the lab host
  that built it alone and on the table that FILE names, and a default build refuses it
  ([RB-volume-unnamed step 3](RB-volume-unnamed.md#step-3-retire-the-stranded-volume) gives its access, its line and
  its statuses). For that word the scan of this step's Target proof is held to the account, the Region and the table that FILE names and repeated against that table right before the word, and the word's lock is this host's alone.
  The production command takes the version of the volume record that both persons read, the `ver:` line of step 2's
  read, and refuses any other version ahead of its first write. `retire` conditions its writes on a read of its own,
  so over an attach record that commits behind the reviewed read it would retire a volume that step 2 stops for.
- **Expected invariant:** `retire` refuses `Named` while the record of the shard it is given names the volume
  active or spare, then refuses `ForeignVolume` unless the volume record names that shard, then reads that
  shard's receipt, since the volume record reads short of active, and refuses `Conflict` while the receipt reads
  `Issued`, and otherwise writes the volume's retired state and the settling shard write. A refusal writes
  nothing. The volume stays attached as it was, and nothing deletes it.
- **Timeout:** none until the command exists.
- **Deviation:** `Named`: stop and reread step 2. `ForeignVolume`: the volume record names another shard than
  the token's, or none; nothing was written. A record that names another shard carries a stale or copied tag,
  and one that names none has no retire act: stop and escalate to `{escalation_owner}` with the tag value and
  the volume record. `Conflict`: the receipt of the shard the volume record names reads `Issued`; nothing was
  written. A create of that shard is in flight, and the act refuses every volume short of active that names the
  shard until the receipt records the volume that create made: stop and reread step 2, whose Deviation states
  what the retry of a create in flight needs. The retirement is requested before this step names its command:
  stop and escalate to `{escalation_owner}`; the volume stays billed meanwhile. Where a superseded receipt records
  the volume, name that receipt in the escalation: the start of the shard's next replacement refuses `Conflict`
  while the receipt's volume is short of retired and the shard record names it in no role
  (`Reconciler::replacement` and `prior` in `failover/reconcile.rs`), so a later loss of that shard's active
  volume gets no replacement until this retirement commits.
- **Retry or reconcile:** reread the volume record; `retire` over a record that already reads retired makes the
  settling shard write alone.
- **Rollback or roll-forward:** none: a retired record stays retired (RETIRED-IS-FINAL). With its record retired,
  the volume starts again at step 2 as a retired volume. The retirement releases no hold. A volume that listed
  impaired or lost for a time can have latched the receipt of a loss judged beside it, and a latched hold stays
  after that volume recovers or is retired: each shard of the zone that reads `ReplacementHeld` goes to
  [RB-correlated-hold](RB-correlated-hold.md), whatever this volume's health reads now. A receipt does not record
  which volume latched it.
- **Evidence:** both persons, the volume record before and after, the shard record.

### Step 5: Delete the volume

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** steps 1 to 3 hold on a fresh read, and step 2 shows an orphan or a retired volume; `{approver}`,
  not the requester, checked the same evidence.
- **Target proof:** the volume id, its token tag value where it carries one, and the record reads of step 2 repeated
  now, the receipts included; and the volume's origin: the provider's audit record of the volume's `CreateVolume`
  names the reconciler's principal and, for a tagged volume, the token as its client token. A matching tag and the
  store's silence do not show who created a volume: a foreign volume that carries a copied tag meets both. The read
  of that audit record and its access: `TBD - BLOCKS EXECUTION`; a volume whose creation cannot be tied to the
  reconciler's principal is not deleted by this runbook. Keep the audit record of each volume's
  `CreateVolume` in `{evidence_store}` within 90 days of the create: the provider's event history drops it
  then, and a flip can displace a volume later than that.
- **Action:** `TBD - BLOCKS EXECUTION`. No cleanup command exists, and no owner ruling names the delete's authority
  (O-13).
- **Expected invariant:** none until the command exists.
- **Timeout:** none.
- **Deviation:** a delete is requested before the step is defined: stop; this runbook blocks it.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none; a deleted volume is gone.
- **Evidence:** both persons, the volume id, the time.
