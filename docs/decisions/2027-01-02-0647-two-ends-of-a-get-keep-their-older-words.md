# 2027-01-02. Two ends of a get keep their older words

Two changes that landed put a smaller promise where an older one stood.
For both the code can keep the older words, and from this entry on it
does. No wire form, no status number and no C type changes, and a client
of an earlier build reads both ends as it reads them today.

## A joined version that is gone ends `Missing`

The older words, of `docs/agents/hosted-client.md`:

- "At the fill's end the get reads the object (`Complete` with the bytes
  on success), receives the producer's failure with its status, or ends
  `Missing`."
- "At the end of each tenure that refused one, the owner writes one line
  to its standard error" and "A tenure that refused no get writes no
  line", where "one" is a get refused with status 7.

What stood in their place. An owner that counts its gets by bytes lets a
get that joined a fill wait for a read seat with the identity of the
version it joined. Where the seat came and a lookup of the key found
another object than that version, the get ended `Pressure` with status 7,
and that refusal moved none of the six counts of the line `get-refusals`.
So the guide said that the get "ends with no bytes: `Pressure` under
status 7 where the owner's read reaches its comparison of the version",
and that "A get can end with status 7 and move none of the six".

What holds now. `Owner::read_version` of `crates/kestrike/src/net/owner.rs`
ends that get `Missing`: the closure of the read's last check notes that
it declined at the comparison of the version, and the owner answers that
decline alone with `Missing`. A read declined because the shaped egress
cannot send its bytes ahead of the get's deadline keeps status 7 and
counts under `deadline`, and `refusal_status` gives every other refusal
the status it gave. Each get that an owner ends with status 7 therefore
counts under one of the line's six causes, and both older sentences hold
again on this road.

What stays as it was. A parked get still has ends of its owner's own
that the older list does not name and that other sentences of the guide
name: the shaped egress, the volume's own limits, a refused lookup when
the seat comes, an owner that stops admitting reads, the owner's longest
wait and a read that fails. The line is still one attempt at one write
behind the tenure's last serving turn: a sink that refuses it and a
process that ends with no end of its serving loop leave no line.

- The get reads no byte of the other object, as before.
- `Missing` proves neither absence nor deletion, as the guide says of
  every miss. Where a later put's object stands under the key, a fresh
  get reads it.
- A caller that fills the key behind this miss can put an older version
  over a newer one. By the guide's section "Versions" the owner holds a
  put's version against the key's intervals and compares it with no
  stored object, so that put publishes and replaces the newer object
  whatever version it carries, unless an interval holds the put's
  version. A put behind any other miss does the same.
- The client marks no wire slot for this get, since it marks a slot on
  status 7 alone.

The cases, of `net::parked_tests::seats`:
`a_joined_get_whose_version_is_replaced_while_it_waits_for_a_read_seat_ends_missing_with_no_bytes_and_no_refusal_line`,
which also reads that the owner sent no ERROR of status 7 in the tenure
and has no line to write, and
`a_joined_get_ends_missing_with_no_byte_of_a_later_object_in_the_slot_its_version_left`.
`a_joined_get_whose_version_a_put_replaces_while_it_waits_for_a_read_seat_completes_missing_under_its_owner_s_endpoint`
of `net::driver_tests` takes the end through the request driver to a
completion: `Missing`, no status, the owner's endpoint, no object and no
byte, and a fresh get of the key then reads the replacement.

This replaces one clause of the record
`parked-gets-follow-under-their-own-caps-and-deadlines` of
`verification/obligations.json`, which said `RequestPressure` at the
comparison of the allocation, and the sentences of the module text of
`crates/kestrike/src/net/parked.rs` and of `docs/sizing.md` that said the
same. The landed text it replaces in part is the intake row
`contract-change-parked-gets-follow-under-their-own-caps-and-deadlines-a-woken-get-that-waits-for-a-read-seat`
under `verification/intake/`: that row keeps its words, which name the two
cases by their former names, and the row
`contract-change-parked-gets-follow-under-their-own-caps-and-deadlines-a-joined-version-that-is-gone-ends-missing`
carries the change. No entry of [the decision record](../DECISIONS.md)
stated the end that changes.

## A get that the driver failed names no endpoint

The older words, of `docs/agents/hosted-client.md`: "Its status is the
engine's retained reason, and its endpoint is present only where the
owner's own error decided it."

What stood in their place. The request driver ends a get `Failed` with
status 16 where the engine completed it and a fragment's lease gave a
manifest that names allocation zero. That completion carried the
endpoint whose frames carried the manifest, so the guide said that the
endpoint is present "only where the owner's own error, or that manifest
in the owner's frames, decided it".

What holds now. `Operation::progress` of
`crates/kestrike/src/net/driver/operation.rs` ends that get with status
16 and no endpoint: the driver's judgement decided it, and no error of
the owner did. Nothing else of that end changes: no byte, no length, no
allocation, and the copied fragments are cleared. The second half of the
older sentence holds again.

- **NOT KEPT:** "Its status is the engine's retained reason". Status 16
  on this get is the driver's own and not the engine's, which completed
  the get. The case
  `net::driver_tests::a_get_whose_manifest_allocates_zero_ends_failed_and_a_positive_allocation_is_carried_exactly`
  shows it and asserts the absent endpoint.
- What an operator loses: the completion no longer names the peer whose
  frames carried the manifest, and no counter of the snapshot names it.
  Under a slot of one endpoint that peer is the slot's endpoint. Under a
  slot of an owner and its standby the completion does not tell which of
  the two sent the manifest. The service then reads the rows of
  `Handle::peers`: the peer held the shard's route while the get ran, and
  of two rows with an active session only the one whose session names
  the higher tenure can hold the route. The rows are as the last
  finished turn left them, so they name the peer only where no row's
  count of activations moved since the get was submitted. No owner of
  this tree is known to send such a manifest; the case plants it.

This replaces, in the entry of 2026-12-27 of
[the decision record](../DECISIONS.md) that opens "The request driver
ends a get `Failed`, with the integrity status and the endpoint", the
endpoint and the reason given for it. The rest of that entry stands.

## Reason

Nobody weakens a promise during a run. Each of the two older sentences
told a service something it can act on: that a get parked behind a fill
ends in one of three ways, that a tenure with no refused get is silent,
and that an endpoint on a failed get names an owner whose own error
failed it. The code could keep all three at the cost of one status where
a read is declined and one flag where a get has ended, so it keeps them.
