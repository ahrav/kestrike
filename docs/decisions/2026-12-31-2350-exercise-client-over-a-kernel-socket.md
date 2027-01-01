# 2026-12-31. The exercise's client cases have a second transport, an ordinary UDP socket of the kernel

The client cases of the supervised lab owner's exercise, `fill` and
`check` of `crates/kestrike/src/net/host_pair_tests/exercise.rs`, drive
the engine's client through the client host's data interface, bound to
a user-space driver. A child module,
`crates/kestrike/src/net/host_pair_tests/exercise/observer.rs`, holds
the same client over an ordinary UDP socket of the kernel, with four
ignored cases of its own: `fill`, `write`, `check` and `read`, a reader
that asks for one key at a time across the kill and writes none.

**What the second transport is for.** The exercise asks of its client
that a real owner serves it across a kill and a restart of the owner's
serving child. An owner's native receive path takes the session from a
sender at the client's configured address and base port and answers to
that port from its eight source ports, so a client on a kernel socket
reads that service with no device of the client host bound. The socket
is bound to that address and port and is never connected. It takes an
answer from the owner's address at the owner's base port or one of the
seven above it, counts every other datagram, under its source for the
first sixteen sources and in one sum for the rest, and forbids IP
fragments.

**What stays one.** The second transport brings no second form of the
session, of the key rules or of a check. Its cases are the engine's
client, the loader of the carried key file and the exercise's own load
and check, over another implementation of the datagram seam.

**What a run through it does not show, and what the first still does.** A
run through the socket reads what an owner answered to a client on a
kernel socket. That the owner served over its native path, and that a
restart happened, rest on the run's setup and its other witnesses. It
shows nothing of the hosted client: not the client's transport over a bound
interface, its bring-up, the card's receive path on the client host
and its port's proven stop of DMA, and not a hosted client that
reconnects behind an owner's restart. The cases of
`exercise.rs` show the first four of those and keep every byte. They
show no reconnect: each of them opens one session in a process of its
own, and no case of either file holds a hosted client that reconnects
behind an owner's restart. The module text of
`observer.rs` holds the sentence that states this beside a result of
such a run.

**The kernel socket that the test tree already holds.** `Udp` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/cut/wire.rs`
is a datagram transport over one nonblocking UDP socket, for the cut's
gated cases. It names its one peer by one socket address, so it takes
no answer from the seven ports above an owner's base port, and it sets
no path-MTU mode, asks no receive room and counts nothing by source.
The two stay apart in this change: one transport for both would change
the cut's gated cases.

**No product path reaches it.** The file is test code, compiled under
`cfg(test)` alone into the library's test target. Beside it the change
holds the line that declares the module and one sentence of
`exercise.rs`, and a row of the ignore registry for each ignored case.

Reason: the result that the exercise owes is the owner's service across
its restart, and the hosted client's transport asks a bind of the
client host's data interface that this result does not need. A second
transport of one client stands beside the first, and the repository
asks for the reason in the same change.

This replaces no decision.
