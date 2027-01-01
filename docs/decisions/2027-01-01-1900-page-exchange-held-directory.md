# 2027-01-01. An owner's start cleans the page exchange of the state directory that its lock holds, the admission refuses a file that start would remove, and the exchange judges a directory's permission bits alone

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
path, as before, so behind such a rename it reads the directory under
that path, meets no owner's side there and ends with no answer.

Not shown: the case holds a directory, renames it and puts a second one
under its path, each with a request and an answer, and reads the two
listings behind the start. The line that hands the helper the lock's
directory is held by the text of the owner's file. No owner was run on a
device for this decision.

## What the admission refuses, and why by identity

The admission of a lab configuration's places (`Provision::admitted` of
`crates/kestrike/src/host/provision.rs`) refuses a configuration or a key
file whose path runs through an entry of the page exchange's directory
under a name that opens with `request-` or `answer-`. It reads the
device and the inode of the directory `page-requests` through the held
state directory, with no link followed, and its walk of each path
compares them with each directory the path runs through, as it compares
the store directory's. Where no directory stands under the exchange's
name there is none to compare. The refusal is the one the admission has
for a path through an entry that is removed, with the entry's path, and
its sentence now names the exchange and an owner's start beside a record
write and a reset.

Reason: an owner's start unlinks every entry of that directory whose
name opens so, whatever the entry is, so a key file or a configuration
there goes with the next start. Under the state directory's own entry the
name `page-requests` already refuses the path. A second name of the same
directory, as a mount gives one, shows neither that name nor the state
directory above it, and the device and the inode are what the two names
share. The store directory is told the same way for the same reason.

What it costs: a file named so in a directory that is the exchange by
its numbers is refused by each lab word that takes the admission, `init`,
`reset` and the owner's own `run` among them, where before it was
admitted and lost at the owner's next start. `principals.1` and every
other name there are admitted as before.

Not shown: the case mounts nothing. It gives the walk the identity of an
ordinary directory as the exchange's, and it reads the admission's own
reading of the identity in a state directory: a directory, a name that
links nothing, a file and a link. No case shows the exchange under a
second name of a real mount. An exchange that an owner's start makes
behind the admission was compared with no path, as a store directory
made behind it is not.

## Which bits of the mode the exchange judges

Both sides of the exchange hold its directory to the permission bits
`0700`, the bits of its mode under `0777`, and to the state directory's
user (`Exchange::held` of `crates/kestrike/src/bind/supervise/page.rs`).
The bits above them, the set-user-ID, set-group-ID and sticky bits, are
not judged. The rule is the one the admission of a state directory has
for that directory's mode (`admitted_directory` of
`crates/kestrike/src/bind/authority.rs`), so the state directory and its
child are held to one rule. A request and an answer stay held to the
whole mode `0600`, as before.

Reason: the exchange compared the whole mode with `0700`. A state
directory of mode `02700` passes its admission, and a directory made
under it inherits the set-group-ID bit, so the owner's start refused the
directory it had just made, and the word `page` refused it as well: no
page was answered under such a state directory. The bit gives a group no
access to the directory. It decides the group of what is made there, and
each file of the exchange is made at mode `0600`.

What it keeps: a directory that its group or others can access, one
whose owner lacks a permission bit and one of another user than the
state directory's are refused by both sides, as before, and the refusal's
words are unchanged.

Not shown: the case makes a state directory of mode `02700`, lets the
start make the exchange, asks a word through it and sets the exchange to
`02750` and `0750`. No case gives a directory to another user, which
takes a capability over a second user; the rule's refusal of another
user is asked by its numbers.

## What this adds to

The three parts add to the entry of 2026-12-30 in `docs/DECISIONS.md`
that opens "A lab build of the owner's program answers
`kestrike-owner page --config FILE --run NAME --at open|close`". That
entry says that the exchange is files of the state directory's
`page-requests`, of mode 0700 and the state directory's user, and that
the owner's side removes every request and answer at its start. The
directory's rule is now the third part's, the permission bits 0700 with
the bits above them not judged, and the start's removals are in the
directory of the first part, the one the owner lock holds. The rest of
that entry stands.
