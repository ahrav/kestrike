# 2026-12-31. A take's second read ends within no take only on a driver that defers what it accepts

This replaces three clauses of the entry of 2026-12-23, amended
2026-12-27, 2026-12-28, 2026-12-29 and 2026-12-31, under "Device
identity and attach" in [Decisions](../DECISIONS.md), which opens "A
soak's receipt opens with the run's line and ends with a line that
states how the run concluded". The entry stays on the page word for
word, and the rest of it stands.

The clauses, each in the entry's words, and what stands in their place:

- "The takes release no submission". The takes release no submission
  that waits: a take's pick releases none (I13 of `Disk` in
  `crates/kestrike/src/storage/device/disk.rs`), and until it has judged
  the soak itself submits no command, as the entry goes on to say. The
  second read is a take's own submit, and what becomes of it is the
  driver's to say.
- "and no take releases it", of the second read that a take can write.
  This holds on a driver that defers what it accepts. The shipped SPDK
  driver is one. On the kinds `ebs` and `hdd` its submit writes the read
  to its queue pair, whose submission doorbell the pair's next ordinary
  poll rings. On kind `nvme` it keeps the read, written to no queue,
  until a pick with room or a `ring` writes it to its pair
  (`SpdkDisk::issue` and `SpdkDisk::submit_held` in
  `crates/kestrike/src/storage/device/spdk/disk.rs`). A take's pick
  rings no submission doorbell, so on each kind the read stays accepted
  and not released through the takes. A driver that hands a command to
  its device at the submit sends the second read within the take.
- "no take releases the second read that a take can write, so no slot
  yields a second terminal within the takes". This holds on a driver
  that defers what it accepts, and there the bound's count is whole: as
  many takes as the table held commands behind the poll end them all
  where each take ends one, and the one further take leaves room for a
  single take that ends no command. On a driver that does not defer, the
  second read can end within the takes. Its terminal is one the bound
  did not count, since the bound is taken behind the poll, and it
  settles no read: the read that failed left the ledger with its failure
  in the take that wrote the second read. A take that applies that
  terminal and no other spends one of the bound and ends none of the
  commands the bound counted, and the one further take leaves room for
  it as for a take that ends no command. Two takes that end none of the
  counted commands can end the taking at its bound while a command's
  completion stands posted, the limit the entry states for entries that
  end no command. Where the ledger is empty first, the taking has ended
  and that terminal waits for the next whole poll.

Reason: the device trait binds the reaping pick and asks no driver to
hold a new submit, as the doc of `Volume::take_arrived` in
`crates/kestrike/src/storage/volume/tick.rs` states. `Soak` is generic
over that trait, and its cases run it over the simulated disk, which
hands a command to its device at the submit
(`crates/kestrike/src/storage/device/sim.rs`). So the three clauses
said of every driver what holds for one that defers. The soak's code
does not change: the taking ends at its bound on either kind of driver,
and a run in which a take wrote a second read already holds the failure
of the read whose first read failed.

The case
`a_take_s_second_read_ends_within_the_takes_on_a_driver_that_does_not_defer_and_spends_the_further_take`
of `crates/kestrike/src/soak/monitor_tests.rs` holds what the third item
says of a driver that does not defer, over the simulated disk: a take
writes a second read,
the device finishes it between two takes, a later take applies its
terminal, and the one further take credits the read behind it. It
rejects a soak that ends its taking once its takes applied as many
terminals as the table held commands behind the poll.

The doc comments of `Soak::collect_ready` and `Soak::take` in
`crates/kestrike/src/soak/mod.rs`, the help text
`crates/kestrike/help/kestrike-soak.txt` and
`docs/runbooks/failover/RB-bind-volume.md` state the same limit.

It replaces no other decision.
