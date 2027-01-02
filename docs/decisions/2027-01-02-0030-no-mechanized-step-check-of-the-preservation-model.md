# 2026-12-24. No mechanized check that each step of `quint/preserve.qnt` keeps `Preserved` stands, and none is claimed

A claim that cites `Preserved` or `Retained` of that model states the
bound of the finite cases that its record names.

Decided in the owner's place by a decision panel of three
judges. This completes, for that model, the entry of 2026-12-15 in
[Decisions](../DECISIONS.md) that opens "Every claim about checkpoint and
recovery correctness names one evidence class".

Two searches from the initial state bound a claim by the states that
they reach within the model's constants: `preserve-safety` under the free
scheduler at `BOUND = 9`, and `preserve-safety-damage`, which adds `corrupt`
to that scheduler, at `BOUND = 8`. Evidence from the runs that a record
names is limited to the one schedule of each run at its length. A directed run
is credited with the predicates that its case registers and with no others, a
witness with reaching its target, and a mutant with its named violation. A
claim that rests on the fallback search or on the coverage join states that
case's root and its bound. No claim takes the bound of the two searches for
another case.

Reason: a search of finite depth says nothing of a state that it does not
reach, so a claim without its bound reads as one over every state.

What stays open: the check remains an open obligation, with the native
`quint verify --inductive-invariant` form still to run. Whether a step from a
state outside those bounds keeps `Preserved` is not checked. The Apalache probe
that `quint/README.md` reports returned no verdict before it was stopped, and
the per-action argument of `quint/README.md` is prose.
