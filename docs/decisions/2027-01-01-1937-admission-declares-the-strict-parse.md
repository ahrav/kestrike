# 2027-01-01. The receipt admission declares the inventory from its strict parse

`Checkout::read` of `crates/kestrike-tools/src/verify_receipts/admit.rs` parses
`scripts/test-inventory.json` by `read_strict`, which refuses a repeated member,
and hands the path to `read_committed` of the selector, which opens the file
again. The strict parse is now the inventory that the admission declares. The
lanes of the filter and of each judgment of that checkout, the declaration and
the inventory that the census classifies come from it, as the filtered records
already come from the strict parse of the catalog.

This replaces one sentence of the entry of 2026-12-15 in
[Decisions](../DECISIONS.md) that opens "The test selector's declaration and the
receipt verifier's contract comparison hold each record": "the lanes of the
filter, of the declaration and of every judgment are those of the inventory the
selector checked". That entry stays as written.

Reason: the admission dropped the document that its strict read admitted and
declared the selector's. The selector's parser keeps the last value of a
repeated member, where the strict read refuses the file. On a tree that another
process writes during the run, the admission could therefore declare an
inventory that the strict read never saw.

The selector still reads the inventory and the catalog again for its own checks,
and reads the registry, which it gives the declaration. Its errors
keep their place. Its schema check, `check_inventory`, now runs over the strict
parse as well, behind the selector's read, so no document is declared that the
schema refuses. On a tree that nobody writes this second check finds what the
first one found, and no result of the admission changes.

One limit stands. The registry is loaded under the baseline of the inventory
that the selector read. A tree written between the two reads can give the
declaration a registry of another baseline than its inventory names.
