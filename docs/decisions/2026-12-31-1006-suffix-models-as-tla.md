# 2026-12-31. Keep Quint's TLA+ text of the two suffix models in the tree

`tla/suffixClosed/` and `tla/suffixAttempt/` hold the TLA+ modules that
Quint 0.33.0 writes of `suffixClosed` in `quint/suffix.qnt` and of `attempt`
in `quint/attempt.qnt`, with the two modules of Apalache that they extend and
a configuration and a witness configuration for each. Nobody edits them.
`quint-check compiled` makes the six `.tla` files again and compares each byte of
them, and the Quint lane starts it once a run. It compares neither the four
configurations nor what else stands in the two directories. The license of
Apalache's two modules stands beside the directories, as `tla/APALACHE-LICENSE`.

Reason: the formal contract's binary starts Quint's symbolic checker for a
target of the backend `quint`, which cannot take these two models, and it
reads a target's files from the commit that the contract pins. Its TLC adapter
takes a TLA+ module. A TLA+ model written by hand would be a second statement
of the log and its recovery, which nothing holds to the first.

The generated text is a copy, so it can fall behind its source. The lane finds
that at its next run and no pull request's checks do, since Quint and Apalache
are installed in that lane alone. An author who changes one of the two Quint
files runs the command that the
[Quint guide](../../quint/README.md#tla-texts-of-the-two-modules) gives.

The files stand in directories of their own because `tla-check` and
`judge-tlc` take each `.tla` and `.cfg` file directly under `tla/` for a file
of their suite.

Apalache's `Variants.tla` links a code review in a comment. The committed copy
names that review in square brackets, as the guide on comments asks of a
quotation, and says there that the line was changed. The command makes the same
replacement ahead of its comparison, and fails where the module does not hold
that line exactly once. It does not compare the review's number.
The check for tracker references gains no exception for a file of another
project.
