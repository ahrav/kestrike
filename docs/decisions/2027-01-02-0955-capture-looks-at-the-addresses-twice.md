# 2027-01-02. The last capture of a bind looks at the ENI's address listing twice

A bind captures an ENI's network state twice: in its first check, and
in its second check, under the host's route-step lock, directly ahead
of the move. The second check's capture is the bind's last, and it
runs the address listing of the device a second time. The first
check's capture reads that listing once, as before. The listing is
`ip -json -details -N -batch -` fed `addr show dev <name>` (`IP_DEVICE`
in `crates/kestrike/src/bind/eni.rs`).

In the last capture the first look stays where it was: it starts
beside the capture's other three programs and reads the kernel while
they run. The second look is one more plain listing run of the same
program on the same command (`Kernel::list`). The capture makes it
where every other step would return a state, and nowhere else: behind
the last run of each of its four programs and behind its read of the
kernel's IPv6 route listing. It reads it with the reader of the first
(`listing::addressed` in `crates/kestrike/src/bind/listing.rs`). A
capture with none behind it (`Host::net_state`) is its own last
capture and looks twice as well.

What ends the last capture at the second look:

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
the reader gives no lifetime.

The capture as it stood runs whole, in its order and with its word
for each refusal, and the second look stands directly ahead of the
return of its state and can only refuse. A capture that any
other step refuses makes no second look: a first look with an IPv6
address that the address table did not give answers `ipv6` whatever
the device lists later, and a capture of which a run failed starts no
further run.

Where the second look did not bear the first out, its run failed or
the capture's deadline had passed, the capture keeps what the
second look gave beside the first look's listing. The classes of such
a refusal hold what the addresses of either look select, and none of
them reads whole: a class of no entries that reads whole says that the
device has none, and the capture read two address listings of which
neither stands.

Why the first capture needs no second look. Whatever an address does
behind the first capture's one look and keeps is in the first look of
the last capture: the reader refuses it there, or the bind's compare
of its two captures does (`NetState::same_configuration`, the answer
`Changed`). A bind that cannot take the route-step lock therefore
makes one read of the ENI's addresses, as its record in
`verification/obligations.json` states.

Reason: a capture records an address as it is assigned, and a release
writes the record back as preferred with no end. A capture turns a
deprecated address away because a release cannot write that state
back. With one look in the last capture, an address whose preferred
lifetime ended while that capture's route and rule runs still ran was
recorded as the first look read it. Both captures of the bind agreed,
the interface moved, and a later release wrote the address back as
preferred where the kernel had marked it deprecated with a valid
lifetime left. The interface's traffic and the cache's data were not
touched; the state that a release writes back was wrong.

What the last capture still cannot see. The second look shortens the
stretch in which an address can change unseen and does not shut it: a
capture is no picture of the device at the move. Behind the second
look stand the capture's checks of the device's MAC and of the count
of uevents, the rest of the ENI's resolution, the compare of the
capture with the bind's record, the read of the loaded modules and the
driver writes of the move. An address that changes in that stretch is
not seen by that capture: one whose preferred lifetime ends there is
recorded as preferred. An address that was deprecated at some moment
between the two looks and is preferred again at the second is recorded
as preferred, which is what the second look read. A change that is
undone again ahead of the last capture's first look, and an
alternative name that joins behind the first capture and that no rule
names, are seen by no capture, as before: the record holds the
addresses as both looks of the last capture read them, and it holds no
name.

Bounds. The second look is a listing run of the tool runner, with a
deadline of its own from its spawn and a cleanup bound of its own
(`LIMITS.total` and `LIMITS.cleanup` in
`crates/kestrike/src/bind/tool.rs`), as each plain listing run has.
It starts only inside the capture's deadline, which is `LIMITS.total`
counted from the instant ahead of the capture's first start and is no
later than the deadline of any of its four programs: where that
instant has passed as the look would start, the capture refuses with
`ip` and starts no run. The longest wait of a last capture is
therefore what its four programs take, as before (the latest program's
`LIMITS.total` from its spawn, one `LIMITS.cleanup` for each of the
four, the starts of their further runs, the last pass of each run's
capture and the readings of the route census), and behind that the
second look's start, one more `LIMITS.total`, one more
`LIMITS.cleanup` and the last pass of that run's capture. It is longer
than it was by that one run, and a bind holds the route-step lock for
it; no text bounds that hold: the lock's own bound (`ROUTE_STEP_WAIT`
in `crates/kestrike/src/bind/lock.rs`) is on the wait of another owner
and not on the hold. The capture
starts, feeds and finishes the second look in one call, so no refusal
leaves it to a drop. `DISCOVERY_LIMIT` holds a capture as before: a
resolution of the ENI asks its deadline behind the round of metadata
requests a capture ran in, and behind a capture it ran outside a
round, so a capture that ends past the deadline, its second look
included, answers `deadline`. The deadline stops no run of a capture,
as before.

This replaces, of the entry of 2026-12-28 in `docs/DECISIONS.md`,
whose bytes stay as they are, the number of reads of the ENI's
addresses in a bind's last capture, and nothing else of it. The
sentence:

> A capture reads the ENI's IPv4 addresses and its alternative names
> from the tool's JSON of the device's address listing, in a third `ip`
> program of its own (`ip -json -details -N -batch -`, fed
> `addr show dev <name>` alone and no family word), through the
> closed-form reader of the release's link listing
> (`listing::addressed` in `crates/kestrike/src/bind/listing.rs`); its
> two text programs list routes and rules alone.

What holds instead, for the number of reads alone: the last capture of
a bind reads the ENI's IPv4 addresses and its alternative names from
that listing in two runs of that program, each fed
`addr show dev <name>` alone and no family word and each read through
that reader, the second behind every other step of the capture; it
records what the first run gave and gives a state only where the
second gives the same. The first capture of a bind reads them in one
run, as the sentence says. The sentence's last clause stands as it is:
the capture's printed program lists routes and rules alone, and no
run of it is fed a link or an address listing. The module text of
`eni.rs` states the two looks.

Cases: the module `bind::capture_second_look_tests`;
`bind::eni_tests::the_capture_feeds_each_program_before_it_finishes_any`,
whose stand-in notes a plain start apart from a settled one and shows
the second look as one plain start behind the fourth finish; and
`bind::eni_tests::a_capture_looks_at_the_addresses_again_behind_the_last_run_of_its_route_and_rule_programs`,
whose stand-in changes the address behind the finish of the IPv4
program and of the program of the links and the IPv4 rules.
