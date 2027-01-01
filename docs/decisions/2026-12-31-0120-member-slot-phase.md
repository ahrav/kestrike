# 2026-12-31. Start a member's periods on their first phase

`block_volume::slots` gives a late start the pending number once, with its
lateness, and never gives the numbers of the periods that passed. A
schedule that moved with each lateness would drift between hosts, and one
that made up missed starts would answer an overload with more work.
