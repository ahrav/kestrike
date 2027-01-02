# 2027-01-02. A store has two identities, an instance holds its class, and a client asks for both ahead of its request

This file replaces no entry. It records what the store contract and its client
hold from this change on, in `crates/kestrike/src/storage/store/contract.rs`
and `crates/kestrike/src/storage/store/client.rs`, and one comparison of
`crates/kestrike/src/host/fallback.rs`.

**The two kinds of identity.**

- The *namespace* (`Store::namespace`) is what a record names. The client
  writes its store's namespace into each shard record and withdraws on a
  shard record or a replacement receipt that names another. In the production
  class the namespace is one table instance's own. In the soak's class it is
  one value for every store directory, and in the simulated class one value
  for every simulated store.
- The *instance* (`Store::instance`, the type `Instance`) is what tells one
  store from each other store that exists beside it, whatever its records
  name. The client copies it into each read and refuses an exact-version write
  on a read whose copy differs from its store's. A class whose namespace is
  one instance's own reports that namespace as its instance, which is the
  trait's default. A class whose namespace is one value for many stores
  reports a value of its own: the soak's file store reports its directory's
  device and inode.

**An instance holds its class.** Both kinds of instance are sixteen bytes, and
the type held nothing else, so a directory's device and inode equalled the
namespace of the same bytes. The type now holds, beside the bytes, whether
they are a namespace or a directory's device and inode, and the two kinds
never compare equal. Reason: the rule that a read of one store never serves a
write to another held by the values that happen to exist and not by the type.
The class costs a read one byte of its store's instance, and the type of a
read grows by one word. No serving path reads the store.

**The equality of two reads still leaves the instance out.** Two reads with
one key, version and value compare equal across stores, as before: callers and
cases compare what a store holds, not where a value was read. A holder that
must not take one store's read for another's asks the instance beside the
equality. The cold fallback does: a saved verdict counts only beside a stored
read that is equal to the read the verdict was taken over and of the same
store instance. Reason: `Unbrought::custody` is public, so an owner of another
store can stand beside a saved verdict. Every other pair keeps the fallback,
with no request to any store.

**A client asks its store what it reports of itself ahead of its request.** A
read, a paired read and each store call of a group of reads ask for the
namespace and the instance ahead of the request and hold the answer to what
they were told. A create asks for the instance ahead of its request. An
exact-version write compares its read's instance with the store's ahead of
its request, and its result carries the instance it compared. No call keeps
what it was told for a later call. Reason: the rule below, which two earlier
orders of the same steps each broke on one side.

**What an interrupted answer leaves.** The rule is: between an answer of the
store and its compare, its raise and its log stands no call that can unwind
with the client admitted.

- A store that unwinds while it reports of itself does so ahead of the
  request. No request is sent, no answer is lost, no floor is raised, and the
  client stays admitted.
- Behind a read's answer the client decodes it, compares a named namespace
  with the one it was told, compares the version and the value with the mark,
  raises the floor and writes the log. It calls the store at no place in that
  run. So an older version is turned down by the read that receives it, and
  no floor stands in memory that the log does not hold.
- Behind a write's acknowledgment the client compares the committed version,
  raises the floor and writes the log, again with no call of the store. So the
  floor never stays below a version that the store acknowledged to this
  client.
- The durable floors are the marks of shard records and of coverage pages. A
  volume's mark stands in memory alone, as before.
- Three runs of other code stand inside that stretch, each as before this
  change. The log's own write and the caller's check of `Client::read_where`
  run with the client withdrawn under the log alarm. The later calls of a
  group run under the batch's guard, which withdraws the client ahead of an
  unwind that goes on.
- One call of a caller's code stands there with the client admitted, as
  before this change: a resent read (RESEND) reads its caller's clock behind
  the second send's answer and ahead of that answer's compare, to time the
  send. A clock that unwinds there leaves the second answer uncompared. It
  stays, on one reading: the one caller outside the cases is the zone loop's
  resends, its clock in the reconciler's program reads the boot clock and
  answers an error where the read fails, and no code of that program catches
  an unwind, so a clock that unwound would end the process with its client.
  A later caller of a timed resend is not held by that reading. The two
  cures each change a second promise: a reading behind the log write makes
  the resend's time count the checks and the log, and a client withdrawn
  while the clock runs makes the log alarm mean a clock.

**What this leaves as it was.**

- Two simulated stores that a case makes apart report one namespace and, with
  the default, one instance. A case that needs two stores gives the second
  another namespace.
- A store that wraps another and does not hand `instance` on is told apart by
  its namespace alone, as the trait's text says. No such wrapper stands
  outside the cases and the test doubles.
- A directory made after another's removal can take its device and inode, so
  a read that outlives its store's directory can pass for a read of the later
  one.
