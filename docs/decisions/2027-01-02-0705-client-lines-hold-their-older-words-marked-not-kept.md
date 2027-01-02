# 2027-01-02. Two entries on the client program's lines and the front page's sentence on `check` hold their older words, marked NOT KEPT

Three older sentences on what `kestrike-client` writes stand as they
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

What was put back. The first entry ended in a sentence that opened
"Amended 2026-12-27:", and the entry of 2026-12-27 that opens "One
helper writes the error lines" said that it "replaces one clause" of
the second. Both wordings took an older sentence back. Those words are
gone. In their place stands NOT KEPT, with the state in which the older
sentence fails, what happens there, and the case that shows it:

- A start that is asked to contain publishes no `end` record and
  writes the kept log ahead of its park, inside two seconds. The case
  `a_served_start_whose_port_s_stop_stays_unproven_writes_the_kept_native_log_ahead_of_its_park`
  of `crates/kestrike/src/native/hosted_tests/kept_log.rs` shows it.
- One helper writes the line of a start refused ahead of its guard and
  the line of a `check`, and the step waits on it for at most two
  seconds. Where the error stream takes no byte in that time, the step
  ends at its status with the line unwritten. The case
  `a_check_whose_error_stream_takes_no_byte_still_ends_by_its_line` of
  `crates/kestrike/tests/client_cli.rs` shows it on a `check`. The line
  is dropped as well, and the status stands, where the error stream
  cannot be duplicated, where the helper cannot start, and where it
  cannot block its three signals; no case shows it.

No older entry is rewritten: the mark stands where the amendment
stood, in the entry of 2026-12-26 and in the entry of 2026-12-27, and
the entry of 2026-12-25 is as it was. The front page keeps its sentence
and gets the mark behind it. What each text stated as fact stays: what
a contained start writes, what the helper does, and which rules of the
older entries still hold.

Reason: each of the three sentences is a promise to a reader of a
client's error stream, and the change that found it unkept put a
smaller one in its place. A promise is not made smaller by the change
that finds it unkept. Until the code keeps the older sentence, the
older sentence is the rule, and the text says where the code fails it.
A reader who holds the older words then learns from the same place
that a line can be missing, and which case shows it.

No code changes with this entry. Whether the code comes back to one of
the three sentences is decided in a change of its own, and that change
takes the mark out where it makes the sentence true.

This replaces the words "Amended 2026-12-27" in the entry of
2026-12-26 and the words "This replaces one clause" in the entry of
2026-12-27, and no decision.
