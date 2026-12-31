# 2026-12-31. `FetchCore::destined` checks the namespace it is given

`FetchCore::destined` of `crates/kestrike/src/net/fetch.rs` calls
`check_pair` as it begins, as every other method of the core that takes
a `ClientRequests` namespace does. Given a namespace other than the one
the core was built with, it panics with the pairing's words. Until now
it read the given namespace's route and request and indexed the core's
own window with no check.

Reason: the struct's text already says that a pairing mismatch panics,
so the function changes and the text stands. The other form was a
narrower text that names the methods with the check and leaves
`destined` out. It would keep one method that, for a pair every other
method refuses, returns another namespace's request with an offset or
indexes past the core's own window. The check holds one invariant: a
core reads and indexes by its own namespace alone, so a frame of
another client's request never selects a held slot of this core.

No path of the product reaches a mismatch. The one caller outside
tests, `Client::aimed` of `crates/kestrike/src/net/client.rs`, passes
the core and the namespace that the client built together.

The case `every_namespace_taking_method_refuses_another_namespace` of
`crates/kestrike/src/net/fetch_tests.rs` gains the row `destined`.
Three helpers of the test build take the namespace with no check:
`attempts`, `seed_attempts` and `holds_next`. The table's text names
them as the three it leaves out, since no path of the product calls
them.

This replaces no decision.
