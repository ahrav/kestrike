# 2027-01-01. The reconciler refuses a serving window that every owner's loader refuses

`ZoneConfig::validate` refuses an `owner.window` that reaches
`DETACH_SETTLE_FLOOR_US`, 120 s, on drifting clocks, with `WindowFloor`. An
owner's loader refuses the same `window_us` by the same constant and the same
comparison (`window_reaches` in
`crates/kestrike/src/failover/zone_loop/config.rs`).

Reason: the zone held the window to its own `detach_settle_us` alone. Under
the default of 300 s it admitted a window from 75,758,565 to 189,396,411 us,
and every owner whose file stated that window then refused its start.

What it costs: a zone file with such a window, which an earlier build loaded,
is refused at the next start of the service. No owner serves under it. Lower
the window in the zone's file to the owners' own.

The zone's own `WindowSettle`, which held the window to `detach_settle_us`,
leaves the code with its line. Every settle time that `validate` admits is
above the floor, so each window that it refused fails `WindowFloor`, and its
line told the operator to raise `detach_settle_us`, which makes no such file
load. The owner's refusal of the same name stays.
