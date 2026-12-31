# 2026-12-31. Uploads without a command join open writes on slow ebs volumes

An upload that finds no free write command joins a write that is still
open where its record begins at that write's end, and takes no command.
An owner does so on an `ebs` volume whose file states fewer than 64,000
operations a second, or none. It does not at 64,000 or more, nor on
`nvme` or `hdd`. The edge is `STALLED_JOINS_UNDER` in
`crates/kestrike/src/storage/device/shape.rs`, and no key of the owner's
file moves it.

Reason: an owner on a slow volume that fell behind once stayed behind.
It looked at waiting uploads only while a command was free, so the more
of them waited the less each write carried. The bar for the joins was
set ahead of the reading, and they met it: read on a drive, record held
by the campaign.

The edge stands at 64,000 because no volume of that rate or above was
read with this form of the joins. A reading there may raise the edge by
that one number.

A join counts against the share of the client whose upload joined. A
write can stay open up to 25 microseconds longer where an upload past its
client's share joined it. Both were left as they are: two rules that
change them stand apart until a pair of client hosts reads them.
