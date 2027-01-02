# 2027-01-01. `UploadCore::first` and `UploadCore::holds_share` check the namespace they are given

`UploadCore::first` and `UploadCore::holds_share` of
`crates/kestrike/src/net/upload.rs` call `check_pair` as they begin.
Every other method by which the product hands the upload core a
`ClientRequests` namespace already calls that check in its own body
ahead of its first use of the namespace, and the core's private
helpers rest on the method that calls them. Given a namespace other
than the one the core was built with, the two readers now panic with
the pairing's words. Until now `first` read the given namespace's
upload and returned its first-fragment cut while that upload takes
data, and `holds_share` held the given table's census against the
core's own count of uploads, both with no check. The value that
`first` returns for the core's own namespace does not change.

That value is the upload's cut: the limit to which
`FragmentGeometry::cut_fragment` of
`crates/kestrike/src/net/geometry.rs` holds the first fragment's
length. The doc of `first` says "The first fragment's length
of upload `id`", and the doc of the field `cut` says "The first
fragment's length." NOT KEPT for an object shorter than the cut: its
first fragment is the object's whole length. Both docs keep their
sentence and carry that mark. `Some` names the phase in which
`supply_with` takes fragments and reserves no source slot. The
request driver hands the value to `cut_fragment` and cuts no buffer
by it alone.

Reason: the upload core's check already says that the core requires
the namespace used at construction and that a mismatch panics, and
the decision of 2026-12-31 on `FetchCore::destined` holds the fetch
core to the same rule. The other form was to leave the two readers
out and say so in the check's text. It would keep two methods that,
for a pair every other such method refuses, answer from another
namespace's table. The check holds one invariant: a core reads and
indexes by the namespace it was built with, and by no other.

No in-tree endpoint caller reaches a mismatch. The callers outside
tests are `Client::uploads_hold_their_share` and `Client::put_first`
of `crates/kestrike/src/net/client.rs`, and each passes the core and
the namespace of its own client, so for them the change alters
nothing. `UploadCore`, its constructor, `ClientRequests::new` and
`first` are public: a caller outside the tree can hand `first`
another namespace in safe code and then gets the pairing's panic,
which the docs of the type and of the reader state as the caller's
precondition.

The case `the_upload_cores_readers_refuse_another_namespace` of
`crates/kestrike/src/net/upload_tests.rs` calls each of the two with
another board's namespace and requires the pairing's panic; over the
core's own namespace both return. Helpers of the test build take a
namespace with no check: `snapshot`, `idle` and `receipt`, and the two
functions `sends` and `seed_sends`, which take no core. `supply`
reaches the check through `supply_with`. No path of the product calls
them.

This replaces no decision.
