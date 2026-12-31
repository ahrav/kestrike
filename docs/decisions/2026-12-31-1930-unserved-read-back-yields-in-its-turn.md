# 2026-12-31. A read-back that was not served yields to every other stop of its turn in the measuring driver

From 2026-12-31 `Run::turn` of
`crates/kestrike-tools/src/tools/measure_drive/driver.rs` keeps as a
turn's stop the first stop among the turn's decisions, but that a
read-back that missed, was refused or failed (`Stop::unserved`) yields to
every other stop of the same turn, one handed over behind it among them:
a read-back whose bytes differ, and a decision that the client's
interface rules out. Before, the turn kept its first stop whatever its
kind. The failed line's form does not change. Where one turn holds
several stops of one rank the first still stands, so the first of two
differing hits of one turn is the run's failed line as before.

What a caller sees: `kestrike-end-to-end load` ends at status 0 where the
driver stopped at a read-back that was not served, the exercise's own
end, and reads that through the same `Stop::unserved`
(`crates/kestrike/benches/end_to_end/program.rs`). A turn of the
read-back that decided a miss ahead of a hit of other bytes ended such a
run at status 0 with the miss's sentence. It now ends at status 1, with
`differs` and the differing key in the sentence and in the samples file's
failed line.

Reason: a read-back of other bytes shows that the cache returned wrong
content for an acknowledged fill, and a read-back that was not served
shows no content at all. The client's order of two decisions of one turn
is no fact of the cache, so it does not decide which of the two a run
reports, and an exercise that takes an unserved read-back as its own end
does not pass over wrong bytes.

Limits: `driver.rs` is an input of the workload `io2-served`, so this
change takes its row of
`verification/measurement/targets/workload-io2-served.json` off the file
until the rows are stated again. The cases are
`a_read_back_of_other_bytes_outranks_a_read_back_of_its_turn_that_is_no_hit`
of the driver's `read_back_tests.rs`, over the stand-in client, and
`under_load_a_read_back_of_other_bytes_ends_at_status_1_whatever_misses_in_its_turn`
of the program's `program_tests.rs`, over the cases' double. The
obligation catalog cites the driver's case under `d-fill-reads-back` and
under `d-wrong-byte-ends-the-run`, whose `invariant` sentences keep their
words: each said of a read-back or of a differing hit what the driver did
only where no read-back of the same turn was unserved ahead of it. No run
on a pair of hosts was made for this entry.
