# A foreign entry of the atomics census gives its reason

2027-01-01

The check `classify-atomics check`, and with it the admission of the receipt verifier, refuses a foreign entry that matches a write and gives no reason, under the code `missing-reason` (`foreign_entries` and `judge_serialized` of `crates/kestrike-tools/src/classify_atomics/serialized.rs`). A reason that is absent, no text, empty or whitespace alone is none. Where several entries name one write, each of them needs a reason.

Reason: a foreign entry takes a write out of the census's count of a surface's writers, on the word of whoever wrote it that the write is none of the surface's. The check read the entry's path, function, word and receiver and passed it without that word, so a reader had no ground to hold the exemption to.

An entry that matches no write exempts nothing. It is refused as `stale-foreign` alone, as before, with a reason or without one, so each recorded row of the check keeps its answer. The five entries of the committed census each give a reason.
