# 2026-12-31. A slow pass is reckoned by the time its unit commands are out

A checkpoint pass on `hdd` that keeps its long interval gives the owner a
time for each run: the time in which the pass has one unit command out or
two, divided by its runs. The owner begins the next pass by that time, and a
refused restart states it.

Reason: a run's read-back leaves beside the write of the run behind it. A
time kept for each run by itself either misses the write that the disk
serves behind the read-back, or counts the long interval, or counts two
commands together twice. The first begins the next pass too late and fills
are refused, and so does the second, which finds the pass longer than the
journal can lead. The third begins it sooner than it has to.

A command that fails counts its time too, as it does in a pass at the short
interval. The waits with no command out count nothing: the long interval,
the recovery share's and that of a certify in flight.
