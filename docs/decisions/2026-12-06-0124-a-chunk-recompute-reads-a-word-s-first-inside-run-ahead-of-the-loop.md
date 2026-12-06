A chunk recompute of the extent allocator reads the first free run inside each
bitmap word ahead of any loop test, in `longest_partial` of
`crates/kestrike/src/storage/extent/bitmap.rs`, and reads the runs above
it with `longest`. Two other forms of that read are left out: the pair mask
`1 + longest(x & x >> 1)`, and a skip of the inside read once the chunk's
running maximum is 62. Reason: in a SIEVE fill-and-evict replay on a 64 GiB
volume, 81% to 98% of the words a recompute reads hold at most one inside
run, so the read's cost is its branches and not its loop iterations. On a
c7g.16xlarge the first-run form takes 6% to 16% fewer cycles per recompute
than the loop alone across four object-size mixes. The pair mask takes 15% to
19% more in three of the four and 0.5% fewer in the fourth, because a one-run
word then runs the loop zero times or once by the run's length. The skip
takes 1.2% to 1.6% more in all four: it applies to 0.25% of the words read
and adds a test to the rest. The pair mask wins on chunks whose words hold
many one-unit runs, 100 cycles against 1,644 for eight words of 31 such runs,
and no replay produced such a chunk. A workload that does is ground for a new
entry.
