# 2027-01-02. A capture looks at the ENI's address listing twice

A capture of an ENI's network state runs the address listing of the
device a second time. The listing is `ip -json -details -N -batch -`
fed `addr show dev <name>` (`IP_DEVICE` in
`crates/kestrike/src/bind/eni.rs`). The first look stays where it was:
it starts beside the capture's other three programs and reads the
kernel while they run. The second look is one more plain listing run of
the same program on the same command (`Kernel::list`). The capture
starts it behind the finish of the four programs, so behind the last
run of the IPv4 program and of the program of the links and the IPv4
rules, and reads it with the reader of the first
(`listing::addressed` in `crates/kestrike/src/bind/listing.rs`).

What ends a capture at the second look:

- A run that fails refuses with `ip`.
- An address that the reader turns away refuses in the reader's word.
  An address whose preferred lifetime ended behind the first look's
  read is listed as `deprecated` from then on, and refuses with
  `deprecated`.
- An interface index, a list of alternative names, a list of IPv4
  addresses in listed order or a list of IPv6 addresses that differs
  from the first look's refuses with `ip`, as a listing that does not
  settle does.

A lifetime that counted down between the two looks is no difference:
the reader gives no lifetime. The refusals of the second look stand
directly behind those of the first look's reader, ahead of each
judgment of a route or a rule. A capture of which one of the four
programs' runs failed refuses as it did before and makes no second
look. For the classes of a refusal the capture keeps the first look's
listing, and the second's where the reader refused the second.

Reason: a capture records an address as it is assigned, and a release
writes the record back as preferred with no end. A capture turns a
deprecated address away because a release cannot write that state
back. With one look, an address whose preferred lifetime ended while
the capture's route and rule runs still ran was recorded as the first
look read it. Both captures of a bind agreed, the interface moved, and
a later release wrote the address back as preferred where the kernel
had marked it deprecated with a valid lifetime left. The interface's
traffic and the cache's data were not touched; the state that a
release writes back was wrong.

What a capture still cannot see. The second look shortens the stretch
in which an address can change unseen, from the first look to the last
route or rule run, and does not shut it: this stays open. A capture is
no picture of the device at the move. Behind the second look stand the
capture's own judgments, its read of the kernel's IPv6 route listing
and its checks of the device's MAC and of the count of uevents; then
the rest of the ENI's resolution, the compare of the second check's
capture with the record, the read of the loaded modules and the driver
writes of the move. An address that changes behind the second look and
ahead of the move is not seen: one whose preferred lifetime ends in
that stretch is recorded as preferred. An address that was deprecated
at some moment between the two looks and is preferred again at the
second is recorded as preferred, which is what the second look read.

Bounds. The second look is a listing run of the tool runner, with a
deadline of its own from its spawn and a cleanup bound of its own
(`LIMITS.total` and `LIMITS.cleanup` in
`crates/kestrike/src/bind/tool.rs`). The capture starts, feeds and
finishes it in one call, so no refusal leaves it to a drop. The `ip`
runs of a capture end within what its four programs took before, and
behind them within the second look's start, one `LIMITS.total` and one
`LIMITS.cleanup`. `DISCOVERY_LIMIT` holds a capture as before: a
resolution of the ENI runs the capture inside a round of its metadata
requests and asks its deadline behind that round, so a capture that
ends past the deadline, its second look included, answers `deadline`.
The deadline stops no run of a capture, as before.

This replaces one sentence of the entry of 2026-12-28 in
`docs/DECISIONS.md`, whose bytes stay as they are. The sentence:

> A capture reads the ENI's IPv4 addresses and its alternative names
> from the tool's JSON of the device's address listing, in a third `ip`
> program of its own (`ip -json -details -N -batch -`, fed
> `addr show dev <name>` alone and no family word), through the
> closed-form reader of the release's link listing
> (`listing::addressed` in `crates/kestrike/src/bind/listing.rs`); its
> two text programs list routes and rules alone.

What holds instead: a capture reads the ENI's IPv4 addresses and its
alternative names from the tool's JSON of the device's address
listing in two runs of that program, each fed `addr show dev <name>`
alone and no family word and each read through that reader, the second
behind the finish of the capture's other programs; it records what the
first run gave and gives a state only where the second gives the same.
The module text of `eni.rs`, which called the address listing a plain
listing run that is read once, states the two looks.

Cases: the module `bind::capture_second_look_tests`, and
`bind::eni_tests::a_capture_looks_at_the_addresses_again_behind_the_last_run_of_its_route_and_rule_programs`,
whose stand-in changes the address behind the finish of the IPv4
program and of the program of the links and the IPv4 rules.
