# 2027-01-02. The clause "every live GET keeps its read operation record and its buffers" stands, marked as not kept

This entry speaks of one clause of
[the decision record](../DECISIONS.md) and leaves both entries that hold it
in place, byte for byte: the entry of 2026-12-21 that extends HOST-GATE on
the product's `ebs` attach shape (`AttachShape::EBS`), and the entry of
2026-12-25 that opens "A live GET stays charged against the read-backed
count until its release".

- The entry of 2026-12-21 gives among its reasons: "every live GET keeps
  its read operation record and its buffers". The clause stands as that
  entry wrote it.
- NOT KEPT by the code, in this history among others, a GET of one chunk
  whose read is drained while the client's acknowledgement is still out:
  the volume frees the read's operation record while the GET is live, so
  a live GET holds none. The case
  `net::get_bound_tests::a_get_whose_read_is_drained_counts_toward_the_bound_while_it_waits_for_its_acknowledgement`
  shows it: four GETs are live and no read operation record is held. In a
  second history a read operation record that is released at its last
  generation retires and serves no read (`vacate` and `retired` in
  `crates/kestrike/src/records.rs`). The owner's start counts the volume's
  configured records, so a GET admitted under the read-backed count can
  find no free record and end `ReadOpsPressure`. No case shows that
  history.
- The entry of 2026-12-25 says that it narrows the clause. It describes
  what the code does: a live GET stays charged against the read-backed
  count until its release, and a read it starts holds a read operation
  record only until that read is drained. It takes nothing from the
  clause of 2026-12-21. What that entry promised is what its words say,
  and in the histories above the code does not keep it.
- The notice speaks of the read operation record. Of the buffers the
  entry of 2026-12-25 states what the code does, and this entry adds
  nothing to it.

The obligation record
`get-admission-holds-the-live-gets-to-the-read-backed-count` of
`verification/obligations.json` carries the same promise in its older
words again, "so each live GET's read holds a read operation record and no
GET ends ReadOpsPressure", with the same notice directly behind them.

Reason: a sentence that stood on the main branch is not loosened by a
later one. Where the code does not keep such a sentence, the sentence
stays and is marked as not kept, with a history in which the code does
not keep it and the case that shows it. Whether the code or the clause
gives way is not decided here. No code and no case changes with this
entry.
