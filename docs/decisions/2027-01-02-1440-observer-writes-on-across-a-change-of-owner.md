# 2027-01-02. The exercise's observer writes on across a change of owner, keeps a record of each write, reads the acknowledged ones back, and asks the former owner to the end

The observer of the supervised lab owner's exercise,
`crates/kestrike/src/net/host_pair_tests/exercise/observer.rs`, is the
engine's client over a kernel socket. A child module,
`crates/kestrike/src/net/host_pair_tests/exercise/observer/across.rs`,
holds four further ignored entry points beside `fill`, `write`, `check`
and `read`, which keep every print, pass and end: `write_on`,
`read_back`, `ask_on` and `judge_asked`.

**The rule they serve.** Each write that an owner acknowledged stands in
a record ahead of the next send, and reads back from the next owner with
its exact bytes or fails by its key's number; and each answer of the
former owner behind the next owner's first answer is seen, timed by the
observer host's boot clock and named.

**Why a writer's unconfirmed PUT is allowed to read back.** A PUT whose
client saw no answer may stand published at the owner: a frame can have
reached it, and the answer can be the datagram that was lost. The record
names such a PUT `unanswered`, apart from one that the owner turned down
and from one of which no frame left. `read_back` passes a key that reads
exact at the generation of its last acknowledged PUT, or exact at the
generation of an unanswered PUT behind that one, and nothing else: an
earlier generation and a generation that the owner turned down are other
bytes. A rule that held the acknowledged generation alone would fail a
next owner for keeping a write that the former owner took.

**Why a miss is no pass.** `check` passes a miss behind a warm or a cold
open, because a restarted owner may have lost what no client was told
was published. An acknowledged PUT is what a client was told. A next
owner that misses such a key has lost a promise, behind every open, and
`read_back` fails it by the key's number.

**Why two stations are two processes.** The observer hears one station:
it binds one socket, reads `KESTRIKE_PEER` once and takes an answer from
that address and its eight ports alone. A second station in one process
would be a second transport or a second form of the session. A run
across a change of owner so starts one process for each station, on one
host, and joins their lines by that host's boot clock. Each line names
the boot's id, and lines of two boots are not joined. The wall clock
stands beside each boot time for a reader of another host's record, and
no rule reads it.

**Why the asker sends by the clock, and how many places it holds.** An
owner that should be silent and answers slowly is what the asker is
for, so it sends at a stated pace whether or not an answer came, and a
request whose wait has not passed stands beside the next ones. The
client that the exercise opens holds two request places; an asker needs
as many as its pace and its wait ask for. `client_as` of
`crates/kestrike/src/net/host_pair_tests.rs` therefore takes the count
of its request table, and `carried_client_in` of `exercise.rs` opens a
client of that many places, which asks its session for as many slots
and holds a window of receive boxes for each. Every other caller passes
the count that stood, so every other client is the one it was. The
places are 64 at the most and the longest wait is 250,000 microseconds
at the least. An owner that grants fewer slots than were asked for shows
as places that are not free, which the asker counts and which fail its
second.

**Why a key that nobody puts to the former owner.** A stale exact read
shows only for a key that changed. The late key is put once, to the next
owner, behind that owner's first service; the former owner's answer for
it is a miss as long as it answers, and a miss of it behind the next
owner's acknowledgment is a stale answer. The writer's and the asker's
words name the key's number, and the run's order holds them equal.

**The line for the row that counts packets.** Behind its last request
the asker writes one line of four fields, `former-last-answer`,
`successor-first-answer`, `last-request` and `clocks-error`, in whole
seconds, for a row that counts the packets at the former owner's address
in windows of sixty seconds. Each rounding goes the way that makes a
window harder to count, and a value that the asker does not have reads
`unknown`, never 0.

**What no run of these shows.** The asker's longest wait is its
resolution: an answer behind it is dropped by the client, its request
counts as unanswered, and the datagram stands in a count of datagrams
alone. A request with no answer says that the client saw none, not that
the owner was silent and not that it turned the request down. An answer
lies where the observer read it. The late key shows a stale answer for
that one key. A first answer taken from a `READER BEGAN` line names no
boot, so the run's order has to show by a line of its own that the host
did not start anew. No entry point holds that a takeover happened, and
none runs in a lane: each is run by hand against real owners, and the
plain cases run the same bodies against made owners on the loopback and
over made lines.

**What stays one.** No second form of the session, of the key rules, of
a PUT, of a GET or of a comparison of bytes: `put` of `exercise.rs` is
cut into its admission, its step and its end so that the writer and the
asker call the same PUT, and the reader's GET into its step; the loops
that stood call those parts and keep their words.

Reason: the takeover's exercise asks of a client which writes were
acknowledged, whether each reads back from the next owner, and whether
the former owner answers anything behind the next owner's first answer.
The writer that stood ends at its first PUT that is not published, the
check holds no list of what a writer was told, and the reader ends by
itself, so none of the three could be shown.

This replaces no decision.
