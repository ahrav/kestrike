# 2027-01-02. A TLC case of the Quint runner holds its server's port for TCP from the draw to the case's end

The runner of the Quint cases (`crates/kestrike-tools/src/quint_check/run.rs`)
claims the port of a TLC case's server by holding one TCP socket of the kind
the server opens: both families, the wildcard address, `SO_REUSEADDR` set,
bound to port 0 and never listening. `free_port` opens and binds the socket and
returns it with the number the kernel gave, and `claim_port` keeps it from
ahead of the case's start to behind its end. The compile of the TLA+ texts
(`compiled.rs` beside it) claims its server's port by the same call.

The number is the one the kernel gave that socket, so no moment stands between
a draw and a claim. While the socket stands the kernel gives its number to no
outgoing connection and to no other bind that asks for any port, on any address
and in either family, and it refuses the number to a bind that names it without
the option. The server sets the option, so it binds and listens beside the
socket. The same socket keeps two runners apart, so the UDP socket of the same
number that a case held goes.

Reason: a case drew its number with a listener that it dropped and then held
the UDP socket of that number. Nothing held the number for TCP until the
server listened, and the kernel could give it to another program's bind of
port 0, to an outgoing connection or to the case's own client. The server then
ended with `Address already in use`, and the case with no completed check. A
claim on the IPv4 loopback address would leave the number to a bind on the IPv6
loopback address, on an IPv6 socket without IPv4 and on another address of the
host, and its draw would take a number that a socket of another address holds,
since the server binds the wildcard address of both families.

What stays as it was: `claim_port` draws again where a draw ends `AddrInUse`,
`PORT_DRAWS` times at the most, and a recorded signal stops a claim ahead of a
draw and behind one. No deadline of a case changes, no case of the registry,
and not what a completed check is. A case record's `port` keeps its name and
meaning. A case whose server did not get its port ends as no completed check
and never as an end of the model.

Limits:

- A program that names a claimed number itself and sets `SO_REUSEADDR` can
  still bind it ahead of the server. No claim that lets the server bind keeps
  such a program out. A case of `run_tests.rs` holds that as a fact, and
  [the CI guide](../agents/ci.md) says in its paragraph on the `quint` lane how
  such a case reads in the runner's output and in the case's log.
- On a kernel that gives no IPv6 socket the claim fails, and each TLC case ends
  with `cannot claim a loopback port` and the kernel's words, where the earlier
  claim ran. No host of a lane is such a kernel, the end is loud, and an arm
  for it that no case can play would be a second mechanism.
- A runner of an earlier tree beside one of this tree still leaves its own
  number free for TCP.
- No case plays another program against the compile's claim, which is the same
  call as a case's.

This replaces the sentence of the CI guide that a TLC case claims its server
port "by holding the UDP socket of the same number, and a runner that finds
the number claimed draws another port".
