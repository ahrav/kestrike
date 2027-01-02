# 2027-01-02. Two entries on the client program's lines, the front page's sentence on `check` and the guide's clause on its lines hold their older words, marked NOT KEPT

Four older sentences on what `kestrike-client` writes stand as they
were written, and each says beside itself that the code does not keep
it:

- The entry of 2026-12-26 in [Decisions](../DECISIONS.md) that opens "A
  port replays the log": the client program offers the environment's
  native log on its error stream behind the end record it publishes,
  "and none of it where it publishes none".
- The entry of 2026-12-25 that opens "The helper thread that writes a
  line of a `kestrike-client` start": "the line of a start that is
  refused ahead of its guard is written on the thread that called
  `run_client`, with SIGPIPE and SIGTTOU as that caller left them."
- `README.md`, on `check`: "`check` also writes one line on the error
  stream that states what it read".
- `docs/agents/hosted-client.md`, on the threads of a client that
  write: the lines of `check` are among the writes "on the thread that
  called `run_client`", "with `SIGXFSZ` alone blocked on that thread".

What was put back. The first entry ended in a sentence that opened
"Amended 2026-12-27:", and the entry of 2026-12-27 that opens "One
helper writes the error lines" said that it "replaces one clause" of
the second. Both wordings took an older sentence back. Those words are
gone. In their place stands NOT KEPT, with the state in which the older
sentence fails, what happens there, and the case that shows it or the
words that no case shows it:

- A start that is asked to contain publishes no `end` record and
  writes the kept log ahead of its park. The case
  `a_served_start_whose_port_s_stop_stays_unproven_writes_the_kept_native_log_ahead_of_its_park`
  of `crates/kestrike/src/native/hosted_tests/kept_log.rs` shows the
  order over a stream that takes the lines. The two seconds bound the
  start's wait on that write and not the log's delivery, so the entry's
  words "inside two seconds" carry a mark as well: the cases
  `the_write_of_the_kept_log_returns_inside_its_bound_over_an_error_stream_no_reader_takes`
  and `the_bound_cuts_the_kept_log_behind_the_line_the_stream_was_taking`
  of the same file show a log unwritten and a log cut.
- A start whose release ran offers the kept log behind its attempt at
  the `end` record, whether or not the attempt published the record.
  Where the publication fails, the log goes out and no `end` record
  stands; no case shows it. So the first entry's later sentence, that a
  start with no `end` record and no request to contain writes none of
  the log, has a mark of its own. A kept log on the error stream, and
  the `END` line of the same tail, prove neither an `end` record nor a
  containment.
- One helper writes the line of a start refused ahead of its guard and
  the error lines of a `check`, none, one or more, and the step waits on it
  for at most two seconds. The calling thread writes the `RESULT` line
  of a `check` alone, on standard output, and the status follows that
  write. A line of the helper's can be missing, cut or late while the
  status stands. It is missing where the error stream takes no byte in
  that time (the case
  `a_check_whose_error_stream_takes_no_byte_still_ends_by_its_line` of
  `crates/kestrike/tests/client_cli.rs` holds a `check` over a full
  error pipe to its `RESULT` line, its status and one wait of two
  seconds), and
  where the error stream cannot be duplicated, where the helper cannot
  start, and where it cannot block its three signals; no case shows
  those three. It is cut where the stream takes a part of it and
  refuses the rest, and late where the stream takes it behind the two
  seconds and ahead of the process's exit; no case shows either.

The entry of 2026-12-27, the front page and the guide say that one
thing of the lines of `check` and of a refused start.

No older entry is rewritten: the mark stands where the amendment
stood, in the entry of 2026-12-26 and in the entry of 2026-12-27, and
the entry of 2026-12-25 is as it was. The front page keeps its sentence
and gets the mark behind it. The guide keeps its clause, and the
paragraph behind it carries the mark. What each text stated as fact
stays: what a contained start writes, what the helper does, and which
rules of the older entries still hold.

Reason: each of these sentences is a promise to a reader of a client's
error stream, and the change that found it unkept put a smaller one in
its place. A promise is not made smaller by the change that finds it
unkept. Until the code keeps the older sentence, the older sentence is
the rule, and the text says where the code fails it. A reader who holds
the older words then learns from the same place that a line can be
missing, cut or late, and which case shows it.

No code changes with this entry. Whether the code comes back to one of
these sentences is decided in a change of its own, and that change
takes the mark out where it makes the sentence true.

This replaces the words "Amended 2026-12-27" in the entry of
2026-12-26 and the words "This replaces one clause" in the entry of
2026-12-27, and no decision.
