# 2027-01-02. A served start keeps where each object of a fill set was put, and its status names the fill objects that must read exact behind a change of owner

A served start of `kestrike-client` keeps, for each seed whose fill set it
filled (`Service::fills` of `crates/kestrike/src/native/hosted/words.rs`),
for each of the set's four objects that a `fill` published: the change of
owner that the start had seen by that put, and the owner that the put was
read under. The owner is read as a put's is, from the put's deciding
endpoint and that endpoint's row ahead of the submit that published and
behind its completion, and a session is kept only where both reads hold the
same one. A `fill` makes one attempt of each object, as before: an object
that published under a session that the two reads state unlike is not put
again, so no published fill object is written twice.

- An object that a `fill` did not publish stays as an earlier `fill` of its
  seed left it: a fill that failed forgets no fill ahead of it.
- The start keeps eight seeds. A `fill` gives its seed the last place, and
  behind a ninth seed the one filled least lately falls out. From then on
  the start cannot tell a seed that fell out from one that it never
  filled.

The C program of the host exercise (`crates/kestrike-c/native/c_client.c`)
keeps the same and holds the same rule.

## Three grounds

Behind a change of owner that the start saw, its record gives for an object
of a fill set one of three grounds, or none (`Service::held`):

1. **Since**: a `fill` put the object from the latest change the start saw
   on.
2. **Tenure**: a `fill` put it ahead of that change, and both owners, the
   object's and the last published put's, were read, the object's tenure
   not earlier than that put's, generation first and then epoch. The owner
   that holds the shard took the object, whatever the order of the steps.
3. **Unpublished**: no `fill` of this start published the object. For a
   seed that is not among the kept ones this holds while no seed has fallen
   out; once one has, the start gives no ground for such a seed.

An owner that was not read gives no ground: the order of the steps then
decides alone.

## The word `get`, `status` and the check

- **The word `get`** refuses a `Missing` of a fill object on the grounds
  Since and Unpublished (`Service::excused`), and passes one on no ground
  and on the ground Tenure.
- **`status`** states one more pair, `fill_exact`, where the start saw a
  change and its record gives a ground for one object or more of the set
  of its latest `fill`: the names of those objects in the set's order, a
  comma apart, as `fill_exact=1.7,3.7`. It stands between `fill` and
  `first_hit_us` by the keys' byte order. Every other status is the one it
  was: a start that saw no change states no such pair, and neither does
  one whose record gives no ground.
- **`check requests`**, under `restart` and `takeover`, fails a `Missing`
  of an object that the pair names with `check:get`. A status that states
  no such pair gets the verdict it got before. A pair of another form than
  names of the fill set of the check's seed, in the set's order and each
  once, passes no `Missing` of a fill object and fails for nothing else, so
  a broken pair passes no more than a whole one. `control` does not read
  the pair. No reason code is added.

## Why the order of the steps, and why the owners beside it

The program's text of the word `get` said that a get of an object put
ahead of a change may end `Missing` and that each object put from the
change on must read exact. The code passed a miss of every fill object once
the start saw a change, whenever the set was written, so a `fill` made
behind the change whose object the new owner then lost passed the word and
the check. The order of the steps is what that text names, and the start
knows it: which change it had seen when a `fill` published an object.

The order alone misreads one run. The start sees a change by a `put`: a
`fill` that ran at the new owner ahead of the put that shows the change
stands ahead of that put in the order of the steps, though the owner that
holds the shard took its objects. There the two owners say so, where both
were read.

The check cannot know the order of a start's steps, and a status of before
states nothing of it. So the start names the objects, and the check reads
the names. A status that names none is read as it was read before, so no
status of a start of before gets another verdict.

## Three older sentences, and how each stands

Each sentence of before stands as it stood, in the program's text, the
module's text, the head of the C program and the two guides. Three of them
grant a miss that the start's record places behind the change. Each was
judged against the program's text of the word `get`, which is the oldest
of them and the one that the program owes its user. Each is one condition
of the code, so that one
can be turned without the others, and the status names the object
whichever way its condition stands.

1. **A fill at the new owner ahead of the put that shows the change**, and
   a history of one tenure under two owner boot nonces: the ground Tenure.
   The program's text and the module's both
   grant the miss. **It passes the word, as before.** One plain sentence
   behind the program's text says that the text's ground, a cold owner
   holds nothing an earlier tenure held, does not fit this object. The
   status names the object, and the check refuses its miss. The condition:
   the list of grounds in `Service::excused` does not hold `Held::Tenure`
   (in the C program, the comparison in `missable` does not hold
   `HELD_TENURE`).
2. **An object that the status names**, in the check. The program's text
   of the event arms asks of each object but the last put's `Complete` or
   `Missing`. The program's text of the word `get` asks exact reads of the
   same object and is the stricter one. **The check refuses the miss**, and
   a sentence behind the older one opens NOT KEPT: for an object put behind
   the change that is not the last put's, and for one that nobody put. The
   condition: the one clause of the closure `cold` in `check` that reads
   the pair's names.
3. **An object that nobody filled.** The module's text, and the hosted
   client's guide after it, let "each other object, the fill set among
   them" read `Missing`. The program's text, which is the older and the
   stricter, speaks of an object put ahead of the change. **The word
   refuses the miss**, and a sentence behind the module's and the guide's
   opens NOT KEPT: for an object of a fill set that no `fill` of this start
   published, while no seed has fallen out of the kept ones. The condition:
   `Held::Unpublished` in the list of `Service::excused` (in the C program,
   `HELD_UNPUBLISHED` in `missable`).

In the entry of 2026-12-30 on the program's word `put` in
`docs/DECISIONS.md` each word stands, and one sentence behind its sentence
on the check opens NOT KEPT and names this decision. In
[the C program's entry](2026-12-30-2345-c-program-put-get-status-behind-owner-change.md)
each word stands, and one plain sentence names this decision.

## The limits that are left

Four where the order of the steps decides alone:

- A `fill` at the new owner ahead of the put that shows the change is not
  named in the status for an object whose session its one attempt did not
  read, so the check passes a miss of that object as well.
- An object whose owner was not read may miss where it was put ahead of the
  latest change the start saw, and may not where it was put from that
  change on.
- Once a ninth seed was filled, a `get` of a seed that is not among the
  kept ones passes each miss of its fill set behind a change, a seed that
  the start never filled among them.
- Behind a change that a put with no session read shows, at another
  endpoint, a fill ahead of that put may miss.

And four of the start's and the check's view:

- The word and the check answer a fill at the new owner ahead of the put
  that shows the change unlike: the word passes its miss, and the check
  refuses it.
- The start sees a change by a `put` alone. Behind a change that no put
  met, a fill that was put from the last seen change on still fails the
  `get` on a miss, until a put shows the later change.
- A status that states no `fill_exact` though one applies, as one of a
  start of before this decision, is read as before: the check passes a
  miss that this decision's word refuses.
- The check reads the facts as the status holds them at its end: a `get`
  that ran ahead of a later `fill` or `put` is judged by the pair of the
  end.

## What it costs

- A status that holds the pair is longer by 62 bytes and a space at the
  most: the key with its equals sign, four names of at most twelve bytes,
  and three commas. A frame holds 4,096 bytes, so such a status reaches
  `check:frame` at most one kept put earlier. No other status changes.
- The start keeps 32 entries, four for each of eight seeds.
- Each `fill` reads the peers' rows ahead of each submit and behind each
  publication, as a `put` does.
