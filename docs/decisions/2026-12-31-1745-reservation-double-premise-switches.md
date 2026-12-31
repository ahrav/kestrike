# 2026-12-31. The reservation double of the host cases models NEW-EXCLUSION behind a switch that is off unless a case sets it

The table of `crates/kestrike/src/storage/volume/gate_fixture.rs` holds the
switch `exclusion`. While a case sets it, a medium command that a host
double submits from a pair the reservation excludes completes with
Reservation Conflict and moves no byte. A pair is excluded where a
reservation of type 2 stands and another pair holds it. With the switch
off the double passes each medium command in every state of its table, as
it did.

Reason: NEW-EXCLUSION is a row of `docs/storage-assumptions.md` with the
word `external assumption`. The standing cases judge what the product does
over a double that gives it no such help, and a rule that were always on
would end commands under them that no case asks about. A case whose
subject is the premise needs the double to hold it. One double with a
switch keeps one table and one driver for both kinds of case, where a
second double would hold the reservation commands twice.

The switch is a member of the table with the default `false`, reads no
environment and exists in test builds alone. The rule models the premise
and is no evidence of a device. Whether it becomes the double's default is
not decided here.
