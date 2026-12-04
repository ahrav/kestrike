`oracles::successive_verdict` of the fleet's test oracles keeps its three
reads of the taken shard's row by index, and `oracles::successive_witnesses`
alone reads that row with `get`. The other option was a guard at each read
of the judgment that fails the seeded rule where the row is absent. Reason:
no report reaches such a guard, so no control could fail it. The judgment's
seeded rule holds each shard row to the placement its layout gives its
index, so a row of the taken shard stands at that shard's place or nowhere,
and its minted rule returns ahead of the first read where `seeded_boot`
finds no row of the shard. The witnesses are built ahead of the judgment
(`hosts::outcome`) with no rule in front of them, so their read is the one a
report of two shards and two rows reached, and a panic is no verdict. The
test
`a_successive_report_that_places_no_taken_shard_fails_the_minted_rule_ahead_of_that_shard_s_row`
holds the order: with the minted rule's return taken out it panics at the
judgment's first read.
