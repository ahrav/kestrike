# Decisions

Decisions that change what this repository holds, each with its reason. A new decision is added at the end with its date. A decision that replaces an earlier one names it.

## Single-reach shards

- **2026-12-03. Under a label other than shared, a warm attach loads saved state only beside a valid root of the device that carries the committed label's format ID, and it ends with the root gate's refusal ahead of its load otherwise.** Reason: on a shard of single reach the committed label is the shard record's statement of which formatted device the shard enrolled, so roots under no label, under a pending label or of another format ID show a device the record does not name, and loading them would serve state the record never committed.
- **2026-12-03. A single-reach bring-up whose authority stands over a volume of another build's format ends the process with a fault and raises no retirement request, and the zone loop reads `foreign-format` as a retirement request only on a shard of shared reach.** Reason: a retirement request is served by the flip of exit B in `RB-retirement`, and the flip refuses a shard whose record states single reach (`flip_for` returns `SingleReach` with no write), so such a request could never be served; the shard takes the stop that `RB-blocker` gives a single-reach shard.
