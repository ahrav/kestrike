# 2027-01-02. The words `replace` and `purge-replace` send other bytes through the loop of `put`, and the start orders them

The entry of 2026-12-30 in `docs/DECISIONS.md` on the word `put` of
`kestrike-client` gives the ground on which the word submits its object
again behind an attempt that did not end `Published`:

> The word is the one writer of its keys and sends the same bytes each
> time, so its new write has no other writer to be ordered with, and an
> owner that had published an earlier attempt unseen can write the same
> object once more.

That ground does not hold for the words `replace` and `purge-replace` of
`kestrike-client` (`crates/kestrike/src/native/hosted/words.rs`) and of
the exercise's C program (`crates/kestrike-c/native/c_client.c`). Each
puts the later bytes of an object under the key of a `put` of its start,
at cache version 2, through that same loop. The start is still the one
writer of its keys, and it no longer sends the same bytes each time. An
owner holds a put's version against the key's intervals and compares it
with no stored object, so a put it publishes replaces the key's object
whatever version that object carries
([Versions](../agents/hosted-client.md#versions)). A write of the first
bytes that an owner published behind the later ones would stand over
them. A right owner would then answer the first bytes, and the exercise
would read them as an earlier publication that recovery retained and
fail the owner for it.

The standing entry keeps its text: it holds for the word `put`, and
inside each of the two words, whose every attempt sends one key, one
version and the same bytes. Between a `put` and the word that replaces
its key, this stands in its place.

**No earlier attempt of a key publishes behind a later `Published`
one.** An owner begins every put through `Storage::begin_fill` of
`crates/kestrike/src/storage/attempt.rs`, from its PUT BEGIN in
`crates/kestrike/src/net/put.rs`. That function grants at most one live
attempt for a full key in the key's index shard, and it compares the key
alone, so the attempt's version changes nothing: under the shard's gate,
`grant` refuses `InProgress` where an occupied record holds the key,
whether or not the record's owner has departed, and the record stays
that key's attempt until the shard's service frees it. A departed
attempt touches nothing more and publishes nothing. A frame of a request
identity below its wire slot's watermark is answered `UnknownOutcome`
and begins no fill (`Route::Older`, `crates/kestrike/src/net/namespace.rs`).
So a put that ended `Published` began behind the end of every earlier
attempt of its key at that owner, the attempts of the `put` ahead of a
word among them, and none of them publishes behind it. An attempt of
the first put that ended `Unknown` at the client and that the owner
still holds refuses each later attempt of its key with status 25,
`InProgress`, until it has ended there: it has published or failed by
the time the owner grants the key again, and the word `put` passes only
behind that grant. An attempt that
an owner held when it was stopped or killed ends with its process. One
that a former owner still holds behind a takeover can publish at that
owner alone, which the start's requests no longer reach: the shard's
route stands at its successor.

**The start sends no first bytes behind the later ones.** A word names
an object that a `put` of its start published and that no word replaced,
so the later bytes of a key go out in one step. The word `put` is turned
away for an object that a word of its start replaced, with
`check:object` and no request sent, as the two words are for an object
they may not replace. `check requests` turns away a status whose fact
`put` names a put of a key behind its replace.

**`purge-replace` is safe by its interval as well.** Its invalidate of
version 1, once `Acknowledged`, stands in the key's coverage. The owner
holds each PUT BEGIN to that coverage ahead of `begin_fill` and refuses
a version it does not admit with status 30, `Covered`
(`fencing.admits`, `crates/kestrike/src/net/put.rs`), and a newly held
invalidate ends a fill of the key in flight whose version stands at or
below its high end ([Versions](../agents/hosted-client.md#versions)).

**The reading of an owner change stays with `put`.** A word whose put
another owner published than the start's last `put` fails its step with
`check:owner`, and only a step that passed replaces the key in the
start's books.

**The first bytes of a replaced key fail under every word.** `get` and
`check requests` fail a replaced key that returned its first bytes,
behind a restart and behind a takeover as with no owner change, since a
check that passes them would read good over a lost put. Where the
judges of 7 January 2027 say that an answered put may be gone behind a
kill, that change brings the word `--ended killed` back with its own
case.

Reason: with that line of the engine the two words need no narrower
rule. A `replace` that went on only behind a first put published at its
first attempt would turn a key away for a cause that says nothing of
the order of its writes: a put takes a further attempt behind a refusal
under pressure and behind an owner that was gone, and the owner's one
attempt of a key orders each of them already. The turn-away of `put`
costs the exercise nothing: no cycle puts a key's first bytes again
once it has replaced them.
