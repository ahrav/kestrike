# 2027-01-02. Older sentences stand again in their records, each with NOT KEPT behind it

Landed changes each put a narrower sentence in the place of an older
one in a record of `verification/obligations.json`. The older sentences
stand: a reading by judges who wrote neither wording held each of them.
Each record therefore states its older sentence again, byte for byte at
its place. Directly behind it the record says `NOT KEPT`, with the one
case in which the tree does not keep the sentence, what happens there,
which part of the sentence is kept, and the case or the line of the tree
that shows it. The words that the landed change had put in the place
follow as a sentence of their own: they say what the tree does, beside
the older sentence and not in its place.

A record speaks of the tree as it is. No statement of the product
changes with this entry, and no case, control, rule text or model.

## The form

- The older sentence stands whole. With the `NOT KEPT` passage and the
  later words taken out, the field reads as the older sentence did.
- Where the older clause ends a sentence of the field, `NOT KEPT` is the
  next sentence. Where it is a member of a list, `NOT KEPT` stands in a
  parenthesis directly behind the member, and the members behind it stay
  in the same list.
- `NOT KEPT` names one case and says which part of the sentence is kept.

## The sentences, in both wordings

| Record | The older sentence, which stands | The later words, which follow `NOT KEPT` | `NOT KEPT` where | The landed change whose narrower text this ends |
| --- | --- | --- | --- | --- |
| `b-sessions-with-every-owner` | "the route table of slots plus endpoints, in which the build held a place for each declared shard, holds a route for each shard announced where the endpoints announce no more undeclared shards than its spare places" | "the route table of slots plus endpoints, in which the build held a place for each declared shard, counts those places alone and has refused no frame, the READY of another shard taking no place and raising no route" | a shard that no slot declares gets no route with places spare (`Client::declare` in `crates/kestrike/src/net/client.rs`) | a client of the request driver merges the frames of its slot's declared shard alone |
| `b-sessions-with-every-owner` | "an endpoint that announces two shards no slot declares, by its READYs or by an ownership frame and a READY, and then announces its slot's shard is given the one spare place of a table of two for the first, is refused a route for the second, a refusal the table counts, and serves its slot's next put under the declared shard" | the clause that opens "an endpoint that announces two shards no slot declares, by its READYs or by an ownership frame and a READY, is given a place of the table for neither" | the endpoint's own announcements take no place and are no refusal that the table counts; the endpoint serves its slot's next put under the declared shard, as the sentence has it | the same change |
| `b-rekey-quiescent` | "a HOLDER sealed under the old key names no route where the same kind was taken ahead of the commit" | "a HOLDER sealed under the old key for a shard no slot declares is dropped at the client's declared shard and counted unrouted by the poll that takes it ahead of the commit, no poll behind the commit counts one, and the table holds a route of its shard neither time" | ahead of the commit, for a shard that no slot declares; behind the commit the clause is kept | the same change |
| `b-refused-start-stops-its-probed-functions` | "a start over the scripted stages that claimed its network function and is refused at its registration runs no such stop: its release names no port's stop, the scripted stop is not called and the function's register reads as the probe left it" | the sentences from "a start over the scripted stages that claimed its network function and that its registration, its caller's attach or its port's attach refuses makes no stop of the allowed functions and asks the claim's own stop of that function once" on | the claim's own stop, which the release asks once at the port's stop, with bus mastering read clear behind it; the scripted stop of the allowed functions is not called, as the sentence has it | a refused start that claimed its network function stops that function inside its release |
| `eni-unrepresented-state-refuses` | "a multipath IPv6 route with a next hop on the device and an IPv6 route that names no device refuse with the detail routes" | "an IPv6 route that names neither a device nor a next hop refuses with the detail routes" | an IPv6 route that names no device and lists next hops, none of them on the device, which the capture takes for no route of the device (`ipv6_state` in `crates/kestrike/src/bind/eni.rs`) | a capture refuses an IPv4 rule attached to a name that no link holds |
| `a-supervisor-stop-leaves-no-child` | "at its return the process table shows no child it started, the record's last line is that child's end with exit 0 and the label stopped, and the shell printed nothing" | "the shell printed nothing behind the one line of its refused read" | a state directory with no host key, where the shell says the one line of its refused read (`supervise` in `crates/kestrike/src/bind/supervise/shell.rs`) | a lab build's supervisor builds a host agent behind its one read of the state directory |
| `an-early-end-s-entry-holds-only-what-its-process-observed` | "the cases show what the agent's turn seals of a status handed to it, and no build runs a host agent beside an owner, so they show no entry of a deployed report" | "no shipped build runs a host agent beside an owner" | the word `supervise` of a lab build of the owner's program; no default build has that word | the same change |
| `fleet-volume-faults-retain-an-impaired-volume-and-replace-a-lone-loss-once` | "with the stall cleared before any suspicion (no takeover, the owner restarts warm and serves its retained set)" | the passage from "with a hold that ends early, behind which the owner's successor publishes the Held exit label" to "no failure takes precedence)" | a standby's evidence qualifies on the current record before the owner's successor serves: the standby then takes the shard over once, on the same volume, and serves the retained set; where the successor serves first the clause is kept | the two branches behind a hold that ends early are stated |

## The second rule of one record

The older sentence of `b-refused-start-stops-its-probed-functions` is not
met at the price of memory. Its record says two sentences more: above
the older sentence stands that no memory is given back while the device
may still write it, and the order of giving back stays as
`Start::stop_allowed` in `crates/kestrike/src/native/bringup.rs` has it,
the claim's stop and the function's reset read back ahead of the
registration's undo, the caller's detach, the environment's finish and
the arena's release.

## What this entry ends, and what stays

It ends the narrower text of each landed change in the record's place,
and no more: the entries of those changes stay as they are, by the rule
of `docs/DECISIONS.md` that existing entries stay in place. They are the
entry of 2026-12-31 that opens "A client of the request driver merges the
frames of its slot's declared shard alone", the entry of 2026-12-27 in
`docs/DECISIONS.md` that opens "A start whose caller claimed its network
function", and the entry of 2026-12-31 that opens "Refuse an IPv4 rule
attached to a name that no link holds". What those entries say of the
code is what the code does.

One more record says the same fact as the last row: the reference of
`alarm-catalog-controls-and-reference-evaluator` takes the same form.

A module's rule text that states the later words as the module's promise
says the older sentence and `NOT KEPT` ahead of them, by the record's
name: in `crates/kestrike/src/net/client.rs` (THE DECLARED SHARD ALONE),
`crates/kestrike/src/net/client/route.rs`,
`crates/kestrike/src/net/driver/router.rs`,
`crates/kestrike/src/native/bringup.rs`, `crates/kestrike/src/bind/eni.rs`,
`crates/kestrike/src/bind/supervise/keyed.rs` (CLASS-NAMED) and
`crates/kestrike/src/bind/supervise/agent.rs` (ONE-AGENT). A comment that
says what its own function or case does stays as it is: `NOT KEPT` names
that function or case as the line that shows the tree.

Each changed record has one `contract-change` row under
`verification/intake/`, whose reason names the row of the landed change
that it joins.

Reason: a record that shows the narrower sentence alone tells its reader
that the older promise never stood. A record that shows the older
sentence alone tells its reader that the tree keeps it. The form shows
both, and the case that tells them apart.
