# Decisions

Decisions that change what this repository holds, each with its reason. A new decision is added at the end with its date. A decision that replaces an earlier one names it.

## Single-reach shards

- **2026-12-03. Under a label other than shared, a warm attach loads saved state only beside a valid root of the device that carries the committed label's format ID, and it ends with the root gate's refusal ahead of its load otherwise.** Reason: on a shard of single reach the committed label is the shard record's statement of which formatted device the shard enrolled, so roots under no label, under a pending label or of another format ID show a device the record does not name, and loading them would serve state the record never committed.
