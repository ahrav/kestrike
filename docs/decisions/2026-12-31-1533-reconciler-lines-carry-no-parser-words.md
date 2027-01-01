# 2026-12-31. No text of the reconciler's program carries the parser's three words

From this build on no text that `kestrike-reconciler` itself writes into
a line, a kind for a data error or a rule, carries the words
`invalid type`, `invalid value` or `unknown variant`, and the runbooks'
rule on a line that carries them stands as it reads. A line can still
hold the words in what it repeats: the name of an unknown field, or a
path. The decision was
made in place of the repository's owner, with the change that makes each
refusal of the configuration loader state the rule it failed.

What changes in the build. A `configuration field "<name>": ...` line
states, behind the field's name, the rule that the field's value failed
(`ConfigError::Value` in `crates/kestrike-reconciler/src/config.rs`),
where it read `invalid value`. A host's `state` and a disk's `reach` are
read as strings through a visitor that gives the word's value, or the
mark of a string outside the words and none of its text. The loader
judges every disk's reach directly behind the parse, ahead of every
other value of the file, and holds a host's state in the loop that
holds the host's number and instance (`values` in
`crates/kestrike-reconciler/src/directory.rs`). A fault of the file's
shape, as a member that an entry lacks, is the parse's and reads ahead
of both. A misspelled state reads
``the state of host N: expected `active`, `draining` or `retired` ``, a
reach outside its words reads
``the reach of a disk of host N: expected `instance` or `attached` ``,
and neither reads a kind of the parser's. The parser's kind for a word outside an
enumeration, which no field of this build's two schemas reaches, reads
`a word its field does not take` (`QUOTING` in
`crates/kestrike-reconciler/src/file.rs`).

Reason. The rule of `docs/runbooks/failover/RB-control-plane.md`, of the
runbooks' `README.md` and of `docs/agents/reconciler.md` marks a line of
an earlier build, which could quote a value of a file that holds a key,
by those three words: such a line is withheld and goes to the security
contact alone. It is a rule on key material, and an operator applies it
by its words. Five lines of the loader and one of the parser's kinds
carried two of the words and quoted nothing, so the rule withheld lines
that held nothing and could not tell this build's line from an earlier
build's. The lines change in the same unit to state their rule, so the
rewording costs nothing beyond it.

The other choice was to narrow the runbooks' rule to what this build
prints. That weakens a rule on keys to save a rewording, and a journal
can hold an earlier build's lines beside this build's for as long as it
is kept.

What the runbooks change. Only where they quote this build's texts:
RB-control-plane's list of the directory file's lines, its sentences on
the `Bounds(...)` line and on the empty list `shards`, and one sentence
there and one in the guide that no text of this build's own carries the
three words.

Limits. The cases hold every refusal that they plant to none of the
three words: each slip of the crate's cases of the loader, seventeen
slips through each of the five words that load the files, a host's
state and a disk's reach outside their words among them, and each kind
of `shape` over a probe type. They do not enumerate every text that a dependency can
print. A line of an operating-system error, which the loader prints as
the system words it, is outside the cases. A line that repeats the name
of an unknown field or a path can hold the words in that name or path,
and a line of an earlier build in
a journal still carries the words: the rule holds for both, and the
words in a line show no build.
