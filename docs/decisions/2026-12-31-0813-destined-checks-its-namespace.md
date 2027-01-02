# 2026-12-31. `FetchCore::destined` checks the namespace it is given

`FetchCore::destined` of `crates/kestrike/src/net/fetch.rs` calls
`check_pair` as it begins. Every other method by which the product
hands the core a `ClientRequests` namespace already reaches that check
ahead of its first use of the namespace, in its own body or through the
method it calls first (`data` through `hold_data`, `wake` through
`due`). Given a namespace
other than the one the core was built with, `destined` now panics with
the pairing's words. Until now it read the given namespace's route and
request and indexed the core's own window with no check.

Reason: the struct's text already says that a pairing mismatch panics,
so the function changes and the text stands. The other form was a
narrower text that names the methods with the check and leaves
`destined` out. It would keep one method that, for a pair every other
such method refuses, returns another namespace's request with an
offset or indexes past the core's own window. The check holds one
invariant: a core reads and indexes by the namespace it was built
with, and by no other. It says nothing of a frame's origin, and it
enforces no order between a lookup and a frame's authentication or
its session's admission. For its own namespace `destined` names a
destination for a header whose routing fields match a live GET, which
lies in that GET's window and whose window entry is empty.

The rule on that order stands untouched, in two module texts. The module
text of `crates/kestrike/src/net/client.rs` says: "Every frame but an
ownership frame is admitted by the session table before any request
state reads it." The module text of `crates/kestrike/src/net/mod.rs`
says: "Every received frame is authenticated per principal by a
[`KeyRing`] before [`Sessions`] or any request state reads it".
NOT KEPT for one lookup and one copy, which the entry of 2026-12-30 in
`docs/DECISIONS.md` on a fragment's body put ahead of the check.

- The lookup. `Inbox::aim` hands `destined` the parsed header of a
  DATA frame with a body. `destined` reads the route, the request and
  the window entry that the header names. No key has checked the frame
  then, and no session has admitted it.
- The copy. Where the caller's sink lends the place in the get's buffer
  that the lookup named, the tag check that follows copies the frame's
  body to it ahead of its verdict. A frame whose tag fails leaves no
  byte there: the case
  `a_data_frame_whose_tag_fails_leaves_no_byte_of_its_body_at_the_destination`
  of `crates/kestrike/src/net/client_tests.rs` holds that.

Three acts stand behind authentication, which `Inbox::alone` or the
pair's check gives, and behind the session's and the route's
admission, which `Inbox::dispatch` gives. Acceptance: the fetch core
takes the fragment. Retention: its window holds the fragment's lease.
Exposure: the application reads the fragment.

No path of the product reaches a mismatch. The one caller outside
tests, `Inbox::aimed` of `crates/kestrike/src/net/client.rs`, holds the
core and the namespace of one client, which `Client::receive_batch`
lends it together.

The case `every_namespace_taking_method_refuses_another_namespace` of
`crates/kestrike/src/net/fetch_tests.rs` gains the row `destined`.
Four helpers of the test build have no row: `check_timers`, which
holds the check, and `attempts`, `seed_attempts` and `holds_next`,
which take the namespace with no check. The table's text names the
four, since no path of the product calls them.

This replaces no decision.
