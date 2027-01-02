# 2026-12-31. Credit a native custody case only by the outcome it observed

The table `CASES` of `crates/kestrike/src/native/burst_tests/custody.rs`
paired each required name with a schedule, and nothing compared the two. With
the zero-acceptance schedule under the name of a short post, every custody
case passed and no short post ran under that name. Each schedule now returns
the name of what it observed: the chains the port accepted and held, whether
the restart boundary behind a proven stop was reached, and the link and the
receive buffers a restart left. A case passes only where that name is its own.
A control runs the zero-acceptance schedule under the short post's name and
fails at that comparison.
