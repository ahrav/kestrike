# 2027-01-02. A bind reads its interface again, eight times at the most inside the time of one read, where the host's count of device events moved across the read

The capture of an ENI's network state (`Host::net_state_listed` in
`crates/kestrike/src/bind/eni.rs`) takes `/sys/kernel/uevent_seqnum`
ahead of its tables and listings and behind them. Where the two readings
are numbers that differ and the pass met no refusal, the capture makes
the whole read again, with programs of its own and with nothing of the
earlier pass in its answer.

- How often: eight passes at the most, `NAME_PASSES`, the bound that
  `Host::ena_function` has for the same count.
- Inside which time: the 30 seconds that the first pass's programs have
  (`LIMITS` in `crates/kestrike/src/bind/tool.rs`), read on the kernel's
  monotonic clock ahead of their start. No pass begins behind that
  instant, and the programs of a further pass end by it
  (`Started::end_by`). All passes together therefore hold the host's
  route-step lock no longer than one pass may.
- What is handed out: the state and the listings of a pass across which
  the count stood still, and nothing else.
- What is refused as before: a count that moved across every pass, or
  that moved as the time ran out, with `Unverifiable("name")` behind the
  last pass; a count that cannot be read as a number, with the same word
  and at once; every other refusal of a pass, at once and under its own
  word. A count that moved beside a name that no longer carries the
  ENI's MAC stays `name` at once, since a wrong MAC is a cause of its
  own.

This supersedes one clause of the entry of 2026-12-25 under "Device
identity and attach" in [Decisions](../DECISIONS.md) that opens "The
unused-device check of a bind makes three causes into a new try". The
clause, in the entry's words: "The ENI's state read (`net_state_from` in
`crates/kestrike/src/bind/eni.rs`) compares the same counter across its
one read and refuses `Unverifiable("name")` where it moved across a read
that otherwise succeeded; it keeps its one read, and `ena_function` there
reads its pass again through `NAME_PASSES`." The rest of the entry
stands.

Reason: the count moves with an event of any device of the host, in every
network namespace, and a host sends such events for a while behind a
boot. The boot unit's bind is final at exit 1, so one event of another
device inside the read left a right boot without its cache until a person
came. A bind reads the interface twice, and the second read stands behind
the move of the volume's controller to `vfio-pci`, so a refusal there
took the volume back as well. The case
`an_event_of_another_device_costs_the_capture_a_further_pass_and_no_refusal`
of `bind::eni_tests` holds that history: nothing of the interface changes,
three events are sent inside one pass, and a capture of one read refuses
for nothing.

The clause gives no reason for the one read. What the comparison protects
stays whole: a device renamed away and back while its tables are read has
its addresses and routes under a name that the read does not look for, so
a state is taken only from a pass across which the count stood still.
Each pass opens and closes with its own reading of the count.

What is lost is the immediate refusal. A capture under a count that keeps
moving refuses behind its last pass and no longer behind its first, and
holds what its caller holds until then, inside the time that one read
already had. At the second read the volume has left its kernel driver, so
such a bind also gives the volume back later by the time of its further
passes.

Limits. A process that keeps the count moving still keeps a bind from its
capture. The 15 seconds of an ENI's resolution (`DISCOVERY_LIMIT`) hold
as before, so passes that together run past them end the resolution with
`Limit("deadline")` and not with `name`. The neighbor read of a bind
compares the same count and is not made again. No run measured how long a
host sends events behind a boot.
