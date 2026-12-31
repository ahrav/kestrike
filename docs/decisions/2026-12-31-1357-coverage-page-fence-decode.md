# 2026-12-31. A stored coverage page whose fence names no tenure does not decode

From 2026-12-31 the page's decoder and the store client's encoding of a
page hold its fence to one rule (PAGE-FENCE, `Session::is_page_fence` in
`crates/kestrike/src/storage/recovery/session.rs`). At the fence check,
a nonzero epoch outside an activated session gives Field in either page
decoder. For a client write under a page key, Prefix gives Version
first; Hashed with an entry byte length fitting u32 gives Field for that
fence. Three fences pass: the zero of an empty page, a seal, which is a
generation at epoch zero, and a tenure's session. They are all that the
product writes. The decoder owns the refusal: the fence step of a
tenure's start and the resume of a fresh acquisition (`Fresh::unfenced`)
lose their own tests of such a fence, which no read reaches behind the
decoder. Decided in the owner's place.

Reason: the client raises its durable mark by the fence of each page that
decodes, ahead of every check of a caller. One damaged page with an
impossible high fence then made the mark refuse, as a regression, the
page that repairs it, across a reopen. The property this keeps: above the
held version, or under no mark, such a page is refused at the read, the
mark stays in memory and in the log, and a client that opens again reads
the correction. At or below the held version the read is a regression
that withdraws the client, as for any bytes there that do not decode.

What each caller gets for such a page:

- A recovery parks with the store's codec error, as for any page that
  does not decode, until an operator rewrites the page. A fresh
  acquisition's resume holds on it, and the restart's own refusal parks.
  The host's branch
  for a newer fence that is no activated session stays, for the seal of a
  later generation.
- A serving owner's re-read withdraws the tenure with the codec's error
  and names the authority no newer fence.
- The reconciler and the zone loop get the codec's error from their read
  of page 0 and record no standby. The loop's attach record step alarms on
  it, where it waited for the owner. While the page stands, the zone's
  count of lost owners at unfenced generations reads incomplete, for the
  one page of one shard, and its deploy gate holds on the missing read.

A limit stands. A damaged page whose epoch reads zero under an impossible
generation still decodes, and its fence still raises the client's mark:
the decoder holds no shard record, so it cannot bound a seal's
generation.
