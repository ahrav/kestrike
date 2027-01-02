# 2027-01-02. In a lab build the host agents of a zone hear one another, and a supervised standby's agent nominates by itself

A lab owner's configuration can state a zone link, eight keys that stand
together or not at all (`crates/kestrike/src/host/zone_link.rs`, LINK-WHOLE
of `host/config.rs`). Under it the host agent of a supervisor's process
(`crates/kestrike/src/bind/supervise/agent.rs`) is the host of the stated
number: it binds one UDP port, reads the hosts of its zone and their two
detection keys from the file `peers` of its state directory, reads the
zone's shard records through a thread of its own, and hands the agent's
turn the heartbeats, the probe messages and the sync that the turn could
only be given in a test before. With no setting the agent stands alone as
it did, in every build, and a build without the lab cfg refuses each of the
eight keys by its name. The rules stand as LINKED, CLOCK-SHOWN,
LINK-KEPT-OR-NO-START and LOSS-LEARNED of `bind/supervise/agent.rs`,
RULES-AT-LOAD and RATIOS-FIXED of `host/zone_link.rs`, and the heads of
`peers.rs`, `port.rs`, `syncs.rs` and `alone.rs` beside it.

Eleven choices are made with it.

- **The host's number and the store's directory are keys of the setting,
  `zone_host` and `zone_store`, for now.** A lab store names host 1 as every
  record's owner and is read by one process, so no lab configuration states
  a host's number or a table of its zone. The agent reads the records
  through one small trait (`ZoneRecords` of `syncs.rs`), whose one
  implementation reads a directory in the file store's record format with
  no lock and no write. Both keys leave the setting, and the reader of the
  zone's table takes that implementation's place, with the change that
  gives the owner's configuration its host and its zone's table.
- **The peers file has the form of the directory's host projection, and a
  word makes it.** `peers` holds, for each listed host, its number,
  instance, partition, color, state, the IPv4 address and port of its
  agent, and its heartbeat key and its probe key; `Directory::new` admits
  the listing, so the file has no place for a report key or a request key.
  The lab word `peers` writes the host's own line from the state
  directory's verified assignment and from the two keys that derive from
  its host key, as the file `peers.entry`, and installs `peers` from that
  line and from the `peers.entry` of each other host. No person types a
  key. An entry file leaves its host by a copy under the operator's own
  account over an authenticated channel into a directory private to the
  lab's user. Both files are of mode 0600 and renamed into place; a reader
  takes a file whole or refuses it whole, by one loader at the start and
  at each sync. A refusal names a line or a field, the listing and a peer
  print no key, and the two key types derive no `Debug`.
- **A start ends where the listing fails the premise of one nomination,
  and says one line where it stands below the partitions a zone needs.**
  The premise: for each other listed host that is not retired, the hosts
  outside its partition, other than the reader, stand in two partitions or
  more; a draining host counts there as an active one, and a retired
  host as none. Below it the host could gather no quorum whatever is
  answered.
  Step 4 of the activation runbook asks more, four partitions of two
  hosts or three of three; a listing under that starts, and the start
  says the rule's name, PARTITIONS. Rejected: ending every start under
  step 4's rule, which refuses the smallest zone in which a nomination can
  form and which a run needs to show one.
- **The records are read off the loop, at the sync period the setting
  states.** One worker thread, `supervisor-zone`, reads the peers file and
  the records, each period behind the read before it, and leaves the
  newest reading in one place that the loop empties. A reading that is no
  sync hands the agent nothing and is said once; the agent goes on by its
  last sync under its own rule on a sync gap.
- **One port, bounded work, no answer of the port's own.** The port is the
  setting's `zone_port` at the address the peers file states for the host;
  a start ends where that address names another port or does not bind. A
  take reads 256 datagrams at the most into one buffer of the longest
  heartbeat's length and a byte. The port sends what a turn of the agent
  gave back and nothing else, so a datagram that does not verify draws no
  datagram.
- **The agent trusts its clock only on a trusted reading of this turn.**
  Under `clock=segment` the supervisor opens a reader of the bounded-clock
  daemon's segment, as an owner's start does, and each turn reads it. Under
  `clock=fixture`, and where the reader is refused, the agent is handed no
  provider: the fixture's reading shows nothing of the host's clock. An
  agent that does not trust its clock casts no DEAD vote and nominates
  nobody.
- **The window, the jitter, the suspicion's count, the sync period and the
  zone's silent window are values of the setting, checked at the load.**
  Every other bound follows from the window by a fixed ratio, and the
  quorum is the arbiter's least, two, which no setting moves. A setting
  that breaks a rule is refused with the rule's name (`LinkRule`), and the
  start prints the values in force. A window stated short for a run shows a
  loss sooner than a zone under a shipped window does.
- **A nomination is given to the incarnation whose status it rests on.**
  A turn's output names, for each nomination, the incarnation of the
  standby's status that addressed it (`Outputs::addressed` of
  `host/agent.rs`), and the shell drops a nomination where the child that
  runs is another, in one line. A successor that has not shown the agent
  its own wait is nominated by nothing of its predecessor's.
- **THE LOSS LEARNED is one line at a nomination's first send.** The
  supervisor says `loss-learned` with the owner's host, the shard, the
  generation, the owner and the attempt of the targeted tenure, each
  counted vote as `PROBER@PARTITION`, the age of the owner's last admitted
  heartbeat or `none`, the time of the turn whose tick published the
  nomination, the turn's time on the boot clock and on the wall clock, and
  `concluded=lost-by-votes`. The detector gives the votes and the
  heartbeat's time out through one read (`Watch::counted` of
  `failover/detect/host.rs`), which changes no state, bound or decision.
- **A listed host that serves no shard runs its agent by a word of its
  own, `agent`.** It says first that it runs the agent alone and opens no
  device, holds the supervisor's lock and the owner lock of its state
  directory to its end, ends where a shard record names its host as owner
  or standby, installs no report and writes nothing into the zone's store.
  Such a host holds one attached and bound volume that no process opens
  and that no shard record names, since the word reads the key and the
  assignment by the supervisor's own steps; it holds no provider
  credential. Rejected: a provision of its own for a host with no volume,
  which changes `init`, the keyed read and the gate for a lab host.
- **The hosts of a zone run the setting together.** A supervisor of a
  build before the link, and one with no setting, binds no port and sends
  nothing, so to a linked standby it reads silent from its first window.
  A host enters a zone's peers files once its supervisor runs with the
  setting and leaves them first on a rollback. The two codecs keep their
  versions.

What it does not change: the detector's core and the arbiter's, the quorum,
what a takeover asks and its order, and every gate. No volume is taken from
a host, no provider is called, and a host whose agent hears nobody or reads
no store serves on for as long as its child does.

This adds to the entry of 2027-01-02 in
[decisions](2027-01-02-0525-supervisor-hands-its-child-an-inbox-pipe.md),
whose pipe carries the nomination. It replaces nothing of that entry. Its
sentence "The supervisor's agent hears no other host and keeps no
nomination, so its turns give back no message of its own, and LOCAL-ALONE
of `bind/supervise/agent.rs` holds for what it hears." stands as written.
NOT KEPT in a lab build whose configuration states a zone link: there the
agent hears the hosts of its peers file, keeps the nominations of its own
detector and gives one back for its standby (the case
`the_standby_s_agent_nominates_a_killed_owner_on_two_votes_and_its_child_s_takeover_stops_at_the_fence_check`
of `bind/supervise/zone_tests.rs`). The head of
`bind/supervise/agent.rs` keeps each of its sentences on an agent that
stands alone as it was written and says the same behind each.

Not shown: every case runs its hosts on one machine over the loopback
network and one store directory, under a window of 200 ms; no run crossed
two hosts, a provider's network or a shipped window. The lab build's `run`
ends a standby's wait at its first view period, so the standby's child of
the case with real programs is the test executable on the library's own
wait, and no run of `kestrike-owner` takes a nomination. No case reads a
clock segment: the cases' trusted clock is the scripted provider. The
records come from a directory that a case lays out, and no case reads them
beside a writer of the store.
