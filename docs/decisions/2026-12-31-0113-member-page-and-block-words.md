# 2026-12-31. Check member pages and payload blocks with different words

A step of a member's metadata ends in a CRC-32C, which `storage::Crc32c`
computes. `block_volume::format::close` covers the bytes of the step
ahead of it. The check of a page kind can also cover an ownership prefix
that the step does not hold. No second checksum of metadata exists.

`block_volume::word` gives a payload block a 32-bit word of another
family, GF MULTILINEAR under a key of 517 words, over the lineage, the
address, the writing index and the block. Of two different inputs chosen
without knowledge of the key, 2^-32 of the keys give equal words. A
CRC-32C has no key and cannot state such a bound. With the address and
the index under the word, a block of another address or of an earlier
write fits with that chance alone. The caller checks the key against the
cell's expected digest: a computed word does not check it.

On AArch64 the sums use carry-less multiply when NEON, AES and PMULL are
all available; otherwise they use the plain loop. Neither a seal nor a
word tells that what it covers is the newest version.
