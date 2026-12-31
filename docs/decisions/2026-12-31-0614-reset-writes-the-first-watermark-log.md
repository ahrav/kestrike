# 2026-12-31. A reset writes the watermark log's first record, and no open writes one

`reset --config FILE` of a lab build removes the store session's
watermark log first and, where the configuration names one owner, writes
a log's first record last (`first_log` in
`crates/kestrike/src/host/owner_store.rs`, called by the reset of
`crates/kestrike/src/host/provision.rs`). Over a state directory with no
log, an open of the session and a seed are each refused. A log that
stands shows that every removal and emptying of a reset was done ahead of
it. A reset of a drive that several owners share records no log: those
owners keep the file store and open no session.

Reason: a session that recorded an empty watermark at any open would take
a store that answers with an older record for current behind a lost log.
With the reset as the one writer of a first log, a lost log refuses every
open until a cycle starts again at a reset, and a host that seeds
nothing, as a standby's host is, opens behind its own reset.

This replaces no decision.
