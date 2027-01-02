# The atomics census gives each ground that it is asked for in words

2027-01-01

The check `classify-atomics check`, and with it the admission of the receipt verifier, asks the census for a ground at four places, and refuses it where a place gives none:

- the `reason` of a foreign entry that matches a write, under `missing-reason`;
- the `argument` of a serialized surface, under `missing-argument`;
- the `actor` of each writer of a surface, under `missing-writer`;
- the `observation`, the `actor` and the `fault` of the obligation of a `needs-kernel` surface, under `missing-obligation`.

A ground that is absent, no text, empty or whitespace alone is none. One function decides that for all four, `text` of `crates/kestrike-tools/src/chaos_contract/values.rs`; `foreign_entries` of `crates/kestrike-tools/src/classify_atomics/serialized.rs` and `judge_site` of `crates/kestrike-tools/src/classify_atomics/judge.rs` ask it. Where several foreign entries name one write, each of them needs a reason. The `fn` of a writer is a name and no ground: the check asks there for a text that is not empty, and no more.

Reason: at each of the four the census rests on the word of whoever wrote it. A foreign entry takes a write out of the count of a surface's writers, and an argument carries the claim that a surface has one writer at a time. Without that word a reader has nothing to hold the claim to. The check read no reason of a foreign entry at all. It took a blank text, a number or a list for an argument, and a blank text for a writer's actor.

The check reads whether a ground is there, and not whether it is true: that is for the reader of the census.

A foreign entry that matches no write exempts nothing. It is refused as `stale-foreign` alone, as before, with a reason or without one, so each recorded row of the check keeps its answer. Each ground that the check asks of the committed census is such a text: 5 reasons, the arguments of its 3 serialized surfaces, the actors of its 74 writers and the three members of its one obligation.
