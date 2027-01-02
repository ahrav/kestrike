# 2027-01-02. The objects of the client exercise and of the host pair's exercise ask a life of six hours

Each put of the two exercises asked its owner to keep the object for one hour.
It asks for six. This file replaces no entry.

**The places.**

- `TTL_MS` of `crates/kestrike/src/native/hosted/words.rs` and of
  `crates/kestrike-c/native/c_client.c`, for the puts of `fill` and `put` and,
  in the first, of `loaded-stop`. A row of the table in
  `crates/kestrike-c/tests/c_client.rs` holds the two programs to one number.
- `PUT_TTL_MS` of `crates/kestrike/src/net/host_pair_tests.rs`, for the puts of
  the host pair's exercise, whose module text says six hours.

**Reason.** A cycle fills its set once, ahead of every change of owner, and
reads the set again behind the last one. With a planned restart, a second owner
host's bind and the waits for the volume to settle, the time between the two can
pass an hour on hosts that do nothing wrong. A get behind an object's life
misses, and the miss does not say whether the change of owner or the clock took
the object. So an object that reached the end of its life would read as one that
the takeover did not keep. An exercise with a change of owner in its middle has
to end inside an object's life. The hour's overrun is reckoned from the steps of
a planned cycle; no run showed it.

**From when the life counts.** The owner adds the life to the reading of its own
storage clock that it takes for the put's PREPARE, and keeps the end in whole
seconds, rounded down (`crates/kestrike/src/net/put.rs`). So an object can end up
to one second ahead of six hours behind that reading, and the life counts from
the PREPARE and not from the put's answer. An object that a later owner recovers
can end earlier still.

**What does not change.** No default, cap or command word of a shipped path
changes, and the measured cells keep the life that they give their own objects.

**What this does not say.** It does not say that a cycle ends inside six hours.
Nor does it say that an owner keeps an object for its whole life: an eviction
still ends one earlier. An exercise that lasts longer than six hours needs
another life or a second fill.
