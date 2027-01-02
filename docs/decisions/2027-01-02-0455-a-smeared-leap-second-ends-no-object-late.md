# 2027-01-02. On a smeared scale the writer and the load each take one part in 86,400 of a pair's lifetime off its life

A smeared leap second changes the rate of the calendar's labels for 24 hours. An
inserted one slows them, so a stored label is reached later than the true instant
it was meant for, by up to one second. The clock contract's rate bound is on the
steady clock, and a writer or a next owner can use all of it, so it covers no
part of a smear. The code gives way and the contract keeps its words: a sentence
that asked more of a host's clock would let an object be served late on a host
that keeps the contract as it is written.

`ClockScale::leap_allowance_ns` in
`crates/kestrike/src/storage/portable/clock.rs` gives a smeared span one part in
86,400 of itself, rounded up. That covers the slowest labels, 86,399 parts in
86,400 of true time, and the fastest, 86,400 parts in 86,399.

- **The writer** (`PortableExpiry::of`) takes the allowance of the lifetime off
  both stored fields, rounded up to a millisecond. The two fields still give the
  reading back as their difference.
- **The load** (`Recovery::deadline`) takes the allowance of the stored lifetime
  off the label time that is left, ahead of the next owner's rate bound. The
  label time left is never longer than the stored lifetime, so this is at least
  the part that the fastest labels ask for, and no second step takes that part
  again.

**Why the load takes it of the lifetime and not of the time left.** A pair stored
without the writer's half counts true time as labels. Take a day of life from the
start of an inserted second's smear, and a load 86,000 true seconds later: 400
true seconds are left, and 400.995 seconds of labels. The allowance of the time
left is 0.005 seconds, and the object would be served 0.991 seconds late. The
allowance of the stored day is one second.

A pair does not say which writer stored it, and a warm start carries it on
unchanged, so the load treats every pair alike. A pair of this writer gives the
part up twice. Each object behind a warm start loses so much of its lifetime on
every day, with a leap second or without.

`Recovery::retained` keeps its boundary at the stored deadline. A pair that the
allowance alone expires is restored as a member that reads expired, and its units
stay held, as for a pair that the reading's width expires.

The stepped scale is unchanged. So are the contract's bytes, the pair's format
and the allowance for a repeated label, which is zero on a smeared scale.
