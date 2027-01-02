# RB-client-key: revoke a client's principal key

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 16 |
| Status | DRAFT |
| Outcome | Every owner process that can serve the principal, a serving owner and a waiting standby alike, runs from a start behind the publication of a key file that holds the principal's new key; the principal's service runs from a start that holds the new key; and a request under the leaked key from the service's own address has failed at each owner that serves the principal, or, behind a takeover, a request under the new key was answered there, since a start admits one key for a principal. Or the procedure stops at a step marked `TBD - BLOCKS EXECUTION`, and each process that has not started again still admits the leaked key. The requests are that proof for a process of the service whose slot lists one owner. For a process whose slot lists more than one, step 5 reads `not shown`: its acts are done, no reply shows which listed owner answered, and the procedure ends at that step's escalation. |
| Applies to / excludes | One principal of the clients' key file, the file an owner's configuration names on its `keys` line, whose key has left the custody of its service. Excludes the keys of a host in the directory file, and a change of every key in place: `Owner::rekey` replaces the keys of a serving owner at a new key epoch while no request is live, the key source loads every key at key epoch 1, and no program calls `rekey`. |
| Entry conditions | `{security_owner}` has stated in writing that the key of principal `{principal}` has left its service's custody, and holds a new key for that principal: 32 bytes from a random source, which no key file holds for another principal. |
| Global abort | A step would write a key file under a name that a configuration names or has named; a step would stop a process of a shard whose row reads another state than `Protected`; or a page of the ownership, recovery, store or device routes fires for a shard that step 1 names. |
| Required access | `{owner_inventory}`, the operator file's list of each owner configuration that names the principal, with its host, its path `{owner_config}` and its shard; `{store_read_role}` for the shard records of steps 1, 3, 4 and 5; `{state_dir}` on `{reconciler_host}` for the shard rows of steps 3, 4 and 5; `{report_viewer}` for step 3's read of a standby's wait (the file that holds the host's report is `TBD - BLOCKS EXECUTION`); write access to the key file's directory and to `{owner_config}` on each listed host, with the publication's command: `TBD - BLOCKS EXECUTION`; control of each owner process and the read of its start: `TBD - BLOCKS EXECUTION`; on `{client_host}`, control of the unit `{client_unit}`, its state directory `{client_state}` and `kestrike-client`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{security_owner}` decides the revocation; `{oncall}` requests and `{approver}` approves each publication and each restart. |
| Highest effect and overlays | REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (step 4, an owner's restart); the other mutating steps REVERSIBLE, TWO-PERSON-REQUIRED |
| Execution ownership | `{oncall}` executes; `{approver}` observes steps 2 to 5. |
| Verification | Step 5, for each owner that serves the principal: a request of the service under the leaked key fails behind the owner's restart, and the same request under the new key is answered by the same tenure of that owner, or, behind a takeover, a request under the new key was answered there, since a start admits one key for a principal. Step 5 shows this for a process of the service whose slot lists one owner, as a unit over `kestrike-client` that names one `--peer` is. For a process whose slot lists more than one owner it reads `not shown`: a proof has to show that the endpoint which decided the passing request is the shard's owner, and that this endpoint's session is bound to the tenure that the shard record names, and the read of the two is `TBD - BLOCKS EXECUTION`. For each waiting standby, that its process started behind its host's publication: the read is `TBD - BLOCKS EXECUTION`. |
| Escalation | `{escalation_owner}` |
| Entry points | A planned action: the statement of `{security_owner}` that a principal's key has leaked. No alarm row names this runbook. |
| Evidence | For each host: the names of the earlier key file, the new key file and the configuration, the SHA-256 of each file's bytes and the time of each rename. For each process: the times of its stop and its start. For each owner: the three `kestrike-client` replies of step 5 with their exit statuses and times; for a process whose slot lists more than one owner, the reading `not shown` and the endpoints its slot lists. All in `{evidence_store}`, with no byte of a key. |

## What the code does

An owner process reads its configuration and then the key file that the configuration's `keys` line names, once,
at its start (READ-ONCE in `crates/kestrike/src/host/keys.rs`, `PrincipalKeys::of`). The key file holds one line a
principal: the principal's number, `=` and 64 hexadecimal digits. The loader refuses a principal with two keys
and a key that two principals share, and every key loads at key epoch 1 (`EPOCH`). So a start admits one key for
a principal: the leaked key or the new key, never both.

A process serves with the keys of its start until it ends. `incarnate` in
`crates/kestrike/src/host/incarnation.rs` takes the endpoint's keys with its composition, ahead of its role
read, and a standby holds them through its wait: the owner that its takeover starts authenticates with them.
The case `a_standby_that_waited_through_a_publication_of_the_keys_serves_its_takeover_with_the_keys_of_its_start`
of the host cases holds this. A standby that started before a publication and took over behind it serves the
client that holds the earlier key and fails the session of the client that holds the new one, and an owner that
started behind the publication does the reverse. A publication of a new key file therefore changes the keys of
no running process. A process stops admitting the leaked key when it ends, and a shard stops admitting it once
its owner process and each process that waits for the shard, named standby or in no role, have started again
behind the publication on their hosts. The open line of an owner process, a host report and the reconciler's status carry no field of
the key file, so no read of this tree shows which keys a running process holds: the proof for a process is its
start behind its host's publication.

The order of the steps follows from that. Every host publishes first. Then a shard's waiting standby starts
again, and only then its owner. An owner that fails behind its own restart is then followed by a standby that
holds the new keys, and one of the shard's two processes is up at every moment of the procedure. An owner that
restarted ahead of its standby and then failed would be followed by a takeover that admits the leaked key again.

The principal's service takes the new key by a start in a fresh process: the hosted client takes
one start a process
([the hosted client's guide](../../agents/hosted-client.md#one-start-in-a-process-and-which-failed-starts-may-be-tried-again)),
`kestrike-client serve` reads its `--key-file` at its start and calls no rekey
(`crates/kestrike/src/bin/kestrike-client.rs`), and a service that links the client can call `Handle::rekey`,
which is refused at the key source's one epoch.
Behind the restart of its shard's owner, the owner drops each frame of the service as `Unauthenticated`, since
the frame's tag fails under the key of the owner's start (`DropReason` in `crates/kestrike/src/net/owner.rs`).
The service's opening gets no answer, spends its resends and ends failed, a get that goes out on the session from
ahead of the restart ends `Failed` with status 19 or `Expired`, and each request with no session
active ends `OwnerUnavailable`
([sessions and recovery](../../agents/hosted-client.md#which-session-policy-this-runtime-has)). The principal's
requests fail from the stop of its shard's owner until a fresh process of the service, started with the new key,
has an active session with the owner's new tenure: the owner's restart and recovery, the read of step 5 and the
service's own start. No figure of this tree bounds that time. Every other client of a restarted owner loses its
session at the owner's stop and opens a new one by its session policy once the new tenure serves; what its
unsettled requests end as stands in the same guide under
[a session that is replaced](../../agents/hosted-client.md#a-session-that-is-replaced).

A reply shows which owner answered only where one owner could answer. A process sends a request to one endpoint
of its one slot, the one that holds the shard's route (`crates/kestrike/src/bin/kestrike-client.rs`). A process
starts with no route, and a route's high-water mark turns away the answer of a tenure below one that the process
has heard and never proves an answer current (`crates/kestrike/src/net/client/route.rs`): a fresh process that
has not heard the successor can take the answer of a deposed owner. A request word's reply names no endpoint and
no session: the reply of `miss` holds the key's name, the get's ending and its time
(`crates/kestrike/src/native/hosted/words.rs`). So a process whose slot lists one owner is answered by that owner
or by none. For a process whose slot lists more than one owner, no word of this tree shows which of them decided
a get, or under which tenure. The word `status` of `kestrike-client` states a deciding endpoint and that
endpoint's session for a put that the start published, and for no get. Step 5 makes no put: its request words
write nothing at the owner.

The revocation removes no object. Where the principal is on the configuration's `put` line, the holder of the
leaked key could put objects, and each one stays served until it expires, is evicted, is replaced or is purged.
The same grant takes invalidates: an interval that the holder had acknowledged stays, and each fill at a version
inside it ends `Failed` with status 30 ([Versions](../../agents/hosted-client.md#versions)).

A key alone opens no owner. On the device path a received frame reaches the owner only where its source address
and port belong to a configured peer (`crates/kestrike/src/native/wire.rs`), and the owner drops a datagram that
carries no peer (`NoPeer`). For a peer's frame, `admit_fields` in `crates/kestrike/src/net/auth.rs` holds the
frame's principal to the one that peer's `client.<n>` line configures and its key epoch to the ring's, ahead of
the tag. A session then activates only on a CONFIRM that names the owner nonce and the epoch of the CHALLENGE the
owner sent to that peer's address (`crates/kestrike/src/net/session.rs`). So a holder of the leaked key also
needs the client's address: its frames arrive from the address and a port that the owner's configuration gives
the principal, and it reads what the owner sends there. That narrows the use of the key to the client's own
host and to a sender that can take that address on the owner's network. The address is no second secret: it is
known on that network, a key that leaked from the client's host leaked beside it, and this tree states no rule of
the network that keeps another sender off the address. Treat the leaked key as usable at a process until that
process has started again.

### Step 1: Name the hosts, the processes and the service

- **Effect:** READ-ONLY
- **Precondition:** the entry conditions hold.
- **Target proof:** the number `{principal}` of the statement of `{security_owner}` stands in a `client.<n>`
  line of each configuration that `{owner_inventory}` lists.
- **Action:** from `{owner_inventory}` take each owner configuration that names `{principal}`: its host, its
  path and its shard. The read of which owner configurations of a fleet name a principal is
  `TBD - BLOCKS EXECUTION`: no program of this tree lists them, so the list is the operator file's. For each
  such shard read the shard record, key `shard#<shard>`, as
  [reading a store record](README.md#reading-a-store-record) states, and take its `owner:` and `standby:` lines.
  The processes of this procedure are, for each shard, the owner process on the host of the `owner:` line and
  the owner process that waits as standby on the host of the `standby:` line. An owner process of the shard on
  any other host of the list belongs to them too: it waits in no role with the keys of its start, and it becomes
  the standby with no new start once the shard record names its host (`stand_by` in
  `crates/kestrike/src/host/recover.rs`). The hosts of step 2 are those
  hosts and every other host of the list. The service's processes are those on `{client_host}` that start with
  the principal. A process reaches each endpoint its one slot lists and no other
  ([the hosted client's guide](../../agents/hosted-client.md#one-owner-a-process-and-what-one-owner-holds)): a
  unit over `kestrike-client` that names one `--peer` lists its one peer, so the service runs one such unit for each owner endpoint it
  reaches, and a service that links the hosted client or the C interface may list a shard's owner and its
  standbys in one process's slot. A unit that names two `--peer` words lists the two owners they name, a shard's
  owner and its standby. Keep, for each process, the endpoints its slot lists, which step 4's
  Deviation reads: the `--peer` word of a unit that names one `--peer` names its one, the two `--peer` words of a
  unit that names two name its two, and the read of a linked service's slot is
  `TBD - BLOCKS EXECUTION`, since no program of this tree prints a running service's configuration.
- **Expected invariant:** each shard's record names an owner and a standby, and the list holds a configuration
  for each of the two hosts.
- **Timeout:** none.
- **Deviation:** a record names a host that the list lacks: stop and escalate to `{escalation_owner}` with the
  record and the list, since a process outside the list would keep the leaked key. A record whose `reach:` line
  reads `instance` or `attached` names no standby at any time, and its row reads `Protected` without one: step 3
  has nothing to restart for it and counts as passed, and step 4 restarts its owner, under the same approvals,
  with no process behind it. A record of shared reach names no standby:
  take the shard's row to the standby-capacity guide `RB-route-standby-capacity` first, and come back once the
  shard reads `Protected`.
- **Retry or reconcile:** steps 3 and 4 read each record again: a takeover or a handoff between the reads
  changes both lines.
- **Rollback or roll-forward:** none.
- **Evidence:** the list, and each record's two lines with its `ver:` line.

### Step 2: Publish the new key file and the configuration on each host

- **Effect:** REVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 1 named the hosts, and no process of step 1 has been restarted for this procedure.
- **Target proof:** on the host, the configuration at `{owner_config}` names `{principal}` on a `client.<n>`
  line, and its `keys` line names the key file that the evidence of the host's last publication names.
- **Action:** `TBD - BLOCKS EXECUTION`: no program of this tree writes a key file for a serving owner. The act
  is the publication that READ-ONCE in `crates/kestrike/src/host/keys.rs` orders, on each host of step 1, the
  standbys' hosts and the owners' hosts alike, ahead of every restart. Check the bytes of the new key file
  under the key source's rules for the configuration's clients and its PUT grant ahead of the write
  (`PrincipalKeys::parsed`): a key file that a start refuses ends each restart of steps 3 and 4 at that
  refusal. Write the whole new key file under a
  name that no configuration has ever named, at mode 0600: each other principal's line as the earlier file
  holds it, and the new key on the line of `{principal}`. Hold the new file to the earlier one, the file that the
  configuration's `keys` line names, ahead of the rename: the two hold the same principals, the line of
  `{principal}` differs, and every other line is the same. The key source's rules admit a file in which the new key
  stands on another principal's line, the earlier file's own bytes, and another owner's file, and a start admits the
  leaked key under each of them or refuses another service. Sync that file and its directory. Then replace the
  configuration by one whose `keys` line names the new file and whose other lines stand as they stood: a synced
  file renamed into place, and its directory synced. The earlier key file stays as it stands.
- **Expected invariant:** a start on the host reads the new configuration beside the new key file or, ahead of
  the rename, the earlier pair. Each running process keeps the keys of its start and still admits the leaked
  key.
- **Timeout:** none.
- **Deviation:** a sync fails ahead of the rename: the change is not made on that host. A directory sync fails
  behind the rename: the publication is unconfirmed. In both cases stop on that host with both key files
  standing and escalate to `{escalation_owner}`.
- **Retry or reconcile:** read the configuration's `keys` line first. A second publication takes a further new
  name.
- **Rollback or roll-forward:** roll forward. A publication is undone by a further one under a further name,
  and no publication names a key file that holds the leaked key.
- **Evidence:** for each host the three names, the SHA-256 of each file's bytes and the time of the rename.

### Step 3: Restart each waiting standby

- **Effect:** REVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 2 is done on every host of step 1, and the shard's row in `status.json` reads the
  state `Protected` ([reading the reconciler status](README.md#reading-the-reconciler-status)).
- **Target proof:** the shard record, read again as in step 1: its `standby:` line names the host whose process
  this step restarts, and its `owner:` line names another host.
- **Action:** `TBD - BLOCKS EXECUTION`: on this tree no production binary runs an owner process, so no unit
  and no command stops and starts one. The act is one stop of the standby's owner process and its next start,
  one shard at a time. That start reads the configuration and the key file of step 2 (`PrincipalKeys::of`) and
  waits as standby again. Each other waiting process of the shard that step 1 names is stopped and started again
  ahead of the standby's, so a designation that the standby's own restart causes names a process with the new
  keys.
- **Expected invariant:** the shard's owner serves throughout. The restarted process holds the new keys and
  waits again. The row is no sign of that wait: it reads `Protected` until the standby has shown no wait for
  63 s and the fresh window (`ZoneBounds::standby_silent_us`), so it also reads so while the stopped process is
  down. The restarted process's own wait shows in its host's
  report ([reading a host report](README.md#reading-a-host-report)); the file that holds that report is
  `TBD - BLOCKS EXECUTION`.
- **Timeout:** `{standby_wait}`.
- **Deviation:** the restarted process ends at its start with a refusal of its configuration or its key file:
  the shard has no waiting standby. Stop, restart no owner, and escalate to `{escalation_owner}` with the
  refusal's line; the correction is a further publication of step 2. The host's report shows no wait of the
  restarted process inside the timeout, or the row does not read `Protected`: stop, restart no owner of that shard,
  and take the row's state and blocker to the standby-capacity guide `RB-route-standby-capacity`. The record
  names another standby than step 1 read: take step 1 again for this shard.
- **Retry or reconcile:** read the shard record and the row first.
- **Rollback or roll-forward:** none. The restarted process admits every other principal as before.
- **Evidence:** the record's lines, the row before and after, and the times of the stop and the start.

### Step 4: Restart the shard's owner

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step 3 passed for this shard: its standby started behind its host's publication and waits, by
  a host report sealed behind that start ([reading a host report](README.md#reading-a-host-report)),
  and the shard's row in `status.json` reads the state `Protected`. Each other waiting process that step 1 names
  started behind its host's publication too.
- **Target proof:** the shard record, read again as in step 1, names the owner and the standby that step 3
  read.
- **Action:** `TBD - BLOCKS EXECUTION`, for the reason step 3 gives. The act is one stop of the shard's owner
  process and its next start, one shard at a time. That start reads the configuration and the key file of
  step 2 and recovers the shard. Once every process of the host that reads this configuration has started behind
  the publication, the earlier key file is removed: a configuration set back to it is then refused at its start.
- **Expected invariant:** from the owner's stop until its next tenure serves, no process serves the shard, and
  every client of the shard fails. The next tenure admits the new key for `{principal}` and every other
  principal's key as before, and the shard's row reads the class `Served`. Where the hosts' agents declare the
  owner lost meanwhile, the standby of step 3 takes the shard over with the new keys.
- **Timeout:** `{owner_wait}`, sized from how long the shard's recovery takes, which no constant bounds ([the sizing guide](../../sizing.md)). The agent's restart grace, 60 s (`RESTART_GRACE_US`), bounds a silence and no restart: a recovery that publishes
  progress renews [the host's silence clock](RB-blocker.md#the-health-bit-of-a-host). The wait is that of a standby's takeover, `{takeover_wait}`, from the read of the shard record that names the standby owner, and from nothing else. Until the record names it, the wait stays `{owner_wait}`. A planned handoff writes the same change and its target restarts as the owner, so while the zone's gate holds a handoff of the shard the wait stays `{owner_wait}` too, unless a fresh entry of the new owner at the record's tenure reads `entries.recovery.kind` `takeover`. A count of time behind the stop shows no takeover, and a
  host that reads `unhealthy` can read so for another shard. A standby's entry of a `takeover`, running or refused,
  can be of an attempt from ahead of the stop, and its `entries.recovery.age_us` beside its report's stamp does not
  settle that: the stamp is the higher of the host's clock and its writer's last stamp
  (`Envelope::slot` in `failover/report.rs`).
- **Deviation:** the row does not read `Served` inside the timeout: take the row to the recovery guide
  `RB-route-recovery`, and restart no further owner until this shard serves. The record names the standby of
  step 3 as owner: that process holds the new keys. Where the slot of the service's process does not list
  the new owner, as the slot of a unit over `kestrike-client` that names one `--peer` does not, go on to step 5 at that owner behind
  [RB-handoff](RB-handoff.md) step C1: the process's start toward the new owner carries the new key, and the
  `miss` that then exits 0 is the proof, with no first request under the leaked key. It is the proof where that
  start names the new owner as its one `--peer`; a start whose slot lists a second owner reads `not shown` at
  step 5. Where the slot of the service's process lists the new owner, step C1 starts nothing for it: the process follows the shard to the
  new owner with the leaked key of its start, and that owner answers no frame under it. Take step 5 in full
  at that owner, its request under the leaked key and its fresh start of the service with the new key
  among its acts. Such a slot lists the former owner beside the new one. The step's acts are done for it and its
  proof is not: step 5's Target proof names one `--peer`, no reply shows which of the two listed owners answered,
  and the step reads `not shown` for this process. The former owner's next start reads the files of step 2. The record names another owner or another standby than step 3 read, ahead of
  the stop: restart nothing and take step 1 again for this shard.
- **Retry or reconcile:** read the shard record and the row first.
- **Rollback or roll-forward:** roll forward. No step publishes the leaked key again.
- **Evidence:** the record's lines, the row before and after, and the times of the stop and the start.

### Step 5: Prove the leaked key dead at the owner and start the service with the new key

- **Effect:** REVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step 4 passed for this shard: its row reads the class `Served`. The service's process on
  `{client_host}` whose slot lists this owner still runs from its start with the leaked key.
- **Target proof:** the `--principal` word of the unit `{client_unit}` reads `{principal}`, and its `--peer`
  word names the address and port of this shard's owner. The unit names that one `--peer` and no second, and its
  `--state` word names `{client_state}`: the step's proof holds for such a unit. A process
  whose slot lists more than one owner, a unit that names two `--peer` words or a linked service, has no such
  proof: its acts go on, and the Expected invariant states what its replies do not show.
- **Action:** for a unit over `kestrike-client`, whose rules `docs/client-host.md` states. Read the shard
  record as in step 1 and keep its `generation:`, `owner:` and `attempts:` lines. Then run
  `kestrike-client miss --state {client_state} --seed {seed} --limit-ms {limit_ms}` against the running
  service, which holds the leaked key: it exits 1 with a reply whose first word is `failed`. Run the same word once
  more, two seconds or longer behind that reply: it exits 1 again. The first of the two goes out on the session from
  ahead of the owner's restart and fails whatever key the owner admits, so the second one is the reading. Then stop the unit
  with `kestrike-client stop --state {client_state} -- systemctl stop {client_unit}` and read its end with
  `kestrike-client check --state {client_state}`. Give the unit's `--key-file` word a new file that holds the
  one line of `{principal}` with the new key, at mode 0600, synced with its directory ahead of the unit's
  start; the write of that file is `TBD - BLOCKS EXECUTION`,
  since no program of this tree writes it. The new file's name changes the unit's text, so run
  `systemctl daemon-reload` ahead of the start: without it the service starts with the leaked key again. Start
  the unit with `systemctl start {client_unit}` and run the same
  `miss` word under the new key: it exits 0 with a reply whose first word is `ok`. Read the shard record once more. A
  service that links the hosted client
  or the C interface has no request word: it ends its process and starts a fresh one whose configuration holds
  the new credential, and the command that shows its three requests is `TBD - BLOCKS EXECUTION`. That command
  has to print, for the request that passes, the endpoint that decided it and that endpoint's session, its owner
  boot nonce and its tenure. A unit that names two `--peer` words takes the acts above as a unit of one does; its
  replies are kept as evidence and are no proof.
- **Expected invariant:** for a unit that names one `--peer`: the second `miss` under the leaked key fails because
  the owner answers no frame under that key. A
  request that fails for another cause reads the same, so a reply that reads `failed` proves nothing by itself. The
  `miss` under the new key passes only where its get ended `Missing`, which the owner decided: the unit's one slot
  lists its one peer, so no other owner's answer reaches its get, and the owner admits the new key
  from the service's address. Where both reads of the shard record name the same owner at the same
  `generation:` and `attempts:` lines, the replies show one tenure that serves the principal and answers nothing under the
  leaked key. The owner's own count of the frames it dropped as `Unauthenticated` would show that refusal
  directly; its read is `TBD - BLOCKS EXECUTION`. The replies show nothing of a
  waiting standby, which no request reaches: its proof is the start of step 3. For a process whose slot lists
  more than one owner the replies show less. An endpoint of the slot decided a get that ended `Missing`, and no
  reply names it. A fresh process holds no high-water mark for the shard, so nothing turns the former owner's
  answer away until the process has heard the new tenure. A proof for such a process has to show two facts: that
  the endpoint which decided the passing request is the shard's owner, and that this endpoint's session is bound
  to the tenure that the shard record names, its `generation:` with an epoch of twice its `attempts:`. The read
  of the two is `TBD - BLOCKS EXECUTION`: no program of this tree prints the endpoint that decided a get, and so
  none prints that endpoint's session for it. So the proof reads `not shown` for that process, whatever its
  replies read, and it does not read as passed.
- **Timeout:** `{limit_ms}` and one minute for each request word, from its start: the word ends by itself inside that
  bound. One that prints no reply line and exits 1 names its cause on the error stream and reads nothing of a key: run
  it once more. One that has not returned by then: end its process, which writes nothing at the owner, leave the unit
  as it stands and escalate to `{escalation_owner}`. The unit's stop takes its `TimeoutStopSec` at the most, 180 s in
  the unit that `docs/client-host.md` states. Between that stop and the start with the new key no bound applies: the
  client may stand stopped until the new file is written, since the owner of step 4 answers no request under the leaked
  key. No start with the leaked key ends that wait.
- **Deviation:** a `miss` under the leaked key exits 0: the owner admits that key, so its process did not start behind
  its host's publication, or the key file of that publication still holds the leaked key. Stop, leave the service as it runs, and escalate to `{escalation_owner}` with the
  reply and the evidence of steps 2 and 4. For a unit whose slot lists two owners, one of the two admits that key
  and the reply does not say which: the acts are the same, with the evidence of steps 2 to 4 for both. The `miss` under the new key exits 1: read the reply's `code=check:` fact and
  the service's key file against the line step 2 published for `{principal}`, and escalate with both. A stop
  of the unit that `docs/client-host.md` reads as unresolved: start no hosted client on that host and escalate.
  The two reads of the shard record differ: another tenure took the shard between them, and the replies
  show nothing of it. Escalate to `{escalation_owner}` with both readings: that tenure's proof is its
  process's start behind its host's publication. The process's slot lists more than one owner: do the step's
  acts, record the proof as `not shown` with the endpoints that its slot lists and each reply in hand, and
  escalate to `{escalation_owner}`. Nothing of it reads as passed.
- **Retry or reconcile:** a request word may run again; it writes nothing at the owner.
- **Rollback or roll-forward:** roll forward. The service does not start with the leaked key again.
- **Evidence:** the three replies with their exit statuses and times, both readings of the shard record, and the
  lines of the stop and the `check`. For a process whose slot lists more than one owner, the reading `not shown`
  and the endpoints its slot lists beside them.
