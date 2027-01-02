# 2027-01-02. The objects of the client exercise and of the host pair's exercise ask a life of six hours

Each put of the two exercises asked its owner to keep the object for one hour.
It asks for six. This file replaces no entry.

**The places.**

- `TTL_MS` of `crates/kestrike/src/native/hosted/words.rs` and of
  `crates/kestrike-c/native/c_client.c`, for the puts of `fill` and `put` and,
  in the first, of `loaded-stop`. A row of the table `STATED` in
  `crates/kestrike-c/tests/c_client.rs` pins the line of each of the two
  constants.
- `PUT_TTL_MS` of `crates/kestrike/src/net/host_pair_tests.rs`, for every put
  of that module and of its exercise, whose module text says six hours.

**Reason.** The planned cycle fills its set once, ahead of every change of
owner, and reads the set again behind the last one. With a planned restart, a
second owner host's bind and the waits for the volume to settle, the time
between the two can pass an hour on hosts that do nothing wrong. A get behind
an object's life misses, and the miss does not say whether the change of owner
or the clock took the object. So an object that reached the end of its life
would read as one that the takeover did not keep. So each read that has to hit
stands inside the life of the object that it reads, counted from that object's
own put. The hour's overrun is reckoned from the steps of a planned cycle; no
run showed it.

**From when the life counts.** The owner adds the life to its storage clock's
sample in the turn of the put's PREPARE, and keeps the end in whole seconds,
rounded down (`crates/kestrike/src/net/put.rs`). So an object can end less than
one second ahead of six hours behind that sample, and the life counts from the
PREPARE and not from the put's answer. An object that a later owner recovers
can end earlier still.

**What does not change.** No default, cap or command word of a shipped path
changes, and the measured cells keep the life that they give their own objects.

**What this does not say.** It does not say that a cycle ends inside six hours.
Nor does it say that an owner keeps an object for its whole life: an eviction
still ends one earlier. A read that may come later than that needs a longer
life ahead of the fill, or a new cycle. A hit behind a second fill of a key is
no evidence for the first one.
