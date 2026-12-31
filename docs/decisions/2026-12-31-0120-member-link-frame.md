# 2026-12-31. Give the members of a block volume a stream frame of their own

`block_volume::link::frame` lays 47 bytes ahead of a body: its length, the
family, the version, the lineage, the seat, the run, the serial, and the
CRC-32C over the preceding fields and the body. The frame of `net` does
not serve here. It is one datagram of the cache's request protocol, with
an object's key, fragments and a session's tag. A member's message can be
longer than a datagram, comes over a stream that cuts it anywhere, and
names a formatting, a seat and a sending.

The reader uses the length to select a complete, in-limit frame, then checks
the CRC before decoding the remaining fields. The frame has one canonical
decoding. Its boundary matches the sender's when the stream prefix is
unchanged. A frame whose seal fails, and a length over the limit, prove no
boundary for the next frame. A sound frame that names another family,
version, lineage or seat still has its own end.

The seal finds damage on the way and authenticates nobody. It stands between
the header's other fields and the body, so damage that crosses its border can
pass: for 263 of the 513 body lengths from 0 to 512 bytes, a change of the
last two bytes of the serial together with the first two of the seal gives a
frame that the check accepts, with another serial. TCP's own checksum stands
ahead of it. No guarantee above the link may count a serial as infallible.
