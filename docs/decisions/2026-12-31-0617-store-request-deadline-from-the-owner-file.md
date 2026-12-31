# 2026-12-31. The deadline of one store request is the owner's configuration's, the loader holds it at or below the store call's, and the table's client is the DynamoDB class within it

The owner's file states `table`, `region`, `host`, a `host.<n>` line for
each owner host, and `store_request_deadline_us`
(`crates/kestrike/src/host/config.rs`). The loader refuses a request
deadline above `store_deadline_us` by both keys, an own host with no
`host.<n>` line, an own host whose line names another instance than
`attachment`, and two host lines that name one instance.

The owner program builds its store client by
`DYNAMODB.within(store_request_deadline_us)`, which gives no class at or
under the class's short deadline of an asked write (`kestrike_aws::ASK`).
The table's open refuses such a request with a line that names the
request and that floor (`table::settings` of the owner program), so a
served file states
`250000 < store_request_deadline_us <= store_deadline_us <= 833333`. The
reread of a serving owner's file ahead of a roll, made where the shard's record names no standby, holds the file to the
same settings, so a tenure does not end for a start that the open would
refuse.

Reason: the owner's periods are accepted under `store_deadline_us`, which
is 833,333 microseconds at the most, and the class ends a request at 1 s,
so no file would load against the class's value. One store call of the
table's client is one request or one group of requests under one
deadline, so the comparison needs no count. The floor has one owner, the
class's constructor, so the loader states no second number. The
reconciler keeps the class's deadline.

The watermark log's write behind a raised mark, and what stands around a
request on a new or idle connection, count against `store_deadline_us` as
well and are timed by no code: the activation runbook keeps them as a
confirmation.

This replaces no decision.
