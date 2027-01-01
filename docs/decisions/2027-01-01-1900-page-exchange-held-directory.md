# 2027-01-01. An owner's start cleans the page exchange of the state directory that its lock holds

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
