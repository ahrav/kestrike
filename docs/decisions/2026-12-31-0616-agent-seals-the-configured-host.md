# 2026-12-31. The supervisor's agent seals the configuration's host into its report

`Supervision` of `crates/kestrike/src/bind/supervise/shell.rs` carries
the host number that the owner's file states, and the agent of the
supervisor's shell seals its report under that number. The owner
program's `supervise` gives it the configuration's `host`. The report's
writer and the shard record's owner agree for a configuration of one
owner: the ranges of a drive of several owners stand in the file store
under that store's one host, whatever host the file states.

Reason: with the table as the owner's store, a seed gives a shard to the
configured host, and a constant would seal host 1 into the report of each
of two hosts.

This replaces no decision.
