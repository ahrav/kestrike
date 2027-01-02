# 2026-12-31. A shard's coverage pages have bounds and no adopted size

A shard's page count `B` and page size `C_page` are chosen once, at its
creation, by
[step 8 of RB-activation](../runbooks/failover/RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards).
This entry adopts the bounds of that choice. It adopts no production count
and no production size, because two figures have no named budget: how many
distinct keys a service invalidates over a shard's life, and how soon a
shard has to serve behind a start. Both places stay open below. The bounds
are asked at creation alone: no open refuses a standing shard for pages of
fewer than 426 entries. An open still asks its own questions, among them the
pages' format and the 19 bytes of an empty page.

| Value | Adopted | Inputs |
|---|---|---|
| Pages, `B` | 1 to 2,400. The production count is open. | A store call takes 100 ms: assumed. One fence pass ends within 30 s: assumed. A pass takes two calls for each 16 pages. |
| Page size, `C_page` | At most what the store class commits under each page's key. In production that is 409,562 bytes less the bytes of the longest key `page#<shard>#<page>`, so 409,554 for one page of a shard of one digit. At least 20,467 bytes, 426 entries, where the shard has two pages or more. The production size is open. | The provider's item limit of 409,600 bytes: assumed, from its documentation. Keys spread evenly over the pages: assumed. |
| Intervals a key | 4 | Assumed. No service's pattern of versions is measured. |
| Entries a page | `(C_page - 19) / 48`, rounded down | The page format's own sizes. |
| Distinct invalidated keys | Three quarters of `B` times the entries a page, divided by the entries a key takes, 1 to 4. All pages together take at most 3,670,015 entries. | The quarter left free: assumed. A fifth of a start's 1 GiB for the coverage: assumed. The service's count of keys: open. |
| Calls of an open | `2 x ceil(B / n)`, where a call carries `n` pages: 64, or as many as 6,553,600 bytes hold, and 16 at the least | A store that throttles no write and answers each read: assumed. |
| Bytes of an open | Up to `B x C_page` read, and as many written | Every page full: assumed. |
| Time of an open | Open | The production store's round trip is not measured, and no time to serve is named. |

No input of the table is measured. Whoever creates the first production
shard records the service's count of keys, and whoever measures the
production store records its round trip. Each then fills its place here.

Two shapes, worked by arithmetic alone. Neither is adopted.

| | 256 pages of 65,536 bytes | 430 pages of 409,552 bytes, shard 7 |
|---|---|---|
| Entries a page | 1,364 | 8,531 |
| Entries of the shard | 349,184 | 3,668,330 |
| Keys at one entry each | 261,888 | 2,751,247 |
| Keys at four entries each | None: step 8 asks 1,704 entries a page here, and this page holds 1,364. | 687,811 |
| Calls of an open | 8 | 54 |
| Bytes each way, at the most | 16,777,216 | 176,107,360 |

The key count is the figure for keys spread evenly over the pages. A page
that overflows ahead of the others refuses its own keys while the others
have room, which is why a quarter stays free and why a small page is refused.

The lower bound of a page is 426 entries (`SPREAD_ENTRIES` in
`crates/kestrike/src/storage/cache/coverage.rs`), for keys that take one
entry each. The code asks no more, since a creation does not state how many
entries a key takes. Step 8 asks `k` times that where a key takes `k`. For
keys of one entry no page overflowed in the drawn counts that step 8 names,
from 16 to 2,400 pages, and fewer pages need fewer entries. One number was chosen over a figure for each count, since step 8
already asks it. A shard of one page needs no least number of entries,
because it holds every key and no page can overflow ahead of another. Its
page still has to hold the 19 bytes of an empty page, or no owner could open
the shard, so the reconciler refuses to create one with a smaller page. The
entry
[A shard of one coverage page is created with room for 64 entries or more](2027-01-02-0355-a-shard-of-one-page-is-created-with-64-entries.md)
narrows this for a shard of one page, whose creation asks 3,091 bytes.

The refusal comes ahead of every request of the call that makes the shard's
record. A caller that provisions the volume first and creates the shard in a
second call has written the volume's record by then. It keeps the witness of
the first call and asks for the shard again with larger pages.
