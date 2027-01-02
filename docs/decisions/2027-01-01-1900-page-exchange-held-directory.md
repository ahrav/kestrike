# 2027-01-01. An owner's start cleans the page exchange of the state directory that its lock holds, the admission refuses an entry that start would remove, and the start sets the mode of the exchange it makes

## Which directory an owner's start cleans

The owner's side of the lab page exchange begins in the state directory
that the owner lock holds. `Exchange::begin` of
`crates/kestrike/src/bind/supervise/page.rs` takes that directory held, a
`&HeldDirectory`, and the owner's helper hands it the lock's own
(`stage.lock.directory()` in
`crates/kestrike-aws/src/bin/kestrike-owner/run/tenure.rs`). The start
makes the directory `page-requests`, holds it and removes each request
and answer in it through that descriptor, and looks no path up.

Reason: the start took the state directory's path and opened it again,
behind the lock. Where a state directory was renamed behind its lock and
another directory stood under its path by then, the start left the locked
directory's old requests and answers in place and removed the entries of
the directory under the path: the requests and answers of an exchange
that no lock of this owner covers, and each other entry there whose name
opens with `request-` or `answer-`. The owner lock makes its own lookups
through its held directory for the same reason.

What it changes: an owner whose state directory was renamed behind its
lock cleans and serves the exchange of the directory it locked. The word
`page` holds no lock and opens the state directory by the configured
path, as before. It reaches whichever exchange that path names when the
word opens it: where an exchange stands there, the word places its
request in it, and the owner's side that serves that exchange takes the
request.

What it rests on: the owner lock covers the state directory and not the
directory under the name `page-requests`. That each state directory has
a directory of its own there is a premise, and no code checks it. Two
state directories that show one directory under that name, as a mount
over the name would, share its requests. The start of each removes what
stands in it, a request placed through one can be answered by the other's
owner, and a run's opening page can then come from the other's volume. A
`page-requests` directory of its own for each state directory is the
operator's to keep, and `docs/runbooks/failover/RB-activation.md` says so.

Not shown: the case holds a directory, renames it and puts a second one
under its path, each with a request and an answer, and reads the two
listings behind the start. No case puts two state directories over one
exchange. The line that hands the helper the lock's directory is held by
the text of the owner's file. No owner was run on a device for this
decision.

## What the admission refuses, and why by the entry

The admission of a lab configuration's places (`Provision::admitted` of
`crates/kestrike/src/host/provision.rs`) refuses a configuration or a key
file whose path runs through an entry of the page exchange's directory
that an owner's start removes. It reads the device and the inode of the
directory `page-requests` through the held state directory, with no link
followed, and its walk of each path compares them with each directory the
path runs through, as it compares the store directory's. Where no
directory stands under the exchange's name there is none to compare.

In that directory the walk judges the entry and not the path's spelling
of it (`swept`). A name that opens with `request-` or `answer-` is
refused whether an entry stands under it or not. Under any other name
the walk looks the entry up, lists the directory for the names that open
so, and refuses the entry where it is one of the listed ones by device
and inode. A listing or a look that fails refuses the path. The refusal
has a sentence of its own, with the entry's path: the path runs through
a request or an answer of the page exchange's directory, or an entry
that the directory lists as one, which an owner's start removes. The
sentence of a path through an entry that `init` or `reset` removes
reads as it did.

Reason: an owner's start unlinks every entry that the directory lists
under a name that opens so, whatever the entry is, so a key file or a
configuration there goes with the next start. Under the state
directory's own entry the name `page-requests` already refuses the path.
A second name of the same directory, as a mount gives one, shows neither
that name nor the state directory above it, and the device and the inode
are what the two names share. The store directory is told the same way
for the same reason. A rule on the path's spelling alone is not enough
there: the state directory's premise of no case folding does not cover a
directory that is mounted over the exchange's name. In one that folds
names, a key file stored as `request-keys` and named by the
configuration as `REQUEST-keys` passed such a rule, the owner's start
loaded it, and that start's helper then removed it.

What it costs: a file named so in a directory that is the exchange by
its numbers is refused by each lab word that takes the admission, `init`,
`reset` and the owner's own `run` among them, where before it was
admitted and lost at the owner's next start. An entry that has a second
link under a request's or an answer's name in that directory is refused
under each of its names, though a start removes the listed name alone.
`principals.1` and every other name there are admitted as before.

What it leaves: a name that links nothing has no numbers, so a file that
`init` has yet to write is judged by its spelling alone. In an exchange's
directory that gives a name a second spelling, such a file can be
admitted under a spelling that the directory then lists as a request's.
An exchange that an owner's start makes behind the admission was
compared with no path, as a store directory made behind it is not.

Not shown: the case mounts nothing and no directory of it folds names.
It takes the places from the function that the admission builds them
with, gives the exchange its second name by a rename behind that read,
and gives one entry two spellings by a second link. It reads the
admission's own reading of the identity in a state directory: a
directory, a name that links nothing, a file and a link. No case shows
the exchange under a second name of a real mount, or in a directory that
folds names.

## The mode of the exchange's directory, and who sets it

Both sides of the exchange hold its directory to the mode `0700`, whole,
and to the state directory's user (`Exchange::held` of
`crates/kestrike/src/bind/supervise/page.rs`), as before. An owner's
start that makes the directory now sets that mode on it, whole, through
a descriptor of the directory it has just made. It sets no mode on a
directory that stood.

Reason: a state directory of mode `02700` passes its admission, and a
directory made under it inherits the set-group-ID bit. The owner's start
refused the directory it had just made, and the word `page` refused it
as well: no page was answered under such a state directory. The fault
was the mode of the directory that the start made, so it is cured where
that mode is made. The rule on the directory stays whole. A comparison
of the permission bits alone would also take a directory that stands
there with the set-user-ID, the set-group-ID or the sticky bit from
another hand, and a mode set on a directory that stood would take one
that no start of this owner made.

What an operator sees: the two acts are two calls. A start that ends
between the making of the directory and the setting of its mode leaves a
directory of the inherited mode, and each later start refuses it, as
each start did under such a state directory before this decision. The
owner says on standard error that the page helper refuses its directory
and that no page is answered, and serves on. The word `page` ends with
status 1 and says that the directory is not of mode 0700 and of its
state directory's user. `docs/runbooks/failover/RB-activation.md` says
what to read and to do then.

What it leaves: the descriptor is opened by the name right behind the
creation, with no link followed. A directory that the same user puts
under the name between the two calls is not told from the one the start
made.

Not shown: the case makes a state directory of mode `02700`, lets the
start make the exchange, reads its mode as `0700` and asks a word
through it. It then sets the exchange to `02700`, `01700`, `04700`,
`02750` and `0750`
with an entry in it, and reads the refusal of both sides and the mode
and the entry behind each refused start. No case gives a directory to
another user, which takes a capability over a second user; the hold is
asked with a user that the case states. No case ends a start between the
two calls.

## What this adds to

The three parts add to the entry of 2026-12-30 in `docs/DECISIONS.md`
that opens "A lab build of the owner's program answers
`kestrike-owner page --config FILE --run NAME --at open|close`". That
entry says that the exchange is files of the state directory's
`page-requests`, of mode 0700 and the state directory's user, and that
the owner's side removes every request and answer at its start. Both
sentences stand. The start's removals are in the directory of the first
part, the one the owner lock holds, and the start sets the mode of a
directory that it makes. The rest of that entry stands.

What the three parts do not touch: how a request and its answer are
told to belong together. A request's `ID` is its deadline and its word's
process ID, and an answer that the owner's side writes behind its word's
last look stands until that owner's next start. Both are as that entry
and the exchange's own text leave them.
