# 2026-12-31. Under the Quint runner the session replay reads the pair of model files that the runner staged

Under `quint-check`, both batches of the case `connect-replay` read the
runner's staged `replay.qnt` and the `session.qnt` beside it. The runner names
the first to the test in the variable `KESTRIKE_Q1_REPLAY_SPEC`; the test read
the checkout's files before. The verdict's list of actions for that case comes
from the staged `session.qnt` as well, from the one read behind the test's end
that also gives the digest of that file in the case's record. It came from the
text of the load before.

Reason: the record names the digests of the staged pair. With the checkout's
files under the test, or the load's list under the verdict, a change of the
checkout during a run gave a record of one text and a replay or a verdict of
another.

What a caller sees: a model that is edited between the load and the start of
the case is judged by its staged text. A mutation or an extra text for this
case is refused as before, and the reason now speaks of the staged pair. The
test by itself, with the variable unset, reads the checkout's files.

A `simulate` case of the session model keeps the list of the load. The
`--witnesses` arguments of its command come from that text, and its verdict has
to hold the log to the same names.
