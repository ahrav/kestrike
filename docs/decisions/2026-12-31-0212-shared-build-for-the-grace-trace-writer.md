# 2026-12-31. A credited replay may start its trace writer from the shared build

The simulation worker's case
`grace::traces_of_sixteen_other_seeds_replay_against_the_grace_words`, which
the lane `long-run` credits, starts the trace writer `grace_fixtures` through
the launcher's shared build, as a hand run of a replay test does. It makes no
fresh build of its own. The lane clears `KESTRIKE_REPLAY_TOOLS` ahead of its
suite, so no caller hands the case the writer of another checkout.

Reason: the lane's row credits the replay's comparison and not the writer.
The replay refuses a trace whose digest of the model differs from the model's
text in the checkout, one whose state count is not its recorded steps plus
one, and one that differs from the `grace` module in what the replay compares:
the return of each call, the era, the certified era, both pins and the cursor
of a pass in progress. Ahead of the replay the case refuses a set of traces
that is not one a seed, a recorded seed other than the one asked, a recorded
recipe, a recorded count of steps other than 16, and a trace that holds the
states of a committed one or of another seed's. So a stale writer leaves a
trace that these checks refuse, or one that they accept for what it holds. The
lane's judge and its credit come from the same shared build.

This replaces nothing. It qualifies one sentence of the entry of 2026-12-08 in
[Decisions](../DECISIONS.md) that opens "The `quint` lane builds the tools
binary": "The start through the launcher stays for a hand run of a replay test,
which credits nothing". This case starts through the launcher and a lane
credits it. The rest of that entry stands for the `quint` lane, whose judge
credits a replay against the digests of the writer's sources. So does the
sentence of
[the tools guide](../agents/tools.md) that opens "A caller that credits a
tool's result", since this caller credits no result of the tool.

Limit: the lane's evidence names no build of the writer.
