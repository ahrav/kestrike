# 2026-12-31. The receipt verifier declares the inventory that its strict read admitted

`Checkout::read` of `crates/kestrike-tools/src/verify_receipts/admit.rs`
hands its strict parse of `scripts/test-inventory.json` to the selector.
`read_committed` of `crates/kestrike-tools/src/selector/inventory.rs` takes
that document, checks its form and returns it, and opens the registry and
the catalog alone. The lanes of that checkout and its declaration, and each
judgment that reads them there, take that one document. The catalog's
records already come from their strict parse.

The credit of a lane and its second judgment still read the inventory once
more, for the files of the lane's evidence alone (`lane_evidence`, as
`command.rs` of that directory calls it): an inventory written again behind
the strict read can give that list other files than the checkout's lanes.

This adds to the entry of 2026-12-15 in [Decisions](../DECISIONS.md) that
opens "The test selector's declaration and the receipt verifier's contract
comparison hold each record of the obligation catalog to the catalog's shape
rule", and turns one sentence there: "The receipt verifier reads the three
files through `read_committed` of the selector". It reads the registry and
the catalog so, and the inventory by its own strict read.

Reason: the selector opened the inventory again behind the strict read, and
the declaration took that second parse. An inventory written again in
between was declared though the strict read never saw it, and the selector's
parser keeps the last of a repeated member, which the strict read refuses.

No verdict on a checkout that stands still changes, and the errors keep
their order. `Checkout::read` parses the inventory twice and no longer three
times: the first read, whose faults stand ahead of the catalog's, stays
apart, and its value names no lane.
