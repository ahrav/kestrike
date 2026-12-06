On a path that loses long datagrams after their send call returned, the
transport keeps the datagram sizes its frames give: a poll's GET frames pack
up to eight to a 1,536-byte datagram, GETs that retry in one poll pack again,
and DATA stays one 8,192-byte fragment in an 8,384-byte datagram. Neither
end probes the path, splits a packed retry or shortens a fragment.
`crates/kestrike/src/net/path_limit_tests.rs` holds a real client and a
real owner to a safe end and a recovery on such a path, at a limit of 1,472
bytes, the UDP payload of a 1,500-byte IPv4 path. Eight GETs admitted in one
poll are lost on every retry and each ends `Failed(OwnerUnavailable)` when
its retries run out, where seven complete. A GET whose DATA the path stops
carrying ends `Incomplete(TimedOut)` at its deadline with a prefix of the
object handed out. An upload whose DATA the path stops carrying ends by its
deadline, settles as `Failed(TimedOut)` and leaves its key absent. A
one-fragment GET and a one-fragment upload finish under the limit, a limit
on the direction in which a transfer sends only short datagrams leaves it to
finish, and a fresh transfer succeeds once the path carries every length.
Reason: the module documentation of `crates/kestrike/src/net/mod.rs`
makes the path MTU part of the security gate, which the security and
deployment owners resolve before production use of the transport, so a path
that carries less than a datagram lies outside the contract. What the
endpoints owe on it is a typed end inside each request's deadline, no
partial object reported complete or published, and a recovery, and the tests
show each. By the class table of `docs/agents/simulation.md` the behavior is
an availability observation: every agreed property holds, and the cache
spends more than it could. Its cost under the fixture's 3 ms retry interval
is on record here. The eight GETs leave 31 times in the same datagram and
end 693 ms after their admission with no frame at the owner. The stalled
upload's two undelivered fragments leave 134 times each, 268 datagrams in
the 400 ms to its deadline, as the client resends them on its retry timer
while the owner's ACKs arrive. A packed retry that splits, a probe of the
path and a backoff of the DATA resends would each change what a client
sends, and each is a design decision of its own that this change leaves
open. The tests assert the frames those datagrams carry and their count,
the upload's count under the listed round order, so a change that takes one
of those decisions changes them with it. The tests model the path with `Net::retain` in the action of each
sender's poll, which the link documents as a path that drops one kind of
traffic, so the link gains no fault and the audit no reason.
