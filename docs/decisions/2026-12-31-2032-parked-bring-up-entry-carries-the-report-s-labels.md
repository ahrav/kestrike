# 2026-12-31. The parked entry of a bring-up's request carries the read gate's refusal and the registrant judgment, and `registrant-foreign` pages on it

A bring-up that ends short of `Live` on a request to retire parks on a
status whose entry names the bring-up's own tenure. From 2026-12-31 that
entry holds, beside the authority's state, flip flag and withdrawal, the
read gate's refusal (`entries.refusal`) and the registrant judgment of the
last Report the authority had evaluated (`entries.registrants`), as the
authority report on which the bring-up's last turn judged its exit held
them. Each is absent where that report held none. `turn_up` in
`crates/kestrike/src/host/serve.rs` leaves that report with the owner, and
`ended_short` builds the entry from it: the bring-up issues no command and
samples no clock for the two labels.

Two things follow for a reader of a host's report, and both are decided
here.

1. The page `registrant-foreign` fires on such an entry. The row reads
   `entries.registrants` `foreign-holder` or `foreign-registrant` beside any
   withdrawal, so the parked entry of a bring-up whose authority withdrew
   over a foreign holder at its first Report pages it beside
   `retirement-requested`, as a serving owner's entry does. The row stays
   byte for byte: its decision row in RB-route-ownership already sends an
   entry with a flip request to RB-retirement, which serves a bring-up that
   parked with a request. RB-route-ownership's row and steps 1, 2 and 4 of
   RB-retirement say what the entry carries.

2. The ticket rows `serving-window-closed` and `registrant-ended`, which
   read the same two fields beside `entries.serving` `serving`, stay as
   they are, with their runbooks. No parked entry of a bring-up's request
   reads `serving`: the serving machine leaves `recovering` on the volume's
   read-readiness alone, and the volume steps that only once it reads
   `Live` (`authority_ready` in
   `crates/kestrike/src/storage/volume/authority.rs`). The case
   `host::serve::tests::a_bring_up_that_parks_on_a_request_holds_no_authority_in_serving`
   gives a rise every other condition of service and holds its states and
   its entry to `recovering`.

Reason: the turn that judged the exit held the diagnosis and the entry
dropped it. A report showed that a bring-up asked to retire and not why:
the retirement procedure reads the cause of a request from
`entries.registrants`, and for a bring-up it found none. That the page
fires is the point of the repair: the same Report pages on a serving
owner, and a bring-up that met it one turn earlier was silent on it.

The entry's stored form is unchanged: both fields stand in the report's
schema, and an entry that carries them encodes as a serving owner's does.

This replaces no decision.
