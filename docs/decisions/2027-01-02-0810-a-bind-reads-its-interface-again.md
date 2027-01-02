# 2027-01-02. A bind reads its interface again where the host's count of device events moved across the read, eight reads a capture at the most

The capture of an ENI's network state (`Host::net_state_listed` in
`crates/kestrike/src/bind/eni.rs`) takes `/sys/kernel/uevent_seqnum`
ahead of its tables and listings and behind them. Where the two readings
are numbers that differ and the pass met no refusal, the capture makes
the whole read again, with programs of its own and with nothing of the
earlier pass in its answer. A further pass can succeed, and it can show a
refusal that the pass before it did not.

- How often: eight passes at the most, `NAME_PASSES`, the bound that
  `Host::ena_function` has for the same count.
- Until when: the capture reads the kernel's monotonic clock ahead of the
  start of its first programs and adds the 30 seconds that a program's
  run has (`LIMITS` in `crates/kestrike/src/bind/tool.rs`). Ahead of each
  further pass it checks the clock, and where that reading is at or
  behind the instant it begins none. The waits for the input, the output
  and the exit of a further pass's programs end by the same instant
  (`Started::end_by`). The instant bounds no start of a program, no read
  of a file and no clean-up of a program that is stopped, so a pass can
  end behind it. Where the clock cannot represent the instant, the first
  pass runs and no further one begins.
- The capture that starts ahead of time: a bind's second look at the
  interface starts a capture while the metadata still lists the
  interfaces, and throws it away where the list changed. That capture
  makes one pass (`Host::net_state_once`). Where its work would serve and
  the count had moved, the look captures anew, with eight passes at the
  most, as it does where the list changed. Further passes of a capture
  that is thrown away would spend the time that the whole look has
  (`DISCOVERY_LIMIT`), and a bind whose capture behind the changed list
  met no event could end with `Limit("deadline")`.
- What is handed out: the state and the listings of a pass across which
  the count stood still, and nothing else.
- What is refused as before, each as the capture's own answer: every
  refusal that a pass met, at once and under its own word, whatever the
  count reads behind it; a count that cannot be read as a number, ahead of
  a pass or behind one that met no refusal, with `Unverifiable("name")`
  and at once; a count that moved across every pass, or that moved as the
  time ran out, with the same word behind the last pass. A count that
  moved across a pass that met no refusal, behind which the address under
  the interface's name does not read as the ENI's MAC, stays `name` at
  once. That failed check proves no rename, since an address that cannot
  be read fails it too; it leaves nothing that shows a further pass by
  this name to be one over the ENI.

A refusal of a pass is the capture's answer, and the bind can end by
another word ahead of it: the resolution of the ENI is judged first, as
with `Limit("deadline")` or a refusal of the interface's function, and
the function's place under VFIO next.

This supersedes one clause of the entry of 2026-12-25 under "Device
identity and attach" in [Decisions](../DECISIONS.md) that opens "The
unused-device check of a bind makes three causes into a new try". The
clause, in the entry's words:

"The ENI's state read (`net_state_from` in `crates/kestrike/src/bind/eni.rs`) compares the same counter across its one read and refuses `Unverifiable("name")` where it moved across a read that otherwise succeeded; it keeps its one read, and `ena_function` there reads its pass again through `NAME_PASSES`."

What is lost with that clause: an event of this very interface inside a
pass that is thrown away no longer ends the bind. The capture takes the
state that a later pass reads, also where the interface changed between
the two. Three reviewers of three other model families found that no
stronger rule can be kept. A listener of the binder hears the events of
its own network namespace alone, while the count is of every one, so it
cannot tell whose event moved the count. And a boot sends an event that
names the interface although nothing of it changed, so a refusal for each
such event refuses a right boot. The rest of the entry stands.

Reason: the count moves with an event of any device of the host, in every
network namespace, and a host sends such events for a while behind a
boot. The boot unit's bind is final at exit 1, so one event of another
device inside the read left a right boot without its cache until a person
came. A bind looks at the interface twice, and the second look stands
behind the move of the volume's controller to `vfio-pci`, so a refusal
there took the volume back as well. The case
`an_event_of_another_device_costs_the_capture_a_further_pass_and_no_refusal`
of `bind::eni_tests` holds that history: nothing of the interface changes,
three events are sent inside one pass, and a capture of one read refuses
for nothing. The case
`the_read_a_changed_list_throws_away_makes_one_pass_and_leaves_the_second_look_its_time`
there holds the history of the capture that starts ahead of time.

The clause gives no reason for the one read. What the comparison protects
stays whole: a device renamed away and back while its tables are read has
its addresses and routes under a name that the read does not look for, so
a state is taken only from a pass across which the count stood still.
Each pass that can hand out a state opens and closes with its own reading
of the count. A pass that refuses ahead of its listings, or whose
listings all fail, takes no closing reading and hands out neither a state
nor a listing.

The immediate refusal is lost as well. A capture under a count that keeps
moving refuses behind its last pass and no longer behind its first, and
its caller keeps what it holds until then. At the second look the volume
has left its kernel driver, so such a bind also gives the volume back
later by the time of its further passes.

Limits. A process that keeps the count moving still keeps a bind from its
capture. The 15 seconds of a look hold as before, so passes that together
run past them end it with `Limit("deadline")` and not with `name`. The
neighbor read of a bind compares the same count and is not made again. No
run measured how long a host sends events behind a boot.
