# 2027-01-02. The clause "every live GET keeps its read operation record and its buffers" stands, marked as not kept

This entry speaks of one clause of
[the decision record](../DECISIONS.md) and leaves both entries that hold it
in place, byte for byte: the entry of 2026-12-21 that extends HOST-GATE on
the product's `ebs` attach shape (`AttachShape::EBS`), and the entry of
2026-12-25 that opens "A live GET stays charged against the read-backed
count until its release".

- Both entries are rules. The entry of 2026-12-21 gives among its reasons:
  "every live GET keeps its read operation record and its buffers". The
  entry of 2026-12-25 rules that a read which a live GET starts holds a
  read operation record only until that read is drained, and says of the
  earlier clause: "This narrows the clause".
- The two disagree on one GET: a GET that waits for the client's
  acknowledgement with its read drained. By the entry of 2026-12-21 it
  keeps its read operation record. By the entry of 2026-12-25 its read
  holds none.
- The older clause stands, as the entry of 2026-12-21 wrote it: a sentence
  that stood on the main branch is not loosened by a later one. NOT KEPT on
  the input that
  `net::get_bound_tests::a_get_whose_read_is_drained_counts_toward_the_bound_while_it_waits_for_its_acknowledgement`
  plays.
- NOT KEPT on one input, which no case plays: a read operation record that
  is released at its last generation, which retires and serves no read, so
  that a GET admitted under the read-backed count finds no free record.
- No obligation record takes credit for either entry's reading of that GET.
  The older clause stands in no `invariant`: two open rows of
  `verification/intake/` hold it word for word,
  `escape-a-live-get-s-drained-read-holds-no-read-operation-record` and
  `escape-the-read-backed-count-counts-a-retired-read-operation-record`.
  The record `get-admission-holds-the-live-gets-to-the-read-backed-count`
  of `verification/obligations.json` holds the words of the main branch,
  which state what the code does, and its credit is the credit of those
  words: it rules nothing between the two entries.
- The notices speak of the read operation record. Of the buffers the entry
  of 2026-12-25 states its rule, and this entry adds nothing to it.

Whether the code or the clause gives way is not decided here. No code and
no case changes with this entry.
