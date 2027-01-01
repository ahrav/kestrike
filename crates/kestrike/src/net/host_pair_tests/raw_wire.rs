//! The raw wire cases of a device kind's ceiling run: each object's datagrams between the pair's dataplane ports,
//! sent from prepared buffers, each one handed to the port's transport and taken from it by the case itself.
//!
//! [`the_owner_answers_prepared_datagrams`] runs on the owner host and [`the_client_times_prepared_datagrams`] on
//! the client host, each as root and alone in its process with `KESTRIKE_MAPPINGS` and `KESTRIKE_PEER`, the other
//! host's ENI address, as the port cases of `ena_hardware_tests` run. `KESTRIKE_MAPPINGS` names the `mappings`
//! file of the binder's state directory. A case writes its own lines, the readiness line, its four closing lines
//! and the pinger's last line, to standard error itself, past the test harness's capture of a case's output, so
//! a launcher reads them under the harness's own options; what the shared bring-up prints, the startup report
//! among it, goes through the print macros and shows for a failing case or without the capture. The responder
//! writes the line [`READY`] once its port is started and serves until a SIGTERM or until
//! `KESTRIKE_SERVE_SECONDS` pass (3,600 by default). The pinger starts behind that line and reads four more
//! environment values: `KESTRIKE_RAW_PLAN`, the file `measure-raw-pair plan` printed for the workload;
//! `KESTRIKE_RAW_TAPE`, the tape of the workload and the run's seed; `KESTRIKE_RAW_COMMIT`, the 40 lowercase
//! hexadecimal digits of the commit the executable was built from; and `KESTRIKE_RAW_SAMPLES`, an
//! absolute path that holds no entry, where the raw samples file stands once the pinger passed. The pinger
//! creates the file under a second name, that path with the suffix [`PENDING`], which holds no entry either,
//! and gives it the path as its last act, behind every check of its verdict: by a hard link, which replaces no
//! entry, the second name's removal and a sync of the directory. So the file appears at `KESTRIKE_RAW_SAMPLES`
//! only behind a verdict that passed, and a run whose pinger failed ahead of that act leaves its file, whole or
//! in part, under the second name, or none. The pinger's exit status is still the verdict: the removal and the
//! sync follow the link, so a pinger that fails or is stopped while it settles the name can leave the file at
//! the path. `measure-raw-pair lines` is given the file of a pinger that exited 0, and no other. A path that
//! ends in that suffix itself is refused. The file's directory and
//! every directory above it, on the path as given and on its canonical form, is owned by root or the running
//! user and writable by neither its group nor others, as [`private_state_dir`] checks it, so a private
//! directory below a shared one, a sticky `/tmp` among them, is refused. A link on the way is taken where root
//! or the running user owns it, and every entry its target leads through is held to the same rule. The plan and
//! the tape are read only in the bytes their writers write, one line feed behind each line and each number
//! without a sign or a leading zero, since the samples header states the digest of each text and the tool holds
//! it to the text it writes for the workload. Each case reads `KESTRIKE_PEER` and the peer's next hop before it
//! brings its port up. A case fails, behind its port's teardown, where its transport started a recovery of the
//! port: the restart's pause stood inside the run's spans, the responder's as much as the pinger's. The pinger
//! writes `observe: raw-wire samples written` behind that check, and gives the samples file its final name
//! behind that line. So a samples file is a run's result only where it stands at its final name, the pinger
//! wrote that line and both cases passed, the responder closed behind the pinger. Each case writes at
//! its close its transport's report, the port's allowance counters as they stood before its first turn and
//! behind its last, and the ops reports of its header, payload and receive pools, all read outside every span,
//! the last counters and the pools' reports behind the last turn while the port still runs, and behind them,
//! as its fourth and last closing line, the datagrams its end dropped, by reason, as the rule DROPS counts
//! them, and the pinger's drains that ended at their bound. The four lines stand on standard error and in no
//! samples file: they are read by whoever keeps a case's standard error. A case fails in
//! its port's teardown, which reads the pools' reports again behind the port's stop, where a pool counts a
//! stray buffer, where the header pool or the receive pool refused a take, and where the payload pool refused
//! more takes than its transport's report counts as `exhausted`. A payload descriptor stack that runs empty
//! under a rate part is pressure and fails no case: the transport does not build a DATA datagram whose take
//! of a descriptor is refused, the end keeps the datagram's run queued and offers it again on its next turn,
//! and the closing lines count the take under the payload pool's `refused` and the datagram under the
//! transport's `exhausted`. The rate parts of a pair run against three limits of the figures they give: the
//! sender's 256 payload descriptors, the sending host's bandwidth allowance and the receiving host's bandwidth
//! allowance. The first two stand at the sender, which an empty descriptor stack or its own host's allowance
//! holds back. The third stands behind the sender's back: what a sender offers above it is queued or dropped
//! on the way, and a dropped datagram that its exchange needs ends the exchange as a row `lost`: a request, a
//! DATA datagram, a reply or an acknowledgment, and a receipt only where no later one covers it. A row `lost`
//! counts an exchange that was not complete within the second behind its send, whether a datagram was dropped
//! or its last one arrived late, and counts no dropped datagram. So a rate part of a hit, where the
//! responder sends and the pinger's host receives, runs held exchanges, as the rules EXCHANGE and WINDOW state
//! them: the responder sends an exchange's DATA datagrams only as far ahead of what the pinger reports
//! received as the window allows, and the part measures what the receiving side admits. The hold is a limit
//! of its own, a count and no rate: a rate part of hits at `d` exchanges in flight has at most `8 * d` DATA
//! datagrams sent and not heard received, and a complete hit of `n` DATA datagrams takes `ceil(n / 8) - 1`
//! receipts that open a window at the least. A receipt that names fewer than a window's datagrams, and a
//! lost one that a later one covers, can add to them or delay a row that still ends whole. A rate part of a
//! fill is not held: there
//! the pinger sends, its own host's allowance stands
//! at the sender, and no window holds the DATA datagrams it has on the way to the responder, each exchange's
//! whole run, `d * n` at the most. A transport
//! that
//! fails a send or a receive panics inside the turn, ahead of the ordered teardown: the port's drop attempts
//! the port's stop on the unwind, and the case fails once the shared runner has the function's bus mastering
//! shown off. Where that is not shown, the case's thread parks for good and the case ends with no verdict.
//!
//! The rules the cases keep:
//!
//! - RAW-NO-CACHE: the port's transport is the one layer between a case and the wire. Each case brings its port
//!   up as the port cases do, hands the transport every datagram and reads every received one itself.
//! - EXCHANGE: a hit is one request datagram from the pinger and the object's DATA datagrams back. A fill is the
//!   request and one reply back, the object's DATA datagrams from the pinger, and one acknowledging datagram back.
//!   A request, a reply and an acknowledgment are [`HEADER_LEN`] bytes. An object of `body + metadata` bytes is
//!   `ceil((body + metadata) / 8192)` DATA datagrams, each the header and at most 8,192 bytes, the last one the
//!   rest. A DATA datagram's header names its place among its object's DATA datagrams, and an end counts each
//!   place once, at its place's length alone, and reads no order among them: an object's DATA datagrams are
//!   whole when every one of them arrived, which ends a hit at the pinger and makes the responder send a fill's
//!   acknowledgment, and a fill ends at the pinger when that acknowledgment arrives. A datagram the path doubled
//!   or cut counts for nothing, and neither does one that names other object bytes than its exchange's or that
//!   arrives while its end has still to send a datagram the awaited one answers. The
//!   responder holds one exchange a slot and takes a request only where it is newer than the last one its slot
//!   took: of a later sequence of the same pinger, or of another pinger, which a request names by a word of
//!   eight bytes its pinger drew from the system's randomness at its start. A request of another pinger is
//!   newer where the slot keeps no request of that pinger at its sequence or a later one and, for a pinger the
//!   slot does not know, has a free entry, as the sentences on a slot's kept pingers state. So a second copy
//!   of a request and a request the path delivers behind a later one of its slot move nothing, a newer request
//!   replaces the slot's exchange, and a second pinger started against one responder is served, up to the
//!   fourth pinger of a slot. A slot keeps, beside its exchange,
//!   the word and the highest sequence of each other pinger it took a request of, three at the most: of each
//!   exchange that a request of another pinger replaced. A request of a pinger the slot keeps so is newer only
//!   above that sequence: a copy of a replaced request, or an earlier request of its pinger, moves nothing
//!   either, so a doubled request starts no run again behind any number of other pingers' requests. The slot
//!   forgets none of them. A request of a pinger it does not know takes a free entry for the exchange it
//!   replaces, and where none is free the request is dropped and the slot is as it was. So a slot takes the
//!   requests of four pingers in a responder's life, its own and three others, and a fifth pinger's requests on
//!   that slot are dropped: its rows there end `lost`, rows with no figure and never rows with a wrong one. A
//!   run of the order, a responder, its pinger and the responder closed behind the pinger, gives a slot one
//!   live pinger. The word tells pingers apart and
//!   orders none: a later request of an earlier pinger that the path delivers into a later pinger's run replaces
//!   its slot's exchange, which then ends as a row `lost` unless the responder had sent its last datagram. A
//!   pinger's sequences rise from one and do not wrap: each of a run's five parts holds [`PART_ROWS`] rows at
//!   most. The responder drops a request that is no header alone, one whose sequence is zero or above the rows
//!   of a run's five parts, and one whose object is empty or longer than [`STRIPE`] DATA datagrams. The
//!   pinger takes a datagram only under its own word, its slot's sequence and object bytes and the kind its
//!   slot awaits. A hit of a rate part is a held exchange, which its request says by its kind. Both ends of a
//!   pair run one build of this module and no word of a datagram says which: a responder of a build that
//!   knows no such kind drops the request, and the exchange would end as a row `lost`; a build that knows
//!   no held kind knows no ask either, so a run against it ends at its first rate part, ahead of its first
//!   held request, as the rule COUNTERS states. The responder
//!   sends a held exchange's DATA datagrams only while the ones it sent, less the greatest count a receipt
//!   named, stand under [`WINDOW`]. The pinger owes a receipt from each receive that counted a DATA datagram
//!   of a held exchange and did not end it, and sends it in its place of the sending order, with a batch its
//!   transport takes of the receipts queued ahead of the turn's requests: a header
//!   alone under the exchange's slot, sequence, object bytes and word, which names how many of the exchange's
//!   DATA datagrams the pinger has counted when the receipt leaves, so one receipt stands for every receive
//!   up to then, and an exchange that ends first sends none. A receipt moves the responder's count only
//!   where it is a header alone
//!   under the slot's exchange and names more than the greatest count heard and no more than the DATA
//!   datagrams the run sent: a receipt of another sequence, pinger or object bytes, a longer one, a second
//!   copy, one the path delivered behind a later one and one that counts datagrams that never left move
//!   nothing. No receipt is sent a second time. A lost receipt is covered by the exchange's next one. Where
//!   none follows and the run stands at its window, the exchange ends as a row `lost` [`LOST_US`] behind its
//!   send, by the pinger's loss scan, and its slot's next request replaces the held run; until one arrives
//!   the run keeps its place in the responder's sending order. A DATA datagram lost on the way is counted by
//!   no receipt and sent no second time, so its run's window stands one narrower for each, and a run that
//!   lost [`WINDOW`] of them stands at its window like one whose receipt was lost. A responder's
//!   turn still makes one send of its queued runs: it
//!   passes over a held run at its window, which keeps its place, and keeps the order of the other runs. A
//!   request of the open part and every datagram of a fill are not held: the open part times one request and
//!   the object's DATA datagrams back at the tape's rate, and a
//!   receipt inside that exchange would add a round trip to the latency it gives.
//! - WINDOW: a held exchange keeps at most [`WINDOW`] DATA datagrams sent and not heard received, 8 of them,
//!   as many as one call of the transport moves. The bound this gives a rate part of hits at `d` exchanges in
//!   flight, on the `d` slots it uses, rests on the turns and on a port's ring. One call of the transport
//!   moves at most [`BATCH`]
//!   datagrams. A responder's turn makes one receive and at most one send of its queued runs, with one more
//!   for the answer of an ask it took, at most one a turn, which the rule COUNTERS keeps outside every part
//!   that the asking pinger starts, and a pinger's turn one receive or,
//!   where it hands a waiting batch of receipts on ahead of a start, none, at
//!   most one send of a batch and one send for each request it starts. A port's receive ring on the pair
//!   surely holds 448
//!   datagrams: the hardware cases start their port with 1,024 receive buffers, which give a ring of 512
//!   descriptors; the driver posts one buffer fewer at the port's start, 511, and posts buffers again only
//!   once 64 are free, an eighth of the ring, so as few as `511 - 63 = 448` stand posted between two
//!   refills. Toward the pinger, at most `8 * d` DATA datagrams are
//!   sent and not heard received, each of at most `192 + 8,192 = 8,384` bytes, and a responder's turn adds at
//!   most 8, so the pinger's ring holds them where `8 * d <= 448`. Toward the responder, the ring holds each
//!   exchange's request and the receipts the responder has not read, each of which names a DATA datagram not
//!   yet heard received, and a pinger's turn adds at most `d + 8`, so the responder's ring holds them where
//!   `d + 8 * d <= 448`. Both inequalities hold up to 49 exchanges in flight and the second ends there,
//!   `9 * 49 = 441 <= 448 < 450 = 9 * 50`: above that depth the count no longer shows that the responder's
//!   ring holds each request and receipt, and above 56 exchanges in flight, `8 * 56 = 448`, that the pinger's
//!   holds each DATA datagram. Both are the last depths the counts cover and no depths at which a pair is
//!   shown to drop; where a ring drops such a datagram,
//!   the row of the exchange that needed it ends `lost`. The counts are by slot and of distinct datagrams:
//!   the receipts that trail a slot's ended hit, 7 at the most, stand against that slot until the responder
//!   reads the slot's next request, which follows them on a path that keeps a slot's order. The bound
//!   takes six things as
//!   given and checks none of them: the ring's count and the driver's refill, of which the port's startup
//!   report prints the first and the pinned driver sets the second, `ENA_REFILL_THRESH_DIVIDER`, 8, in its
//!   `drivers/net/ena/ena_ethdev.h`, for a port that names no threshold of its own;
//!   that a ring hands its datagrams over in the order they arrived; that the path hands each end a slot's
//!   datagrams in the order they were sent and none of them twice, since a receipt that arrives behind a
//!   later one stands in the responder's ring beside the receipts of the window the later one opened, and a
//!   second copy of a datagram beside the first; how much the receiving host's allowance
//!   queues before it drops, for which the host's provider names no depth; that no datagram of an
//!   exchange stands on the way, to either end, once the exchange ended `lost`, since a request that
//!   replaces a held run starts the run's count at nothing: such DATA datagrams would stand beside the next
//!   run's, 8 a slot at the most of a held run, and such a request and its receipts beside the slot's next
//!   request; and that a ring holds nothing else: the two inequalities count the part's own datagrams, and
//!   a frame of no exchange that reaches the port takes a receive buffer until its end's next receive drops
//!   it, so the number of such frames comes off the 448 first. A part
//!   rests nothing on the fifth where neither it nor a part before it holds a row `lost`.
//! - PREPARED: every datagram leaves a header buffer that stood before the part: a request its slot's own, and
//!   a datagram of a queued run, a receipt among them, one of the end's [`BATCH`] batch headers, a copy of its
//!   slot's header that takes a DATA datagram's place or a receipt's count at the send. A DATA datagram
//!   carries a range of one arena buffer filled before the
//!   part. A request's header takes its exchange's kind, sequence and object bytes at the send and holds its
//!   pinger's word from before the first part, and the responder answers under a header it writes from the
//!   request's slot, sequence, object bytes and word, with the answer's kind and every other byte zero. An
//!   ask and its answer leave their end's first batch header, written whole at the bound, where no queued
//!   run uses it; the answer holds beside those fields the mark and the counts that the rule COUNTERS
//!   states.
//! - FLOW: a header also holds its slot where the transport reads a request's wire slot, so an exchange's
//!   datagrams leave from the source port the transport gives that slot, in both directions. An exchange takes
//!   the lowest free slot, as a request of the cache does, so a rate part at depth `d` runs on the slots below
//!   `d`, the open part on the slots below its largest count in flight, and a part's exchanges leave over the
//!   source ports the transport gives the cache's requests at that depth. The match is by slot alone: each raw
//!   request is a datagram of its own, where the cache packs the GETs of one turn into datagrams that leave from
//!   their first GET's port. Each direction of an exchange stays on one flow: the pinger's datagrams leave its
//!   base port plus the slot's offset for the responder's base port, and the responder's leave its own base port
//!   plus that offset for the pinger's. So does a PUT of the cache, and a GET of the cache that leaves in a
//!   datagram of its own and whose response is at most [`STRIPE`] DATA datagrams; the response of a longer GET
//!   changes its port from stripe to stripe, and the pinger refuses a plan with a longer object.
//! - SPAN: a row's `start_us` is the clock read at the send of its request, and its `end_us` the clock read
//!   behind the receive that returned the exchange's last datagram. A request the transport or the slots cannot
//!   take waits and keeps its intended send. Where [`PATIENCE_US`] pass in the open part with no exchange in
//!   flight and the due request still not taken, the run ends with that reason, behind its header line alone.
//!   An exchange that is not complete [`LOST_US`] after its send is a row `lost`: it ends at the turn that found
//!   it so, by its loss scan or ahead of a send of its queued datagrams, a fill's DATA datagrams or a held
//!   hit's receipt, or at the datagram that
//!   arrives [`LOST_US`] or more behind the send, its last one or a fill's reply, behind which the pinger sends
//!   none of the fill's DATA datagrams. A row that ends more than `u32::MAX` microseconds behind its send, which
//!   a row's stamp does not hold, ends the run with its part's name once the part ended, so no row is written
//!   with an earlier end than the clock read that ended it. The run holds each clock read to the read before
//!   it: a read that stands below it, which a clock that only rises does not give, counts as that earlier
//!   read, so no span and no part's time is counted from a later read to an earlier one. From the read that
//!   fell on the pinger starts no exchange, sends none of its queued datagrams and ends no exchange as
//!   complete: the part that read stood in does no further work of an exchange, and the ask it stood in
//!   takes no further turn. The reads then stand still for as long as the clock reads below its old mark,
//!   so no second of a loss, no minute of the open part and no time of a rate part passes by them. A part
//!   ends there once, whichever of its reads fell, its begin read, a turn's, a start's, a receive's or its
//!   end read: with each exchange in flight ended as lost and a drain of what the responder still sends, as
//!   the rule DRAIN states it. Behind a begin read or a receive's read that fell, a part whose loop goes on
//!   still makes the read at the head of its next turn: that read finds the fall, and the loop ends there.
//!   A part whose begin read fell starts no exchange. An ask ends with no answer, ahead of its turn's
//!   receive. The run ends with the name of the part the read stood in or ahead of, behind that
//!   part or that ask, ahead of the part's own refusal and with none of the part's rows written: no row is
//!   written `ok` with a span the clock did not
//!   read. The slots, the batch headers and the rows'
//!   storage are reserved and touched before a part starts, the rows' storage before the port is brought up, and
//!   a part runs inside that memory.
//! - COUNTERS: the pinger takes one snapshot of both ports' allowance counters ahead of each rate part's
//!   begin read and one behind the end read of each rate part it writes, and reads no port and sends no
//!   datagram of the exchange below between the two. A part the run refuses is written on no line and takes
//!   no snapshot behind it. A snapshot holds, for each port, the five counts the port's read gives, in the port's
//!   order, or none where the read gave none. It holds the values the read returned and vouches for no more:
//!   not for a delay with which the device publishes a count. A read whose statistics command failed gives
//!   none where the end's executable linked a native install built from its commit's patch set, whose ENA
//!   driver counts no allowance counter as read behind a failed command. The two patch sets of the header
//!   line's `facts` state that of the pinger's executable, and nothing states it of the responder's. The
//!   pinger reads its own port by the function its caller gives
//!   the run, as it reads the clock by its caller's. The responder's port it asks for by one exchange of two
//!   headers. The ask is a header alone under slot 0 and the pinger's word and names, where a request holds
//!   its sequence, which of the run's eight bounds it is, counted from one. The responder answers the asks
//!   of the pinger whose requests it serves and of no other: the pinger of the exchange that slot 0 holds.
//!   An ask stands under slot 0 and leaves on that slot's flow, and a run's first request takes slot 0, so
//!   a run's asks follow a request of their pinger on that slot, on a path that keeps a slot's order. The
//!   responder reads its port on
//!   the turn that takes an ask of the pinger it serves, in that form, by the function its case gave its
//!   end, and answers on that
//!   turn by one send of its own: a header alone under slot 0 and the ask's bound and word, which says at
//!   its place whether the read gave the counts and holds them at [`COUNTS_AT`]. It answers each bound once:
//!   it keeps the word and the highest bound of each pinger it answered an ask of and forgets none,
//!   [`PINGERS`] at the most, as many as slot 0 takes the requests of, so a bound stays answered where the
//!   slot changes hands and back. An ask gets no read and no answer where
//!   its bound is not above the bound kept under its word, and where slot 0 holds no exchange of its
//!   pinger: at an end that took no request on slot 0, as a copy of an ended run's ask finds the next
//!   run's responder, and as a run's own ask does where its first request was dropped on the way and its
//!   open part ended before it took slot 0 again; behind another pinger's request that took the slot and
//!   holds it behind the receive,
//!   whichever of the two one receive
//!   returns first; and under the word of a pinger whose requests slot 0 drops, a fifth pinger's among
//!   them, whose asks get none because its requests on that slot get no run. Of the asks one receive
//!   returns, the turn answers one at the most, an ask of the pinger slot 0 serves behind that receive:
//!   that pinger's highest bound among its asks that found its exchange on the slot as the turn read
//!   them, also where the slot went to another pinger and back between them. The
//!   pinger takes the first answer in that form under its word and the bound it asked at, and holds none for
//!   a port whose answer says so. The ask's second runs from the clock
//!   read that follows the ask's first offer and is tested at each turn's clock read, [`LOST_US`] behind it,
//!   and an answer that the receive of a turn inside the second returns is taken. An ask whose second ran
//!   out shows nothing of the responder's read: the ask can still be on the way, and the read under way.
//!   So a rate part whose opening ask got no answer inside its second is not started: the run ends there
//!   with a refusal that names the part, its place among the run's parts and the bound, ahead of the
//!   pinger's own read and of the part's begin read, with no line of the part written. An answer that says
//!   the read gave none starts its part. A closing bound whose answer did not arrive holds none for the
//!   responder's port, and the next part starts behind the answer of its own opening ask. An ask takes no
//!   slot's
//!   exchange, no sequence and no row, and an answer no place of the sending order, so a held run keeps its
//!   place and its window through both. The pinger hands the transport an ask until it takes it and sends
//!   none behind that, and a responder whose transport does not take an answer drops it. A transport counts
//!   an ask or an answer whose post its device left uncertain as taken, so neither is handed over again, and
//!   it takes no datagram behind such a post until its own turn ran: it answers a send until then that its
//!   recovery is due, and the end that reads that answer runs the transport's turn at once and keeps what it
//!   offered. An ask that the path delivers twice is held to the same tests at each arrival and an answered
//!   bound is kept, so the responder answers one of the two at the most.
//!   Ahead of a part
//!   the exchange stands first and the pinger's own read behind it, next to the begin read; behind a part
//!   the own read stands first, next to the end read. The responder's read for an ask and the send of its
//!   answer stand inside no part that the asking pinger starts: a part starts behind the answer of its
//!   opening ask, and the responder, whose turn makes one read, has made its read for the closing ask of
//!   the part before ahead of that answer, or makes none for it. Of the asking pinger's exchanges, what can
//!   still fall inside a part's clocks is a datagram of one that is over: the ask or the answer of an
//!   earlier closing bound whose ask got no answer in time, where the path delivers it late, and a copy
//!   that the path delivers of an ask or
//!   of an answer that ended in time. The pinger drops such an answer as a datagram of no exchange in
//!   flight, and the responder gives such an ask no read and no answer; each is a frame of the kind that
//!   the rule WINDOW takes off a ring's count first. Two datagrams of the exchange stand outside the part's
//!   clocks and
//!   between the responder's two reads of the part: the answer of the opening ask, which leaves behind the
//!   read ahead of the part, and the closing ask, which arrives ahead of the read behind it. So what the
//!   responder's two reads of a part span, where it made both, holds those two datagrams beside the part's
//!   own. A closing bound whose
//!   answer did not arrive holds `"owner":null` and says no more of it. Three inputs still give an ask of
//!   another run a read, each made of datagrams of an earlier run that the path delivers late. A responder
//!   that outlives its pinger answers a late ask of that pinger, above its kept bound, until the next
//!   pinger's first request takes slot 0. A late copy of an ended run's request on slot 0 starts a run at
//!   the next responder, and a copy of that run's ask behind it is answered until the live pinger's request
//!   takes slot 0. And inside the live pinger's run, a late request of an earlier pinger that takes slot 0,
//!   followed by a late ask of that pinger above its kept bound, gets a read and an answer until the live
//!   pinger's next request on slot 0 takes the slot back. In the third, the live pinger's exchange that the
//!   late request replaced ends as a row `lost` unless the responder had sent its last datagram; a late
//!   request that falls between two exchanges of the live pinger on slot 0 shows on no row; and an ask of
//!   the live pinger that arrives while the earlier pinger holds slot 0 gets none, which refuses an opening
//!   and writes a closing as `"owner":null`. A run of the order gives a responder one pinger and no earlier
//!   one. Both ends of a pair run one build
//!   of this module: a responder of a build that knows no ask answers none, and the run then ends at its
//!   first rate part, whose opening ask gets no answer. An end runs once.
//! - DRAIN: ahead of each rate part's opening ask the pinger drains its port: it runs its transport's turn
//!   and takes one batch, turn after turn, until a turn brings no datagram, and drops what it takes: what the
//!   responder still sent of a part that ended, the DATA datagrams of an exchange that ended `lost` among it.
//!   A run holds four drains, one behind the open part and one behind each rate part but the last, each
//!   behind the ended part's lines and their flush and ahead of the next part's opening bound. A drain
//!   sends nothing and reads no clock and no port, so it stands outside both parts and between no two
//!   reads of one bound: both ports' reads of the opening bound follow it, and a datagram it takes stands
//!   in neither port's difference of the next part. A rate part has no intended begin: it begins at its own
//!   begin read and starts toward its depth for `saturation_s` from there, so a drain moves no part against
//!   a schedule, and the open part, whose rows are due at offsets from its begin, stands ahead of the first
//!   drain. What a drain took of a run's time stands in the samples file between the `end_us` of the part
//!   ahead of it and the `begin_us` of the part behind it, beside the bounds' asks and the lines'
//!   write. A drain ends at the first turn that brings none, so it takes what its port's ring holds and what
//!   arrives while it empties the ring: a datagram that arrives behind that turn is taken by the opening
//!   ask's turns, or falls inside the part, where the pinger drops and counts it. A drain makes
//!   [`DRAIN_TURNS`] turns at the most, and one whose every turn brought a datagram is counted, and written
//!   on the pinger's fourth closing line as `drain-bounded`. A part in which a clock read fell makes one
//!   drain more, as the rule SPAN states: inside the part's own call, behind the end of its exchanges, by
//!   the same turns and the same bound, and the run ends behind it with no part's line written.
//! - INPUTS: the pinger reads each launcher's file whole, inside a bound it holds the file's length to ahead
//!   of the read: a file that reports more bytes than its bound is refused with none of its bytes held, and
//!   one that yields more bytes than it reports at the first byte above the bound. Both bounds are working
//!   values. A plan's file holds [`PLAN_BYTES`] at the most. A tape's file holds at the most what
//!   [`tape_bytes`] states from the plan's `population_objects`, the one bound both raw cases hold that
//!   file to, so the plan is read and judged ahead of the tape's load: the header's line, the three
//!   sections' opening lines, a row of the load and of the saturation section for each object of the
//!   population, and [`PART_ROWS`] rows of the open section, since the plan holds neither the rate nor the
//!   open section's count, each line at the widest form the cases' readers take of it, a row's for a class
//!   of a plan: the readers read a row's class as a number of the host's width, so a row of a class no
//!   plan names can be wider. The bound is one on the file's bytes and holds them whatever its rows are.
//!   The read of a file inside
//!   its bound stays whole, a stated limit: the text of a tape and the rows read from it stand in memory
//!   together until the tape is read.
//! - DROPS: an end counts each datagram it receives and drops under one of seven reasons: that of the first
//!   test of the end's reading that the datagram fails. Four tests stand ahead of every slot's rule, in this
//!   order. `cut`: the transport cut it. `another-peer`: it came from another peer than the pair's.
//!   `no-header`: it is shorter than a header. `no-slot`: it names a slot the end holds none of. Behind them
//!   a datagram is read by the rule of its kind: a request's length ahead of its form and of whether it is
//!   newer; a DATA datagram's exchange ahead of its place and its place ahead of its length; a receipt's
//!   exchange ahead of its length and its count; an ask's length ahead of its form, and its form ahead of
//!   the pinger that slot 0 serves. `no-exchange`: it is of no exchange the end has in flight. At the pinger
//!   that is a datagram of another word, sequence, object bytes or kind than its slot awaits, or on a slot
//!   that awaits nothing, and every datagram that an ask or a drain takes but the ask's first answer. At
//!   the responder it is a DATA datagram or a receipt of another exchange than its slot's, a DATA datagram
//!   of an exchange whose slot awaits none, a receipt of an
//!   exchange that is not held, an ask in its form of a pinger whose exchange slot 0 does not hold, as the
//!   turn reads the ask or behind the turn's receive, and a datagram of a kind the responder awaits none
//!   of. At either end it is a datagram of the awaited kind that arrives while its slot has still to send
//!   what that datagram answers. `another-length`: a request, an ask or a receipt of its slot's held
//!   exchange with a byte behind its header, and a datagram of the awaited kind, a DATA datagram of a place
//!   its run still awaits among them, at another length than its kind's and place's. `moved-nothing`: the
//!   rule of its kind takes it for nothing: a request, a header alone, of a sequence or an object no pinger
//!   sends, one no newer than its slot's last, and one of a pinger the slot has no entry for; a DATA
//!   datagram of an exchange whose slot awaits one, at a place counted already or past its run, at any
//!   length; a receipt
//!   of its slot's held exchange, a header alone, that raises no count; an ask, a header alone, out of its
//!   form, and one of the served pinger that the turn does not answer. A datagram that an end takes is no
//!   drop: a request that starts a run, a DATA
//!   datagram its run counts, a reply, an acknowledgment, a receipt that raises the count, an ask that is
//!   answered and the answer an ask takes. The counts are whole numbers of the end that stand before its
//!   first part, and a drop is one add, inside the turn that drops the datagram. A drop stays apart from a
//!   row `lost`: no row, no loss count and no line of the samples file reads a count, and an exchange that
//!   ends `lost` with no datagram received moves none.
//!
//! The samples file opens with one header line, which repeats the tape header's kind, seed and workload digest,
//! names the commit under `built_from` and states under `facts` each class's DATA datagrams and, as
//! `plan_sha256`, the SHA-256 of the plan file's bytes as the pinger read them, so a reader that holds the
//! workload tells a samples file made under its plan from one made under another. Behind it, as `tape_sha256`,
//! stands the SHA-256 of the tape file's bytes as the pinger read them, whole, before any section is cut: a
//! row carries its class and no key, so the plan's digest binds the sizes and the spans and the tape's binds
//! the keys, and a reader that builds the workload's tape tells a file made under a tape of other keys.
//! Between the datagrams and the plan's digest the `facts` state two patch sets of the native install, each
//! a constant of the binding crate's library that this executable was built with, read from no file at the
//! run: `install_patches`, the digest on the `Patches` line of the build record of the install the executable
//! linked, or `null` where that install gave none, and `commit_patches`, the digest of the patch set in the
//! commit the executable was built from. The tool `measure-raw-pair` refuses a file that lacks either member,
//! states `null` for the first or states two digests that differ: it prints no line of record from a writer
//! that linked an install of another patch set than its commit's. The two digests are those of the pinger's
//! executable alone: the responder, which serves every exchange, states no patch set, and nothing in this file
//! holds the responder's build to the pinger's.
//!
//! The parts `open`, `hit-1`, `hit`, `fill-1` and `fill` follow the header, each opened by
//! `{"part":NAME,"depth":D,"begin_us":N}` and closed by `{"part":NAME,"end_us":N}` around its rows
//! `[intended_us,start_us,end_us,op,class,outcome]`. `open` holds the tape's open section for `steady_s` in the
//! tape's order, a key of the population as a hit and a key above it as a fill. A rate part starts exchanges
//! toward its depth for `saturation_s`, the most it has in flight, hits over the saturation section's keys,
//! each a held exchange, and fills over the
//! load section's, and
//! holds its rows in the order they started, each intended at its start. It starts an exchange only on a turn
//! whose first clock read stands below `saturation_s` from its begin, a row's `start_us` being a later read of
//! that turn, and a part of hits on no turn on which a receipt still waits for the transport behind the
//! turn's batch, so receipts that wait lower what such a part has in flight on that turn. A part's `end_us`
//! is read behind the end of the last exchange in flight, a lost one included, so
//! a part starts toward its depth over its first `saturation_s` alone. A rate part's two lines each hold one
//! member more behind the part's stamp, `"counters":{"client":C,"owner":C}`: the snapshot ahead of the
//! part on its opening line and the one behind it on its closing line, each port's five counts as an array
//! in the port's order, or `null` for a port the snapshot holds none of. The order is that of the native
//! port's `ALLOWANCES`: `bw_in_allowance_exceeded`, `bw_out_allowance_exceeded`, `pps_allowance_exceeded`,
//! `conntrack_allowance_exceeded` and `linklocal_allowance_exceeded`, inbound and outbound as the named
//! port sees them. No count is written for a port
//! that gave none. The open part's lines hold no such member.
//!
//! One storage holds a part's rows: the rows of `saturation_s` at [`ROWS_PER_SECOND`] or the open part's rows,
//! whichever are more, and [`PART_ROWS`] rows at most, the most rows the tool `measure-raw-pair` reads of a
//! part, which are 512 MiB at the 16 bytes of a row. The pinger refuses, before it brings its port up and at the
//! open section's opening line, ahead of its rows, a tape whose open section holds more rows inside `steady_s`.
//! A rate part that fills the storage starts no further exchange and ends once its last exchange ended, and the
//! pinger refuses it by its name. Above a `saturation_s` of 111 seconds the [`PART_ROWS`] rows of a part, and not
//! the reserve of [`ROWS_PER_SECOND`], bound the rate a rate part can hold: [`PART_ROWS`] rows divided by
//! `saturation_s`. The samples file is flushed and synced behind its header line and behind each part, ahead of
//! the next part's begin, so no part is timed while the file's own bytes are written back.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::bind::private_state_dir;
use crate::native::{Dataplane, PacketMempool, stations};
use crate::net::REQUEST_AT;
use crate::net::datagram::{
    DatagramError, Datagrams, HEADER_LEN, Outgoing, Payload, PeerId, Received,
};
use crate::net::ena_hardware_tests::{
    BATCH, CLIENT_PORT, IgnoredTerm, OWNER_PORT, PoolRule, Unexpected, mappings, peer, served_under,
};
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::packet::{PacketLease, PacketPool};
use crate::net::serving::Serving;
use crate::storage::{Buffer, PoolKind};

/// The line the responder writes to standard error once its port answers.
const READY: &str = "observe: raw-wire responder ready";
/// The exchanges one end holds in flight at most, and the slots a request names: the workload form's greatest
/// `concurrency`, so the wire refuses no plan the form admits.
const SLOTS: u32 = 1024;
/// How long behind its send an exchange that is not complete is lost.
const LOST_US: u64 = 1_000_000;
/// How long the open part waits, with no exchange in flight, for the transport to take its due request.
const PATIENCE_US: u64 = 60_000_000;
/// The slots one turn's loss scan reads at most.
const SCAN: u32 = 16;
/// The DATA datagrams of one stripe of the transport: the response of a GET of the cache to a longer object
/// changes its source port from stripe to stripe, which a raw exchange on one port would not follow. An end
/// also counts the DATA datagrams of an exchange in the 64 bits of one word.
const STRIPE: u32 = 64;
/// DRAIN: the turns a drain makes at the most, as many as the DATA datagrams a responder holds queued for a
/// pinger where every slot holds an unheld hit of a whole stripe: `SLOTS * STRIPE`, 65,536. A turn that does
/// not end the drain took one datagram at the least, so a drain whose every turn brought a datagram took
/// 65,536 datagrams or more and is counted as one that ended at its bound, and every other drain ended at a
/// turn that brought none. A working value: it bounds a
/// drain against a sender that does not stop, and is no measured figure of a pair.
const DRAIN_TURNS: u32 = SLOTS * STRIPE;
/// The DATA datagrams of a held exchange the responder sends ahead of the count its pinger's receipts named,
/// at the most: as many as one call of the transport moves. The module's text states the bound it gives a
/// rate part's exchanges in flight.
const WINDOW: u32 = 8;
// The figures of that bound: a port's ring surely holds 448 datagrams, the 511 posted at its start less the
// 63 the driver can leave unposted between two refills. A held exchange puts `WINDOW` DATA datagrams on the
// way to the pinger at the most, which fit that count at 56 exchanges in flight and not at 57, and its
// request and the receipts of `WINDOW` DATA datagrams on the way to the responder, which fit it at 49 and
// not at 50.
const _: () = assert!(56 * WINDOW <= 448 && 448 < 57 * WINDOW);
const _: () = assert!(49 * (1 + WINDOW) <= 448 && 448 < 50 * (1 + WINDOW));
// The module's text states the window as the datagrams of one call of the transport, and a turn's part of
// the bound by that count.
const _: () = assert!(WINDOW as usize == BATCH);
/// The pingers a slot takes requests of in a responder's life: its exchange's and the others it keeps beside
/// it. The end keeps an answered bound for as many, the pingers that slot 0, which an ask stands under, can
/// serve.
const PINGERS: usize = 4;
/// The rows a rate part reserves for each second it runs, [`PART_ROWS`] at most: the figure the raw volume case
/// reserves a second for the volume's commands, and no measured bound of the pair's ports. A rate part that
/// fills the storage ends the run with that reason, so a pair whose ports carry more exchanges a second shows
/// it.
const ROWS_PER_SECOND: u64 = 300_000;
/// The rows one part holds at most: the most rows the tool `measure-raw-pair` reads of a part, so the pinger
/// writes no part its reader refuses for its length.
const PART_ROWS: u64 = 1 << 25;
/// The longest `steady_s` and `saturation_s` of a plan, the longest duration of the workload's form.
const DURATION_MAX_S: u64 = 86_400;
/// The classes a plan names at most.
const CLASSES: usize = 255;
/// What the samples file's second name adds to its final name. The file stands under the second name while the
/// pinger runs, and takes the final name once the pinger passed.
const PENDING: &str = ".pending";
/// INPUTS: the most bytes a plan's file holds, a working value above the longest text a plan's form writes,
/// fewer than 11,000 bytes for eight lines of which two hold 255 numbers of 20 digits.
const PLAN_BYTES: u64 = 16 << 10;
/// INPUTS: the most bytes of a tape's header line and of its three sections' opening lines together, each
/// with its line feed, at the widest form [`identity`] and [`opened`] read, here and in the raw volume case:
/// 166 for a header of a kind of 32 bytes and a seed of 20 digits, and 47, 75 and 53 for the openings of the
/// load, the open and the saturation section, each count and the open section's rate of 20 digits.
pub(crate) const TAPE_LINES_BYTES: u64 = 341;
/// INPUTS: the most bytes of a row of a tape's load, open and saturation sections, in that order and each
/// with its line feed, at the widest form [`request`] reads, here and in the raw volume case, of a row of a
/// class of the plan: an offset and a key of 20 digits and a class of three, of a plan's 255 classes at the
/// most.
pub(crate) const TAPE_ROW_BYTES: [u64; 3] = [41, 56, 40];
// A row's stamp is 16 bytes, the figure the module's text states the storage of a part by.
const _: () = assert!(size_of::<Stamp>() == 16);
// A pinger's sequence is a `u32` that rises by one for each row of a run's five parts.
const _: () = assert!(5 * PART_ROWS < u32::MAX as u64);
/// The longest payload of a DATA datagram.
const DATA_LEN: u32 = FRAGMENT_LEN;
/// Where a raw header holds its slot, its sequence and its object's bytes, each four bytes in little-endian
/// order, its kind, a DATA datagram's place among its object's DATA datagrams, counted from zero, or a
/// receipt's count, and its
/// pinger's word, eight bytes in little-endian order. The slot's low 16 bits also stand, in big-endian order, at
/// [`REQUEST_AT`], where the transport reads the wire slot it picks a datagram's source port by. Every other
/// byte is zero, but for the mark of an answer to an ask, which stands at the place, and the answer's counts,
/// which stand behind the last byte the transport reads: the transport reads a raw datagram as no DATA
/// fragment of the cache, so no stripe moves its port.
const SLOT_AT: usize = 16;
const SEQUENCE_AT: usize = 20;
const TOTAL_AT: usize = 24;
const KIND: usize = 28;
const PLACE: usize = 29;
const PINGER_AT: usize = 32;
/// The kinds of a raw datagram.
const HIT: u8 = 1;
const FILL: u8 = 2;
const REPLY: u8 = 3;
const DATA: u8 = 4;
const ACK: u8 = 5;
/// The request of a held exchange, a hit of a rate part, and the receipt its pinger sends for the exchange's
/// DATA datagrams: a header alone, which names at [`PLACE`] how many of them the pinger has counted.
const HELD: u8 = 6;
const RECEIPT: u8 = 7;
/// A pinger's ask for the responder's port's allowance counters and the responder's answer, each a header
/// alone under slot 0 with no object bytes. An ask names at [`SEQUENCE_AT`] which of its run's [`BOUNDS`]
/// bounds it is, counted from one, and holds zero at [`PLACE`]. An answer repeats the ask's bound and word,
/// holds 1 at [`PLACE`] where its port's read gave the counters and 0 where it gave none, and holds the
/// counts at [`COUNTS_AT`].
const ASK: u8 = 8;
const TOLD: u8 = 9;
/// The bounds of a run's four rate parts, at each of which the pinger asks once.
const BOUNDS: u32 = 8;
/// The allowance counters a port's read gives.
const COUNTERS: usize = 5;
/// Where an answer holds its port's allowance counters, eight bytes each in little-endian order, in the
/// port's order: behind every byte the transport reads of a header.
const COUNTS_AT: usize = 104;
// An answer's counts end inside its header.
const _: () = assert!(COUNTS_AT + 8 * COUNTERS <= HEADER_LEN);
/// The names of the plan's lines, in the plan's order.
const PLAN: [&str; 8] = [
    "object_bytes",
    "metadata_bytes",
    "population_objects",
    "volume_gib",
    "concurrency",
    "steady_s",
    "saturation_s",
    "raw_flush",
];

/// The figures of the plan the wire runs by: each class's object and metadata bytes, the population, the depth of
/// the rate parts and the parts' seconds. The plan is one line for each name of [`PLAN`], the name and its values
/// separated by single spaces. The `concurrency` is 1 to [`SLOTS`], and `steady_s` and `saturation_s` are 1 to
/// [`DURATION_MAX_S`] each, the workload form's ranges. `sha256` is the SHA-256 of the plan's text as the reader
/// was handed it, in 64 lowercase hexadecimal digits, which the samples header states.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    object_bytes: Vec<u64>,
    metadata_bytes: Vec<u64>,
    population_objects: u64,
    concurrency: u64,
    steady_s: u64,
    saturation_s: u64,
    sha256: String,
}

impl Plan {
    /// Reads a plan only where writing its figures again, as `measure-raw-pair plan` writes them, gives the text's
    /// bytes: each line ended by one line feed, each number without a sign or a leading zero. The reader holds
    /// `volume_gib` and `raw_flush` to that form and keeps neither.
    ///
    /// # Errors
    ///
    /// The first line that carries another name than its place's or a value of another form, a plan of another
    /// count of lines, a plan whose sizes name no class, more than 255 classes or another count of metadata
    /// sizes, a concurrency outside 1 to [`SLOTS`], a `steady_s` or a `saturation_s` outside 1 to
    /// [`DURATION_MAX_S`], and a text of other bytes than the plan's lines written again, as one with a carriage
    /// return, without its last line feed or with a number written `+2` or `02`. The reader takes of a text one
    /// line more than a plan's lines and of a line one value more than a plan's classes, so a text of more lines
    /// or values is refused with none of the further ones read or kept.
    fn read(text: &str) -> Result<Self, String> {
        let lines: Vec<&str> = text.lines().take(PLAN.len() + 1).collect();
        let value = |at: usize| {
            let line = lines.get(at).copied().unwrap_or("");
            let rest = line
                .strip_prefix(PLAN[at])
                .and_then(|rest| rest.strip_prefix(' '));
            rest.ok_or_else(|| {
                format!(
                    "line {} of the plan is not {} and its values",
                    at + 1,
                    PLAN[at]
                )
            })
        };
        let numbers = |at: usize| {
            let values = value(at)?.split(' ').take(CLASSES + 1);
            let parsed: Result<Vec<u64>, _> = values.map(str::parse).collect();
            parsed.map_err(|_| format!("the plan's {} holds a value that is no number", PLAN[at]))
        };
        let number = |at: usize| match numbers(at)?[..] {
            [value] => Ok(value),
            _ => Err(format!("the plan's {} is not one number", PLAN[at])),
        };
        let (object_bytes, metadata_bytes) = (numbers(0)?, numbers(1)?);
        let (population_objects, volume_gib) = (number(2)?, number(3)?);
        let plan = Self {
            object_bytes,
            metadata_bytes,
            population_objects,
            concurrency: number(4)?,
            steady_s: number(5)?,
            saturation_s: number(6)?,
            sha256: sha256(text),
        };
        let raw_flush = value(7)?;
        if !matches!(raw_flush, "true" | "false") {
            return Err("the plan's raw_flush is neither true nor false".to_owned());
        }
        let classes = plan.object_bytes.len();
        if lines.len() != PLAN.len()
            || !(1..=CLASSES).contains(&classes)
            || plan.metadata_bytes.len() != classes
        {
            return Err("the plan's lines or classes are outside its form".to_owned());
        }
        if !(1..=u64::from(SLOTS)).contains(&plan.concurrency) {
            return Err(format!("the plan's concurrency is outside 1 to {SLOTS}"));
        }
        for (name, seconds) in [
            ("steady_s", plan.steady_s),
            ("saturation_s", plan.saturation_s),
        ] {
            if !(1..=DURATION_MAX_S).contains(&seconds) {
                return Err(format!(
                    "the plan's {name} is outside 1 to {DURATION_MAX_S}"
                ));
            }
        }
        let spaced = |values: &[u64]| {
            let written: Vec<String> = values.iter().map(u64::to_string).collect();
            written.join(" ")
        };
        let figures = [
            spaced(&plan.object_bytes),
            spaced(&plan.metadata_bytes),
            plan.population_objects.to_string(),
            volume_gib.to_string(),
            plan.concurrency.to_string(),
            plan.steady_s.to_string(),
            plan.saturation_s.to_string(),
            raw_flush.to_owned(),
        ];
        let lines = PLAN.iter().zip(&figures);
        let written: String = lines
            .map(|(name, figure)| format!("{name} {figure}\n"))
            .collect();
        // The header's digest is of these bytes, and the tool's reader holds it to the plan it prints.
        if written != text {
            return Err(
                "the plan's bytes are not the lines measure-raw-pair plan writes for its figures"
                    .to_owned(),
            );
        }
        Ok(plan)
    }
}

/// One row of the tape: its offset in the open section, zero in the others, its key and its class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Request {
    offset_us: u64,
    key: u64,
    class: usize,
}

/// The rows of a tape the pinger runs. `members` is the header's text between `"form":1,` and its closing brace:
/// the kind, the seed and the workload's digest, which the samples header repeats byte for byte. `sha256` is the
/// SHA-256 of the tape's whole text as the reader was handed it, in 64 lowercase hexadecimal digits, which the
/// samples header states.
#[derive(Debug, PartialEq, Eq)]
struct Tape {
    members: String,
    load: Vec<Request>,
    open: Vec<Request>,
    saturation: Vec<Request>,
    sha256: String,
}

impl Tape {
    /// Reads the tape a plan runs: of its open section, the rows inside the plan's `steady_s`, at most
    /// [`PART_ROWS`] of them.
    ///
    /// # Errors
    ///
    /// As for [`read`](Self::read).
    fn of(text: &str, plan: &Plan) -> Result<Self, String> {
        let steady_us = plan.steady_s.saturating_mul(1_000_000);
        Self::read(text, steady_us, PART_ROWS as usize)
    }

    /// Reads a tape of form 1 and keeps, of its open section, the rows whose offset lies below `steady_us`. A line
    /// is read only where writing its values again, as the tape's writer writes them, gives the line's bytes, and
    /// each line ends with one line feed.
    ///
    /// # Errors
    ///
    /// A text that does not end with a line feed; a first line that is no header of form 1; a section that does
    /// not open in the tape's order with its count of rows and, for `open`, its positive rate; a saturation
    /// section of another count of rows than the load section's; an open section whose opening puts more than
    /// `rows_max` rows below `steady_us`, refused at that line, ahead of the section's rows; a section whose kept
    /// rows have no memory; a row that is missing or is not the row of its place, as [`request`] reads it; and a
    /// line behind the last section's rows.
    fn read(text: &str, steady_us: u64, rows_max: usize) -> Result<Self, String> {
        let ended = text.strip_suffix('\n');
        let ended = ended.ok_or("the tape does not end with a line feed")?;
        let mut lines = ended.split('\n');
        let members = lines.next().and_then(identity);
        let members = members.ok_or("line 1 of the tape is no header of form 1")?;
        let mut sections = [Vec::new(), Vec::new(), Vec::new()];
        let (mut population, mut written) = (0, String::new());
        for (name, rows) in ["load", "open", "saturation"]
            .into_iter()
            .zip(&mut sections)
        {
            let opening = lines.next().and_then(|line| opened(line, name));
            let (count, rate) =
                opening.ok_or_else(|| format!("the tape's section {name} does not open"))?;
            if name == "load" {
                population = count;
            } else if name == "saturation" && count != population {
                return Err(format!(
                    "the tape's section saturation holds {count} rows, and its load section {population}"
                ));
            }
            // The rows the section keeps: all of them outside `open`, and of `open` the rows whose offset,
            // `floor(index * 1,000,000 / rate)`, lies below `steady_us`: its first
            // `ceil(steady_us * rate / 1,000,000)` rows. The opening line fixes the count, so a section of more
            // rows than a part holds is refused here, with none of its rows read or stored.
            let inside = (u128::from(steady_us) * u128::from(rate)).div_ceil(1_000_000);
            let kept = match name {
                "open" => u128::from(count).min(inside),
                _ => u128::from(count),
            };
            if name == "open" && kept > rows_max as u128 {
                return Err(format!(
                    "the tape's open section holds more than {rows_max} rows inside steady_s"
                ));
            }
            let room = usize::try_from(kept).ok();
            let room = room.and_then(|kept| rows.try_reserve_exact(kept).ok());
            room.ok_or_else(|| {
                format!("no memory for the {kept} rows of the tape's section {name}")
            })?;
            for index in 0..count {
                let place = (name, index, rate, population);
                let row = lines
                    .next()
                    .and_then(|line| request(line, place, &mut written));
                let row = row.ok_or_else(|| {
                    format!("row {index} of the tape's section {name} does not read")
                })?;
                if u128::from(index) < kept {
                    rows.push(row);
                }
            }
        }
        if lines.next().is_some() {
            return Err("a line stands behind the tape's last section".to_owned());
        }
        let [load, open, saturation] = sections;
        Ok(Self {
            members: members.to_owned(),
            load,
            open,
            saturation,
            sha256: sha256(text),
        })
    }
}

/// The SHA-256 of `text`'s bytes, in 64 lowercase hexadecimal digits.
fn sha256(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether `text` is `digits` lowercase hexadecimal digits.
fn hexadecimal(text: &str, digits: usize) -> bool {
    let digit = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    text.len() == digits && text.bytes().all(digit)
}

/// Reads a tape's header of form 1, `{"form":1,"kind":K,"seed":S,"workload_sha256":H}`, and returns its text
/// between `"form":1,` and the closing brace: a kind of 1 to 32 lowercase letters, digits and hyphens, a seed and
/// a digest of 64 lowercase hexadecimal digits, each written as the tape's writer writes it and nothing beside
/// them. A kind or a digest out of that form is refused where it is read, so the members are written again, for
/// the comparison with the header's bytes, only from fields of the form's lengths.
fn identity(header: &str) -> Option<&str> {
    let members = header.strip_prefix("{\"form\":1,")?.strip_suffix('}')?;
    let rest = members.strip_prefix("\"kind\":\"")?;
    let (kind, rest) = rest.split_once("\",\"seed\":")?;
    let (seed, rest) = rest.split_once(",\"workload_sha256\":\"")?;
    let digest = rest.strip_suffix('"')?;
    let seed: u64 = seed.parse().ok()?;
    let named = |byte: u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
    let formed = (1..=32).contains(&kind.len()) && kind.bytes().all(named);
    if !formed || !hexadecimal(digest, 64) {
        return None;
    }
    let written = format!("\"kind\":\"{kind}\",\"seed\":{seed},\"workload_sha256\":\"{digest}\"");
    (written == members).then_some(members)
}

/// Reads the opening line of the tape's section `name`: its count of rows and its rate, which is zero outside
/// `open`. The line is `{"section":NAME,"rows":N}`, and `{"section":"open","rows":N,"rate":R}` with a positive
/// rate for `open`.
fn opened(line: &str, name: &str) -> Option<(u64, u64)> {
    let rest = line.strip_prefix("{\"section\":\"")?.strip_prefix(name)?;
    let rest = rest.strip_prefix("\",\"rows\":")?.strip_suffix('}')?;
    let (rows, rate) = match name {
        "open" => rest.split_once(",\"rate\":")?,
        _ => (rest, "0"),
    };
    let (rows, rate): (u64, u64) = (rows.parse().ok()?, rate.parse().ok()?);
    let written = match name {
        "open" => format!("{{\"section\":\"open\",\"rows\":{rows},\"rate\":{rate}}}"),
        _ => format!("{{\"section\":\"{name}\",\"rows\":{rows}}}"),
    };
    ((name == "open") == (rate > 0) && written == line).then_some((rows, rate))
}

/// Reads the tape row at `index` of the section `name`, whose open section states `rate` and whose load section
/// holds `population` rows: `[null,"fill",KEY,CLASS,1]` with the key `index` in `load`,
/// `[OFFSET,"get",KEY,CLASS,1]` with the offset `floor(index * 1,000,000 / rate)` in `open`, and
/// `[null,"get",KEY,CLASS,1]` with a key below `population` in `saturation`. `written` is the buffer the row is
/// written into again; a line of other bytes than that writing is no row.
fn request(
    line: &str,
    (name, index, rate, population): (&str, u64, u64, u64),
    written: &mut String,
) -> Option<Request> {
    let mut fields = line.strip_prefix('[')?.strip_suffix(']')?.split(',');
    let (_offset, _op, key, class) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    let (key, class): (u64, usize) = (key.parse().ok()?, class.parse().ok()?);
    let offset_us = match name {
        "open" => {
            let due = (u128::from(index) * 1_000_000).checked_div(u128::from(rate))?;
            u64::try_from(due).ok()?
        }
        _ => 0,
    };
    written.clear();
    let (keyed, rewritten) = match name {
        "load" => (
            key == index,
            write!(written, "[null,\"fill\",{key},{class},1]"),
        ),
        "open" => (
            true,
            write!(written, "[{offset_us},\"get\",{key},{class},1]"),
        ),
        _ => (
            key < population,
            write!(written, "[null,\"get\",{key},{class},1]"),
        ),
    };
    (keyed && rewritten.is_ok() && written == line).then_some(Request {
        offset_us,
        key,
        class,
    })
}

/// The DATA datagrams of an object of `total` bytes.
fn datagrams(total: u32) -> u32 {
    total.div_ceil(DATA_LEN)
}

/// Writes an exchange's kind, slot, sequence and object bytes into `header` and leaves its other bytes as they
/// stand: zero, but for the pinger's word of a pinger's header.
fn stamp(header: &mut [u8; HEADER_LEN], kind: u8, slot: u32, sequence: u32, total: u32) {
    header[SLOT_AT..SLOT_AT + 4].copy_from_slice(&slot.to_le_bytes());
    header[REQUEST_AT..REQUEST_AT + 2].copy_from_slice(&(slot as u16).to_be_bytes());
    header[SEQUENCE_AT..SEQUENCE_AT + 4].copy_from_slice(&sequence.to_le_bytes());
    header[TOTAL_AT..TOTAL_AT + 4].copy_from_slice(&total.to_le_bytes());
    header[KIND] = kind;
}

/// What a raw datagram's header states: its kind, slot, sequence and object bytes, a DATA datagram's place
/// among its object's DATA datagrams, a receipt's count or an answer's mark, and its pinger's word. An ask
/// and its answer state their bound where a request states its sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamped {
    kind: u8,
    slot: u32,
    sequence: u32,
    total: u32,
    place: u8,
    pinger: u64,
}

/// What the header of a raw datagram states, or `None` for one shorter than a header.
fn stamped(datagram: &[u8]) -> Option<Stamped> {
    let header = datagram.first_chunk::<HEADER_LEN>()?;
    let word = |at: usize| {
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    Some(Stamped {
        kind: header[KIND],
        slot: word(SLOT_AT),
        sequence: word(SEQUENCE_AT),
        total: word(TOTAL_AT),
        place: header[PLACE],
        pinger: u64::from(word(PINGER_AT)) | (u64::from(word(PINGER_AT + 4)) << 32),
    })
}

/// Writes what an answer holds of its port's read into `header`, which [`stamp`] wrote: 1 at [`PLACE`] and
/// the counts from [`COUNTS_AT`], eight bytes each in little-endian order, where the read gave `counts`, and
/// nothing where it gave none.
fn mark(header: &mut [u8; HEADER_LEN], counts: Counters) {
    let Some(counts) = counts else { return };
    header[PLACE] = 1;
    let (places, _) = header[COUNTS_AT..COUNTS_AT + 8 * COUNTERS].as_chunks_mut::<8>();
    for (place, count) in places.iter_mut().zip(counts) {
        *place = count.to_le_bytes();
    }
}

/// What `datagram` holds as the answer to the ask of `bound` under the pinger's `word`: the counts [`mark`]
/// wrote, or `Some(None)` where it says that the read gave none. `None` for every other datagram: one that
/// is no header alone, of another kind, word or bound, and one out of an answer's form, which stands under
/// slot 0 with no object bytes and a mark of 0 or 1.
fn told(datagram: &[u8], word: u64, bound: u32) -> Option<Counters> {
    let read = stamped(datagram).filter(|_| datagram.len() == HEADER_LEN)?;
    let formed = (read.kind, read.slot, read.total) == (TOLD, 0, 0) && read.place <= 1;
    if !formed || (read.pinger, read.sequence) != (word, bound) {
        return None;
    }
    let (places, _) = datagram[COUNTS_AT..COUNTS_AT + 8 * COUNTERS].as_chunks::<8>();
    let counts = || std::array::from_fn(|at| u64::from_le_bytes(places[at]));
    Some((read.place == 1).then(counts))
}

/// What one end holds for one slot: the header of the exchange the slot serves and the run of datagrams the end
/// still sends and awaits for it.
#[derive(Debug, Clone, Copy)]
struct Slot {
    header: [u8; HEADER_LEN],
    /// The pinger's word, the sequence and the object bytes of the slot's exchange: on the responder, of the
    /// request the slot took last.
    pinger: u64,
    sequence: u32,
    total: u32,
    /// On the responder, the word and the highest sequence of each other pinger the slot took a request of,
    /// three at the most: of each exchange that a request of another pinger replaced. An entry whose sequence
    /// is zero is free, a pinger's sequences being one and above. No entry is forgotten: a request of a
    /// pinger the slot does not know is dropped where none is free.
    past: [(u64, u32); PINGERS - 1],
    /// The datagrams of the slot's run the end has still to send, and the payload bytes they carry in all.
    out: u32,
    out_bytes: u32,
    /// Whether the slot stands in the sending order.
    queued: bool,
    /// The kind the end awaits for the slot, zero for none, and how many datagrams of it.
    awaits: u8,
    awaited: u32,
    /// The places of the awaited DATA datagrams that arrived, one bit each.
    seen: u64,
    /// Whether the slot's exchange is held: a hit of a rate part, of whose DATA datagrams the responder sends
    /// no more than [`WINDOW`] ahead of the count its pinger's receipts named.
    held: bool,
    /// On the responder, the greatest count a receipt of the slot's held exchange named: how many of the
    /// exchange's DATA datagrams its pinger had counted.
    heard: u32,
    /// The pinger's row of the slot's exchange.
    row: usize,
}

/// What an arrived datagram of the awaited kind is to its slot's awaited run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrival {
    /// None of the run: it counts for nothing, and is dropped for this reason.
    Stray(Dropped),
    /// One of the run, which awaits more.
    Counted,
    /// The run's last: the awaited run is whole.
    Whole,
}

/// Why an end drops a datagram it received, as the rule DROPS states the reasons, in the order the closing
/// line states their counts. A dropped datagram counts under one reason: that of the first test of its
/// end's reading that it fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dropped {
    /// The transport cut it.
    Cut,
    /// It came from another peer than the pair's.
    AnotherPeer,
    /// It is shorter than a header.
    NoHeader,
    /// It names a slot the end holds none of.
    NoSlot,
    /// It is of no exchange its end has in flight.
    NoExchange,
    /// It is of another length than its kind's and place's.
    AnotherLength,
    /// The rule of its kind takes it for nothing.
    MovedNothing,
}

/// The names of the reasons of [`Dropped`] on the closing line, in the reasons' order.
const REASONS: [&str; 7] = [
    "cut",
    "another-peer",
    "no-header",
    "no-slot",
    "no-exchange",
    "another-length",
    "moved-nothing",
];

/// What an end counts of the datagrams it dropped: one count for each reason of [`Dropped`], and the drains
/// of its pinger whose every turn of [`DRAIN_TURNS`] brought a datagram. The counts stand in the end before
/// its first part, a drop is
/// one add of a whole number, and no row, no loss count and no line of the samples file reads them.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Drops {
    by: [u64; REASONS.len()],
    bounded: u64,
}

impl Drops {
    /// Counts one dropped datagram under `reason`.
    fn count(&mut self, reason: Dropped) {
        self.by[reason as usize] += 1;
    }
}

/// The counts as the fourth closing line states them behind `observe: raw-wire drops`: each reason's name
/// and its count in the order of [`REASONS`], and `drain-bounded` with the drains that ended at their bound.
impl std::fmt::Display for Drops {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (name, count) in REASONS.iter().zip(self.by) {
            write!(f, "{name} {count} ")?;
        }
        write!(f, "drain-bounded {}", self.bounded)
    }
}

/// What a received datagram's header states, or the reason its end drops the datagram for ahead of every
/// slot's rule, the first of these that holds: the transport cut it, it came from another peer than the
/// pair's, it is shorter than a header, it names a slot at or above `slots`, the slots its end holds.
fn stated(datagram: &[u8], meta: &Received, slots: usize) -> Result<Stamped, Dropped> {
    if meta.truncated {
        return Err(Dropped::Cut);
    }
    if meta.peer != Some(PeerId(0)) {
        return Err(Dropped::AnotherPeer);
    }
    let read = stamped(datagram).ok_or(Dropped::NoHeader)?;
    match (read.slot as usize) < slots {
        true => Ok(read),
        false => Err(Dropped::NoSlot),
    }
}

/// A port's allowance counters as one read gave them, in the port's order, or `None` where the read gave
/// none.
type Counters = Option<[u64; COUNTERS]>;

/// Both ports' allowance counters at one bound of a rate part: the pinger's own port's and the responder's,
/// which is `None` as well where the answer of a closing bound did not arrive.
struct Snapshot {
    client: Counters,
    owner: Counters,
}

/// A snapshot as the member `counters` of a rate part's line: `{"client":C,"owner":C}`, each port's five
/// counts as an array or `null`.
impl std::fmt::Display for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (name, port) in [("{\"client\":", self.client), (",\"owner\":", self.owner)] {
            f.write_str(name)?;
            match port {
                Some(counts) => {
                    for (at, count) in counts.iter().enumerate() {
                        write!(f, "{}{count}", if at == 0 { '[' } else { ',' })?;
                    }
                    f.write_str("]")?;
                }
                None => f.write_str("null")?,
            }
        }
        f.write_str("}")
    }
}

impl Slot {
    /// Makes the slot await `awaited` datagrams of `kind`, none of them arrived.
    fn await_run(&mut self, kind: u8, awaited: u32) {
        (self.awaits, self.awaited, self.seen) = (kind, awaited, 0);
    }

    /// Counts one arrived datagram of the awaited kind, of `len` bytes, and returns what it is to the awaited
    /// run. A datagram counts at its own length alone: a reply and an acknowledgment at a header's, a DATA
    /// datagram at the header and its place's payload, [`DATA_LEN`] bytes or the object's rest. A DATA datagram
    /// counts once for its place: a second one of a place, and one of a place past the run's datagrams, counts
    /// for nothing. The awaited DATA datagrams are [`STRIPE`] at most, one bit of `seen` each. A slot that has
    /// still to send a datagram of its own run counts none: the awaited run answers that run, a fill's
    /// acknowledgment its DATA datagrams and a fill's DATA datagrams its reply, so a datagram ahead of the
    /// run's last send is none of the exchange. A queued receipt is no such run: it answers the DATA
    /// datagrams that arrived and none answers it, so a slot counts a DATA datagram while its receipt has
    /// still to leave. A datagram that counts for nothing is a stray one with the reason it is dropped for:
    /// no exchange in flight ahead of the run's last send, moved nothing for a place counted already or past
    /// the run, and another length.
    fn arrived(&mut self, place: u8, len: usize) -> Arrival {
        if self.out > 0 && self.header[KIND] != RECEIPT {
            return Arrival::Stray(Dropped::NoExchange);
        }
        let mut payload = 0;
        if self.awaits == DATA {
            let places = (self.awaited + self.seen.count_ones()).min(u64::BITS);
            if u32::from(place) >= places || self.seen & (1 << place) != 0 {
                return Arrival::Stray(Dropped::MovedNothing);
            }
            let before = u32::from(place) * DATA_LEN;
            payload = self.total.saturating_sub(before).min(DATA_LEN) as usize;
        }
        if len != HEADER_LEN + payload {
            return Arrival::Stray(Dropped::AnotherLength);
        }
        if self.awaits == DATA {
            self.seen |= 1 << place;
        }
        self.awaited -= 1;
        match self.awaited {
            0 => Arrival::Whole,
            _ => Arrival::Counted,
        }
    }

    /// The DATA datagrams of the slot's DATA run that the end has sent: the object's, less the ones the run
    /// has still to send.
    fn sent(&self) -> u32 {
        datagrams(self.total).saturating_sub(self.out)
    }

    /// The datagrams of the slot's run the end may hand the transport now: all the run has still to send, and
    /// of a held exchange's DATA datagrams as many as leave the sent ones no more than [`WINDOW`] ahead of the
    /// heard count. A pinger's held slot sends a receipt and no DATA datagram, so the window binds the
    /// responder's run alone.
    fn offers(&self) -> u32 {
        if !self.held || self.header[KIND] != DATA {
            return self.out;
        }
        self.out
            .min((self.heard + WINDOW).saturating_sub(self.sent()))
    }
}

/// One end of the raw wire: the transport, its receive pool, the buffer every DATA payload is a range of, its
/// slots with the order in which their runs leave, the headers of one batch of a queued run's datagrams, the
/// read of its port's allowance counters that it answers a pinger's ask by, the word and the highest
/// bound of each pinger it answered an ask of, and the counts of the datagrams it dropped. It answers the
/// pinger whose exchange slot 0 holds, and keeps
/// an entry for each pinger that slot can serve, [`PINGERS`]. An entry whose bound is zero is free, an
/// ask's bounds being one and above. No entry is forgotten.
struct End<'p, 'a, D> {
    link: D,
    pool: &'p PacketPool<'a>,
    source: Buffer<'a>,
    slots: Vec<Slot>,
    sending: VecDeque<u32>,
    heads: [[u8; HEADER_LEN]; BATCH],
    counters: fn(&D) -> Counters,
    answered: [(u64, u32); PINGERS],
    drops: Drops,
}

impl<'p, 'a, D: Datagrams<'a>> End<'p, 'a, D> {
    /// An end over `link` with [`SLOTS`] idle slots, whose headers a slot's first exchange stamps, and whose
    /// DATA payloads are ranges of `source`, which the end fills with a pattern. The end reads no port: it
    /// answers an ask with none until [`End::count_by`] gives it a read.
    ///
    /// # Panics
    ///
    /// When `source` is shorter than a DATA payload.
    fn new(link: D, pool: &'p PacketPool<'a>, mut source: Buffer<'a>) -> Self {
        for (at, byte) in source.bytes_mut().iter_mut().enumerate() {
            *byte = (at % 251) as u8;
        }
        assert!(
            source.source(0..DATA_LEN as usize).is_some(),
            "the source buffer holds a DATA payload"
        );
        let idle = Slot {
            header: [0; HEADER_LEN],
            pinger: 0,
            sequence: 0,
            total: 0,
            past: [(0, 0); PINGERS - 1],
            out: 0,
            out_bytes: 0,
            queued: false,
            awaits: 0,
            awaited: 0,
            seen: 0,
            held: false,
            heard: 0,
            row: 0,
        };
        Self {
            link,
            pool,
            source,
            slots: vec![idle; SLOTS as usize],
            sending: VecDeque::with_capacity(SLOTS as usize),
            heads: [[0; HEADER_LEN]; BATCH],
            counters: |_| None,
            answered: [(0, 0); PINGERS],
            drops: Drops::default(),
        }
    }

    /// The transport, the source buffer and the counts of the datagrams the end dropped, for the teardown
    /// and the closing lines behind the last turn.
    fn into_parts(self) -> (D, Buffer<'a>, Drops) {
        (self.link, self.source, self.drops)
    }

    /// Makes this end a pinger's: every slot's header holds `word`, which each of its requests then names its
    /// pinger by, and the end takes the datagrams answered under that word alone.
    fn name_pinger(&mut self, word: u64) {
        for slot in &mut self.slots {
            slot.pinger = word;
            slot.header[PINGER_AT..PINGER_AT + 8].copy_from_slice(&word.to_le_bytes());
        }
    }

    /// Makes this end a responder's on a port: it answers a pinger's ask with what `read` gives of its
    /// transport, the port's allowance counters or none.
    fn count_by(&mut self, read: fn(&D) -> Counters) {
        self.counters = read;
    }

    /// Answers `ask`, the ask a turn answers: reads the port's allowance counters and hands the transport
    /// one header under the ask's bound and word, which holds what [`mark`] writes of the read. The header is
    /// the end's first batch header, which the
    /// turn's batch writes anew behind it. An answer the transport does not take is dropped, and the
    /// transport's own turn follows: for want of room, and where the transport answers that its recovery is
    /// due. An answer whose post the device left uncertain counts as taken: the transport sets it aside and
    /// takes nothing of the turn's batch behind it, whose flush runs the transport's turn.
    ///
    /// # Panics
    ///
    /// When the transport fails the send.
    fn tell(&mut self, ask: Stamped) {
        let counts = (self.counters)(&self.link);
        let head = &mut self.heads[0];
        *head = [0; HEADER_LEN];
        stamp(head, TOLD, 0, ask.sequence, 0);
        head[PINGER_AT..PINGER_AT + 8].copy_from_slice(&ask.pinger.to_le_bytes());
        mark(head, counts);
        let told = Outgoing {
            peer: PeerId(0),
            header: &self.heads[0],
            payload: [Payload::EMPTY; 2],
        };
        match self.link.send(&[told]) {
            Ok(0) | Err(DatagramError::RecoveryDue) => self.link.reclaim(),
            Ok(_) => {}
            Err(error) => panic!("the transport failed a send: {error:?}"),
        }
    }

    /// Gives `slot` a run of `out` datagrams of `kind` that carry `out_bytes` payload bytes in all, behind the
    /// runs queued before it. A slot that still stands in the sending order keeps its place with the new run.
    fn queue(&mut self, slot: u32, kind: u8, out: u32, out_bytes: u32) {
        let run = &mut self.slots[slot as usize];
        run.header[KIND] = kind;
        (run.out, run.out_bytes) = (out, out_bytes);
        if !run.queued {
            run.queued = true;
            self.sending.push_back(slot);
        }
    }

    /// Hands the transport up to [`BATCH`] datagrams of the queued runs, in order, each under a batch header,
    /// and moves each run by what the transport took. A run offers what [`Slot::offers`] states: a held
    /// exchange's run at its window offers nothing and keeps its place in the order, and the batch goes on
    /// with the runs behind it. A DATA datagram's header names its place, the object's DATA datagrams less the
    /// ones its run has still to send, and the datagram carries the first bytes of the source, [`DATA_LEN`] of
    /// them or the run's rest. A receipt's header names the DATA datagrams its slot has counted. Returns
    /// whether the batch offered a datagram and the transport took every datagram it offered: `false` for a
    /// batch taken in part, for one of which the transport took none and for one that offered nothing. The
    /// count holds a datagram whose post the device left uncertain, the last one the transport took, so such
    /// a batch can read whole. A transport that answers that its recovery is due took none of the batch, and
    /// its own turn follows here, ahead of the end's next send.
    ///
    /// # Panics
    ///
    /// When the transport fails the send.
    fn flush(&mut self) -> bool {
        let mut lens = [0; BATCH];
        // The runs of the batch in the sending order, each as its slot and the datagrams it offers.
        let mut offered = [(0, 0); BATCH];
        let (mut count, mut runs) = (0, 0);
        for &slot in &self.sending {
            if count == BATCH {
                break;
            }
            let run = &self.slots[slot as usize];
            let offers = run.offers().min((BATCH - count) as u32);
            if offers == 0 {
                continue;
            }
            let first = match run.header[KIND] {
                DATA => run.sent(),
                RECEIPT => run.seen.count_ones(),
                _ => 0,
            };
            let mut bytes = run.out_bytes;
            for at in 0..offers {
                self.heads[count] = run.header;
                self.heads[count][PLACE] = (first + at) as u8;
                lens[count] = bytes.min(DATA_LEN);
                bytes -= lens[count];
                count += 1;
            }
            offered[runs] = (slot, offers);
            runs += 1;
        }
        if count == 0 {
            return false;
        }
        let header: &[u8] = &[];
        let mut batch = [Outgoing {
            peer: PeerId(0),
            header,
            payload: [Payload::EMPTY; 2],
        }; BATCH];
        for (at, datagram) in batch.iter_mut().enumerate().take(count) {
            datagram.header = &self.heads[at];
            let len = lens[at] as usize;
            if let Some(range) = self.source.source(0..len).filter(|_| len > 0) {
                datagram.payload[0] = Payload::Retained(range);
            }
        }
        let mut taken = match self.link.send(&batch[..count]) {
            Ok(taken) => taken,
            Err(DatagramError::RecoveryDue) => {
                self.link.reclaim();
                0
            }
            Err(error) => panic!("the transport failed a send: {error:?}"),
        };
        let whole = taken == count;
        let mut ended = 0;
        for &(slot, offers) in &offered[..runs] {
            let run = &mut self.slots[slot as usize];
            let moved = taken.min(offers as usize);
            run.out_bytes = run
                .out_bytes
                .saturating_sub((moved as u32).saturating_mul(DATA_LEN));
            run.out -= moved as u32;
            taken -= moved;
            if run.out == 0 {
                run.queued = false;
                ended += 1;
            }
        }
        // A run that left whole leaves the order: at its front, where every such run stands that no held run
        // at its window is ahead of, and behind such a run by one scan of the order.
        while ended > 0
            && (self.sending.front()).is_some_and(|slot| !self.slots[*slot as usize].queued)
        {
            self.sending.pop_front();
            ended -= 1;
        }
        if ended > 0 {
            let slots = &self.slots;
            self.sending.retain(|slot| slots[*slot as usize].queued);
        }
        whole
    }

    /// One turn of the responder: it receives a batch, queues the answer of each datagram and sends what the
    /// transport takes. A hit request is answered with the object's DATA datagrams, a held one's only as far
    /// ahead of the count its pinger's receipts named as [`WINDOW`] allows; a fill request with a reply,
    /// and with an acknowledgment once the slot has received every DATA datagram of the object under the
    /// request's word, sequence and object bytes, each place once. An answer leaves under a header the responder
    /// writes from the request's slot, sequence, object bytes and word, every other byte zero, so the wire slot
    /// the transport reads is the slot the responder serves. A request is dropped where it is no header alone,
    /// where its sequence is none a pinger sends, zero or above the rows of a run's five parts, where its
    /// object is empty or longer than [`STRIPE`] DATA datagrams, and where it is no newer than the last one its
    /// slot took: one of the same pinger under that sequence or an earlier one, a second copy and a request the
    /// path delivered late among them. A request of another pinger replaces the slot's exchange, and the slot
    /// keeps the replaced exchange's word and sequence, of three other pingers at the most: a request of a
    /// pinger it keeps so, under that sequence or an earlier one, is no newer either, so a second copy of a
    /// request starts no run again behind any number of other pingers' requests. The slot forgets no pinger it
    /// took a request of: a request of a pinger it does not know is dropped where no entry is free, with the
    /// slot as it was. A slot that took none takes any, a pinger's first sequence being one. A receipt raises
    /// the count of its slot's held exchange where it is a header alone under the exchange's word, sequence
    /// and object bytes and names more than the count heard and no more than the DATA datagrams the run sent,
    /// and moves nothing otherwise. An ask moves no run and no count. The end answers the asks of the pinger
    /// whose requests it serves and of no other: the pinger of the exchange that slot 0 holds, the slot an
    /// ask stands under and a run's first request takes. The turn answers one ask at the most, as
    /// [`End::tell`] answers it, behind its receive and ahead of its send of the queued runs, and keeps its
    /// bound under its pinger's word. It notes an ask that is a header alone under slot 0 with a bound of
    /// the run's [`BOUNDS`], no object bytes and no place, where slot 0 holds an exchange of the ask's
    /// pinger as the turn reads the ask. Behind the receive it answers, of the asks it noted, the highest
    /// bound of the pinger whose exchange slot 0 then holds, where that bound stands above the bound the
    /// end keeps under the pinger's word, a word it keeps
    /// none of taking a free entry. The end's table holds an entry for each pinger slot 0 can serve, so a
    /// served word finds its own or a free one; an ask that found none would get no read and no answer.
    /// Every other ask gets no read and no answer: one of a pinger whose exchange slot 0 does not hold as
    /// the turn reads the ask,
    /// ahead of that pinger's first request on the slot or behind another pinger's, one of a pinger whose
    /// exchange the slot holds no longer behind the receive, a lower bound of the answered pinger in the
    /// same receive, and
    /// one at or below
    /// the bound kept under its word. A
    /// datagram the transport cut, one of another peer than the pinger's and any other datagram is dropped.
    /// Each dropped datagram is counted on the end, under its reason as the rule DROPS states them; a noted
    /// ask that gets no answer is counted behind the receive.
    ///
    /// # Panics
    ///
    /// When the transport fails the receive or the send.
    fn answer(&mut self) {
        self.link.reclaim();
        let mut into: [Option<PacketLease<'_>>; BATCH] = [const { None }; BATCH];
        let mut meta = [Received::default(); BATCH];
        let got = self.link.receive(self.pool, &mut into, &mut meta);
        let got = got.unwrap_or_else(|error| panic!("the transport failed a receive: {error:?}"));
        let mut asked: [Option<Stamped>; BATCH] = [None; BATCH];
        // Whether the turn noted an ask: a turn that noted none counts none behind its receive.
        let mut asks = false;
        for ((lease, meta), noted) in into.iter_mut().zip(&meta).zip(&mut asked).take(got) {
            let Some(lease) = lease.take() else { continue };
            let len = lease.bytes().len();
            let read = match stated(lease.bytes(), meta, self.slots.len()) {
                Ok(read) => read,
                Err(reason) => {
                    self.drops.count(reason);
                    continue;
                }
            };
            let run = &mut self.slots[read.slot as usize];
            // Whether the datagram names the slot's exchange: its pinger's word, sequence and object bytes.
            let own =
                (run.pinger, run.sequence, run.total) == (read.pinger, read.sequence, read.total);
            // The reason the datagram is dropped for, or none where the turn took it.
            let dropped = match read.kind {
                HIT | HELD | FILL => 'request: {
                    let data = datagrams(read.total);
                    if len != HEADER_LEN {
                        break 'request Some(Dropped::AnotherLength);
                    }
                    let formed = (1..=5 * PART_ROWS).contains(&u64::from(read.sequence))
                        && (1..=STRIPE).contains(&data);
                    let stale = read.pinger == run.pinger && read.sequence <= run.sequence;
                    if !formed || stale {
                        break 'request Some(Dropped::MovedNothing);
                    }
                    if read.pinger != run.pinger {
                        // The slot's exchange goes where the request's pinger stood, or into a free entry,
                        // so no pinger the slot took a request of is forgotten. An idle slot's zero
                        // sequence leaves the entry free.
                        let known =
                            |(word, sequence): &(u64, u32)| *sequence > 0 && *word == read.pinger;
                        let free = || run.past.iter().position(|kept| kept.1 == 0);
                        let entry = match run.past.iter().position(known) {
                            Some(at) if read.sequence <= run.past[at].1 => None,
                            Some(at) => Some(at),
                            None => free(),
                        };
                        let Some(entry) = entry else {
                            break 'request Some(Dropped::MovedNothing);
                        };
                        run.past[entry] = (run.pinger, run.sequence);
                    }
                    run.header = [0; HEADER_LEN];
                    stamp(
                        &mut run.header,
                        read.kind,
                        read.slot,
                        read.sequence,
                        read.total,
                    );
                    run.header[PINGER_AT..PINGER_AT + 8]
                        .copy_from_slice(&read.pinger.to_le_bytes());
                    (run.pinger, run.sequence, run.total) =
                        (read.pinger, read.sequence, read.total);
                    (run.held, run.heard) = (read.kind == HELD, 0);
                    if read.kind != FILL {
                        run.await_run(0, 0);
                        self.queue(read.slot, DATA, data, read.total);
                    } else {
                        run.await_run(DATA, data);
                        self.queue(read.slot, REPLY, 1, 0);
                    }
                    None
                }
                DATA if own && run.awaits == DATA && run.awaited > 0 => {
                    match run.arrived(read.place, len) {
                        Arrival::Stray(reason) => Some(reason),
                        Arrival::Counted => None,
                        Arrival::Whole => {
                            run.awaits = 0;
                            self.queue(read.slot, ACK, 1, 0);
                            None
                        }
                    }
                }
                RECEIPT if own && run.held => {
                    // The count rises with each receipt that names more than the last, up to the DATA
                    // datagrams the run sent: a second copy, a receipt the path delivered behind a later one
                    // and a count of datagrams that never left move nothing.
                    let count = u32::from(read.place);
                    if len != HEADER_LEN {
                        Some(Dropped::AnotherLength)
                    } else if run.heard < count && count <= run.sent() {
                        run.heard = count;
                        None
                    } else {
                        Some(Dropped::MovedNothing)
                    }
                }
                ASK => {
                    let formed = (read.slot, read.total, read.place) == (0, 0, 0)
                        && (1..=BOUNDS).contains(&read.sequence);
                    // The end serves the pinger of slot 0's exchange: the turn notes an ask of that pinger
                    // as it reads the ask.
                    let serving = &self.slots[0];
                    if len != HEADER_LEN {
                        Some(Dropped::AnotherLength)
                    } else if !formed {
                        Some(Dropped::MovedNothing)
                    } else if serving.sequence > 0 && serving.pinger == read.pinger {
                        *noted = Some(read);
                        asks = true;
                        None
                    } else {
                        Some(Dropped::NoExchange)
                    }
                }
                _ => Some(Dropped::NoExchange),
            };
            if let Some(reason) = dropped {
                self.drops.count(reason);
            }
        }
        // Of the noted asks the turn answers the highest bound of the pinger whose exchange slot 0 holds
        // behind the receive, where it stands above the bound kept under that word, zero in a free entry.
        // Each other noted ask is dropped: one of a pinger the slot holds no longer as of no exchange in
        // flight, one of the served pinger as an ask that moved nothing.
        if asks {
            let served = self.slots[0].pinger;
            let noted = asked.iter().flatten().filter(|ask| ask.pinger == served);
            let mut unanswered = noted.clone().count() as u64;
            let unserved = asked.iter().flatten().count() as u64 - unanswered;
            self.drops.by[Dropped::NoExchange as usize] += unserved;
            if let Some(&ask) = noted.max_by_key(|ask| ask.sequence) {
                let known = |(word, bound): &(u64, u32)| *bound > 0 && *word == ask.pinger;
                let entry = self.answered.iter().position(known);
                let free = || self.answered.iter().position(|(_, bound)| *bound == 0);
                let entry = entry.or_else(free);
                if let Some(entry) = entry.filter(|at| ask.sequence > self.answered[*at].1) {
                    self.answered[entry] = (ask.pinger, ask.sequence);
                    self.tell(ask);
                    unanswered -= 1;
                }
            }
            self.drops.by[Dropped::MovedNothing as usize] += unanswered;
        }
        self.flush();
    }
}

/// One row's stamps, while its exchange is in flight and once it ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Stamp {
    start_us: u64,
    /// The microseconds from `start_us` to the row's end, set at its last datagram or when it is found lost.
    span_us: u32,
    class: u8,
    fill: bool,
    lost: bool,
}

/// The pinger above its end: the free slots, the exchanges in flight and the storage of one part's rows.
struct Pinger<'e, 'p, 'a, D> {
    end: &'e mut End<'p, 'a, D>,
    /// Each class's object bytes, body and metadata.
    totals: Vec<u32>,
    /// The free slots, the lowest on top.
    free: BinaryHeap<Reverse<u32>>,
    /// One above the highest slot the part has taken, and the next slot below it the loss scan reads.
    used: u32,
    scan: u32,
    rows: Vec<Stamp>,
    /// The rows a part holds at most: the touched rows of the reserved storage, [`PART_ROWS`] at most.
    room: usize,
    /// The sequence of the last exchange: the count of the run's exchanges so far.
    sequence: u32,
    /// The exchanges in flight.
    live: usize,
    /// Whether a row of the part ended at a clock read its stamp does not hold: more than `u32::MAX`
    /// microseconds behind its send, or below its send.
    outlasted: bool,
    /// Whether the part holds its hits: a rate part, whose hits are requested as held exchanges.
    held: bool,
    /// The bounds of rate parts the pinger has asked the responder at: the bound its last ask names.
    asked: u32,
}

impl<'e, 'p, 'a, D: Datagrams<'a>> Pinger<'e, 'p, 'a, D> {
    /// A pinger over `end` with every slot free, which keeps a part's rows in the storage of `rows`: as many
    /// rows as `rows` holds, each touched, whatever more its allocation has room for.
    fn new(end: &'e mut End<'p, 'a, D>, totals: Vec<u32>, mut rows: Vec<Stamp>) -> Self {
        let room = room(rows.len());
        rows.clear();
        Self {
            end,
            totals,
            free: (0..SLOTS).map(Reverse).collect(),
            used: 0,
            scan: 0,
            room,
            rows,
            sequence: 0,
            live: 0,
            outlasted: false,
            held: false,
            asked: 0,
        }
    }

    /// Sends the request of one exchange from the lowest free slot and opens its row, or returns `false` with
    /// no row opened and no sequence, slot or row taken while no slot is free, the transport takes no datagram
    /// or the rows' storage is full. A hit of a part that holds its hits is requested as a held exchange. A
    /// request whose post the device left uncertain counts as taken: its row opens, and the exchange ends as
    /// lost where the device did not send it. The clock is read at the send. SPAN: where that read or a read
    /// before it fell, the call returns `false` the same way, with no request offered, so the pinger starts
    /// no exchange from the read that fell on. A request the transport did not
    /// take is followed by the transport's own turn: for want of room, and where the transport answers that
    /// its recovery is due, behind such a post of the same turn, so no send stands between that post and the
    /// turn that settles it.
    ///
    /// # Panics
    ///
    /// When the transport fails the send.
    fn start(&mut self, fill: bool, class: usize, clock: &impl Clock) -> bool {
        let room = self.rows.len() < self.room;
        let Some(&Reverse(slot)) = self.free.peek().filter(|_| room) else {
            return false;
        };
        let (total, sequence) = (self.totals[class], self.sequence + 1);
        let kind = match (fill, self.held) {
            (true, _) => FILL,
            (false, true) => HELD,
            (false, false) => HIT,
        };
        let run = &mut self.end.slots[slot as usize];
        stamp(&mut run.header, kind, slot, sequence, total);
        let request = Outgoing {
            peer: PeerId(0),
            header: &run.header,
            payload: [Payload::EMPTY; 2],
        };
        let start_us = clock.read();
        if clock.fell() {
            return false;
        }
        match self.end.link.send(&[request]) {
            Ok(0) | Err(DatagramError::RecoveryDue) => {
                self.end.link.reclaim();
                return false;
            }
            Ok(_) => {}
            Err(error) => panic!("the transport failed a send: {error:?}"),
        }
        let run = &mut self.end.slots[slot as usize];
        (run.sequence, run.total, run.row, run.out) = (sequence, total, self.rows.len(), 0);
        run.held = kind == HELD;
        match fill {
            true => run.await_run(REPLY, 1),
            false => run.await_run(DATA, datagrams(total)),
        }
        self.sequence = sequence;
        self.free.pop();
        self.used = self.used.max(slot + 1);
        self.rows.push(Stamp {
            start_us,
            span_us: 0,
            class: class as u8,
            fill,
            lost: false,
        });
        self.live += 1;
        true
    }

    /// Ends the exchange of `slot` at `end_us`, lost or complete, takes what is left of its run out of the
    /// sending order and frees the slot. A stamp holds a span from its row's send on, of `u32::MAX` microseconds
    /// at the most: a row that ends further behind its send, or at a clock read below its send, which a clock
    /// that only rises does not give, is marked on the pinger, and [`run`] refuses its part, so no row is
    /// written with another end than the clock read that ended it.
    fn close(&mut self, slot: u32, end_us: u64, lost: bool) {
        let run = &mut self.end.slots[slot as usize];
        run.await_run(0, 0);
        run.out = 0;
        if std::mem::take(&mut run.queued) {
            self.end.sending.retain(|queued| *queued != slot);
        }
        let row = &mut self.rows[run.row];
        let span_us = end_us.checked_sub(row.start_us);
        let span_us = span_us.and_then(|span_us| u32::try_from(span_us).ok());
        self.outlasted |= span_us.is_none();
        row.span_us = span_us.unwrap_or(u32::MAX);
        row.lost = lost;
        self.free.push(Reverse(slot));
        self.live -= 1;
    }

    /// Ends as lost each exchange whose queued datagrams the next batch would offer, a fill's DATA datagrams
    /// or a held hit's receipt, and whose send stands [`LOST_US`] or more behind `now_us`, then hands the
    /// transport the batch of the runs that are left, so no datagram of an exchange that can no longer count
    /// takes a place of a batch. Returns what [`End::flush`] returns of that batch.
    ///
    /// # Panics
    ///
    /// When the transport fails the send.
    fn flush(&mut self, now_us: u64) -> bool {
        let (mut at, mut offered) = (0, 0);
        while offered < BATCH as u32 {
            let Some(&slot) = self.end.sending.get(at) else {
                break;
            };
            let run = &self.end.slots[slot as usize];
            if now_us.saturating_sub(self.rows[run.row].start_us) >= LOST_US {
                self.close(slot, now_us, true);
            } else {
                offered += run.offers();
                at += 1;
            }
        }
        self.end.flush()
    }

    /// Ends as lost each exchange, of up to [`SCAN`] slots read in turn over the taken slots, that is in flight
    /// [`LOST_US`] behind its send at `now_us`.
    fn expire(&mut self, now_us: u64) {
        for _ in 0..SCAN.min(self.used) {
            let slot = self.scan;
            self.scan = (slot + 1) % self.used;
            let run = &self.end.slots[slot as usize];
            if run.awaits != 0 && now_us.saturating_sub(self.rows[run.row].start_us) >= LOST_US {
                self.close(slot, now_us, true);
            }
        }
    }

    /// Receives one batch. The clock is read behind a receive that returned a datagram, and that reading ends
    /// each exchange whose last datagram the batch held: the last DATA datagram of a hit, each place counted
    /// once, and the acknowledgment of a fill. A fill's reply queues the object's DATA datagrams, and a DATA
    /// datagram that a held hit counts and that is not its last queues the hit's receipt, which leaves in
    /// its place of the sending order. Where the
    /// reading stands [`LOST_US`] or more behind the exchange's send, the exchange is lost at that reading,
    /// at its last datagram or at a fill's reply, which then queues nothing. A datagram of no exchange in flight
    /// is dropped, and so is one the transport cut, one of another peer than the responder's, one of another
    /// pinger's word or of other object bytes than its exchange's, and one of another length than its kind's
    /// and place's, each counted on the end under its reason as the rule DROPS states them. SPAN: a receive
    /// whose own clock read fell ends no exchange as complete and queues nothing: it ends each exchange in
    /// flight as lost, as [`lose`](Self::lose) does, and drops each datagram of its batch. [`stated`] judges
    /// each one first: a datagram the transport cut, one of another peer, one shorter than a header and one
    /// of a slot the end holds none of is counted under its own reason, in the order of the rule DROPS, and a
    /// datagram that passes those four tests is counted as one of no exchange in flight.
    ///
    /// # Panics
    ///
    /// When the transport fails the receive.
    fn receive(&mut self, clock: &impl Clock) {
        self.end.link.reclaim();
        let mut into: [Option<PacketLease<'_>>; BATCH] = [const { None }; BATCH];
        let mut meta = [Received::default(); BATCH];
        let got = self.end.link.receive(self.end.pool, &mut into, &mut meta);
        let got = got.unwrap_or_else(|error| panic!("the transport failed a receive: {error:?}"));
        if got == 0 {
            return;
        }
        let end_us = clock.read();
        // SPAN: a batch whose own read fell completes no exchange: each exchange in flight ends as lost
        // ahead of the batch's datagrams. A datagram that passes the four tests of `stated` then is of no
        // exchange in flight and is counted so; one that fails a test is counted under that test's reason.
        if clock.fell() {
            self.lose(end_us);
        }
        for (lease, meta) in into.iter_mut().zip(&meta).take(got) {
            let Some(lease) = lease.take() else { continue };
            let read = match stated(lease.bytes(), meta, self.end.slots.len()) {
                Ok(read) => read,
                Err(reason) => {
                    self.end.drops.count(reason);
                    continue;
                }
            };
            let run = &mut self.end.slots[read.slot as usize];
            let stood = (run.pinger, run.sequence, run.total, run.awaits);
            let named = (read.pinger, read.sequence, read.total, read.kind);
            if stood != named || run.awaited == 0 {
                self.end.drops.count(Dropped::NoExchange);
                continue;
            }
            match run.arrived(read.place, lease.bytes().len()) {
                Arrival::Stray(reason) => {
                    self.end.drops.count(reason);
                    continue;
                }
                // A held exchange owes a receipt for a DATA datagram it counted and that is not its last:
                // one receipt for all that its slot has counted when the receipt leaves.
                Arrival::Counted => {
                    if run.held {
                        self.end.queue(read.slot, RECEIPT, 1, 0);
                    }
                    continue;
                }
                Arrival::Whole => {}
            }
            let late = end_us.saturating_sub(self.rows[run.row].start_us) >= LOST_US;
            if read.kind == REPLY && !late {
                run.await_run(ACK, 1);
                let total = self.totals[usize::from(self.rows[run.row].class)];
                self.end.queue(read.slot, DATA, datagrams(total), total);
            } else {
                self.close(read.slot, end_us, late);
            }
        }
    }

    /// Asks the responder for its port's allowance counters at the next bound of a rate part, as the rule
    /// COUNTERS states the exchange, and returns what its answer holds, as [`told`] reads it: the port's
    /// counts, or `Some(None)` where the answer says that the port's read gave none. Returns `None` where no
    /// answer arrived inside the ask's second, which shows nothing of the responder's read.
    /// The second runs from the clock read that follows the ask's first offer and is tested at each turn's
    /// clock read, [`LOST_US`] behind it; an answer that the receive of a turn inside the second returns is
    /// taken, so an answer can be taken up to one turn behind the second. The ask leaves the end's first
    /// batch header, which no queued run uses at a bound, and the transport is offered it on each turn until
    /// it takes it. The transport's own turn follows each offer, ahead of the clock read that can end the
    /// ask, so no send stands between a post the device left uncertain and the turn that settles it, the
    /// next ask's and the next part's first request among them. No exchange is in flight at a bound, so
    /// every datagram that [`told`] takes for no answer to this ask is dropped, counted under the reason
    /// [`stated`] gives it or as one of no exchange in flight. The ask reads the batch that holds its answer
    /// to the batch's end, so each datagram behind the answer is counted as well, a second copy of the
    /// answer among them. SPAN: an ask ends with no answer at the first turn whose clock read finds that a
    /// read fell, ahead of that turn's receive: its second is not counted by reads that stand still, and the
    /// run ends at that fall.
    ///
    /// # Panics
    ///
    /// When the transport fails the send or the receive.
    fn ask(&mut self, clock: &impl Clock) -> Option<Counters> {
        self.asked += 1;
        let word = self.end.slots[0].pinger;
        let head = &mut self.end.heads[0];
        *head = [0; HEADER_LEN];
        stamp(head, ASK, 0, self.asked, 0);
        head[PINGER_AT..PINGER_AT + 8].copy_from_slice(&word.to_le_bytes());
        let (mut sent, mut asked_us) = (false, None);
        loop {
            if !sent {
                let ask = Outgoing {
                    peer: PeerId(0),
                    header: &self.end.heads[0],
                    payload: [Payload::EMPTY; 2],
                };
                let taken = self.end.link.send(&[ask]);
                sent = taken
                    .unwrap_or_else(|error| panic!("the transport failed a send: {error:?}"))
                    == 1;
            }
            self.end.link.reclaim();
            let now_us = clock.read();
            let late = now_us.saturating_sub(*asked_us.get_or_insert(now_us)) >= LOST_US;
            if late || clock.fell() {
                return None;
            }
            let mut into: [Option<PacketLease<'_>>; BATCH] = [const { None }; BATCH];
            let mut meta = [Received::default(); BATCH];
            let got = self.end.link.receive(self.end.pool, &mut into, &mut meta);
            let got =
                got.unwrap_or_else(|error| panic!("the transport failed a receive: {error:?}"));
            let mut answer = None;
            for (lease, meta) in into.iter_mut().zip(&meta).take(got) {
                let Some(lease) = lease.take() else { continue };
                let read = stated(lease.bytes(), meta, self.end.slots.len());
                let counts = told(lease.bytes(), word, self.asked).filter(|_| read.is_ok());
                match (counts, answer) {
                    (Some(counts), None) => answer = Some(counts),
                    _ => {
                        let reason = read.err().unwrap_or(Dropped::NoExchange);
                        self.end.drops.count(reason);
                    }
                }
            }
            if answer.is_some() {
                return answer;
            }
        }
    }

    /// DRAIN: takes and drops what the responder still sends of the part that ended, each datagram counted
    /// under the reason [`stated`] gives it or as one of no exchange in flight, until a turn brings none. A
    /// turn is the transport's own turn and one receive. The drain sends nothing and reads no clock and no
    /// port. It ends at [`DRAIN_TURNS`] turns that each brought a datagram, and counts such an end on the
    /// end's drops.
    ///
    /// # Panics
    ///
    /// When the transport fails the receive.
    fn drain(&mut self) {
        for _ in 0..DRAIN_TURNS {
            self.end.link.reclaim();
            let mut into: [Option<PacketLease<'_>>; BATCH] = [const { None }; BATCH];
            let mut meta = [Received::default(); BATCH];
            let got = self.end.link.receive(self.end.pool, &mut into, &mut meta);
            let got =
                got.unwrap_or_else(|error| panic!("the transport failed a receive: {error:?}"));
            if got == 0 {
                return;
            }
            for (lease, meta) in into.iter_mut().zip(&meta).take(got) {
                let Some(lease) = lease.take() else { continue };
                let read = stated(lease.bytes(), meta, self.end.slots.len());
                let reason = read.err().unwrap_or(Dropped::NoExchange);
                self.end.drops.count(reason);
            }
        }
        self.end.drops.bounded += 1;
    }

    /// SPAN: ends each exchange in flight as lost at `now_us`, the run's value of the clock read that fell
    /// or of a read behind it, which takes what is left of its run out of the sending order and frees its
    /// slot, so the pinger sends no further datagram of the part. A loss cannot be judged [`LOST_US`] behind
    /// a send by reads that stand still.
    fn lose(&mut self, now_us: u64) {
        for slot in 0..self.used {
            if self.end.slots[slot as usize].awaits != 0 {
                self.close(slot, now_us, true);
            }
        }
    }

    /// SPAN: the one end of a part in which a clock read fell, whichever read it was: the part's begin read,
    /// a turn's, a start's, a receive's or the part's own end read, `now_us`. Each exchange still in flight
    /// ends as lost at that end read, as [`lose`](Self::lose) ends it, and the pinger then drains what the
    /// responder still sends, as the rule DRAIN states: by [`DRAIN_TURNS`] turns at the most and by no
    /// clock. The end keeps its transport, its pool and its buffers through it.
    ///
    /// # Panics
    ///
    /// When the transport fails the receive.
    fn abandon(&mut self, now_us: u64) {
        self.lose(now_us);
        self.drain();
    }

    /// Runs the open part: row `i` of `rows` is sent at the first turn at or behind its intended send, the part's
    /// begin plus its offset, on which a slot and the transport take it, a key below `population` as a hit and
    /// any other as a fill. Returns the part's begin and end, with the rows in `self.rows` in the tape's order.
    /// SPAN: a part in which a clock read fell does no further work of an exchange: it starts none, sends no
    /// queued datagram and ends none as complete. It leaves its loop at the turn's read that finds the
    /// fall, and behind a start whose own read fell ahead of that turn's send of queued datagrams and of its
    /// receive. Behind a begin read or a receive's read that fell, a part with rows still to send makes the
    /// read at the head of its next turn, which finds the fall: a part whose begin read fell starts no
    /// exchange. The part ends once, behind its end read, as [`abandon`](Self::abandon) ends it, with the
    /// rows still to come unsent. The run ends at that fall.
    ///
    /// # Errors
    ///
    /// [`PATIENCE_US`] of turns on which no exchange was in flight and the due request was not taken. A request
    /// that waits for a slot, with every slot's exchange in flight, and a row that is not yet due do not count.
    fn open(
        &mut self,
        population: u64,
        rows: &[Request],
        clock: &impl Clock,
    ) -> Result<(u64, u64), String> {
        self.rows.clear();
        (self.used, self.scan, self.outlasted) = (0, 0, false);
        self.held = false;
        let begin_us = clock.read();
        let mut next = 0;
        let mut idle_since = None;
        while next < rows.len() || self.live > 0 {
            let now_us = clock.read();
            if clock.fell() {
                break;
            }
            self.expire(now_us);
            let mut due = false;
            while next < rows.len() && begin_us + rows[next].offset_us <= now_us {
                due = !self.start(rows[next].key >= population, rows[next].class, clock);
                if due {
                    break;
                }
                next += 1;
            }
            if clock.fell() {
                break;
            }
            if due && self.live == 0 {
                let since_us = *idle_since.get_or_insert(now_us);
                if now_us - since_us >= PATIENCE_US {
                    return Err(format!(
                        "the open part's row {next} was not taken for {} seconds with no exchange in flight",
                        PATIENCE_US / 1_000_000
                    ));
                }
            } else {
                idle_since = None;
            }
            self.flush(now_us);
            self.receive(clock);
        }
        let end_us = clock.read();
        if clock.fell() {
            self.abandon(end_us);
        }
        Ok((begin_us, end_us))
    }

    /// Runs a rate part: for `duration_us` it starts exchanges toward `depth`, the most it has in flight, each
    /// started as one before it ends,
    /// over the keys of `section` in order and from its first key again behind its last, a hit as a held
    /// exchange. A held hit moves only behind its receipt, so a part of hits hands the transport its queued
    /// receipts ahead of the turn's requests and starts no exchange while one of them still waits, which
    /// lowers what it has in flight on that turn: no request
    /// takes the place of the transport a receipt needs, and none follows a batch the transport took in part.
    /// Where a slot is free and receipts still wait behind a batch the transport took whole, the turn ends
    /// there with no receive, which would queue further receipts beside them: the next turn hands the next
    /// batch on, and the part starts toward its depth on the first turn on which none waits.
    /// Returns the part's
    /// begin and end, with the rows in `self.rows` in the order they started. A part that fills the rows' storage
    /// starts no further exchange and returns once its last exchange ended, with the storage full. SPAN: a
    /// part in which a clock read fell does no further work of an exchange, whatever is left of its time:
    /// it starts none, sends no queued datagram and ends none as complete. Behind a begin read or a
    /// receive's read that fell it still makes the read at the head of its next turn, which finds the fall:
    /// a part whose begin read fell starts no exchange. It ends once, as the open part does and as
    /// [`abandon`](Self::abandon) ends it, and the run ends at that fall.
    fn closed(
        &mut self,
        section: &[Request],
        fill: bool,
        depth: usize,
        duration_us: u64,
        clock: &impl Clock,
    ) -> (u64, u64) {
        self.rows.clear();
        (self.used, self.scan, self.outlasted) = (0, 0, false);
        self.held = true;
        let begin_us = clock.read();
        loop {
            let now_us = clock.read();
            if clock.fell() {
                break;
            }
            self.expire(now_us);
            let full = self.rows.len() >= self.room;
            let running = now_us - begin_us < duration_us && !full;
            if !running && self.live == 0 {
                break;
            }
            if !fill {
                let whole = self.flush(now_us);
                // Receipts that wait behind a whole batch, beside a free slot, leave ahead of a receive.
                if running && self.live < depth && whole && !self.end.sending.is_empty() {
                    self.end.link.reclaim();
                    continue;
                }
            }
            let clear = fill || self.end.sending.is_empty();
            while running && clear && self.live < depth {
                let class = section[self.rows.len() % section.len()].class;
                if !self.start(fill, class, clock) {
                    break;
                }
            }
            if clock.fell() {
                break;
            }
            if fill {
                self.flush(now_us);
            }
            self.receive(clock);
        }
        let end_us = clock.read();
        if clock.fell() {
            self.abandon(end_us);
        }
        (begin_us, end_us)
    }
}

/// What a part's lines hold beside its rows' stamps.
enum Beside<'t> {
    /// The open part: the rows of the tape's open section, whose offsets intend the part's rows.
    Open(&'t [Request]),
    /// A rate part: the snapshots of both ports' allowance counters ahead of the part and behind it.
    Rate([Snapshot; 2]),
}

/// Writes one part: its opening line, one row for each stamp and its closing line, and flushes `out` behind them.
/// A row of the open part is intended at the part's begin plus its tape row's offset, a row of a rate part at its
/// start. A rate part's opening line holds, as `counters` behind its begin, the snapshot ahead of the part, and
/// its closing line, behind its end, the snapshot behind it.
fn part(
    out: &mut impl Write,
    (name, depth): (&str, u64),
    (begin_us, end_us): (u64, u64),
    rows: &[Stamp],
    beside: &Beside<'_>,
) -> std::io::Result<()> {
    write!(
        out,
        "{{\"part\":\"{name}\",\"depth\":{depth},\"begin_us\":{begin_us}"
    )?;
    match beside {
        Beside::Open(_) => writeln!(out, "}}")?,
        Beside::Rate([ahead, _]) => writeln!(out, ",\"counters\":{ahead}}}")?,
    }
    for (at, row) in rows.iter().enumerate() {
        let intended_us = match beside {
            Beside::Open(open) => begin_us + open[at].offset_us,
            Beside::Rate(_) => row.start_us,
        };
        let (start_us, ended_us) = (row.start_us, row.start_us + u64::from(row.span_us));
        let op = if row.fill { "fill" } else { "hit" };
        let outcome = if row.lost { "lost" } else { "ok" };
        let class = row.class;
        writeln!(
            out,
            "[{intended_us},{start_us},{ended_us},\"{op}\",{class},\"{outcome}\"]"
        )?;
    }
    write!(out, "{{\"part\":\"{name}\",\"end_us\":{end_us}")?;
    match beside {
        Beside::Open(_) => writeln!(out, "}}")?,
        Beside::Rate([_, behind]) => writeln!(out, ",\"counters\":{behind}}}")?,
    }
    out.flush()
}

/// Each class's object bytes, body and metadata, of a plan the tape's rows fit.
///
/// # Errors
///
/// A class whose object is empty, above `u32` bytes or longer than [`STRIPE`] DATA datagrams, and a tape with an
/// empty section or a row of no class of the plan.
fn totals(plan: &Plan, tape: &Tape) -> Result<Vec<u32>, String> {
    let sizes = plan.object_bytes.iter().zip(&plan.metadata_bytes);
    let totals = sizes
        .map(|(body, metadata)| {
            let total = body.checked_add(*metadata)?;
            u32::try_from(total).ok().filter(|total| *total > 0)
        })
        .collect::<Option<Vec<u32>>>()
        .ok_or("a class's object is empty or above u32 bytes")?;
    if totals.iter().any(|total| datagrams(*total) > STRIPE) {
        return Err(format!(
            "a class's object takes more than the {STRIPE} DATA datagrams of one stripe"
        ));
    }
    let rows = tape.load.iter().chain(&tape.open).chain(&tape.saturation);
    if tape.load.is_empty()
        || tape.open.is_empty()
        || tape.saturation.is_empty()
        || rows.clone().any(|row| row.class >= totals.len())
    {
        return Err("the tape holds an empty section or a row of no class of the plan".to_owned());
    }
    Ok(totals)
}

/// The rows a part holds at most in a storage of `rows` touched rows: the storage's own, [`PART_ROWS`] at most.
fn room(rows: usize) -> usize {
    rows.min(PART_ROWS as usize)
}

/// The rows of the storage for a plan of `saturation_s` and a tape that holds `open` rows inside `steady_s`:
/// the rows of `saturation_s` at [`ROWS_PER_SECOND`], [`PART_ROWS`] at most, or the open part's rows, whichever
/// are more.
///
/// # Errors
///
/// An open part of more than [`PART_ROWS`] rows.
fn part_rows(saturation_s: u64, open: usize) -> Result<usize, String> {
    let open = open as u64;
    if open > PART_ROWS {
        return Err(format!(
            "the tape's open section holds {open} rows inside steady_s, above the {PART_ROWS} rows of a part"
        ));
    }
    let rate_rows = saturation_s.saturating_mul(ROWS_PER_SECOND).min(PART_ROWS);
    Ok(rate_rows.max(open) as usize)
}

/// Reserves and touches the storage of one part's rows for a plan and a tape [`totals`] takes, and returns it
/// holding the rows [`part_rows`] states, which are the rows a part runs in. The pinger case calls it before it
/// brings its port up, so a plan whose rows find no memory starts no port and creates no file.
///
/// # Errors
///
/// What [`totals`] and [`part_rows`] refuse, and no memory for the rows.
fn reserved(plan: &Plan, tape: &Tape) -> Result<Vec<Stamp>, String> {
    totals(plan, tape)?;
    let rows = part_rows(plan.saturation_s, tape.open.len())?;
    let mut stamps = Vec::new();
    let reserved = stamps.try_reserve_exact(rows);
    reserved.map_err(|_| format!("no memory for the {rows} rows of a part"))?;
    stamps.resize(rows, Stamp::default());
    Ok(stamps)
}

/// The two patch sets of the native install as the header's `facts` state them ahead of `plan_sha256`:
/// `install_patches`, the digest `installed` or `null` for an install that gave none, and `commit_patches`,
/// the digest `committed`.
fn patch_sets(installed: Option<&str>, committed: &str) -> String {
    let installed = installed.map_or_else(|| "null".to_owned(), |digest| format!("\"{digest}\""));
    format!("\"install_patches\":{installed},\"commit_patches\":\"{committed}\"")
}

/// Runs the five parts in the file's order from `end`, each part's rows in the storage of `rows`, and writes
/// the samples file to `out`, each part's rows behind the part. `out` is flushed behind the header and behind
/// each part, ahead of the next part's begin. A rate part's two lines hold the snapshots of both ports'
/// allowance counters that the run takes at the part's two bounds, as the rule COUNTERS states them: its own
/// port's by `counters`, a function over the transport, which the end owns through the run, and the
/// responder's by [`Pinger::ask`]. A rate part starts behind the answer of its opening ask alone: an ask
/// whose second ran out does not show that the responder's read is done, so the run ends there, ahead of its
/// own port's read and of the part's begin read. A closing ask with no answer leaves the responder's port of
/// that bound at none. An end runs once: a run numbers its bounds from one, and the responder
/// answers no bound of a pinger's word a second time.
///
/// # Errors
///
/// What [`totals`] refuses, a storage shorter than the open part, an open part whose due request the transport
/// did not take for [`PATIENCE_US`], a rate part whose opening ask got no answer inside its second, refused
/// with its name, its place among the run's parts and the bound, a rate part that filled the storage of its
/// rows, a part with a row that
/// ended more than `u32::MAX` microseconds behind its send, refused once the part ended with none
/// of its rows written, a part in or ahead of which a clock read stood below the read before it, as [`risen`]
/// holds the reads, refused behind that part or behind the ask the read stood in, ahead of every other
/// refusal of the part and with none of its rows written, and a failed write to `out`. A run's pinger ends
/// no row below its
/// send, since each of the run's reads is held to the read before it; the first half of the refusal's
/// sentence for a row is the pinger's own, for one that is driven without a run. Only the first two stand
/// ahead of the header line.
fn run<'a, D: Datagrams<'a>>(
    end: &mut End<'_, 'a, D>,
    (plan, tape, commit): (&Plan, &Tape, &str),
    rows: Vec<Stamp>,
    clock: &impl Fn() -> u64,
    counters: fn(&D) -> Counters,
    out: &mut impl Write,
) -> Result<(), String> {
    let totals = totals(plan, tape)?;
    let counts: Vec<String> = totals
        .iter()
        .map(|total| datagrams(*total).to_string())
        .collect();
    let header = format!(
        "{{\"raw\":\"wire\",{},\"built_from\":\"{commit}\",\"facts\":{{\"data_datagrams\":[{}],{},\"plan_sha256\":\"{}\",\"tape_sha256\":\"{}\"}}}}",
        tape.members,
        counts.join(","),
        patch_sets(spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES),
        plan.sha256,
        tape.sha256
    );
    let mut pinger = Pinger::new(end, totals, rows);
    if pinger.room < tape.open.len() {
        return Err(format!(
            "the storage of {} rows is shorter than the open part",
            pinger.room
        ));
    }
    let unwritten = |error: std::io::Error| format!("the samples file is not written: {error}");
    let headed = writeln!(out, "{header}").and_then(|()| out.flush());
    headed.map_err(unwritten)?;
    // SPAN: every read of the run's clock, the pinger's and the asks', is held to the read before it, and a
    // read that fell ends the run behind the step it stood in, ahead of the next and ahead of what the step
    // itself returned.
    let clock = &Rising {
        clock,
        last_us: std::cell::Cell::new(0),
        fell: std::cell::Cell::new(false),
    };
    let falls = |name: &str| match clock.fell() {
        true => Err(format!(
            "a clock read stood below the read before it, at the part {name} or ahead of it"
        )),
        false => Ok(()),
    };
    let steady = pinger.open(plan.population_objects, &tape.open, clock);
    falls("open")?;
    let steady = steady?;
    let outlasted = |name: &str| {
        format!(
            "a row of the part {name} ended below its send or more than {} microseconds behind it, a span its stamp does not hold",
            u32::MAX
        )
    };
    if pinger.outlasted {
        return Err(outlasted("open"));
    }
    let open = Beside::Open(&tape.open);
    part(out, ("open", 0), steady, &pinger.rows, &open).map_err(unwritten)?;
    let duration_us = plan.saturation_s.saturating_mul(1_000_000);
    for ((name, section, fill, depth), place) in [
        ("hit-1", &tape.saturation, false, 1),
        ("hit", &tape.saturation, false, plan.concurrency),
        ("fill-1", &tape.load, true, 1),
        ("fill", &tape.load, true, plan.concurrency),
    ]
    .into_iter()
    .zip(2..)
    {
        // The exchange with the responder stands outside the pinger's own two reads, which stand next to the
        // part's begin read and its end read inside `closed`. A part is refused here, ahead of both, where
        // its opening ask got no answer: the responder's read can then still be under way. The drain stands
        // ahead of the opening bound, so both ports' reads of that bound follow it.
        pinger.drain();
        let owner = pinger.ask(clock);
        falls(name)?;
        let Some(owner) = owner else {
            return Err(format!(
                "the part {name}, part {place} of the run's 5, is not started: the ask of its opening bound, bound {} of the run's {BOUNDS}, got no answer within {} second",
                pinger.asked,
                LOST_US / 1_000_000
            ));
        };
        let ahead = Snapshot {
            client: counters(&pinger.end.link),
            owner,
        };
        let span = pinger.closed(section, fill, depth as usize, duration_us, clock);
        falls(name)?;
        // A part that is refused is written on no line, so it takes no snapshot behind it.
        if pinger.rows.len() >= pinger.room {
            return Err(format!(
                "the part {name} filled the storage of its {} rows",
                pinger.room
            ));
        }
        if pinger.outlasted {
            return Err(outlasted(name));
        }
        let client = counters(&pinger.end.link);
        let behind = Snapshot {
            client,
            owner: pinger.ask(clock).flatten(),
        };
        falls(name)?;
        let bounds = Beside::Rate([ahead, behind]);
        part(out, (name, depth), span, &pinger.rows, &bounds).map_err(unwritten)?;
    }
    Ok(())
}

/// SPAN: a clock as the pinger reads it: its read, in microseconds, and whether a read of it fell. Behind a
/// read that fell the pinger starts no exchange, sends no queued datagram and ends no exchange as complete:
/// a part does no further work of an exchange and an ask takes no further turn. Both end on the flag that
/// the read set, also where a later read stands above the old mark: the flag stays set, and the reads
/// stand still only for as long as the clock reads below that mark.
trait Clock {
    /// The clock's read.
    fn read(&self) -> u64;
    /// Whether a read stood below the read before it.
    fn fell(&self) -> bool;
}

/// A clock that no run holds to its earlier reads, as a case hands one to the pinger: it states no fall.
impl<C: Fn() -> u64> Clock for C {
    fn read(&self) -> u64 {
        self()
    }

    fn fell(&self) -> bool {
        false
    }
}

/// SPAN: the clock of a run, each read held to the read before it by [`risen`].
struct Rising<'c, C> {
    clock: &'c C,
    /// The greatest read so far.
    last_us: std::cell::Cell<u64>,
    fell: std::cell::Cell<bool>,
}

impl<C: Fn() -> u64> Clock for Rising<'_, C> {
    fn read(&self) -> u64 {
        risen((self.clock)(), &self.last_us, &self.fell)
    }

    fn fell(&self) -> bool {
        self.fell.get()
    }
}

/// SPAN: holds a clock read to the read before it. Returns `read_us`, or the greatest read so far, `last_us`,
/// where `read_us` stands below it, which a clock that only rises does not give, and then sets `fell`. A
/// run that reads its clock through this function counts no span and no part's time from a later read to
/// an earlier one. Behind a read that fell the returned value stands at `last_us` for as long as the clock
/// reads below it, so nothing waits on that value to pass a later mark: the run judges `fell` behind each
/// read its waits go on by, starts no exchange from the read that fell on, and ends at the part that read
/// stood in or ahead of.
fn risen(read_us: u64, last_us: &std::cell::Cell<u64>, fell: &std::cell::Cell<bool>) -> u64 {
    if read_us < last_us.get() {
        fell.set(true);
    }
    last_us.set(last_us.get().max(read_us));
    last_us.get()
}

/// What the pinger reads, checks and reserves ahead of its port, apart from the samples path: the plan, the tape
/// the plan runs and the rows' storage [`reserved`] for them. `plan` and `tape` load the two texts, as
/// [`loaded`] does, the tape's by the bound it is handed: [`tape_bytes`] of the plan's population. The plan's
/// text is loaded, read and judged ahead of the tape's load, so a plan out of form
/// is refused whatever stands at the tape's path, and each text is dropped where its reading ends, the tape's
/// ahead of the reservation of the rows' storage.
///
/// # Errors
///
/// In this order: a plan's text that `plan` does not load and what [`Plan::read`] refuses of it, a population
/// that gives the tape's file no bound, a tape's text
/// that `tape` does not load and what [`Tape::of`] refuses of it, a `commit` that is not 40 lowercase
/// hexadecimal digits, and what [`reserved`] refuses.
fn admitted(
    plan: impl FnOnce() -> Result<String, String>,
    tape: impl FnOnce(u64) -> Result<String, String>,
    commit: &str,
) -> Result<(Plan, Tape, Vec<Stamp>), String> {
    // Each text lives to the end of its statement: the plan's is read and dropped ahead of the tape's load, and
    // the tape's ahead of the reservation below.
    let plan = Plan::read(&plan()?)?;
    let tape = Tape::of(&tape(tape_bytes(plan.population_objects)?)?, &plan)?;
    if !hexadecimal(commit, 40) {
        return Err("KESTRIKE_RAW_COMMIT is not 40 lowercase hexadecimal digits".to_owned());
    }
    let rows = reserved(&plan, &tape)?;
    Ok((plan, tape, rows))
}

/// INPUTS: [`admitted`] of the launcher's two files, the plan's at `plan` and the tape's at `tape`, each
/// loaded as [`loaded`] loads it: the plan's inside [`PLAN_BYTES`], and the tape's inside the bound that
/// `admitted` hands its loader. The pinger's case reads its inputs through this function alone.
///
/// # Errors
///
/// As [`admitted`], with what [`loaded`] refuses of each file.
fn entered(plan: &Path, tape: &Path, commit: &str) -> Result<(Plan, Tape, Vec<Stamp>), String> {
    admitted(
        || loaded("KESTRIKE_RAW_PLAN", plan, PLAN_BYTES),
        |bound| loaded("KESTRIKE_RAW_TAPE", tape, bound),
        commit,
    )
}

/// INPUTS: the most bytes the file of the tape holds that a plan of `population` objects runs, a working
/// value and the one bound both raw cases hold that file to, this case and the raw volume's:
/// [`TAPE_LINES_BYTES`], a row of the load and of the saturation section for each object, and
/// [`PART_ROWS`] rows of the open section, each row at its [`TAPE_ROW_BYTES`]. A case's reader takes an
/// open section of more rows than that where no more of them lie inside `steady_s`; this bound refuses
/// such a tape only where its bytes pass it, and counts no rows. The tool prints no plan beside such a
/// tape: it prints a plan only for a workload whose tape holds [`PART_ROWS`] rows at the most in each
/// section.
///
/// # Errors
///
/// A population whose bound passes 64 bits.
pub(crate) fn tape_bytes(population: u64) -> Result<u64, String> {
    let [load, open, saturation] = TAPE_ROW_BYTES;
    let rows = population.checked_mul(load + saturation);
    let fixed = TAPE_LINES_BYTES + PART_ROWS * open;
    let bound = rows.and_then(|rows| rows.checked_add(fixed));
    bound.ok_or_else(|| {
        format!("the plan's population_objects of {population} gives its tape's file no bound in 64 bits")
    })
}

/// Loads the text of the regular file at `path`, which the environment value `name` names and which holds
/// `limit` bytes at the most: [`PLAN_BYTES`] for a plan's file, and for a tape's file what [`tape_bytes`]
/// states from its plan.
///
/// The open waits for no writer and takes no controlling terminal, and the opened file is judged ahead of any
/// read: a FIFO, a directory or a device at the path is refused by its type, and a file that reports more
/// bytes than the bound by its length, with none of its bytes read or held. Of a file that reports a length
/// inside the bound the loader reserves that length and reads the bound's bytes and one more at the most,
/// whatever the file yields. A file that yields more bytes than it reports, one that grows under the read
/// among them, is loaded whole where what it yields stays inside the bound, and is refused at the first
/// byte above the bound, with none of its bytes handed on. The bound is one on the bytes read: the vector
/// that takes bytes above the reported length grows as a vector does, and its capacity can stand above
/// them. The loader hands a loaded text on and reads none of it: how far a reader takes a tape's text, and
/// whether it comes to the text's digest, is [`Tape::of`]'s, and a tape that is refused behind its load
/// costs the memory of its length.
///
/// # Errors
///
/// Each with `name`: the error of the open, of the opened file's metadata or of the read; an opened file that
/// is no regular file; a file of more bytes than the bound, by the length it reports or by the bytes it
/// yields; a length whose bytes find no memory; and bytes that are no UTF-8 text.
fn loaded(name: &str, path: &Path, limit: u64) -> Result<String, String> {
    use std::io::Read as _;
    let failed = |error: std::io::Error| format!("{name}: {error}");
    let longer =
        || format!("{name}: the file holds more than the {limit} bytes its text is read to");
    // `O_NONBLOCK` opens a FIFO with no writer at once, and `O_NOCTTY` keeps a terminal from becoming the
    // process's controlling one. A read of a regular file is the same under both.
    let mut options = std::fs::OpenOptions::new();
    let flags = libc::O_NONBLOCK | libc::O_NOCTTY;
    let file = options.read(true).custom_flags(flags).open(path);
    let file = file.map_err(failed)?;
    let opened = file.metadata().map_err(failed)?;
    if !opened.is_file() {
        return Err(format!("{name}: the opened file is no regular file"));
    }
    if opened.len() > limit {
        return Err(longer());
    }
    let mut bytes = Vec::new();
    let room = usize::try_from(opened.len()).ok();
    let room = room.and_then(|length| bytes.try_reserve_exact(length).ok());
    room.ok_or_else(|| format!("{name}: no memory for the file's bytes"))?;
    let read = file.take(limit.saturating_add(1)).read_to_end(&mut bytes);
    if read.map_err(failed)? as u64 > limit {
        return Err(longer());
    }
    String::from_utf8(bytes).map_err(|_| format!("{name}: the file's bytes are no UTF-8 text"))
}

/// Refuses a run whose transport started a recovery of its port: the restart's pause, and the memory it takes,
/// stood inside the spans of the exchanges then in flight, so the run's rows are no ceiling's.
fn unrecovered(resets: u64) -> Result<(), String> {
    match resets {
        0 => Ok(()),
        resets => Err(format!(
            "the transport started {resets} recoveries of its port inside the run"
        )),
    }
}

/// A case's verdict behind its teardown, from what its run returned, the recoveries its transport started and
/// whether its earlier lines reached standard error. `last` writes the case's last line, and is called only
/// where the run ended whole, no recovery was started and every earlier line was written.
///
/// # Errors
///
/// In this order: the run's own refusal, what [`unrecovered`] refuses, and a line that did not reach standard
/// error, the last one among them.
fn verdict(
    ran: Result<(), String>,
    resets: u64,
    told: std::io::Result<()>,
    last: impl FnOnce() -> std::io::Result<()>,
) -> Result<(), String> {
    ran?;
    unrecovered(resets)?;
    let told = told.and_then(|()| last());
    told.map_err(|error| format!("a line of the case did not reach standard error: {error}"))
}

/// Checks the samples path ahead of the port's start: an absolute path with no entry, whose directory and every
/// directory above it root and the running user alone own and can write, as [`private_state_dir`] checks them, so
/// no other user can replace an entry on the path before the file's creation. That check takes a link on the way
/// where root or the running user owns it and holds every entry the link's target leads through to the same
/// rule. The path is itself no second name: one whose file name ends in [`PENDING`] is refused ahead of every
/// reading, since a passed run's file there would stand under the name of a run that failed or has not ended,
/// which `measure-raw-pair lines` refuses. The file's second name, [`pending`] of the path, lies in the same
/// directory and is held to the same reading: it holds no entry. The creation refuses an entry that stands at
/// the second name all the same, and the link that gives the file its final name one that stands there. Returns
/// the second name.
///
/// # Errors
///
/// The sentence of the first check the path fails: a relative path, a path whose file name ends in [`PENDING`],
/// a directory on the path that is unread or that another user owns or can write, what [`vacant`] refuses of
/// the path, and what it refuses of the second name, with that name.
fn placed(samples: &Path) -> Result<PathBuf, String> {
    // SAFETY: reads the effective user ID.
    let user = unsafe { libc::geteuid() };
    placed_below(samples, |parent| private_state_dir(parent, user))
}

/// [`placed`] by the check `private` makes of the path's directory, which names the first directory it refuses:
/// the path is absolute and its file name does not end in [`PENDING`], its directory passes `private`, and then
/// the readings of the path and of its second name, [`vacant`], decide.
///
/// # Errors
///
/// As for [`placed`], in that order.
fn placed_below(
    samples: &Path,
    private: impl FnOnce(&Path) -> Result<(), PathBuf>,
) -> Result<PathBuf, String> {
    if !samples.is_absolute() {
        return Err("KESTRIKE_RAW_SAMPLES is no absolute path".to_owned());
    }
    let name = samples.file_name();
    if name.is_some_and(|name| name.as_encoded_bytes().ends_with(PENDING.as_bytes())) {
        return Err(format!(
            "KESTRIKE_RAW_SAMPLES ends in {PENDING}, the suffix of the name the file holds until the case \
             passed"
        ));
    }
    let parent = samples.parent().unwrap_or(samples);
    if let Err(shared) = private(parent) {
        return Err(format!(
            "KESTRIKE_RAW_SAMPLES lies under {shared:?}, which is unread or another user can write"
        ));
    }
    vacant(samples)?;
    let second = pending(samples);
    match vacant(&second) {
        Ok(()) => Ok(second),
        Err(reason) => Err(format!(
            "{reason}: {second:?}, the name the file holds until the case passed"
        )),
    }
}

/// The samples file's second name: `samples` with the suffix [`PENDING`], an entry of the same directory.
fn pending(samples: &Path) -> PathBuf {
    let mut name = samples.as_os_str().to_owned();
    name.push(PENDING);
    PathBuf::from(name)
}

/// Whether no entry stands at `samples`, read without following a link there. A path that goes on behind its
/// file's name, by a separator or a `.`, is refused first: an lstat of such a path follows a link at the name.
///
/// # Errors
///
/// A path that does not end in the name of a file, an entry at the path, a link without a target among them, and
/// a path that is read as neither an entry nor the lack of one, as a path below a file is.
fn vacant(samples: &Path) -> Result<(), String> {
    let path = samples.as_os_str().as_encoded_bytes();
    let named = samples.file_name();
    if !named.is_some_and(|name| path.ends_with(name.as_encoded_bytes())) {
        return Err("KESTRIKE_RAW_SAMPLES does not end in the name of a file".to_owned());
    }
    match samples.symlink_metadata() {
        Ok(_) => Err("KESTRIKE_RAW_SAMPLES names a path that holds an entry".to_owned()),
        Err(absent) if absent.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(unread) => Err(format!(
            "KESTRIKE_RAW_SAMPLES names a path that is not read: {unread}"
        )),
    }
}

/// Creates the samples file at `path`, its second name, for its owner alone. The open fails for an existing
/// entry, a link at the path included, so an earlier run's file keeps its bytes.
fn created(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

/// Gives the samples file at `second` its final name `samples`, an entry of the same directory, with no
/// replacement. The directory is opened first and its handle kept, so two steps that can fail follow the
/// link: the second name's removal and a sync of the directory, behind which the final name is kept. The link
/// is a hard link, which fails where an entry stands at `samples`. `removed` removes an entry, as
/// [`std::fs::remove_file`] does, and `synced` syncs the directory, as [`std::fs::File::sync_all`] does. The
/// final name stands from the link on, while those two steps can still fail. Where the second name's removal
/// fails with the entry still there, the file stands under that name: the final name is removed again and the
/// directory synced once more, and the refusal says whether both were done. Where the second name is gone,
/// by the removal or because the removal finds no entry, as behind another process that removed it, the
/// final name is the file's one name: it is kept, so a run that passed does not lose its samples, and where
/// the sync then fails the refusal says that the name stands with its directory not synced. A case that is
/// stopped behind the link leaves the file at `samples`.
///
/// # Errors
///
/// A directory that is not opened and a link that is not made, each with no entry made at `samples`. A
/// removal that fails behind the link, with what became of the final name: removed again with the
/// directory synced, or possibly still there, with the error of the step that did not take it back. A sync
/// that fails behind the removal, with the file at `samples` alone.
fn named(
    second: &Path,
    samples: &Path,
    removed: impl Fn(&Path) -> std::io::Result<()>,
    synced: impl Fn(&std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    let unnamed =
        |error: std::io::Error| format!("the samples file does not take its final name: {error}");
    let directory = std::fs::File::open(samples.parent().unwrap_or(samples)).map_err(unnamed)?;
    std::fs::hard_link(second, samples).map_err(unnamed)?;
    let removal = match removed(second) {
        // A second name that is no entry is gone as one this step removed.
        Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removal => removal,
    };
    let Err(error) = removal else {
        // The final name is the file's one name from here on: a sync that fails leaves it standing.
        return synced(&directory).map_err(|unsynced| {
            format!(
                "the samples file's final name is not settled: {unsynced}; the file stands under that \
                 name alone, and its directory is not synced"
            )
        });
    };
    // The link stands beside the second name, whose removal failed: the final name is taken back, and the
    // refusal says whether it was.
    let undone = removed(samples).and_then(|()| synced(&directory));
    Err(match undone {
        Ok(()) => format!(
            "the samples file's final name is not settled: {error}; the name is removed again and its \
             directory synced"
        ),
        Err(kept) => format!(
            "the samples file's final name is not settled: {error}; the name may still stand, since its \
             removal is not settled either: {kept}"
        ),
    })
}

/// The pinger's last act. Where `passed`, the case's verdict behind every check of it, is `Ok`, the samples
/// file at `second` takes its final name `samples`, as [`named`] gives it. Where the verdict is a refusal,
/// nothing is touched: the file keeps its second name and no entry is made at `samples`.
///
/// # Errors
///
/// The verdict's refusal, and what [`named`] refuses.
fn concluded(passed: Result<(), String>, second: &Path, samples: &Path) -> Result<(), String> {
    passed?;
    let removed = |entry: &Path| std::fs::remove_file(entry);
    named(second, samples, removed, std::fs::File::sync_all)
}

/// The samples file behind a buffer. A flush hands the buffered bytes to the file and returns once the file's
/// device holds them, so none of them is left to be written back while a later part is timed.
struct Settled(std::io::BufWriter<std::fs::File>);

impl Write for Settled {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()?;
        self.0.get_ref().sync_data()
    }
}

/// The word a pinger names itself by: eight bytes of the system's randomness, so two pingers share it only where
/// two such draws are equal, whatever their hosts' clocks and process numbers read.
fn pinger_word() -> std::io::Result<u64> {
    let mut word = [0; 8];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut word)?;
    Ok(u64::from_le_bytes(word))
}

/// Writes `line` to standard error itself, past the test harness's capture of what a case prints through the
/// print macros, so a launcher reads the line while the case runs and behind a case that passed. The line is
/// handed over in one write to a second descriptor of standard error, so a descriptor that takes no write
/// fails the call, where the standard library's own handle reports such a write as done. A write that fails is
/// returned and unwinds nothing, so it stands in no teardown's way.
fn observe(line: std::fmt::Arguments<'_>) -> std::io::Result<()> {
    let line = format!("{line}\n");
    let descriptor = std::io::stderr().as_fd().try_clone_to_owned()?;
    std::fs::File::from(descriptor).write_all(line.as_bytes())
}

/// Writes a case's four closing lines: its transport's report, the port's allowance counters as they stood
/// before the case's first turn and behind its last, the ops reports of its header, payload and receive
/// pools, each behind its pool's name, and the datagrams its end dropped, as [`Drops`] writes them.
fn closing(
    report: &impl std::fmt::Debug,
    before: &impl std::fmt::Debug,
    after: &impl std::fmt::Debug,
    [header, payload, receive]: &[impl std::fmt::Debug; 3],
    drops: &Drops,
) -> std::io::Result<()> {
    observe(format_args!("observe: raw-wire transport {report:?}"))?;
    observe(format_args!(
        "observe: raw-wire allowances before {before:?} after {after:?}"
    ))?;
    observe(format_args!(
        "observe: raw-wire pools header {header:?} payload {payload:?} receive {receive:?}"
    ))?;
    observe(format_args!("observe: raw-wire drops {drops}"))
}

/// The responder of the raw wire: it brings the owner host's port up, writes [`READY`] to standard error and
/// answers each request of the pinger from prepared buffers, and each bound that the pinger whose exchange
/// its slot 0 holds asks at, once, with a read of its
/// port's allowance counters, as the rule COUNTERS states, until a SIGTERM or the serving time ends it, then
/// stops the port with its proof and tears down in order, with the pools' ops reports held to
/// [`PoolRule::Pressure`] at its transport's `exhausted` count. It reads `KESTRIKE_PEER` and the peer's next
/// hop ahead of the port's start, and reads the allowance counters and the pools' ops reports behind its last
/// turn while the port still runs.
/// Behind the teardown it fails, as [`verdict`] decides, where its transport started a recovery of the port and
/// where one of its lines did not reach standard error, having served no turn and written no further line where
/// the readiness line did not. A transport that fails a send or a receive panics inside the turn, ahead of the
/// ordered teardown, and the port's drop attempts the port's stop on the unwind: the case then fails behind the
/// function's bus mastering shown off with no request of its own pending, and its thread parks for good where
/// that is not shown.
#[test]
#[ignore = "needs a cell: root, the owner host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, and KESTRIKE_PEER"]
fn the_owner_answers_prepared_datagrams() {
    let _term = IgnoredTerm::outside_serving();
    let seconds: u64 =
        std::env::var("KESTRIKE_SERVE_SECONDS").map_or(3600, |text| text.parse().unwrap());
    let (mappings, lock) = mappings();
    let peers = [(peer(), CLIENT_PORT)];
    // A peer with no recorded next hop is refused here, ahead of the port's start; the bring-up reads the
    // same record for its wire behind that start.
    stations(&mappings, OWNER_PORT, &peers).expect("the peer's next hop is recorded");
    let mut closed = None;
    let supervisor = Arc::new(Unexpected);
    served_under(
        &mappings,
        lock,
        (OWNER_PORT, &peers),
        supervisor,
        &mut (),
        |dataplane, ()| {
            let Dataplane {
                transport: burst,
                view,
                arena,
                pools,
                ..
            } = dataplane;
            let before = burst.port().allowances();
            let source = arena.acquire(PoolKind::ReadResponse);
            let mut end = End::new(burst, view, source.expect("a buffer for the DATA payloads"));
            end.count_by(|link| link.port().allowances());
            let mut serving = Serving::start(Duration::from_secs(seconds));
            let ready = observe(format_args!("{READY}"));
            while ready.is_ok() && serving.keep() {
                end.answer();
            }
            drop(serving);
            let (link, source, drops) = end.into_parts();
            drop(source);
            let report = link.report();
            let after = link.port().allowances();
            let port = link.into_port();
            let ops = pools.map(PacketMempool::report);
            let told = ready.and_then(|()| closing(&report, &before, &after, &ops, &drops));
            let rule = PoolRule::Pressure {
                exhausted: report.exhausted,
            };
            closed = Some((report.resets, told));
            (port, rule)
        },
    );
    let (resets, told) = closed.expect("the bring-up ran the case's body");
    let ended = verdict(Ok(()), resets, told, || Ok(()));
    ended.unwrap_or_else(|reason| panic!("{reason}"));
}

/// The pinger of the raw wire: against the responder, the tape's open section and the four rate parts run from
/// prepared buffers, and the samples file holds a row for each exchange and, on each rate part's two lines,
/// both ports' allowance counters at the part's bounds, its own port's read by the function the case gives
/// the run. Before it brings its port up, the case
/// checks the samples path and the file's second name, paths with no entry below directories no other user owns
/// or can write, reads its inputs and reserves the rows' storage, as [`entered`] does, draws its word, and reads
/// `KESTRIKE_PEER` and the peer's next hop. It creates the samples file under its second name once the port is
/// started. What ends the run behind that, a samples file that is not created or not synced and each error
/// that [`run`] states, a rate part whose opening ask got no answer among them, is written to standard
/// error ahead of the teardown and fails the case behind it, as a recovery of the port inside the run does, and
/// the case writes its last line, `observe: raw-wire samples written`, only where none of them did, as
/// [`verdict`] decides. Behind that verdict, as its last act, the case gives the file its final name, as
/// [`concluded`] does: the file appears at the samples path only behind a verdict that passed, and a pinger that
/// failed ahead of that act leaves no entry there. The pinger's exit status is still the verdict: a pinger that
/// fails or is stopped while it settles the name can leave the file at the path. The allowance
/// counters and the pools' ops reports are read behind the last turn while the port still runs, and the
/// teardown holds the pools' ops reports to [`PoolRule::Pressure`] at the transport's `exhausted` count. A
/// transport that fails a send or a receive panics inside the turn, ahead of the ordered teardown, and the
/// port's drop attempts the port's stop on the unwind: the case then fails behind the function's bus mastering
/// shown off, and its thread parks for good where that is not shown.
#[test]
#[ignore = "needs a cell: root, the client host's dataplane ENI bound by kestrike-bind and named by KESTRIKE_MAPPINGS, KESTRIKE_PEER, the responder's readiness line and the KESTRIKE_RAW_* values of the module's text"]
fn the_client_times_prepared_datagrams() {
    let var = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("set {name}; see the module's text"))
    };
    let samples = var("KESTRIKE_RAW_SAMPLES");
    let samples = Path::new(&samples);
    let second = placed(samples).unwrap_or_else(|reason| panic!("{reason}"));
    let commit = var("KESTRIKE_RAW_COMMIT");
    let (plan, tape) = (var("KESTRIKE_RAW_PLAN"), var("KESTRIKE_RAW_TAPE"));
    // The tape's file is opened only behind a plan that reads, and each text is dropped inside the call, ahead
    // of the reservation of the rows' storage and of the port's start.
    let inputs = entered(Path::new(&plan), Path::new(&tape), &commit);
    let (plan, tape, rows) = inputs.unwrap_or_else(|reason| panic!("{reason}"));
    let word = pinger_word().unwrap_or_else(|error| panic!("/dev/urandom: {error}"));
    let (mappings, lock) = mappings();
    let peers = [(peer(), OWNER_PORT)];
    // A peer with no recorded next hop is refused here, ahead of the port's start; the bring-up reads the
    // same record for its wire behind that start.
    stations(&mappings, CLIENT_PORT, &peers).expect("the peer's next hop is recorded");
    let mut closed = None;
    let supervisor = Arc::new(Unexpected);
    served_under(
        &mappings,
        lock,
        (CLIENT_PORT, &peers),
        supervisor,
        &mut (),
        |dataplane, ()| {
            let Dataplane {
                transport: burst,
                view,
                arena,
                pools,
                ..
            } = dataplane;
            let before = burst.port().allowances();
            let source = arena.acquire(PoolKind::ReadResponse);
            let mut end = End::new(burst, view, source.expect("a buffer for the DATA payloads"));
            end.name_pinger(word);
            let file = created(&second);
            let written = file
                .map_err(|error| format!("the samples file is not created new: {error}"))
                .and_then(|file| {
                    let start = Instant::now();
                    let clock = || start.elapsed().as_micros() as u64;
                    let mut out = Settled(std::io::BufWriter::new(file));
                    run(
                        &mut end,
                        (&plan, &tape, &commit),
                        rows,
                        &clock,
                        |link| link.port().allowances(),
                        &mut out,
                    )?;
                    // The run's last flush settled every byte and the file's length; this sync also settles the
                    // metadata a sync of the data may leave, once, behind the last timed part.
                    let synced = out.0.get_ref().sync_all();
                    synced.map_err(|error| format!("the samples file is not synced: {error}"))
                });
            let (link, source, drops) = end.into_parts();
            drop(source);
            let report = link.report();
            let after = link.port().allowances();
            let port = link.into_port();
            // The run's refusal is written first, since a teardown that fails panics ahead of the verdict
            // below, and written without a panic of its own.
            if let Err(reason) = &written {
                let _ = observe(format_args!("the raw wire case ends: {reason}"));
            }
            let ops = pools.map(PacketMempool::report);
            let told = closing(&report, &before, &after, &ops, &drops);
            let rule = PoolRule::Pressure {
                exhausted: report.exhausted,
            };
            closed = Some((written, report.resets, told));
            (port, rule)
        },
    );
    let (written, resets, told) = closed.expect("the bring-up ran the case's body");
    let last = || observe(format_args!("observe: raw-wire samples written"));
    let ended = verdict(written, resets, told, last);
    // The file takes its final name behind every check of the verdict, and a refusal of that step fails the
    // case as well.
    let ended = concluded(ended, &second, samples);
    ended.unwrap_or_else(|reason| panic!("{reason}"));
}

#[path = "raw_wire_tests.rs"]
mod tests;
