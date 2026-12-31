# 2026-12-31. A removal returns the empty overflow bucket that its bucket links

A removal whose pair's bucket stays linked reads the bucket that one links
and, where it holds no pair, unlinks it and pushes it to the shard's free
stack in the removal's own commit (`linked_empty` and `clear` in
`crates/kestrike/src/storage/remove.rs`). The unlink is the two link stores
that the removal of an emptied bucket makes, inside the same bracket and
behind the store that clears the removed pair's lane. The look costs one
visit for the linked bucket and one for each bucket behind it, inside the
depth bound of the removal's walk. A budget short of those leaves the bucket
linked and refuses nothing. A bucket that holds a pending pair stays linked.

Reason: a refund frees a fill's pending pair and leaves the overflow bucket
that the reservation popped linked and empty, since the refund holds no walk
of the chain and knows no predecessor to unlink the bucket by
(`refund` in `crates/kestrike/src/storage/place_claim.rs`, `cancel_pair` in
`crates/kestrike/src/index/bucket.rs`). A publication that replaces a
resident key refunds its pending pair, and so does a reservation that ends
unpublished. A bucket returned to the stack only where a removal cleared its
last held pair, and an empty bucket has none. So each chain whose buckets
stood full at such a PUT kept a bucket, more chains did as keys left and
came, and once the stack was empty a reservation at a full chain was refused
`IndexFull`, which a PUT answers as object pressure, in a shard below its key
limit.

What stays as it was: the refund and the cancel themselves; the chain's next
reservation still takes a linked bucket's free pair with no second pop; the
plan's load and overflow reserve in `crates/kestrike/src/host/plan.rs`; the
key limit; the status a PUT answers; every frame of the wire.

The forms not taken, each built and run beside this one on the churn of one
shard through the fill fixtures:

- A reservation whose walk stops at a free pair unlinks the empty bucket
  behind that pair's bucket. It returns the buckets as well, also in a shard
  with no removal, and it made no operation slower. It was not taken because
  it opens a bracket of its own in the reservation, a new set of stores
  beside the readers, where this form adds one line to a bracket that
  stands.
- A recycle at the refund itself. It keeps no empty bucket at rest. It was
  not taken because, as built, its lookup that hits read slower than the
  commit before, beyond the spread of that commit against itself, and
  because no refund holds a walk: each of the five places that refund,
  inside a publication's bracket, inside an invalidation's and outside any,
  needs the chain's base bucket handed in, a walk to the predecessor and, in
  the last case, a bracket of its own.

Criteria, with what was compared. Buckets off the stack under PUTs over
resident keys with keys leaving, and under aborted fills: met for each of the
three forms against the commit before them, which linked its whole reserve
and refused reservations of resident keys. No reservation refused that the
commit before admits, in runs with no removal: met for each form; in those
runs the commit before keeps its buckets as well, since only a chain that
stood full takes one and no chain empties. No operation slower than the
commit before, beyond the spread of that commit against itself, among a
removal, a lookup that hits, one that misses, an insert and a reservation,
in pairs that ran at the same time on one host: met for this form and for
the reservation's, not met for the recycle at the refund. Measured, record
held by the campaign.

Limits that are left:

- An empty bucket stays linked until a removal clears a pair of the bucket
  that links it. A chain that sees no removal keeps the bucket, as the
  chain's next place; a shard with no removal returns none, and holds at most
  one such bucket for each link of a chain that stood full at one
  reservation.
- One removal returns one bucket. Where the removed pair's own bucket empties
  and the bucket behind it is empty too, the second waits for the next
  removal from the bucket ahead.
- A removal whose budget ends with its own walk leaves the bucket linked.
- A refusal below the key limit remains where a chain is full to its depth
  bound, or where more chains hold keys or pending pairs in overflow buckets
  at once than the reserve has buckets: the plan's own chance, which this
  change leaves as it is.
- A malformed link or control word that the look reads fails the removal
  closed, `Corrupt`, where the removal read neither word before.
