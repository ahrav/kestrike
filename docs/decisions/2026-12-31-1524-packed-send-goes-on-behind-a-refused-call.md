# 2026-12-31. The engine client's packed send goes on behind a refused call, and the entry on a send's count says so

The loop of `send_staged` in `crates/kestrike/src/net/client.rs` stands
as it is. It treats a call that a transport refuses with
`DatagramError::RecoveryDue` as it treats a failed call: it records the
input-output error, counts the datagram that leads the call as sent and
lost, and builds the next call of the same poll from the datagram
behind it. No stop is added.

This reads one sentence of the entry of 2026-12-26 in
`docs/DECISIONS.md` that opens "A send's returned count holds every
datagram the transport took from its caller" against that loop, and
narrows the sentence in its place. The entry keeps its date and its
place, and no other word of it moves.

The sentence as it stood:

> The engine's client reads the answer as the input-output error the
> refusal gave before and offers no such frame again, so every number
> and counter a hosted caller reads stands.

The sentence as it stands now:

> In the sends of a poll and of a close the engine's client reads the
> answer as the input-output error the refusal gave before and keeps no
> frame of a refused call due: the datagram that leads the call counts
> as sent and lost, as behind a failed call, and a packed send offers
> the datagrams behind it to the poll's next call, which the transport
> refuses in its turn while its recovery is due, so every number and
> counter a hosted caller reads stands.

Reason: the entry chose the client's handling of a failed send,
unchanged, so that every number a hosted caller reads stands. The loop
had today's form on the entry's date, and the change the entry records
gave the client one line, the error number that `code_of` returns for
the new variant. The clause "offers no such frame again" was wide in
one word. Inside the one poll a packed send does offer the datagrams
behind the leading one again, to calls that a transport whose recovery
is due refuses. What the entry chose is that none of them stays due.

The sentence is held to the sends of a poll and of a close, where the
client records the answer. `Client::invalidate` and
`Client::who_holds` send one frame outside a poll: behind the same
answer the first returns `RequestPressure`, with the request number
and the send sequence of that call spent, and the second returns
`false`, and neither records a poll's error. The sentence ties the
end of the refusal to the recovery and to no reclaim: a reclaim can
run its cleanup alone, and a recovery can be held back.

With such a transport a poll of several datagrams makes one call for
each datagram. It adds nothing to `PollReport::sent`, records `failed`
with the input-output error and leaves `blocked` unset. No frame is
put back and no wake of a refused send is set, so each GET counts as
handed over and retries as a lost one does. `Client::close` ends when
no frame is due, with every CANCEL consumed and none sent.

Two stops were weighed and not taken. A stop that counts every frame
the poll has left as lost at the first refusal leaves the poll's
report as it is for a transport that keeps the `Datagrams` contract:
the same count sent, the same error, no frame due, and the same
retries of its GETs. It is not without effect on a put. The client
tells a frame that some call carried from one that no call carried,
and an upload whose first BEGIN lies behind the datagrams of the first
call would then count as never handed over: where its session ends
before a later send carries a frame of it, the upload would end
`NotStarted` where today it ends `Unknown`. The stop saves calls that
each end at the transport's early check, in a turn whose device awaits
its recovery, and it costs a second error arm in the loop. A stop that
leaves the frames behind the leading datagram due changes what a
hosted caller reads: the client's next deadline, the turn a GET's
ladder starts from, what `close` reports and when it ends. That is the
custody rule the entry gave the owner and did not give the client, and
nothing asks for it here.

The doc of `DatagramError::RecoveryDue` in
`crates/kestrike/src/net/datagram.rs` now says what both send paths of
the client do with the datagrams of a refused call: the send of one
datagram offers nothing again, and the packed send offers the
datagrams behind the leading one to the poll's next call.

Six texts said that a close offers no CANCEL twice, or that the
client offers no refused frame again, and spoke of "a send the
transport refuses" for two different answers. They now say which
frames go to a next call and which answer ends a pass: the doc of the
driver's close in `crates/kestrike/src/net/driver/mod.rs`, the module
text of `crates/kestrike/src/native/hosted/runtime.rs` on the stop's
close, the hosted client's guide `docs/agents/hosted-client.md` under
the orderly stop and under what a service can tell, the docs of
`PollReport::blocked` and `Client::close` in
`crates/kestrike/src/net/client.rs`, and the module text of
`crates/kestrike/src/net/mod.rs`. A send call that takes nothing
with no error sets `blocked`, leaves the frames it was given unsent
and ends a close's pass. Those frames are the close's datagrams: a
final ACK that the close made due, a CANCEL or a PUT CANCEL. So
`blocked` names a zero take and says nothing of delivery, and a
report with `blocked` unset does not say that a CANCEL went out. A
call that the transport answers with an error, `RecoveryDue` among
them, sets `failed` and ends nothing. In the hosted client's turn it
is a send by an endpoint's poll that records that error; an
invalidate that the turn offers behind its polls is refused with no
failed-poll count and can be offered again while it is still pending
and eligible. Words alone. The entry of 2026-12-26 on the hosted stop's close in
`docs/DECISIONS.md` keeps its words, "offers no CANCEL twice", as
the record of its date; the texts above are the ones a reader acts
on.

The case
`a_transport_whose_recovery_is_due_is_called_once_for_each_datagram_and_keeps_no_frame_due`
of `crates/kestrike/src/net/client_tests/packed.rs` gives the packed
send a transport that answers `RecoveryDue` until its reclaim and holds
the numbers above. It rejects either stop built for that error alone,
which every case that stood before it passes. The sizes of the calls
do not tell which datagrams a call was given, since every CANCEL has
one length, so the case reads the kind, the request and the sequence
of each frame of a refused call. It requires of the refused poll the
nine GETs and then the ninth alone, and of the close's nine calls the
CANCELs from the one behind the last call's leading CANCEL on, each
datagram one frame long. That rejects a loop that builds the next
call from the refused call's leading datagram again, and one that
finds a reoffered GET by the datagrams it skipped where it has to
count frames. The case
`a_put_begin_behind_eight_datagrams_is_handed_by_a_later_call_refused_as_recovery_due`
holds the put's side of the reading: a BEGIN behind the first call's
eight datagrams is carried by the later calls of the poll, each
refused, as the put's one BEGIN under its own wire ID and sequence,
behind the frames that the case counts and names by kind for each
call. The refused poll decides nothing of the upload, and the upload ends
`Unknown` where its session ends before a retry. It rejects a loop
that, behind such a refusal, counts only the first call's datagrams
as carried, under which the upload ends `NotStarted`, and one that
ends the upload `Unknown` at the refusal, which a caller could read as
a put it need not retry. The case
`a_lone_get_refused_by_a_transport_whose_recovery_is_due_is_lost_and_retried`
holds the send of one datagram to the same reading: one call, the
input-output error, no frame kept due, and the GET resent by its
retry. The test transport
`Throttled` of `crates/kestrike/src/net/client_tests.rs` gains the
limit that makes it refuse each send so until its reclaim. It models
the refusal alone: it reports no recovery behind that reclaim. It
records the frames of a datagram with a payload as well as of one
without, since the transport's contract takes both, and the case
`a_put_data_fragment_refused_as_recovery_due_is_recorded_in_each_offer_and_not_taken`
holds that a refused PUT DATA datagram is recorded in each offer and
not taken.

This narrows one sentence of the entry named above and replaces no
decision.
