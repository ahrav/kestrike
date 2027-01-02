# 2027-01-02. A coverage page names the page count that it was written under

A key's page is its hash modulo the shard's page count `B` (`page_of` in
`crates/kestrike/src/storage/cache/coverage.rs`), so what a page blocks
means something only beside the count under which its keys were placed.
Page format 3 is format 2 with that count behind the version. Every field
is big-endian:

<!-- figures: bound -->
| Field | At byte | Bytes |
|---|---|---|
| Magic `PAGE` | 0 | 4 |
| Version, 3 | 4 | 2 |
| Page count, above 0 | 6 | 2 |
| Fence | 8 | 8 |
| Saturation flag, 0 or 1 | 16 | 1 |
| Length of the entry bytes | 17 | 4 |
| Entry bytes, 48 an entry | 21 | as the length states |

The hash and every rule of the entries stay as format 2 has them. A page
that names a count of zero does not decode (`CodecError::Field`).

A build reads the three formats and writes format 3 alone. A creation
writes each page empty under the record's count. A tenure's fence write is
the one write that stores in format 3, under the record's count, a page it
read in format 1 or 2 or under another count, and the store client refuses
every other write that names another format or count than the page it
replaces (PAGE-WRITES in `crates/kestrike/src/storage/store/client.rs`).

The one comparison stands in the table of the formats (`keeps_meaning`): a
tenure takes a page of format 3 only where the count the page names is its
shard record's, or the page is the empty page that no tenure fenced (no
fence, no saturation, no entry), which blocks nothing under any count and
is what a creation that was cut and ran again under another count leaves.
Any other page of format 3 turns the shard away with
`Withdraw::Placement`, which carries both counts, and the host parks as it
parks that refusal for format 1. Reason: a shard record replaced from
outside by one with a lower count made each later start fence fewer pages,
and an object that an acknowledged invalidation covers on a page above
them could be served. Every fence reads page 0, so the count is compared
with no store request more.

A pass that read a page its fence write would store otherwise than it
stands writes no page until every page of the shard is fenced or was read
in that pass, the hold that format 1 had. So a start that a page turns away
stored no page under the changed count, and the remedy finds the pages as
they were: the record's count is put back, and no page is rewritten.

A start over pages of format 1 or 2 therefore needs one pass in which its
store answers a read of every page not yet fenced. Where the store answers
it and commits the pass's writes, one start stores the whole shard in
format 3, at the widest count that a creation admits, 2,400 pages. A start
that ends unresolved leaves each page it fenced in format 3, and no build
writes an earlier format, so the pages to convert only fall: a shard takes
at most as many starts that each gain a page as it has pages to convert.
A start whose store answers no such pass gains no page and ends
unresolved, and the start behind it meets the shard as it stood, so the
shard stays unfenced for as long as its store stays so. That held for a
shard of format 1 and holds for a shard of format 2 now, which is each
shard that an earlier build created; the first start whose store answers
the pass ends fenced.

That is one promise of the build before that this change does not keep.
The record `a-page-job-and-a-fence-reach-the-store-sixteen-requests-a-call`
says of a fence:

a pass that read every page still unfenced and left none of them that is stored in page format 1 unfenced ends this, and the fence carries by the page limit again
NOT KEPT on the input that `failover::fencing_tests::a_start_over_format_2_pages_behind_its_last_format_1_page_is_held_until_a_pass_reads_them_all` plays.

A fence write converts a page of format 2 as it converts one of format 1.
A start over a shard of format 2 went on page by page behind its last
page of format 1, and now it writes no page until one pass has read every
unfenced page. The record's count of that fence's passes, 4, 1 and 2
pages, holds over pages that this build created and not over three pages
of format 2. In the case that plays the input
such a start commits page 0 and ends unresolved at page 1 at a store that
answers no later read call of more than two pages, and so does the next
start at that store: the shard stays unfenced and serves nobody until one
pass has read every unfenced page. The words hold again once the shard's
pages stand in format 3 under the record's count. Reason: an unread page
is of a format that nobody knows, so a page stored under the record's
count ahead of it can carry a wrong count; the count put back would then
meet that page, and no start would open the shard any more. The catalog's
record holds the older sentence as the build before had it and carries no
mark: the sentence stands word for word in the open intake row
`escape-a-fence-over-unfenced-pages-of-format-2-does-not-carry-by-its-page-limit`,
and the case that shows it stands in no record's list of cases.

What follows from it:

- The rollout gate refuses a wave between this build and a build that does
  not read format 3, in both directions.
- The empty page is 21 bytes where it was 19. A page of `C_page` bytes
  holds `(C_page - 21) / 48` entries, one fewer than before where `C_page`
  modulo 48 is 19 or 20. A shard of two pages or more needs pages of
  20,469 bytes, 426 entries, where the entry of 2026-12-31 on the bounds
  of a shard's pages reads 20,467, and that entry's 19 bytes of an empty
  page read 21. The two entries of 2026-12-26 in `docs/DECISIONS.md` on
  the coverage ceiling and on step 8 of the activation runbook read
  `(C_page - 19) / 48`; the code and that step now hold 21.
- A record whose `page_cap` is 19 or 20 bytes is refused at a start
  (`FencingRefusal::PageCap`), and a one-page shard of such a cap at its
  creation, where a cap of 19 was admitted with pages that hold no entry.
  The refusal names the cap and the least cap that serves, as
  `PageCap(ShortCap { cap: 19, least: 21 })`, in the fence's refusal and
  in the fresh path's record check. No build creates a production shard
  yet, so none stands with such a cap, and no place of the tree beside a
  case writes a record of 19 or 20 bytes: the soak program creates its
  records at 1 byte, which no fence ever admitted, or at `page_len` of
  four entries, which follows the format.
- A page of format 1 or 2 that fills its cap does not fit in format 3 with
  the entries it holds. Its fence write drops the entries and stores the
  page saturated under the record's count, which blocks every version of
  every key on it, so no invalidation is lost (PAGE-CAP). The cost: behind
  such a fence each older version of each key on that page is a miss, for
  the shard's life. It happens once for a page, at the first fence write
  that stores it in format 3, where the page's length is within two bytes
  of its cap, and for no page that stands in format 3.
- The seal and the bar of page 0 write in the format they read, so over a
  page 0 that stands unfenced in format 2 neither writes, as for format 1.
- `kestrike-record` prints the count of a format-3 page as `pages:`.

What it does not show:

- A shard whose pages all stand in format 1 or 2 names no count until its
  first fence by this build, so a count lowered ahead of that fence passes
  as it did.
- A count is no seal against a writer who changes the pages as well.

A store request for the key one past the count in each fence was
considered and built. It was taken out: it costs one request in every
fence, and every fence already reads the pages that now carry the count.
